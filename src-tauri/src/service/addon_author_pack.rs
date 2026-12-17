//! The author mode, packing (plans/addons_api_support/11-catalog-distribution.md §3.4, R9, R18; stage K8): the working
//! folder of an addon becomes the release assets the catalog accepts —
//!
//! - `<id>-<ver>.zip` when the package fits one asset (under 2 GiB);
//! - `<id>-<ver>.part<N>.zip`, N = 1..K, otherwise: every part a zip of its own, all unpack into one folder, no file
//!   in two parts, `addon.ltx` first in `part1`.
//!
//! The same split as `make_zips` of the validator (`catalog/validator/gwcat/package.py`): files in the order
//! `addon.ltx`, then by lower-case path; a part is closed before an estimate of its size passes the limit. The estimate
//! here is an upper bound for stored, deflate and zstd alike (the worst growth of incompressible data plus the zip
//! headers), and the real size of every part is checked after it is written. Compression — stored, deflate or zstd
//! (11 §3.4; the validator reads zstd with Python 3.14+, `release.yml` uses 3.14).
//!
//! The archives are reproducible: fixed order, fixed time stamps (2000-01-01, as `make_zips`), fixed permissions —
//! packing the same folder again gives the same bytes, so a re-run of a publication sees the uploaded assets as its
//! own. `pack.json` beside the assets remembers the fingerprint of the folder: an unchanged folder is not packed again.
//!
//! After packing, every part is read back with the rules of the validator (`inspect_zip`, `merge_parts`,
//! `classify_assets`, `check_layout`) — the author never uploads what the CI would refuse for its layout.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use super::addon_author::{self as author, Findings, ManifestSummary, PART_MAX_BYTES};

pub const PACK_FILE: &str = "pack.json";
const PACK_SCHEMA: u32 = 1;
/// Bump when the bytes of the archives change for the same folder (order, options): an older `pack.json` is stale.
const PACK_FORMAT: u32 = 1;
const COPY_BUF: usize = 1 << 20;
/// Zip headers of one entry besides its name (local header, data descriptor, central directory, zip64 extras).
const ENTRY_OVERHEAD: u64 = 256;

pub const ERR_PACK: &str = "AUTHOR_ERR_PACK";
pub const ERR_PART_TOO_LARGE: &str = "AUTHOR_ERR_PART_TOO_LARGE";
pub const ERR_CANCELLED: &str = "AUTHOR_ERR_CANCELLED";
pub const ERR_CHECK: &str = "AUTHOR_ERR_CHECK";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
  Stored,
  #[default]
  Deflate,
  Zstd,
}

impl Compression {
  fn method(self) -> CompressionMethod {
    match self {
      Compression::Stored => CompressionMethod::Stored,
      Compression::Deflate => CompressionMethod::Deflated,
      Compression::Zstd => CompressionMethod::Zstd,
    }
  }
  fn level(self) -> Option<i64> {
    match self {
      Compression::Stored => None,
      Compression::Deflate => Some(6),
      Compression::Zstd => Some(3),
    }
  }
}

/// The name of asset `index` (1-based) of `count` (11 §3.4).
pub fn asset_name(id: &str, version: &str, index: usize, count: usize) -> String {
  if count == 1 { format!("{}-{}.zip", id, version) } else { format!("{}-{}.part{}.zip", id, version, index) }
}

/// An upper bound of the bytes `name` of `size` takes in a zip with any of the three methods: deflate grows
/// incompressible data by 5 bytes per 16 KiB block at most, zstd by about 1/256 (ZSTD_COMPRESSBOUND).
pub fn entry_estimate(name: &str, size: u64) -> u64 {
  size + size / 256 + 4096 + ENTRY_OVERHEAD + 2 * name.len() as u64
}

/// The files in the order of the package: `addon.ltx` first, then by lower-case path (as `make_zips`).
pub fn package_order(files: &BTreeMap<String, u64>) -> Vec<String> {
  let mut names: Vec<String> = files.keys().cloned().collect();
  names.sort_by_key(|n| (n != "addon.ltx", n.to_lowercase(), n.clone()));
  names
}

/// Splits the package into parts of at most `part_max` (estimated). A file larger than the limit gets a part of its
/// own (the real size is checked after packing; with compression it may still fit).
pub fn split_parts(files: &BTreeMap<String, u64>, part_max: u64) -> Vec<Vec<String>> {
  let mut groups: Vec<Vec<String>> = Vec::new();
  let mut current: Vec<String> = Vec::new();
  let mut current_size = 0u64;
  for name in package_order(files) {
    let size = entry_estimate(&name, files[&name]);
    if !current.is_empty() && current_size + size > part_max {
      groups.push(std::mem::take(&mut current));
      current_size = 0;
    }
    current.push(name);
    current_size += size;
  }
  if !current.is_empty() {
    groups.push(current);
  }
  groups
}

/// One asset of a release, packed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackedAsset {
  pub name: String,
  pub path: String,
  pub size: u64,
  pub sha256: String,
  pub files: usize,
}

/// `pack.json` beside the assets, and the answer of `pack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackResult {
  pub schema: u32,
  pub id: String,
  pub version: String,
  pub tag: String,
  pub compression: Compression,
  pub part_max: u64,
  /// The fingerprint of the packed folder (paths, sizes, modification times) and of the options.
  pub fingerprint: String,
  pub folder: String,
  pub out_dir: String,
  pub unpacked_size: u64,
  pub assets: Vec<PackedAsset>,
  /// True: the folder had not changed since the last packing, its archives are reused.
  #[serde(default)]
  pub reused: bool,
}

/// The progress of packing: `stage` = "pack" | "hash" | "check", the asset, bytes done of total.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackProgress {
  pub stage: &'static str,
  pub asset: String,
  pub done: u64,
  pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackError {
  pub code: &'static str,
  pub detail: String,
}

impl std::fmt::Display for PackError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    if self.detail.is_empty() { write!(f, "{}", self.code) } else { write!(f, "{}: {}", self.code, self.detail) }
  }
}

fn pack_err(code: &'static str, detail: impl Into<String>) -> PackError {
  PackError { code, detail: detail.into() }
}

fn io_err(what: &str, e: impl std::fmt::Display) -> PackError {
  pack_err(ERR_PACK, format!("{}: {}", what, e))
}

/// The fingerprint of a folder for `pack.json`: every packed path with its size and modification time, the options.
pub fn fingerprint(root: &Path, files: &BTreeMap<String, u64>, compression: Compression, part_max: u64) -> String {
  let mut h = Sha256::new();
  h.update(format!("format {} {:?} {}\n", PACK_FORMAT, compression, part_max).as_bytes());
  for (name, size) in files {
    let mtime = std::fs::metadata(root.join(name))
      .and_then(|m| m.modified())
      .ok()
      .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
      .map(|d| d.as_nanos())
      .unwrap_or(0);
    h.update(format!("{}\t{}\t{}\n", name, size, mtime).as_bytes());
  }
  crate::utils::hash::hex_lower(&h.finalize())
}

/// A previous packing of the same folder and options whose archives are all still in place (sizes match).
pub fn reusable(out_dir: &Path, fingerprint: &str) -> Option<PackResult> {
  let bytes = std::fs::read(out_dir.join(PACK_FILE)).ok()?;
  let mut prev: PackResult = serde_json::from_slice(&bytes).ok()?;
  let whole = prev.schema == PACK_SCHEMA
    && prev.fingerprint == fingerprint
    && !prev.assets.is_empty()
    && prev.assets.iter().all(|a| std::fs::metadata(&a.path).is_ok_and(|m| m.len() == a.size));
  whole.then(|| {
    prev.reused = true;
    prev
  })
}

/// Archives of this id and version left by an earlier packing (another split or compression) — removed before a new
/// packing, so the folder never holds a mix of `.zip` and `.partN.zip`.
fn remove_old_assets(out_dir: &Path, id: &str, version: &str) {
  let prefix = format!("{}-{}.", id, version);
  let Ok(read_dir) = std::fs::read_dir(out_dir) else { return };
  for entry in read_dir.flatten() {
    let name = entry.file_name().to_string_lossy().into_owned();
    if name.starts_with(&prefix) && (name.ends_with(".zip") || name.ends_with(".zip.tmp")) {
      let _ = std::fs::remove_file(entry.path());
    }
  }
  let _ = std::fs::remove_file(out_dir.join(PACK_FILE));
}

/// `create_dir_all(dir)` that notes the folders it really created (`create_dir` answered Ok), the parents first. Only
/// they may be removed again: a folder that was there is never in the list, also one named through `..` (a path that
/// does not exist yet as written, `out/new/../old`, may lead to an existing folder).
fn create_dirs(dir: &Path, created: &mut Vec<PathBuf>) -> std::io::Result<()> {
  if dir.as_os_str().is_empty() {
    return Ok(());
  }
  match std::fs::create_dir(dir) {
    Ok(()) => {
      created.push(dir.to_path_buf());
      return Ok(());
    }
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
    Err(_) if dir.is_dir() => return Ok(()),
    Err(e) => return Err(e),
  }
  match dir.parent() {
    Some(parent) => create_dirs(parent, created)?,
    None => return Err(std::io::Error::other("failed to create the whole tree")),
  }
  match std::fs::create_dir(dir) {
    Ok(()) => {
      created.push(dir.to_path_buf());
      Ok(())
    }
    Err(_) if dir.is_dir() => Ok(()),
    Err(e) => Err(e),
  }
}

/// Removes the folders `create_dirs` created (the deepest first) while they are empty.
fn remove_empty_dirs(created: &[PathBuf]) {
  for d in created.iter().rev() {
    if std::fs::remove_dir(d).is_err() {
      break;
    }
  }
}

/// Creates the output folder (the folders it created go to `created`) and refuses what can be refused before packing:
/// the folder inside the addon, a file that cannot fit a part without compression.
fn check_output(input: &PackInput<'_>, created: &mut Vec<PathBuf>) -> Result<(), PackError> {
  let out_real = create_dirs(input.out_dir, created).and_then(|_| input.out_dir.canonicalize()).map_err(|e| io_err("output folder", e))?;
  let root_real = input.root.canonicalize().map_err(|e| io_err("addon folder", e))?;
  // The archives inside the folder would be packed by the next run (the validator warns about `dist/` the same way)
  if out_real.starts_with(&root_real) {
    return Err(pack_err(ERR_PACK, "the output folder is inside the addon folder"));
  }
  if input.compression == Compression::Stored {
    if let Some((name, size)) = input.files.iter().find(|(n, s)| **s + ENTRY_OVERHEAD + 2 * n.len() as u64 > input.part_max) {
      return Err(pack_err(ERR_PART_TOO_LARGE, format!("{} ({} bytes) does not fit an asset of {} bytes without compression", name, size, input.part_max)));
    }
  }
  Ok(())
}

/// The input of `pack`.
pub struct PackInput<'a> {
  pub root: &'a Path,
  pub files: &'a BTreeMap<String, u64>,
  pub manifest: &'a ManifestSummary,
  pub out_dir: &'a Path,
  pub compression: Compression,
  pub part_max: u64,
}

/// Packs the working folder into the assets of a release (see the module doc). The check of the folder has passed
/// already (the caller refuses a folder with errors).
pub fn pack(input: &PackInput<'_>, progress: &dyn Fn(PackProgress), cancel: &AtomicBool) -> Result<PackResult, PackError> {
  let (id, version) = (input.manifest.id.as_str(), input.manifest.version.as_str());
  if id.is_empty() || version.is_empty() {
    return Err(pack_err(ERR_CHECK, "addon.ltx has no usable id / version"));
  }
  if input.files.is_empty() {
    return Err(pack_err(ERR_CHECK, "no files to pack"));
  }
  // A refusal before anything is written leaves no empty `<id>-<ver>` folder behind (the folders this call created are
  // removed again, while they are empty)
  let mut created = Vec::new();
  if let Err(e) = check_output(input, &mut created) {
    remove_empty_dirs(&created);
    return Err(e);
  }
  let fp = fingerprint(input.root, input.files, input.compression, input.part_max);
  if let Some(prev) = reusable(input.out_dir, &fp).filter(|p| {
    p.folder == input.root.display().to_string() && p.id == id && p.version == version && current_manifest(p).is_some()
  }) {
    return Ok(prev);
  }
  remove_old_assets(input.out_dir, id, version);

  let groups = split_parts(input.files, input.part_max);
  let total: u64 = input.files.values().sum();
  let mut assets = Vec::new();
  let written = write_assets(input, &groups, total, &mut assets, progress, cancel).and_then(|_| {
    // Read back with the rules of the validator
    progress(PackProgress { stage: "check", asset: String::new(), done: 0, total: assets.len() as u64 });
    let mut f = Findings::default();
    let paths: Vec<PathBuf> = assets.iter().map(|a| PathBuf::from(&a.path)).collect();
    check_assets(&paths, id, version, input.part_max, &mut f);
    if f.errors() > 0 {
      let detail = f.0.iter().filter(|x| x.level == author::Level::Error).map(|x| format!("{} {} {}", x.code, x.path, x.message)).collect::<Vec<_>>().join("; ");
      return Err(pack_err(ERR_CHECK, detail));
    }
    Ok(())
  });
  // A cancelled or failed packing leaves no archive under its final name: a part set without pack.json would look
  // complete to an author who uploads the files by hand
  if let Err(e) = written {
    for a in &assets {
      let _ = std::fs::remove_file(&a.path);
    }
    return Err(e);
  }

  let result = PackResult {
    schema: PACK_SCHEMA,
    id: id.to_string(),
    version: version.to_string(),
    tag: author::tag_of(version),
    compression: input.compression,
    part_max: input.part_max,
    fingerprint: fp,
    folder: input.root.display().to_string(),
    out_dir: input.out_dir.display().to_string(),
    unpacked_size: total,
    assets,
    reused: false,
  };
  let json = serde_json::to_vec_pretty(&result).map_err(|e| io_err(PACK_FILE, e))?;
  std::fs::write(input.out_dir.join(PACK_FILE), json).map_err(|e| io_err(PACK_FILE, e))?;
  Ok(result)
}

/// Writes the parts one by one (`<name>.tmp`, renamed when complete and within the limit) and hashes them; the assets
/// renamed so far are in `assets` also on an error.
fn write_assets(
  input: &PackInput<'_>,
  groups: &[Vec<String>],
  total: u64,
  assets: &mut Vec<PackedAsset>,
  progress: &dyn Fn(PackProgress),
  cancel: &AtomicBool,
) -> Result<(), PackError> {
  let (id, version) = (input.manifest.id.as_str(), input.manifest.version.as_str());
  let mut done = 0u64;
  for (i, group) in groups.iter().enumerate() {
    let name = asset_name(id, version, i + 1, groups.len());
    let path = input.out_dir.join(&name);
    let tmp = input.out_dir.join(format!("{}.tmp", name));
    let written = write_part(input, group, &tmp, &name, &mut done, total, progress, cancel);
    if let Err(e) = written {
      let _ = std::fs::remove_file(&tmp);
      return Err(e);
    }
    let size = std::fs::metadata(&tmp).map_err(|e| io_err(&name, e))?.len();
    if size > input.part_max {
      let _ = std::fs::remove_file(&tmp);
      let detail = if group.len() == 1 {
        format!("{}: {} is {} bytes packed, an asset is at most {}", name, group[0], size, input.part_max)
      } else {
        format!("{} is {} bytes, an asset is at most {}", name, size, input.part_max)
      };
      return Err(pack_err(ERR_PART_TOO_LARGE, detail));
    }
    std::fs::rename(&tmp, &path).map_err(|e| io_err(&name, e))?;
    progress(PackProgress { stage: "hash", asset: name.clone(), done: 0, total: size });
    let cb = |d: u64, t: u64| progress(PackProgress { stage: "hash", asset: name.clone(), done: d, total: t });
    let sha256 = crate::utils::hash::sha256_file(&path, Some(&cb), Some(cancel)).map_err(|e| {
      let _ = std::fs::remove_file(&path);
      if cancel.load(Ordering::Relaxed) { pack_err(ERR_CANCELLED, "") } else { io_err(&name, e) }
    })?;
    assets.push(PackedAsset { name, path: path.display().to_string(), size, sha256, files: group.len() });
  }
  Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_part(
  input: &PackInput<'_>,
  group: &[String],
  tmp: &Path,
  asset: &str,
  done: &mut u64,
  total: u64,
  progress: &dyn Fn(PackProgress),
  cancel: &AtomicBool,
) -> Result<(), PackError> {
  let file = std::fs::File::create(tmp).map_err(|e| io_err(asset, e))?;
  let mut zip = zip::ZipWriter::new(std::io::BufWriter::with_capacity(COPY_BUF, file));
  let time = zip::DateTime::from_date_and_time(2000, 1, 1, 0, 0, 0).map_err(|e| io_err(asset, format!("{:?}", e)))?;
  let mut buffer = vec![0u8; COPY_BUF];
  let mut last_emit = std::time::Instant::now();
  for name in group {
    let size = input.files[name];
    let options = SimpleFileOptions::default()
      .compression_method(input.compression.method())
      .compression_level(input.compression.level())
      .last_modified_time(time)
      .unix_permissions(0o644)
      // zip64 when the entry (uncompressed or, for incompressible data, compressed) may reach 4 GiB
      .large_file(entry_estimate(name, size) >= 0xFFFF_FFFF);
    zip.start_file(name.as_str(), options).map_err(|e| io_err(name, e))?;
    let mut src = std::fs::File::open(input.root.join(name)).map_err(|e| io_err(name, e))?;
    let mut copied = 0u64;
    loop {
      if cancel.load(Ordering::Relaxed) {
        return Err(pack_err(ERR_CANCELLED, ""));
      }
      let n = src.read(&mut buffer).map_err(|e| io_err(name, e))?;
      if n == 0 {
        break;
      }
      zip.write_all(&buffer[..n]).map_err(|e| io_err(asset, e))?;
      copied += n as u64;
      *done += n as u64;
      if last_emit.elapsed().as_millis() >= 200 {
        last_emit = std::time::Instant::now();
        progress(PackProgress { stage: "pack", asset: asset.to_string(), done: *done, total });
      }
    }
    // The folder changed while it was packed: the size of the check and of pack.json would lie
    if copied != size {
      return Err(pack_err(ERR_PACK, format!("{} changed while it was packed ({} bytes, was {})", name, copied, size)));
    }
  }
  let mut inner = zip.finish().map_err(|e| io_err(asset, e))?;
  inner.flush().map_err(|e| io_err(asset, e))?;
  progress(PackProgress { stage: "pack", asset: asset.to_string(), done: *done, total });
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The rules of the validator for release assets (catalog/validator/gwcat/package.py)

/// The package parts among the asset names of a release, in order (`classify_assets`); errors and warnings go to `f`.
pub fn classify_assets(names: &[String], id: &str, version: &str, f: &mut Findings) -> Vec<String> {
  let whole = format!("{}-{}.zip", id, version);
  let part_prefix = format!("{}-{}.part", id, version);
  let bin_prefix = format!("{}-{}-bin-", id, version);
  let mut parts: BTreeMap<u32, String> = BTreeMap::new();
  let mut has_whole = false;
  for name in names {
    if *name == whole {
      has_whole = true;
    } else if let Some(n) = part_number(name, &part_prefix) {
      parts.insert(n, name.clone());
    } else if name.starts_with(&bin_prefix) && name.ends_with(".zip") {
      f.warning("asset_plugin_build_v1", "plugin builds are accepted only from the CI of sdk (v2): ignored", name.clone());
    } else {
      f.warning("asset_unknown", format!("not a package asset (expected {} or {}-{}.part<N>.zip): ignored", whole, id, version), name.clone());
    }
  }
  if has_whole && !parts.is_empty() {
    f.error("asset_whole_and_parts", format!("the release has both {} and .part<N>.zip: one or the other", whole), "");
    return Vec::new();
  }
  if has_whole {
    return vec![whole];
  }
  if parts.is_empty() {
    f.error("asset_no_package", format!("no package asset: attach {} (or {}-{}.part1.zip ...)", whole, id, version), "");
    return Vec::new();
  }
  let numbers: Vec<u32> = parts.keys().copied().collect();
  if numbers != (1..=numbers.len() as u32).collect::<Vec<_>>() {
    let list = numbers.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
    f.error("asset_parts_gap", format!("parts must be numbered 1..N without gaps: {}", list), "");
    return Vec::new();
  }
  if numbers.len() == 1 {
    f.warning("asset_single_part", format!("one part: name it {}", whole), "");
  }
  parts.into_values().collect()
}

/// `<prefix><N>.zip`, N = 1..9999 without a leading zero.
fn part_number(name: &str, prefix: &str) -> Option<u32> {
  let digits = name.strip_prefix(prefix)?.strip_suffix(".zip")?;
  let ok = (1..=4).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
  if ok { digits.parse().ok() } else { None }
}

/// The files of one zip part (`inspect_zip`): posix name -> size; errors into `f`.
pub fn inspect_zip(path: &Path, label: &str, f: &mut Findings) -> BTreeMap<String, u64> {
  let mut files = BTreeMap::new();
  let archive = std::fs::File::open(path).map_err(|e| e.to_string()).and_then(|file| zip::ZipArchive::new(file).map_err(|e| e.to_string()));
  let mut archive = match archive {
    Ok(a) => a,
    Err(e) => {
      f.error("package_bad_zip", format!("not a zip: {}", e), label);
      return files;
    }
  };
  for i in 0..archive.len() {
    let entry = match archive.by_index_raw(i) {
      Ok(e) => e,
      Err(e) => {
        f.error("package_bad_zip", e.to_string(), label);
        continue;
      }
    };
    let name = entry.name().to_string();
    let at = format!("{}: {}", label, name);
    if files.contains_key(&name) {
      f.error("package_duplicate_entry", "the zip has this name twice", at);
      continue;
    }
    if entry.encrypted() {
      f.error("package_encrypted", "an encrypted entry", at);
      continue;
    }
    if entry.is_symlink() {
      f.error("package_symlink", "a symbolic link", at);
      continue;
    }
    if !author::check_name(&name, f) {
      continue;
    }
    if entry.is_dir() {
      continue;
    }
    if !matches!(entry.compression(), CompressionMethod::Stored | CompressionMethod::Deflated | CompressionMethod::Zstd) {
      f.error("package_compression", format!("compression method {:?}: only stored, deflate, zstd (11 section 3.4)", entry.compression()), at);
      continue;
    }
    files.insert(name, entry.size());
  }
  files
}

/// The files of all parts (`merge_parts`): a name in two parts is an error, `addon.ltx` must be in part1.
pub fn merge_parts(parts: &[(String, BTreeMap<String, u64>)], f: &mut Findings) -> BTreeMap<String, u64> {
  let mut out = BTreeMap::new();
  let mut owner: BTreeMap<String, String> = BTreeMap::new();
  for (label, files) in parts {
    for (name, size) in files {
      if let Some(first) = owner.get(name) {
        f.error("package_parts_overlap", format!("'{}' is in {} and {}", name, first, label), label.clone());
        continue;
      }
      out.insert(name.clone(), *size);
      owner.insert(name.clone(), label.clone());
    }
  }
  if parts.len() > 1 {
    if let Some(o) = owner.get("addon.ltx").filter(|o| **o != parts[0].0) {
      f.error("package_manifest_not_in_part1", "addon.ltx must be in part1 (11 section 3.4)", o.clone());
    }
  }
  out
}

fn archived_manifest(path: &Path) -> Option<Vec<u8>> {
  let mut archive = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
  let entry = archive.by_name("addon.ltx").ok()?;
  let mut bytes = Vec::new();
  entry.take(author::MANIFEST_MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
  Some(bytes)
}

/// The metadata fingerprint can miss a same-size edit with a preserved timestamp. Compare the first part itself.
pub fn current_manifest(packed: &PackResult) -> Option<String> {
  let bytes = archived_manifest(Path::new(&packed.assets.first()?.path))?;
  let mut findings = Findings::default();
  let manifest = author::check_manifest(&bytes, &mut findings, Some(&packed.id))?;
  if findings.errors() > 0 || manifest.version != packed.version {
    return None;
  }
  let file = std::fs::File::open(Path::new(&packed.folder).join("addon.ltx")).ok()?;
  let mut current = Vec::new();
  file.take(author::MANIFEST_MAX_BYTES + 1).read_to_end(&mut current).ok()?;
  if current != bytes {
    return None;
  }
  String::from_utf8(bytes).ok()
}

/// The assets of a version as the CI checks them before it unpacks them: names, sizes, zips, the layout of the whole.
pub fn check_assets(paths: &[PathBuf], id: &str, version: &str, part_max: u64, f: &mut Findings) {
  let names: Vec<String> = paths.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect();
  let ordered = classify_assets(&names, id, version, f);
  let mut parts = Vec::new();
  for name in &ordered {
    let Some(path) = paths.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == name.as_str())) else { continue };
    if std::fs::metadata(path).is_ok_and(|m| m.len() > part_max) {
      f.error("asset_too_large", format!("a part is under 2 GiB (at most {} bytes)", part_max), name.clone());
    }
    parts.push((name.clone(), inspect_zip(path, name, f)));
  }
  let files = merge_parts(&parts, f);
  let manifest = parts.first().and_then(|(name, _)| {
    let path = paths.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == name.as_str()))?;
    archived_manifest(path)
  });
  let summary = manifest.and_then(|bytes| author::check_manifest(&bytes, f, Some(id)));
  if let Some(m) = &summary {
    if m.version != version {
      f.error("manifest_version_mismatch", format!("[addon] version = {}, the release is v{}", m.version, version), "addon.ltx");
    }
  }
  author::check_layout(&files, summary.as_ref(), f);
}

/// Default limit of one asset.
pub fn default_part_max() -> u64 {
  PART_MAX_BYTES
}
