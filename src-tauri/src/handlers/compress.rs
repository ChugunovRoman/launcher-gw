use crate::consts::{self, MANIFEST_NAME};
use crate::handlers::dto::{CompressProgressPayload, FirstPartyPlugin, ManifestFileKind, PatchMeta, ReleaseManifest, ReleaseManifestFile};
use crate::service::main::Service;
use crate::service::pack_snapshot::{self, Plan, Request};
use crate::utils::CountingWriter::CountingWriter;
use crate::utils::engine_detect::{self, EngineDetection, EngineWarning};
use anyhow::Result;
use globset::{GlobBuilder, GlobSetBuilder};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use tauri::Emitter;
use walkdir::WalkDir;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

/// What the Pack view gets back from a finished pack run.
///
/// The skipped-files field stays for IPC compatibility. A read failure now
/// aborts packaging before the previous release is replaced.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackResult {
  pub snapshot_tag: Option<String>,
  /// Source files (relative paths) left out of the pack because they could not
  /// be opened. Empty on a fully successful run.
  pub skipped_files: Vec<String>,
  /// Same semantics as `ReleaseManifest::total_files_count` — the number of
  /// source files a player ends up with after unpacking.
  pub total_files_count: u32,
  /// Engine pin written into the manifest (`engine.version`): the one passed
  /// in, else the detected build; None = no pin.
  pub engine_version: Option<String>,
  /// Detection of the `xrCore` under `<sourceDir>/bin` (`xrCore.dll` /
  /// `xrCore.so` / `xrCore.dylib`; None when the source has no engine or the
  /// detection failed — see `engine_warnings`).
  pub engine_detection: Option<EngineDetection>,
  /// Engine pin warnings (`code`: `ENGINE_NOT_PUBLISHED`,
  /// `ENGINE_NOT_RELEASE_BUILD`, `ENGINE_PIN_MISMATCH`,
  /// `ENGINE_DETECT_FAILED`; `message`: English text).
  pub engine_warnings: Vec<EngineWarning>,
  /// Notes about the addon folders of the source ([`PackAddonWarning`]):
  /// a folder of development `appdata\addons.ltx` links by `path` (not
  /// packed), a folder with an unreadable marker (packed).
  pub addon_warnings: Vec<PackAddonWarning>,
  /// Notes about what a game release must carry ([`PackReleaseWarning`]):
  /// the engine of `bin/` without `gw_merge` beside it.
  pub release_warnings: Vec<PackReleaseWarning>,
}

/// A note of the pack of a full release about a file the game needs (shown by
/// the Pack view; the pack itself is done).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackReleaseWarning {
  /// [`PACK_WARN_GW_MERGE_MISSING`] | [`PACK_WARN_GW_MERGE_EXCLUDED`].
  pub code: String,
  /// The file relative to the source, '/'-separated (`bin/gw_merge.exe`).
  pub path: String,
}

/// `bin/` holds an engine (`xrCore.dll` / `xrCore.so` / `xrCore.dylib`), but no
/// `gw_merge` beside it: the launcher of the players finds no `gw_merge` and
/// shows no conflicts of files, no merge forecast and no patch editor
/// (decision 63/4, there is no fallback). Put it there with
/// `GlobalWar/utils/release/put_gw_merge.py`.
pub const PACK_WARN_GW_MERGE_MISSING: &str = "gwMergeMissing";
/// `bin/gw_merge` is there, but the exclusion masks of the pack drop it.
pub const PACK_WARN_GW_MERGE_EXCLUDED: &str = "gwMergeExcluded";

/// The engine cores of `bin/` and the `gw_merge` the launcher looks for beside
/// each (`addon_conflicts::find_merge_tool`: the folder of the engine exe).
/// The core names are the ones inside the engine zips of xray-16.
const ENGINE_MERGE_TOOLS: [(&str, &str); 3] = [
  ("xrCore.dll", "gw_merge.exe"),
  ("xrCore.so", "gw_merge"),
  ("xrCore.dylib", "gw_merge"),
];

/// Whether the flat engine of `<src>/bin` ships with its `gw_merge` (decision
/// 63/4). Only a full release is checked: a patch keeps the `gw_merge` of its
/// base. An engine of an edition (`bin/<os>_<arch>_<edition>`) comes from the
/// engine zips of the engine CI, which carry `gw_merge` themselves.
fn gw_merge_warnings(src_dir: &Path, exclude: &[String]) -> Vec<PackReleaseWarning> {
  let mut builder = GlobSetBuilder::new();
  for pattern in exclude {
    // The same masks as `collect_pack_files` (a bad one has already failed the pack there)
    if let Ok(glob) = GlobBuilder::new(pattern).case_insensitive(true).build() {
      builder.add(glob);
    }
  }
  let masks = builder.build().ok();
  let bin = Path::new(consts::BIN_DIR);
  let mut out = Vec::new();
  for (core, tool) in ENGINE_MERGE_TOOLS {
    if !src_dir.join(bin).join(core).is_file() {
      continue;
    }
    let rel = bin.join(tool);
    let path = format!("{}/{}", consts::BIN_DIR, tool);
    if !src_dir.join(&rel).is_file() {
      out.push(PackReleaseWarning { code: PACK_WARN_GW_MERGE_MISSING.to_string(), path });
    } else if masks.as_ref().is_some_and(|m| m.is_match(&rel) || m.is_match(bin)) {
      out.push(PackReleaseWarning { code: PACK_WARN_GW_MERGE_EXCLUDED.to_string(), path });
    }
  }
  out
}

/// A note of the pack about an addon folder of the source (decision 59/3,
/// 11 §8.2), shown by the Pack view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackAddonWarning {
  /// [`PACK_WARN_LINKED_SKIPPED`] | [`PACK_WARN_MARKER_UNREADABLE`].
  pub code: String,
  /// The folder relative to the source, '/'-separated.
  pub folder: String,
  /// English details (the `path` line, the error).
  pub detail: String,
}

/// A folder of development inside the source that `appdata\addons.ltx` links
/// by `path`: never packed, whatever the masks say.
pub const PACK_WARN_LINKED_SKIPPED: &str = "linkedSkipped";
/// `.gw_addon.json` of an addon folder is there but cannot be read: the folder
/// is packed as a folder of the developer (not official, no marker `game`).
pub const PACK_WARN_MARKER_UNREADABLE: &str = "markerUnreadable";

#[tauri::command]
pub async fn create_split_archives(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<tokio::sync::Mutex<Service>>>,
  sourceDir: String,
  targetPath: String,
  chunkSize: u64,
  excludePatterns: Vec<String>,
  exePath: Option<String>,
  // Engine build the release is pinned to (xray-16 tag, plan §4.3).
  // Empty/None = detect it from the `xrCore` of `bin/` (fixes plan §1.2); nothing
  // detected = legacy release with the engine bundled flat into `bin/`.
  engineVersion: Option<String>,
  // Game release the pack is for: the detected build is checked against its
  // `engine_1` repo. Optional (older frontends): no publication check then.
  releaseName: Option<String>,
  // Pack also the addon folders a catalog, a zip or a copied folder put into
  // `addons\` (a marker `.gw_addon.json` with `source` other than `game`).
  // Default false: the developer's own installs never ship (decision 59/3).
  includeCatalogAddons: Option<bool>,
  snapshot_tag: Option<String>,
) -> Result<PackResult, String> {
  // The masks of every packing of the launcher stay, whatever the view sent with the pack
  let excludePatterns = crate::utils::exclude::game_patterns(&excludePatterns);

  let snapshot_tag = if releaseName.as_deref().is_some_and(pack_snapshot::dev_channel) {
    Some(pack_snapshot::new_dev_build())
  } else { snapshot_tag };
  let manual_pin = engine_detect::normalize_manual_pin(engineVersion.as_deref()).map_err(str::to_string)?;

  // Engine pin (fixes plan §1.2): a source with an engine is checked against
  // the xray-16 tags; the pin passed in wins, the detection only warns then.
  let source = Path::new(&sourceDir);
  let touches_engine = engine_detect::find_engine_core(source).is_some();
  let outcome = engine_detect::detect_for_upload(service.inner(), &[source], touches_engine, releaseName.as_deref()).await;
  let (engine_version, engine_warnings) = engine_detect::decide_engine_pin(manual_pin.as_deref(), &outcome);
  let engine_detection = match outcome {
    engine_detect::DetectOutcome::Detected(d) => Some(d),
    _ => None,
  };
  for w in &engine_warnings {
    log::warn!("create_split_archives: {} ({})", w.message, w.code);
  }
  log::info!(
    "create_split_archives: engine pin {:?} (passed {:?}, detected {:?})",
    engine_version,
    manual_pin,
    engine_detection.as_ref().and_then(|d| d.version.as_deref())
  );

  let release_warnings = gw_merge_warnings(source, &excludePatterns);
  for w in &release_warnings {
    log::warn!("create_split_archives: {} ({})", w.path, w.code);
  }

  let (manifest, skipped_files, addon_warnings) = pack_split_archives_reported(
    &app,
    PackProgress::pack_view(),
    sourceDir,
    targetPath,
    chunkSize,
    excludePatterns,
    exePath,
    engine_version.clone(),
    None,
    Vec::new(),
    includeCatalogAddons.unwrap_or(false),
    snapshot_tag.map(|tag| Request { tag, base: None }),
  )
  .await?;

  Ok(PackResult {
    snapshot_tag: manifest.snapshot_tag,
    skipped_files,
    total_files_count: manifest.total_files_count,
    engine_version,
    engine_detection,
    engine_warnings,
    addon_warnings,
    release_warnings,
  })
}

/// Routing data of a patch upload, flattened into its pack progress events so
/// the frontend can tell concurrent uploads apart.
#[derive(Debug, Clone, Serialize)]
pub struct PackProgressTag {
  pub patch_tag: String,
  pub release_name: String,
}

/// Where and how `CompressProgressPayload` is reported.
#[derive(Debug, Clone)]
pub struct PackProgress {
  /// Event name: `consts::EVT_PACKING_PROGRESS` (Pack view) or
  /// `consts::EVT_PATCH_PACK_PROGRESS` (patch upload).
  pub event: &'static str,
  /// Flattened into the payload when set (patch uploads).
  pub tag: Option<PackProgressTag>,
  /// Throttled progress while each archive is hashed.
  pub hash_progress: bool,
}

impl PackProgress {
  /// Pack view: plain payload, one "hashing" emit per archive.
  pub fn pack_view() -> Self {
    Self { event: consts::EVT_PACKING_PROGRESS, tag: None, hash_progress: false }
  }

  fn emit(&self, app: &impl PackRuntime, payload: CompressProgressPayload) {
    app.report(self, payload);
  }
}

/// Allow the same writer to run in a temporary directory without a Tauri window.
trait PackRuntime {
  fn report(&self, progress: &PackProgress, payload: CompressProgressPayload);
  fn snapshot_root(&self) -> Result<PathBuf, String>;
  fn snapshot_token(&self) -> String { String::new() }
}

impl PackRuntime for tauri::AppHandle {
  fn snapshot_token(&self) -> String { pack_snapshot::github_token_blocking(self) }

  fn snapshot_root(&self) -> Result<PathBuf, String> {
    pack_snapshot::root(self)
  }

  fn report(&self, progress: &PackProgress, payload: CompressProgressPayload) {
    #[derive(Serialize, Clone)]
    struct Tagged<'a> {
      #[serde(flatten)]
      payload: CompressProgressPayload,
      #[serde(flatten)]
      tag: Option<&'a PackProgressTag>,
    }
    let _ = self.emit(progress.event, Tagged { payload, tag: progress.tag.as_ref() });
  }
}

/// Minimum interval between two progress emits while an archive is hashed.
const HASH_PROGRESS_THROTTLE_MS: u128 = 200;

/// Builds split `data{N}.zip` archives (zip+zstd) from `sourceDir` into
/// `targetPath` and writes `manifest.json` next to them. Shared by the Pack
/// view (full releases, `patch_meta = None`) and patch uploads
/// (`patch_meta = Some(..)` adds patch fields into the manifest).
///
/// Returns the manifest and the names of source files that were skipped as
/// unreadable (item 33 — the Pack view and the patch upload report them).
///
/// `progress` — event name, optional routing tag and whether archives report
/// throttled hashing progress (`status = 2`, `processed_size` / `total_size`
/// = hashed / archive bytes); see [`PackProgress`].
///
/// Returns the manifest, the files skipped as unreadable and the notes about
/// the addon folders ([`PackAddonWarning`]).
///
/// `extra_raw_files` — (src, target) pairs copied as-is into the pack dir and
/// recorded with `kind = Raw` (dev/test hook for future `.db` archives; not
/// exposed in the Pack UI).
pub async fn pack_split_archives_reported(
  app: &tauri::AppHandle,
  progress: PackProgress,
  sourceDir: String,
  targetPath: String,
  chunkSize: u64,
  excludePatterns: Vec<String>,
  exePath: Option<String>,
  engine_version: Option<String>,
  patch_meta: Option<PatchMeta>,
  extra_raw_files: Vec<(PathBuf, String)>,
  include_catalog_addons: bool,
  snapshot: Option<Request>,
) -> Result<(ReleaseManifest, Vec<String>, Vec<PackAddonWarning>), String> {
  // The masks of every packing of the launcher stay, whatever the view sent with the pack
  let excludePatterns = crate::utils::exclude::game_patterns(&excludePatterns);
  // Zip+zstd packing of tens of GB is pure sync CPU/IO — run it on the
  // blocking pool so it does not stall the async runtime (and every IPC
  // command with it) for minutes.
  let app = app.clone();
  tokio::task::spawn_blocking(move || {
    pack_split_archives_blocking(
      &app,
      &progress,
      sourceDir,
      targetPath,
      chunkSize,
      excludePatterns,
      exePath,
      engine_version,
      patch_meta,
      extra_raw_files,
      include_catalog_addons,
      snapshot,
    )
  })
  .await
  .map_err(|e| e.to_string())?
}

/// Close a finished archive: hash it and push its manifest entry, or drop it
/// when nothing was written into it.
///
/// `entries_written` is the number of files stored in this part. Zero means a
/// rollover created `data<N>.zip` and every file that followed was skipped as
/// unreadable — such a part must not reach the manifest, otherwise every client
/// downloads an empty archive for nothing (item 88). The empty file is removed
/// from the pack dir as well.
///
/// The hash is computed by re-reading the file: ZipWriter seeks backwards
/// inside the archive, so a streaming hash over the written bytes is wrong.
/// `on_hash_progress(done, total)` is forwarded to `sha256_file`.
fn close_archive(
  out_dir: &Path,
  archive_name: String,
  entries_written: u32,
  manifest: &mut ReleaseManifest,
  compressed_size: &mut u64,
  on_hash_progress: Option<&dyn Fn(u64, u64)>,
) -> Result<(), String> {
  let file_path = out_dir.join(&archive_name);

  if entries_written == 0 {
    log::warn!("Archive {} got no entries — discarding it instead of shipping an empty part", &archive_name);
    if let Err(e) = fs::remove_file(&file_path) {
      log::warn!("Failed to remove empty archive {:?}: {}", &file_path, e);
    }
    return Ok(());
  }

  let sha = crate::utils::hash::sha256_file(&file_path, on_hash_progress, None).map_err(|e| e.to_string())?;
  let size = file_path.metadata().map_err(|e| e.to_string())?.len();
  *compressed_size += size;
  log::info!("Packed {}: {} bytes, sha256 {}", &archive_name, size, &sha);
  manifest.files.push(ReleaseManifestFile {
    name: archive_name,
    size,
    sha256: Some(sha),
    kind: ManifestFileKind::Zip,
    target: None,
  });
  Ok(())
}

/// Progress event emitted right before an archive is hashed (and, for patch
/// uploads, repeatedly while it is hashed).
fn emit_hashing_progress(
  app: &impl PackRuntime,
  progress: &PackProgress,
  archive_name: &str,
  total_size: u64,
  processed_size: u64,
) {
  let percentage = if total_size > 0 { (processed_size as f64 / total_size as f64) * 100.0 } else { 0.0 };
  progress.emit(
    app,
    CompressProgressPayload {
      status: 2,
      current_file: archive_name.to_owned(),
      total_size,
      processed_size,
      percentage,
    },
  );
}

/// True for `data<N>.zip` names produced by a previous pack run.
fn is_pack_archive_name(name: &str) -> bool {
  name.len() > "data.zip".len() && name.starts_with("data") && name.ends_with(".zip") && name[4..name.len() - 4].parse::<u32>().is_ok()
}

// The same directory must not be repacked while an upload is reading it.
static PACK_DIRS: LazyLock<StdMutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

pub(super) struct PackGuard(PathBuf);

impl PackGuard {
  pub(super) fn acquire(dir: &Path) -> Result<Self, String> {
    let path = fs::canonicalize(dir).map_err(|e| e.to_string())?;
    if !crate::utils::locks::lock(&PACK_DIRS).insert(path.clone()) {
      return Err(format!("Package already in use: {}", dir.display()));
    }
    Ok(Self(path))
  }
}

impl Drop for PackGuard {
  fn drop(&mut self) {
    crate::utils::locks::lock(&PACK_DIRS).remove(&self.0);
  }
}

// Reuse the install journal for the final same-volume swap. Only package
// artifacts are replaced. Other files in a developer's output folder stay put.
fn publish_pack(out: &Path, stage: &Path) -> anyhow::Result<()> {
  let manifest = Path::new(MANIFEST_NAME);
  let mut previous = HashSet::new();
  let old_path = out.join(manifest);
  let replacing = old_path.try_exists()?;
  if replacing {
    crate::utils::paths::check_install_path(out, manifest)?;
    if let Ok(old) = serde_json::from_slice::<ReleaseManifest>(&fs::read(old_path)?) {
      for raw in old.files.iter().filter(|f| f.kind == ManifestFileKind::Raw) {
        let path = crate::utils::paths::safe_download_join(out, &raw.name).map_err(anyhow::Error::msg)?;
        if path.is_file() {
          crate::utils::paths::check_install_path(out, Path::new(&raw.name))?;
          if let Some(expected) = &raw.sha256 {
            if crate::utils::hash::sha256_file(&path, None, None)?.eq_ignore_ascii_case(expected) {
              previous.insert(raw.name.clone());
            }
          }
        }
      }
    }
  }
  for e in fs::read_dir(out)? {
    let entry = e?;
    let name = entry.file_name().to_string_lossy().into_owned();
    if replacing && is_pack_archive_name(&name) && entry.file_type()?.is_file() {
      previous.insert(name);
    }
  }
  for e in fs::read_dir(stage)? {
    let name = e?.file_name().to_string_lossy().into_owned();
    let managed = previous.remove(&name) || (replacing && (name == MANIFEST_NAME || name == consts::PATCH_ARCHIVE_SHA_FILE));
    if !managed && out.join(&name).try_exists()? {
      anyhow::bail!("Refusing to overwrite an unrelated file: {}", name);
    }
  }
  crate::service::install::apply_staged(out, stage, &previous.into_iter().collect::<Vec<_>>(), manifest, manifest, true)
}

fn pack_key(path: &Path) -> Result<String, String> {
  let name = path.to_str().ok_or_else(|| format!("Non-UTF8 package path: {:?}", path))?;
  if !cfg!(windows) && name.contains('\\') {
    return Err(format!("Invalid package path: {}", name));
  }
  crate::utils::paths::assert_relative_target(name)?;
  if crate::service::install::reserved(path) {
    return Err(format!("Reserved package path: {}", name));
  }
  Ok(name.replace('\\', "/").to_lowercase())
}

// An individual target may also collide with a directory required by
// another part of the same pack (including raw assets and removals).
pub(super) fn check_target_tree(targets: &HashSet<String>) -> Result<(), String> {
  for path in targets {
    for (pos, _) in path.match_indices('/') {
      if targets.contains(&path[..pos]) {
        return Err(format!("Conflicting package targets: {} and {}", &path[..pos], path));
      }
    }
  }
  Ok(())
}

struct PluginReader<'a>(&'a mut dyn std::io::Read, &'a mut sha2::Sha256);
impl std::io::Read for PluginReader<'_> {
  fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
    let n = self.0.read(buf)?;
    sha2::Digest::update(self.1, &buf[..n]);
    Ok(n)
  }
}

fn pack_split_archives_blocking(
  app: &impl PackRuntime,
  progress: &PackProgress,
  sourceDir: String,
  targetPath: String,
  chunkSize: u64,
  excludePatterns: Vec<String>,
  exePath: Option<String>,
  engine_version: Option<String>,
  patch_meta: Option<PatchMeta>,
  extra_raw_files: Vec<(PathBuf, String)>,
  include_catalog_addons: bool,
  snapshot: Option<Request>,
) -> Result<(ReleaseManifest, Vec<String>, Vec<PackAddonWarning>), String> {
  let src_dir = Path::new(&sourceDir);
  let out_dir = Path::new(&targetPath);
  let max_size = chunkSize.checked_mul(1024 * 1024).ok_or(consts::PACK_ERR_INVALID_CHUNK_SIZE)?;

  // Input validation happens BEFORE the target dir is touched: pointing the
  // packer at the wrong source folder used to wipe the previous finished pack
  // and only then report "No files found" (item 80).
  if !src_dir.is_dir() {
    return Err(format!("{}: {}", consts::PACK_ERR_SOURCE_NOT_FOUND, &sourceDir));
  }
  if chunkSize == 0 {
    return Err(consts::PACK_ERR_INVALID_CHUNK_SIZE.to_owned());
  }

  let source = fs::canonicalize(src_dir).map_err(|e| e.to_string())?;
  // Only the patcher's own excluded _archive is allowed inside the source.
  let patch_output = patch_meta.is_some() && out_dir == src_dir.join(consts::PATCH_ARCHIVE_DIR);
  if patch_output {
    crate::utils::paths::check_install_path(src_dir, Path::new(consts::PATCH_ARCHIVE_DIR)).map_err(|e| e.to_string())?;
  } else if let Some(existing) = out_dir.ancestors().find(|p| p.exists()) {
    if fs::canonicalize(existing).map_err(|e| e.to_string())?.starts_with(&source) {
      return Err("PACK_OUTPUT_IN_SOURCE".into());
    }
  }

  // 1. Сначала считаем общий размер всех файлов
  progress.emit(
    app,
    CompressProgressPayload {
      status: 0,
      current_file: "".to_owned(),
      total_size: 0,
      processed_size: 0,
      percentage: 0.,
    },
  );
  log::debug!("Start compress. Searching files in: {}", &sourceDir);
  let mut exclude = package_patterns(src_dir, &excludePatterns);
  // Never distribute installed patch markers, previous fragments or the
  // local collector state. A patch injects only its selected fragment below.
  exclude.push(format!("{}/{}", consts::APPDATA_DIR, consts::PATCHES_DIR_NAME));
  if patch_meta.is_some() {
    exclude.push(consts::PATCH_ARCHIVE_DIR.to_owned());
  }
  let (mut all_files, _, official) = collect_pack_files(src_dir, &exclude, include_catalog_addons)?;
  let mut patch_meta = patch_meta;
  if let Some(pm) = &mut patch_meta {
    if let Some((path, bytes, fields)) = super::patches::pack_fragment(src_dir, &pm.patch_name, &pm.updated_fields)
      .map_err(|e| e.to_string())? {
      let size = bytes.len() as u64;
      pm.updated_fields = fields;
      all_files.push((PackSource::Memory(bytes), path, size));
    } else if !pm.updated_fields.is_empty() {
      return Err("Missing patch settings fragment".to_owned());
    }
  }
  let existing = patch_meta.as_ref().filter(|m| m.reuse_snapshot).map(|m| m.patch_name.clone());
  if let Some(tag) = &existing {
    pack_snapshot::validate_tag(tag)?;
    all_files.retain(|(_, rel, _)| !is_release_marker(rel));
    let marker = format!("[release]\ntag = {tag}\n").into_bytes();
    let len = marker.len() as u64;
    all_files.push((PackSource::Memory(marker), PathBuf::from(pack_snapshot::MARKER), len));
  }
  let snapshot_tag = existing.or_else(|| snapshot.as_ref().map(|s| s.tag.clone()));
  let mut plan = match snapshot {
    None => None,
    Some(req) => {
      let mut plan = Plan::new(req.tag, req.base.as_deref().unwrap_or(src_dir))?;
      if let Some(base) = req.base {
        if fs::canonicalize(&base).map_err(|e| e.to_string())? == fs::canonicalize(src_dir).map_err(|e| e.to_string())? {
          return Err("SNAPSHOT_FULL_GAME_REQUIRED".into());
        }
        // Use the full game's filters; the delta's _archive mask has no meaning here.
        let (base_files, _, _) = collect_pack_files(&base, &package_patterns(&base, &[]), false)?;
        for (src, rel, _) in base_files {
          if let PackSource::Disk(path) = src {
            plan.base_file(&rel, path)?;
          }
        }
        if let Some(meta) = &patch_meta {
          for path in &meta.deleted_files {
            plan.delete(path);
          }
        }
      }
      // Never edit the developer's checkout. Inject the exact same bytes into
      // the archive and snapshot, replacing a marker from a previous build.
      all_files.retain(|(_, rel, _)| !is_release_marker(rel));
      let marker = plan.marker().into_bytes();
      let len = marker.len() as u64;
      all_files.push((PackSource::Memory(marker), PathBuf::from(pack_snapshot::MARKER), len));
      Some(plan)
    }
  };
  let incremental = patch_meta.is_none() && snapshot_tag.as_deref().is_some_and(pack_snapshot::dev_build);
  let mut hashes = Vec::new();
  if incremental {
    all_files.retain(|(_, rel, _)| !rel.to_string_lossy().eq_ignore_ascii_case(crate::service::dev_delta::MAP));
  }
  all_files.sort_by(|a, b| a.1.cmp(&b.1));
  let mut patch_count = 0;
  let mut dev_commits = std::collections::BTreeMap::new();
  if incremental {
    let changed = crate::utils::patch_collect::dev_changes(src_dir, &mut dev_commits).map_err(|e| format!("Dev git: {e:#}"))?;
    if !changed.is_empty() {
      // A stable partition preserves deterministic path order inside each group.
      all_files.sort_by_cached_key(|(_, rel, _)| {
        let patch = is_release_marker(rel) || changed.contains(rel);
        if patch { patch_count += 1; }
        !patch
      });
    }
  }
  let mut total_size = all_files.iter().map(|(_, _, n)| *n).sum::<u64>();
  let mut targets = HashSet::new();
  for (_, path, _) in &all_files {
    if !targets.insert(pack_key(path)?) {
      return Err(format!("Duplicate package path: {}", path.display()));
    }
  }
  if let Some(pm) = &mut patch_meta {
    if plan.is_some() || pm.reuse_snapshot {
      pm.deleted_files.retain(|p| !is_release_marker(Path::new(p)));
    }
    for file in &mut pm.deleted_files {
      *file = file.replace('\\', "/");
      if !targets.insert(pack_key(Path::new(file))?) {
        return Err(format!("Conflicting patch deletion: {}", file));
      }
    }
    pm.deleted_files.sort();
    let markers = crate::utils::patch_collect::build_save_breaking_set();
    pm.breaks_saves |= targets.iter().any(|name| markers.is_match(name));
  }
  log::debug!(
    "Search files completed ! all_files: {} total_size: {}",
    &all_files.len(),
    total_size
  );

  if all_files.is_empty() && !patch_meta.as_ref().is_some_and(|p| !p.deleted_files.is_empty()) {
    return Err(consts::PACK_ERR_NO_SOURCE_FILES.to_owned());
  }

  // Size validation also runs before the cleanup (item 80): a file that can
  // never fit into a chunk aborts the pack without destroying the old one.
  for (_, entry_name, size) in &all_files {
    if *size > max_size {
      return Err(format!(
        "File '{}' ({} MB) exceeds the chunk size limit ({} MB)",
        entry_name.display(),
        size / (1024 * 1024),
        chunkSize
      ));
    }
  }

  // Same for the raw extras: resolve and validate their flat names up front.
  let mut raw_plan: Vec<(PathBuf, String, String)> = Vec::with_capacity(extra_raw_files.len());
  for (src, target) in extra_raw_files {
    let normalized_target = target.replace('\\', "/");
    crate::utils::paths::assert_relative_target(&normalized_target)
      .map_err(|e| format!("extra_raw_files target '{}': {}", &normalized_target, e))?;

    let flat_name = Path::new(&normalized_target)
      .file_name()
      .and_then(|n| n.to_str())
      .ok_or_else(|| format!("extra_raw_files target has no file name: {}", &normalized_target))?
      .to_string();
    let meta = fs::symlink_metadata(&src).map_err(|e| format!("{}: {}", src.display(), e))?;
    if !meta.is_file() || crate::utils::paths::linked_metadata(&meta) || meta.len() == 0 || meta.len() > max_size {
      return Err(format!("Invalid raw asset or size: {}", src.display()));
    }
    if !targets.insert(pack_key(Path::new(&normalized_target))?)
      || flat_name.eq_ignore_ascii_case(MANIFEST_NAME)
      || flat_name.eq_ignore_ascii_case(consts::PATCH_ARCHIVE_SHA_FILE)
      || is_pack_archive_name(&flat_name.to_lowercase())
      || raw_plan.iter().any(|(_, _, n)| n.eq_ignore_ascii_case(&flat_name)) {
      return Err(format!("Duplicate or reserved raw file name: {}", flat_name));
    }
    raw_plan.push((src, normalized_target, flat_name));
  }

  check_target_tree(&targets)?;
  if plan.is_some() {
    // Resolve Python and verify the pinned builder before replacing a previous
    // pack or spending time compressing a full game.
    pack_snapshot::check_setup(&app.snapshot_root()?, &app.snapshot_token())?;
  }

  fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
  let output = fs::canonicalize(out_dir).map_err(|e| e.to_string())?;
  if (output.starts_with(&source) && !(patch_output && output == source.join(consts::PATCH_ARCHIVE_DIR)))
    || source.starts_with(&output) {
    return Err("PACK_OUTPUT_IN_SOURCE".into());
  }
  let _lock = PackGuard::acquire(&output)?;
  crate::service::install::recover_patches(&output).map_err(|e| e.to_string())?;
  let stage = output.join(format!(".gw-stage-{}", uuid::Uuid::new_v4()));
  fs::create_dir(&stage).map_err(|e| e.to_string())?;
  let _stage = scopeguard::guard(stage.as_path(), |path| { let _ = fs::remove_dir_all(path); });
  let out_dir = stage.as_path();

  let mut manifest = ReleaseManifest {
    snapshot_tag,
    // schema 2 = sha256 + kind/target per file (see download-integrity plan).
    schema: 2,
    // `total_files_count` counts the source files a player ends up with after
    // unpacking every pack artifact — files actually stored in the archives
    // plus raw files copied as-is. It is NOT `manifest.files.len()` (that is
    // the number of downloadable artifacts) and not the number of scanned
    // source files (unreadable ones are skipped). Filled in after packing so
    // all three places stay consistent (item 89).
    total_files_count: 0,
    total_size,
    compressed_size: 0,
    files: vec![],
    exe_path: None,
    engine: None,
    patch_name: None,
    base_patch: None,
    base_release_tag: None,
    deleted_files: vec![],
    updated_fields: vec![],
    breaks_saves: false,
    // Official addons shipped by this pack (K1/E6, 11-catalog-distribution.md §8.6)
    first_party_addons: official.ids.clone(),
    first_party_plugins: Some(official.plugins.clone()),
  };

  // Engine pin of a full release (plan §4.3). Patches pin through
  // `PatchMeta::engine_version` below instead.
  manifest.engine = engine_version
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
    .map(|version| crate::handlers::dto::EnginePin { version });

  // Optional launcher exe (e.g. Stalker-CoC.exe) recorded in the manifest as a
  // path RELATIVE to sourceDir (packPath). The launcher uses it to start the
  // game directly, bypassing -fsltx / CWD workarounds.
  if let Some(abs) = exePath.as_deref().filter(|s| !s.is_empty()) {
    let exe = fs::canonicalize(abs).map_err(|e| format!("{}: {}", abs, e))?;
    let rel = exe.strip_prefix(&source).map_err(|_| format!("Executable outside package: {}", abs))?;
    if !all_files.iter().any(|(_, path, _)| path == rel) {
      return Err(format!("Executable missing from package: {}", abs));
    }
    manifest.exe_path = Some(rel.to_string_lossy().replace('\\', "/"));
  }

  // 2. Процесс упаковки
  let mut processed_size = 0;
  let mut part_number = 1;
  // Entries actually written into the current `data<N>.zip` — an archive with
  // zero entries must not be hashed and recorded (item 88).
  let mut current_group_entries: u32 = 0;
  // Source files stored in the archives (skipped ones excluded) — the basis of
  // `manifest.total_files_count` (item 89).
  let mut packed_files_count: u32 = 0;
  // Names of files skipped as unreadable, reported to the UI (item 33).
  let skipped_files: Vec<String> = Vec::new();
  let mut compressed_size: u64 = 0;

  let shared_written = Arc::new(StdMutex::new(0u64));
  let current_archive_size_ref = Arc::clone(&shared_written);

  // Обновляем функцию создания чанка
  let create_chunk = |path: PathBuf, counter: Arc<StdMutex<u64>>| {
    // Сбрасываем счетчик для нового файла
    if let Ok(mut w) = counter.lock() {
      *w = 0;
    }

    let file = File::create(path).map_err(|e| e.to_string())?;
    let writer = BufWriter::new(file);
    let counting_writer = CountingWriter::new(writer, counter);
    Ok::<ZipWriter<CountingWriter<BufWriter<File>>>, String>(ZipWriter::new(counting_writer))
  };

  // Первый чанк
  let mut zip = create_chunk(out_dir.join(format!("data{}.zip", part_number)), Arc::clone(&shared_written))?;

  // Настройки: для 50ГБ лучше всего Zstd (level 3) или Stored (без сжатия)
  let options: FileOptions<'_, ()> = FileOptions::default()
    .compression_method(CompressionMethod::Zstd)
    .compression_level(Some(3))
    .last_modified_time(zip::DateTime::default());

  // Throttled in-archive hashing progress (patch uploads only, see the doc of
  // `pack_split_archives_reported`). The archive name is set right before
  // each `close_archive`.
  let hash_progress_enabled = progress.hash_progress;
  let hashing_archive = std::cell::RefCell::new(String::new());
  let last_hash_emit = std::cell::Cell::new(std::time::Instant::now());
  let on_hash_progress = |done: u64, total: u64| {
    if done < total && last_hash_emit.get().elapsed().as_millis() < HASH_PROGRESS_THROTTLE_MS {
      return;
    }
    last_hash_emit.set(std::time::Instant::now());
    emit_hashing_progress(app, progress, &hashing_archive.borrow(), total, done);
  };
  let hash_progress: Option<&dyn Fn(u64, u64)> = if hash_progress_enabled { Some(&on_hash_progress) } else { None };

  // ZIP writes its central directory only at finish. Count it separately
  // and leave room for the previous Zstd frame's buffered tail.
  let mut directory_bytes = 128u64;
  let mut pending = 0u64;
  let all_files_count = all_files.len();
  for (source, entry_name, size) in all_files {
    // The per-file chunk limit is already validated above, before the cleanup.

    let current_archive_size = *crate::utils::locks::lock(&current_archive_size_ref);

    // Rollover to the next archive BEFORE adding the file so that no single
    // part exceeds the configured chunk size.
    let name_bytes = entry_name.to_string_lossy().len() as u64;
    let bound = size.saturating_add(size / 128).saturating_add(512 + name_bytes * 2);
    let after_patch = patch_count > 0 && packed_files_count == patch_count;
    if current_group_entries > 0 && (after_patch || current_archive_size + directory_bytes + pending + bound > max_size) {
      zip.finish().and_then(|mut writer| Ok(writer.flush()?)).map_err(|e| e.to_string())?;

      let archive_name = format!("data{}.zip", part_number);
      emit_hashing_progress(app, progress, &archive_name, total_size, processed_size);
      *hashing_archive.borrow_mut() = archive_name.clone();
      last_hash_emit.set(std::time::Instant::now());
      close_archive(out_dir, archive_name, current_group_entries, &mut manifest, &mut compressed_size, hash_progress)?;

      part_number += 1;
      let archive_path = out_dir.join(format!("data{}.zip", part_number));
      // Создаем новый чанк, обнуляя тот же счетчик
      zip = create_chunk(archive_path, Arc::clone(&shared_written))?;
      current_group_entries = 0;
      directory_bytes = 128;
    }
    directory_bytes += 86 + name_bytes;
    pending = (size + 256).min(256 * 1024);

    let str_file_name = if cfg!(windows) {
      entry_name.to_string_lossy().replace('\\', "/")
    } else {
      entry_name.to_string_lossy().into_owned()
    };

    // Эмит прогресса ПЕРЕД началом сжатия файла
    let percentage = if total_size > 0 { (processed_size as f64 / total_size as f64) * 100.0 } else { 0.0 };
    progress.emit(
      app,
      CompressProgressPayload {
        status: 1,
        current_file: str_file_name.clone(),
        total_size,
        processed_size,
        percentage,
      },
    );

    // Open the file BEFORE creating the zip entry. If start_file runs first
    // and File::open fails, a zero-length entry is left in the archive (R2 fix).
    let mut reader: Box<dyn std::io::Read> = match &source {
      PackSource::Disk(full_path) => match std::fs::File::open(full_path) {
        Ok(f) => Box::new(std::io::BufReader::new(f)),
        Err(e) => return Err(format!("{}: {}", full_path.display(), e)),
      },
      PackSource::Memory(bytes) => Box::new(std::io::Cursor::new(bytes.as_slice())),
    };

    let str_file_name = entry_name.to_string_lossy().replace('\\', "/");
    let options = options.large_file(size >= u32::MAX as u64);
    #[cfg(unix)]
    let options = {
      use std::os::unix::fs::PermissionsExt;
      let executable = match &source {
        PackSource::Disk(path) => path.metadata().map_err(|e| e.to_string())?.permissions().mode() & 0o111 != 0,
        PackSource::Memory(_) => false,
      };
      options.unix_permissions(if executable { 0o755 } else { 0o644 })
    };
    zip.start_file(&str_file_name, options).map_err(|e| e.to_string())?;

    let mut plugin_hash = <sha2::Sha256 as sha2::Digest>::new();
    let expected_hash = official.plugin_hashes.get(&entry_name);
    let mut reader: Box<dyn std::io::Read + '_> = if incremental || expected_hash.is_some() {
      Box::new(PluginReader(&mut reader, &mut plugin_hash))
    } else { reader };
    if let Some(plan) = &mut plan {
      let disk_path = match &source {
        PackSource::Disk(path) => path.as_path(),
        PackSource::Memory(_) => Path::new(""),
      };
      if plan.copy(&entry_name, disk_path, &mut reader, &mut zip)? != size {
        return Err(format!("SNAPSHOT_INCOMPLETE: {}", entry_name.display()));
      }
    } else {
      if std::io::copy(&mut reader, &mut zip).map_err(|e| e.to_string())? != size {
        return Err(format!("Source file changed while packing: {}", str_file_name));
      }
    }

    drop(reader);
    if incremental || expected_hash.is_some() {
      let hash = format!("{:x}", sha2::Digest::finalize(plugin_hash));
      if expected_hash.is_some_and(|expected| *expected != hash) {
        return Err(format!("Plugin changed during packaging: {}", str_file_name));
      }
      if incremental { hashes.push(hash); }
    }
    processed_size += size;
    current_group_entries += 1;
    packed_files_count += 1;
  }

  zip.finish().and_then(|mut writer| Ok(writer.flush()?)).map_err(|e| e.to_string())?;

  let archive_name = format!("data{}.zip", part_number);
  emit_hashing_progress(app, progress, &archive_name, total_size, processed_size);
  *hashing_archive.borrow_mut() = archive_name.clone();
  last_hash_emit.set(std::time::Instant::now());
  // A deletion-only patch has no ZIP payload.
  close_archive(out_dir, archive_name, current_group_entries, &mut manifest, &mut compressed_size, hash_progress)?;

  if manifest.files.is_empty() && !patch_meta.as_ref().is_some_and(|p| !p.deleted_files.is_empty()) {
    return Err(format!(
      "{}: {} of {} source files could not be read",
      consts::PACK_ERR_NOTHING_PACKED,
      skipped_files.len(),
      all_files_count
    ));
  }

  if let Some(part) = manifest.files.iter().find(|f| f.size > max_size) {
    return Err(format!("{} exceeds the archive size limit ({} > {})", part.name, part.size, max_size));
  }
  manifest.total_files_count = packed_files_count;

  // Extra raw files (dev/test hook for future engine `.db` archives): copy
  // into the pack dir under a flat name and record with kind = Raw. Flat name
  // is required — download names must be simple file names (safe_download_join).
  for (src, normalized_target, flat_name) in raw_plan {
    if manifest.files.iter().any(|f| f.name == flat_name) {
      return Err(format!("extra_raw_files name collision with an existing pack file: {}", &flat_name));
    }

    let dest = out_dir.join(&flat_name);
    fs::copy(&src, &dest).map_err(|e| format!("copy raw file {:?}: {}", &src, e))?;

    progress.emit(
      app,
      CompressProgressPayload {
        status: 2,
        current_file: flat_name.clone(),
        total_size: 0,
        processed_size: 0,
        percentage: 0.,
      },
    );
    let sha = crate::utils::hash::sha256_file(&dest, None, None).map_err(|e| e.to_string())?;
    let size = dest.metadata().map_err(|e| e.to_string())?.len();

    if size == 0 || size > max_size {
      return Err(format!("Invalid raw asset size: {}", flat_name));
    }
    log::info!("Added raw file {}: {} bytes, sha256 {}", &flat_name, size, &sha);
    compressed_size += size;
    total_size += size;
    manifest.total_files_count += 1;
    manifest.files.push(ReleaseManifestFile {
      name: flat_name,
      size,
      sha256: Some(sha),
      kind: ManifestFileKind::Raw,
      target: Some(normalized_target),
    });
  }

  manifest.compressed_size = compressed_size;
  manifest.total_size = total_size;

  // Patch metadata lands in the manifest as-is (full releases leave it empty).
  if let Some(pm) = &patch_meta {
    manifest.patch_name = Some(pm.patch_name.clone());
    manifest.base_patch = pm.base_patch.clone().filter(|s| !s.is_empty());
    manifest.base_release_tag = pm.base_release_tag.clone().filter(|s| !s.is_empty());
    manifest.deleted_files = pm.deleted_files.clone();
    if plan.is_some() || pm.reuse_snapshot {
      manifest.deleted_files.retain(|p| !is_release_marker(Path::new(p)));
    }
    manifest.updated_fields = pm.updated_fields.clone();
    manifest.breaks_saves = pm.breaks_saves;
    manifest.engine = pm
      .engine_version
      .clone()
      .filter(|s| !s.is_empty())
      .map(|v| crate::handlers::dto::EnginePin { version: v });
  }

  if incremental {
    crate::service::dev_delta::create(out_dir, &mut manifest, hashes, max_size).map_err(|e| format!("{e:#}"))?;
  }
  let manifest_path = out_dir.join(MANIFEST_NAME);
  let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
  if let Some(pm) = &patch_meta {
    super::patches::check_published(&output, &pm.patch_name, &json)?;
  }
  if let Some(plan) = plan {
    progress.emit(app, CompressProgressPayload {
      status: 3, current_file: String::new(), total_size, processed_size, percentage: 100.0,
    });
    let private = app.snapshot_root()?;
    plan.build(&private, &json, &app.snapshot_token())?;
    if incremental && !dev_commits.is_empty() {
      let source = fs::canonicalize(src_dir).map_err(|e| e.to_string())?;
      let data = serde_json::to_vec(&(source, dev_commits)).map_err(|e| e.to_string())?;
      fs::write(private.join(pack_snapshot::job_id(&json)).join("dev-source.json"), data).map_err(|e| e.to_string())?;
    }
  }
  fs::write(&manifest_path, &json).map_err(|e| e.to_string())?;
  if patch_meta.is_some() {
    super::patches::write_pack_checksums(out_dir, &manifest.files).map_err(|e| e.to_string())?;
  }
  publish_pack(&output, out_dir).map_err(|e| format!("{:#}", e))?;

  progress.emit(
    app,
    CompressProgressPayload {
      status: if manifest.snapshot_tag.is_some() { 3 } else { 1 },
      current_file: "".to_owned(),
      total_size,
      processed_size,
      percentage: 100.,
    },
  );

  Ok((manifest, skipped_files, official.warnings))
}

/// Resolve the entire pack before writing anything. A missing middle part is
/// an error even in the old format without manifest.json.
fn local_pack_files(dir: &Path) -> Result<Vec<ReleaseManifestFile>, String> {
  let manifest = dir.join(MANIFEST_NAME);
  if manifest.try_exists().map_err(|e| e.to_string())? {
    let m: ReleaseManifest = serde_json::from_slice(&fs::read(manifest).map_err(|e| e.to_string())?)
      .map_err(|e| format!("{}: {}", MANIFEST_NAME, e))?;
    crate::service::get_release::validate_package(dir, &m)?;
    return Ok(m.files);
  }
  let mut parts = Vec::new();
  let mut single = None;
  for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
    let name = entry.map_err(|e| e.to_string())?.file_name().to_string_lossy().into_owned();
    let lower = name.to_ascii_lowercase();
    if is_pack_archive_name(&lower) {
      let number = lower[4..lower.len() - 4].parse::<u32>().map_err(|e| e.to_string())?;
      parts.push((number, name));
    } else if lower == "game.zip" {
      single = Some(name);
    }
  }
  if parts.is_empty() {
    parts.push((1, single.ok_or(consts::ERR_RELEASE_NO_ASSETS)?));
  }
  parts.sort();
  let mut files = Vec::new();
  for (i, (number, name)) in parts.into_iter().enumerate() {
    if number as usize != i + 1 {
      return Err(format!("UNPACK_MISSING_PART: data{}.zip", i + 1));
    }
    let meta = fs::symlink_metadata(dir.join(&name)).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() == 0 { return Err(format!("UNPACK_MISSING_PART: {}", name)); }
    files.push(ReleaseManifestFile { name, size: meta.len(), sha256: None, kind: ManifestFileKind::Zip, target: None });
  }
  Ok(files)
}

fn unpack_package_sync(dir: &Path, out: &Path, progress: Arc<dyn Fn(f64) + Send + Sync>) -> Result<(), String> {
  crate::utils::paths::assert_creatable_directory(out)?;
  let source = fs::canonicalize(dir).map_err(|e| e.to_string())?;
  let target = crate::utils::paths::canonicalize_target(out)?;
  if source.starts_with(&target) { return Err("UNPACK_OVERLAP".into()); }
  let files = local_pack_files(dir)?;
  let count = files.len() as f64;
  let hashes = files.iter().filter(|f| f.sha256.is_some()).count();
  let check_weight = if hashes == 0 { 0.0 } else { 25.0 };
  for (i, (file, sha)) in files.iter().filter_map(|f| f.sha256.as_ref().map(|sha| (f, sha))).enumerate() {
    let hash = crate::utils::hash::sha256_file(&dir.join(&file.name), None, None).map_err(|e| e.to_string())?;
    if !hash.eq_ignore_ascii_case(sha) { return Err(format!("UNPACK_HASH_MISMATCH: {}", file.name)); }
    progress(check_weight * (i + 1) as f64 / hashes as f64);
  }
  let step = (100.0 - check_weight) / count;
  for (i, file) in files.iter().enumerate() {
    let src = dir.join(&file.name);
    let base = check_weight + step * i as f64;
    if file.kind == ManifestFileKind::Raw {
      let rel = file.target.as_deref().filter(|s| !s.is_empty()).unwrap_or(&file.name).replace('\\', "/");
      crate::utils::paths::check_install_path(out, Path::new(&rel)).map_err(|e| e.to_string())?;
      let dest = out.join(rel);
      fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
      let temp = dest.with_file_name(format!(".gw-{}.tmp", uuid::Uuid::new_v4()));
      let _cleanup = scopeguard::guard(&temp, |p| { let _ = fs::remove_file(p); });
      if fs::copy(&src, &temp).map_err(|e| e.to_string())? != file.size {
        return Err(format!("UNPACK_HASH_MISMATCH: {}", file.name));
      }
      crate::service::unpack::replace_file(&temp, &dest).map_err(|e| e.to_string())?;
    } else {
      let emit = progress.clone();
      let svc = crate::service::unpack::ServiceUnpacker::new(move |_, _, done, total| {
        if total > 0 { emit(base + step * done as f64 / total as f64); }
      });
      svc.extract_zip("", &file.name, &src, out, false).map_err(|e| e.to_string())?;
    }
    progress(base + step);
  }
  Ok(())
}

#[tauri::command]
pub async fn unpack_package(app: tauri::AppHandle, source: String, target: String) -> Result<(), String> {
  tokio::task::spawn_blocking(move || {
    let progress = Arc::new(move |pct: f64| { let _ = app.emit("unpack_archive_progress", ("", pct)); });
    unpack_package_sync(Path::new(&source), Path::new(&target), progress)
  }).await.map_err(|e| e.to_string())?
}

#[test]
fn manual_unpack_preflights_all_parts_and_includes_raw_targets() {
  let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
  let dir = root.join("source");
  let out = root.join("output");
  fs::create_dir_all(&dir).unwrap();
  scopeguard::defer! { let _ = fs::remove_dir_all(&root); }
  let run = || unpack_package_sync(&dir, &out, Arc::new(|_| {}));
  let mut zip = ZipWriter::new(File::create(dir.join("data1.zip")).unwrap());
  zip.start_file("level.bin", zip::write::SimpleFileOptions::default()).unwrap();
  zip.write_all(b"level").unwrap();
  zip.finish().unwrap();
  fs::write(dir.join("data3.zip"), b"bad").unwrap();
  assert!(run().unwrap_err().contains("data2.zip"));
  assert!(!out.exists());
  fs::remove_file(dir.join("data3.zip")).unwrap();
  let mut m = ReleaseManifest { files: local_pack_files(&dir).unwrap(), ..Default::default() };
  fs::write(dir.join("raw"), b"raw").unwrap();
  m.files.push(ReleaseManifestFile {
    name: "raw".into(), target: Some("data/x.db".into()), kind: ManifestFileKind::Raw, size: 3, sha256: Some("bad".into()),
  });
  fs::write(dir.join(MANIFEST_NAME), serde_json::to_vec(&m).unwrap()).unwrap();
  assert!(run().unwrap_err().contains("UNPACK_HASH_MISMATCH"));
  assert!(!out.exists());
  m.files[1].sha256 = Some(crate::utils::hash::sha256_file(&dir.join("raw"), None, None).unwrap());
  fs::write(dir.join(MANIFEST_NAME), serde_json::to_vec(&m).unwrap()).unwrap();
  run().unwrap();
  assert_eq!(fs::read(out.join("level.bin")).unwrap(), b"level");
  assert_eq!(fs::read(out.join("data/x.db")).unwrap(), b"raw");
}

/// Unpack a single `.zip` archive into `outputDir`.
/// Multi-volume `.7z` is not supported — use Pack's `dataN.zip` archives.
#[tauri::command]
pub async fn extract_archive(
  service_unpack: tauri::State<'_, Arc<crate::service::unpack::ServiceUnpacker>>,
  versionName: String,
  archivePath: String,
  outputDir: String,
) -> Result<(), String> {
  let archive = PathBuf::from(&archivePath);
  let output = PathBuf::from(&outputDir);

  if !archive.is_file() {
    return Err(format!("Archive not found: {}", archivePath));
  }

  let name_lower = archive
    .file_name()
    .and_then(|n| n.to_str())
    .unwrap_or("")
    .to_ascii_lowercase();
  if name_lower.contains(".7z") {
    return Err("7z archives are not supported. Use .zip (e.g. data1.zip from Pack).".to_string());
  }
  if !name_lower.ends_with(".zip") {
    return Err(format!("Unsupported archive type (expected .zip): {}", archivePath));
  }

  let file_label = archive
    .file_name()
    .and_then(|n| n.to_str())
    .unwrap_or("archive.zip")
    .to_string();

  let unpacker = service_unpack.inner().clone();
  tokio::task::spawn_blocking(move || {
    unpacker
      // Game/mod archives extract unchanged — no engine denylist here.
      .extract_zip(&versionName, &file_label, &archive, &output, false)
      .map_err(|e| e.to_string())
  })
  .await
  .map_err(|e| e.to_string())?
}

/// The masks of a game release, a patch and the addon packs of the workshop: [`crate::utils::exclude::game_patterns`]
/// plus the developer files of the mod's checkout. The checkout of `addons/` (a native plugin SDK) is masked down to
/// what does not ship with the game: its sources, CMake setup, shared code and samples ship, and win over the masks
/// ([`crate::utils::exclude::shipped_addon_sdk`]).
pub(crate) fn package_patterns(root: &Path, extra: &[String]) -> Vec<String> {
  let mut masks = crate::utils::exclude::game_patterns(extra);
  masks.extend([
    "CLAUDE.md", "AGENTS.md", "hear*.ltx", "pr50gw.ltx", "ucl_tracy.ltx",
    "appdata/addons", "appdata/addons_merged", "appdata/level_packs", "appdata/saves",
    "appdata/hear*", "appdata/ucl_tracy",
  ].map(str::to_owned));
  let addons = root.join("addons");
  if addons.join("CMakePresets.json").is_file() && addons.join("CMakeLists.txt").is_file() {
    // The SDK of the addons (sources, CMake setup, shared code, samples) ships with the game so a player can build
    // the addons from the sources of the game (`utils::exclude::shipped_addon_sdk` wins over the masks). Only what
    // no mask covers stays out here: the archives the addons CI builds, the developer test addons and the compiled
    // libraries of the samples (the samples ship as sources; the engine loads them with `-addon_dir`).
    for name in ["dist", "releases", "tests"] {
      masks.push(format!("addons/{name}"));
    }
    masks.push("addons/examples/*/bin".to_owned());
  }
  masks
}

/// The files of a pack (`src_dir` without what the exclude masks match) as
/// `(source, path in the archive, size)` with their total size, and its
/// official addons (11 §8.2, §8.6): their markers `source = game` are among
/// the files (a marker file of the source folder is replaced).
///
/// The addons root is `$game_addons$` of `<src_dir>\fsgame.ltx`, as the engine
/// resolves it ([`pack_addon_layout`]; `addons\` without the alias).
///
/// `include_catalog`: false (default, decision 59/3) — a folder of the addons
/// root whose marker says a catalog, a zip or a copied folder put it there
/// ([`catalog_installed`]) is not packed at all: the developer's own installs
/// never ship with the game. The exclude masks apply either way.
///
/// A folder of development inside `src_dir` that `appdata\addons.ltx` links
/// by `path` is never packed, whatever the masks and `include_catalog` say
/// (noted in [`OfficialAddons::warnings`]).
///
/// The sources and build files of the addons SDK are packed whatever the masks say
/// ([`crate::utils::exclude::shipped_addon_sdk`]): a player builds the addons from the sources of the game.
#[allow(clippy::type_complexity)]
fn collect_pack_files(src_dir: &Path, exclude: &[String], include_catalog: bool) -> Result<(Vec<(PackSource, PathBuf, u64)>, u64, OfficialAddons), String> {
  let mut builder = GlobSetBuilder::new();
  for pattern in exclude {
    builder.add(
      GlobBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .map_err(|e| e.to_string())?,
    );
  }
  let setter = builder.build().map_err(|e| e.to_string())?;
  let mut warnings: Vec<PackAddonWarning> = Vec::new();
  let layout = pack_addon_layout(src_dir, &mut warnings);

  let mut total_size = 0;
  let mut all_files = Vec::new();

  // Use filter_entry to prune entire excluded subtrees (e.g. "installer",
  // "Compressor") instead of visiting every file and skipping with `continue`.
  let walker = WalkDir::new(src_dir).sort_by_file_name().follow_links(false).into_iter().filter_entry(|e| {
    match e.path().strip_prefix(src_dir) {
      Ok(rel) => {
        !crate::service::install::reserved(rel)
          && (!setter.is_match(rel) || crate::utils::exclude::shipped_addon_sdk(rel))
          && !layout.is_linked(rel)
          && (include_catalog || !catalog_installed(e.path(), rel, layout.root.as_deref()))
      }
      Err(_) => true,
    }
  });
  for entry in walker {
    // A swallowed walk error (no permissions, too long a path,
    // or other I/O error) silently drops files from both the archives and the
    // manifest, and the client trusts the manifest. An incomplete release is
    // worse than a refused one, so log and abort (items 75 and 84).
    let entry = match entry {
      Ok(entry) => entry,
      Err(e) => {
        let path = e.path().map(|p| p.display().to_string()).unwrap_or_else(|| src_dir.display().to_string());
        log::warn!("Directory walk failed at '{}': {}", &path, e);
        return Err(format!("{}: '{}': {}", consts::PACK_ERR_WALK_FAILED, &path, e));
      }
    };

    let full_path = entry.path();
    let relative_path = full_path.strip_prefix(src_dir).map_err(|e| e.to_string())?;

    if entry.depth() != 0 {
      let meta = entry.metadata().map_err(|e| e.to_string())?;
      if crate::utils::paths::linked_metadata(&meta) {
        return Err(format!("Linked package path: {}", full_path.display()));
      }
      if !meta.is_file() { continue; }
      let size = meta.len();
      total_size += size;
      all_files.push((PackSource::Disk(full_path.to_path_buf()), relative_path.to_path_buf(), size));
    }
  }

  // Official addons of the pack (11 §8.2, §8.6), from the files the masks let
  // through: their ids, the hashes of their plugin libraries, and a marker
  // `.gw_addon.json` with `source = game` put into the archive (instead of a
  // marker file of the source folder, if any).
  let mut official = official_addons(src_dir, layout.root.as_deref(), &all_files)?;
  warnings.append(&mut official.warnings);
  official.warnings = warnings;
  all_files.retain(|(_, rel, _)| !official.markers.iter().any(|(m, _)| m == rel));
  total_size = all_files.iter().map(|(_, _, size)| *size).sum();
  for (rel, bytes) in &official.markers {
    let size = bytes.len() as u64;
    total_size += size;
    all_files.push((PackSource::Memory(bytes.clone()), rel.clone(), size));
  }
  Ok((all_files, total_size, official))
}

/// The parts of a relative path as strings.
fn path_parts(rel: &Path) -> Vec<String> {
  rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()
}

/// The parts of `parts` compare as the paths of the game do (no letter case).
fn parts_key(parts: &[String]) -> String {
  parts.join("/").to_lowercase()
}

/// `head` starts `parts` (no letter case).
fn starts_with_parts(parts: &[String], head: &[String]) -> bool {
  parts.len() >= head.len() && parts.iter().zip(head).all(|(a, b)| a.to_lowercase() == b.to_lowercase())
}

/// The components of `path` with `.` and `..` resolved without the disk.
fn normalized_parts(path: &Path) -> Vec<String> {
  use std::path::Component;
  let mut out: Vec<String> = Vec::new();
  for c in path.components() {
    match c {
      Component::CurDir => {}
      Component::ParentDir => {
        // Never above the root / the drive
        if out.last().is_some_and(|last| last != "/" && !last.ends_with(':') && !last.starts_with("\\\\")) {
          out.pop();
        }
      }
      Component::RootDir => out.push("/".to_string()),
      Component::Prefix(p) => out.push(p.as_os_str().to_string_lossy().into_owned()),
      Component::Normal(n) => out.push(n.to_string_lossy().into_owned()),
    }
  }
  out
}

/// `target` relative to `base` (both resolved without the disk, no letter
/// case); `None` — not inside `base`; empty — `base` itself.
fn relative_inside(base: &Path, target: &Path) -> Option<Vec<String>> {
  let base = normalized_parts(base);
  let target = normalized_parts(target);
  starts_with_parts(&target, &base).then(|| target[base.len()..].to_vec())
}

/// Where the addons of a pack source are, as the engine resolves them.
#[derive(Debug, Default)]
struct PackAddonLayout {
  /// `$game_addons$` relative to the source; `None` — outside it (the pack has
  /// no addon folders then).
  root: Option<Vec<String>>,
  /// [`parts_key`] of the folders of development inside the source that
  /// `appdata\addons.ltx` links by `path`.
  linked: HashSet<String>,
}

impl PackAddonLayout {
  fn is_linked(&self, rel: &Path) -> bool {
    !self.linked.is_empty() && self.linked.contains(&parts_key(&path_parts(rel)))
  }
}

/// The addons root of `src_dir` and the folders of development it links
/// (11 §8.7): `<src_dir>\fsgame.ltx` gives `$game_addons$` and
/// `$app_data_root$` (as the engine; without them `addons\` and `appdata\`),
/// `appdata\addons.ltx` the `path` of each `[addon.<id>]`
/// (`$alias$rest`, relative to the source, absolute). A linked folder inside
/// the source is left out of the pack, except:
/// - the source itself, the addons root and a folder above it (a broken
///   `path` must not empty the pack);
/// - a folder right inside the addons root: an addon folder like any other
///   (the launcher writes `path` only for a folder outside the root).
///
/// No list, or an unreadable one — nothing is linked.
fn pack_addon_layout(src_dir: &Path, warnings: &mut Vec<PackAddonWarning>) -> PackAddonLayout {
  use crate::service::addon_slots::{self, GameLayout};
  let layout = GameLayout {
    game_root: src_dir.to_path_buf(),
    fsgame: src_dir.join("fsgame.ltx"),
    user_ltx: None,
    cmd_params: String::new(),
    lang: String::new(),
  };
  let paths = addon_slots::addon_paths(&layout);
  let root = relative_inside(src_dir, &paths.addons_dir);
  match &root {
    None => log::info!("pack: the addons root {:?} is outside {:?}: no addon folders in the pack", paths.addons_dir, src_dir),
    Some(r) if !(r.len() == 1 && r[0].eq_ignore_ascii_case("addons")) => {
      log::info!("pack: the addons root of {:?} is '{}' ($game_addons$ of fsgame.ltx)", src_dir, r.join("/"))
    }
    Some(_) => {}
  }
  let mut out = PackAddonLayout { root, linked: HashSet::new() };
  let text = match fs::read(&paths.addons_ltx) {
    Ok(text) => text,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
    Err(e) => {
      log::warn!("pack: cannot read {:?}: {} — the folders it links are not known", paths.addons_ltx, e);
      return out;
    }
  };
  let list = crate::service::addons_ltx::read_list(&text);
  for entry in &list.entries {
    let Some(value) = entry.get(crate::service::addon_install::KEY_PATH) else { continue };
    let Some(target) = addon_slots::resolve_list_path(&layout, value) else { continue };
    let Some(rel) = relative_inside(src_dir, &target) else { continue };
    let folder = rel.join("/");
    if rel.is_empty() || out.root.as_ref().is_some_and(|root| starts_with_parts(root, &rel)) {
      log::warn!("pack: [addon.{}] path = {} links the source or the addons root: ignored", entry.id, value);
      continue;
    }
    if out.root.as_ref().is_some_and(|root| rel.len() == root.len() + 1 && starts_with_parts(&rel, root)) {
      log::info!("pack: [addon.{}] path = {} is a folder of the addons root: packed as an addon folder", entry.id, value);
      continue;
    }
    if !target.is_dir() {
      log::info!("pack: [addon.{}] path = {}: no such folder", entry.id, value);
      continue;
    }
    if out.linked.insert(parts_key(&rel)) {
      log::info!("pack: '{}' is a folder of development ([addon.{}] path = {}): not packed", folder, entry.id, value);
      warnings.push(PackAddonWarning {
        code: PACK_WARN_LINKED_SKIPPED.to_string(),
        folder,
        detail: format!("[addon.{}] path = {}", entry.id, value),
      });
    }
  }
  out
}

/// A folder right inside the addons root (`root`) with a readable marker
/// `.gw_addon.json` whose `source` is not `game`: an addon the launcher
/// installed from a catalog (`index`), a zip (`zip`) or a copied folder
/// (`local`). A folder without a marker or with an unreadable one is not (it is
/// packed as before: a folder of the developer, not official —
/// `official_addons` notes the unreadable marker).
fn catalog_installed(full: &Path, rel: &Path, root: Option<&[String]>) -> bool {
  let Some(root) = root else { return false };
  let parts = path_parts(rel);
  if parts.len() != root.len() + 1 || !starts_with_parts(&parts, root) || !full.is_dir() {
    return false;
  }
  let Ok(bytes) = fs::read(full.join(crate::service::addon_install::MARKER_FILE)) else { return false };
  match serde_json::from_slice::<crate::service::addon_install::Marker>(&bytes) {
    Ok(m) if m.source != crate::service::addon_install::SOURCE_GAME => {
      log::info!("pack: {:?} was installed by the launcher (source = {}): not packed", full, m.source);
      true
    }
    _ => false,
  }
}

fn is_release_marker(rel: &Path) -> bool {
  rel.to_string_lossy().replace('\\', "/").eq_ignore_ascii_case(pack_snapshot::MARKER)
}

/// A file of the pack: on disk, or made by the packer (the markers of the
/// official addons).
enum PackSource {
  Disk(PathBuf),
  Memory(Vec<u8>),
}

/// The official addons of a pack (11 §8.2, §8.6, K1/E6).
#[derive(Debug, Default)]
struct OfficialAddons {
  /// `first_party_addons`: ids of `<addons root>/<folder>/addon.ltx`, sorted.
  ids: Vec<String>,
  /// `<addons root>/<folder>/.gw_addon.json` (`source = game`) to put into the
  /// archive, one per folder with an `addon.ltx` in the pack.
  markers: Vec<(PathBuf, Vec<u8>)>,
  /// The plugin libraries of the official folders, every platform present.
  plugins: Vec<FirstPartyPlugin>,
  /// Detect replacement of a plugin between discovery and the ZIP write.
  plugin_hashes: std::collections::HashMap<PathBuf, String>,
  /// Notes about the addon folders of the source (linked folders of
  /// development, unreadable markers) for the Pack view.
  warnings: Vec<PackAddonWarning>,
}

/// `(os, ext)` of the engine's `kPluginOs` / `kLibraryExt`, and its archs.
pub(crate) const PLUGIN_PLATFORMS: [(&str, &str); 3] = [("windows", "dll"), ("linux", "so"), ("macos", "dylib")];
pub(crate) const PLUGIN_ARCHS: [&str; 3] = ["x64", "x86", "arm64"];

/// The official addons among the files a pack takes (`files` — after the
/// exclude masks, so an excluded folder, `addon.ltx` or library is not
/// counted): the folders right inside the addons root `root` (relative to
/// `src_dir`; `None` — outside the source: none), not starting with '.' (as
/// the engine, E3), whose source folder has no marker of the catalog
/// (`.gw_addon.json` with `source` other than `game` — an addon a catalog
/// installed into the developer's game is not shipped as official) and no
/// unreadable marker (packed, but noted in `warnings`):
/// - `ids`: `[addon] id` of each `addon.ltx` in the pack (a manifest that does
///   not parse is left out with a warning);
/// - `markers`: a marker `source = game` for each of them (the launcher takes
///   an addon as `first_party` only with it, 11 §8.6);
/// - `plugins`: SHA-256 of every library `<folder>/bin/<os>/<arch>/*.<ext>`
///   in the pack — a patch ships a changed DLL without its `addon.ltx`, so the
///   path, not the manifest, says which library it is. The launcher writes them
///   as `plugin_sha256` (never the hash of the file on the player's disk).
fn official_addons(src_dir: &Path, root: Option<&[String]>, files: &[(PackSource, PathBuf, u64)]) -> Result<OfficialAddons, String> {
  use crate::service::addon_install::{self as inst, Marker};
  let mut out = OfficialAddons::default();
  let Some(root) = root else { return Ok(out) };
  let root_dir: PathBuf = root.iter().fold(src_dir.to_path_buf(), |dir, part| dir.join(part));
  // folder -> official (the marker check is done once per folder)
  let mut folders: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
  // A bundled addon has no installation time until the player installs it.
  let installed_at = String::new();
  for (source, rel, _) in files {
    let PackSource::Disk(full) = source else { continue };
    let parts = path_parts(rel);
    if !starts_with_parts(&parts, root) {
      continue;
    }
    // `<folder>/...` inside the addons root
    let rest = &parts[root.len()..];
    if rest.len() < 2 || rest[0].starts_with('.') {
      continue;
    }
    let folder = rest[0].clone();
    let dir = root_dir.join(&folder);
    let warnings = &mut out.warnings;
    let official = *folders.entry(folder.clone()).or_insert_with(|| {
      let unreadable = |e: String| {
        let folder = parts[..root.len() + 1].join("/");
        log::warn!("pack: {:?}: unreadable {}: {} — packed, not shipped as official", dir, inst::MARKER_FILE, e);
        PackAddonWarning { code: PACK_WARN_MARKER_UNREADABLE.to_string(), folder, detail: e }
      };
      match fs::read(dir.join(inst::MARKER_FILE)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
          warnings.push(unreadable(e.to_string()));
          false
        }
        Ok(bytes) => match serde_json::from_slice::<Marker>(&bytes) {
          Ok(m) if m.source == inst::SOURCE_GAME => true,
          Ok(m) => {
            log::warn!("pack: {:?} was installed from a catalog (source = {}) — not shipped as official", dir, m.source);
            false
          }
          Err(e) => {
            warnings.push(unreadable(e.to_string()));
            false
          }
        },
      }
    });
    if !official {
      continue;
    }
    if rest.len() == 2 && rest[1].eq_ignore_ascii_case("addon.ltx") {
      let manifest = match crate::service::addon_slots::read_manifest_info(&dir) {
        Ok(m) => m,
        Err(e) => {
          log::warn!("pack: {:?}: {} — not listed in first_party_addons", dir, e);
          continue;
        }
      };
      if out.ids.contains(&manifest.id) {
        continue;
      }
      let marker = Marker {
        schema: inst::MARKER_SCHEMA,
        id: manifest.id.clone(),
        source: inst::SOURCE_GAME.to_string(),
        catalog: String::new(),
        catalog_url: String::new(),
        repo: String::new(),
        version: manifest.version.clone(),
        installed_at: installed_at.clone(),
        pinned: false,
        assets: Vec::new(),
        files: Vec::new(),
        // The release is unpacked into any game folder: its marker names no place
        location: String::new(),
      };
      let json = serde_json::to_vec_pretty(&marker).map_err(|e| e.to_string())?;
      out.markers.push((rel.with_file_name(inst::MARKER_FILE), json));
      out.ids.push(manifest.id);
      continue;
    }
    // <folder>/bin/<os>/<arch>/<file>.<ext> — no letter case (ASCII): the engine on Windows loads
    // `Bin\Windows\X64\` too (its file system ignores the case), so the library is hashed as well
    if rest.len() != 5 || !rest[1].eq_ignore_ascii_case("bin") {
      continue;
    }
    let Some(arch) = PLUGIN_ARCHS.iter().find(|a| rest[3].eq_ignore_ascii_case(a)) else { continue };
    let Some((os, _)) = PLUGIN_PLATFORMS.iter().find(|(os, ext)| {
      rest[2].eq_ignore_ascii_case(os)
        && Path::new(&rest[4]).extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
    }) else {
      continue;
    };
    if rest[1] != "bin" || rest[2] != *os || rest[3] != *arch {
      // Only a file system without letter case (Windows) finds it under this name
      log::warn!("pack: {:?}: the engine looks for bin/{}/{}/ — the case of the folders differs", full, os, arch);
    }
    let sha256 = crate::utils::hash::sha256_file(full, None, None)
      .map_err(|e| format!("{:?}: cannot hash the plugin library: {:#}", full, e))?
      .to_ascii_lowercase();
    let id = crate::service::addon_slots::read_manifest_info(&dir).map(|m| m.id).unwrap_or_else(|_| folder.clone());
    out.plugin_hashes.insert(rel.clone(), sha256.clone());
    out.plugins.push(FirstPartyPlugin {
      id,
      os: os.to_string(),
      arch: arch.to_string(),
      // The contract of the manifest (11 §8.6, `plugin_key` of the launcher):
      // `addons/<folder>/bin/<os>/<arch>/<file>` relative to the addons root,
      // whatever folder `$game_addons$` names (`bin/<os>/<arch>` as the engine
      // spells them; the launcher compares the path without letter case)
      path: format!("addons/{}/bin/{}/{}/{}", rest[0], os, arch, rest[4]),
      sha256,
    });
  }
  out.ids.sort();
  out.plugins.sort_by(|a, b| a.path.cmp(&b.path));
  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  struct LocalPack;
  impl PackRuntime for LocalPack {
    fn report(&self, _: &PackProgress, _: CompressProgressPayload) {}
    fn snapshot_root(&self) -> Result<PathBuf, String> { unreachable!() }
  }

  fn test_pack(source: &Path, out: &Path, patch: bool) -> Result<ReleaseManifest, String> {
    let meta = patch.then(|| PatchMeta {
      reuse_snapshot: false,
      patch_name: "0.5.5-patch2".into(),
      base_patch: Some("0.5.5-patch1".into()),
      base_release_tag: Some("0.5.5-patch1".into()),
      deleted_files: vec![r"gamedata\levels\old\level.ai".into()],
      updated_fields: vec![], breaks_saves: false, engine_version: None,
    });
    let (manifest, ..) = pack_split_archives_blocking(
      &LocalPack, &PackProgress::pack_view(), source.display().to_string(), out.display().to_string(),
      1, vec![], None, None, meta, vec![], false, None,
    )?;
    Ok(manifest)
  }

  #[test]
  fn repacking_a_patch_is_reproducible_and_excludes_collector_state() {
    let dir = temp_pack_dir("repack");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let out = dir.join(consts::PATCH_ARCHIVE_DIR);
    fs::write(dir.join("fsgame.ltx"), b"content").unwrap();
    fs::write(dir.join(".gw-patch-source.json"), b"{}").unwrap();
    assert!(test_pack(&dir, &out, false).is_err());
    assert!(test_pack(&dir, &dir.join("nested"), true).is_err());
    let first = test_pack(&dir, &out, true).unwrap();
    assert_eq!(first.total_files_count, 1);
    assert_eq!(first.deleted_files, ["gamedata/levels/old/level.ai"]);
    assert!(first.breaks_saves);
    let json = fs::read(out.join(MANIFEST_NAME)).unwrap();
    let data = fs::read(out.join("data1.zip")).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&data)).unwrap();
    let entry = zip.by_index(0).unwrap();
    assert_eq!(entry.name(), "fsgame.ltx");
    assert_eq!(entry.last_modified().unwrap().year(), 1980);
    test_pack(&dir, &out, true).unwrap();
    assert_eq!(fs::read(out.join(MANIFEST_NAME)).unwrap(), json);
    assert_eq!(fs::read(out.join("data1.zip")).unwrap(), data);
    assert!(out.join(consts::PATCH_ARCHIVE_SHA_FILE).is_file());
  }

  #[test]
  fn delete_only_patch_does_not_need_an_empty_zip() {
    let dir = temp_pack_dir("delete_only");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let out = dir.join(consts::PATCH_ARCHIVE_DIR);
    let manifest = test_pack(&dir, &out, true).unwrap();
    assert!(manifest.files.is_empty() && !out.join("data1.zip").exists());
    crate::handlers::upload_v2::inspect_package(&out, &manifest).unwrap();
  }

  #[test]
  fn publication_checks_archives_counts_and_file_contents_before_upload() {
    use crate::handlers::upload_v2::inspect_package;
    let dir = temp_pack_dir("preflight");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let source = dir.join("source");
    let out = dir.join("out");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&out).unwrap();
    fs::write(source.join("game.exe"), b"test").unwrap();
    let path = out.join("data1.zip");
    fs::write(&path, b"unrelated").unwrap();
    assert!(test_pack(&source, &out, false).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"unrelated");
    fs::remove_file(&path).unwrap();
    let mut m = test_pack(&source, &out, false).unwrap();
    inspect_package(&out, &m).unwrap();
    m.total_files_count += 1;
    assert!(inspect_package(&out, &m).is_err());
    m.total_files_count -= 1;
    m.total_size += 1;
    assert!(inspect_package(&out, &m).is_err());
    m.total_size -= 1;
    m.exe_path = Some("missing.exe".into());
    assert!(inspect_package(&out, &m).is_err());
    m.exe_path = None;
    m.deleted_files.push("game.exe/settings".into());
    assert!(inspect_package(&out, &m).is_err());
    m.deleted_files.clear();
    let mut bytes = fs::read(&path).unwrap();
    bytes[10] ^= 1;
    fs::write(&path, bytes).unwrap();
    assert!(inspect_package(&out, &m).unwrap_err().contains("Local artifact changed"));
  }


  #[test]
  fn snapshot_tags_and_overlays() {
    for tag in ["v0.5.6", "0.5.6-Beta", "0.5.5-patch6", "0.6-rc.2"] {
      pack_snapshot::validate_tag(tag).unwrap();
    }
    for tag in ["", "Global War Dev", "../1.0", "v1..2", "1.0\n", "1.0-patch4294967296", "--help"] {
      assert!(pack_snapshot::validate_tag(tag).is_err());
    }
    let base = temp_pack_dir("snapshot-overlay");
    scopeguard::defer! { let _ = fs::remove_dir_all(&base); };
    assert!(Plan::new("0.6".into(), &base).is_err());
    fs::create_dir_all(base.join("gamedata/configs")).unwrap();
    fs::create_dir_all(base.join("gamedata/scripts")).unwrap();
    fs::write(base.join("gamedata/configs/system.ltx"), b"[system]").unwrap();
    let mut plan = Plan::new("0.6".into(), &base).unwrap();
    assert_eq!(plan.marker(), "[release]\ntag = 0.6\n");
    let rel = Path::new("gamedata/scripts/a.script");
    let mut output = Vec::new();
    plan.base_file(rel, base.join(rel)).unwrap();
    assert_eq!(plan.copy(rel, rel, &mut &b"test"[..], &mut output).unwrap(), 4);
    assert_eq!(output, b"test");
    assert!(plan.copy(rel, rel, &mut &b"other"[..], &mut output).is_err());
    assert!(is_release_marker(Path::new(r"GAMEDATA\Configs\gw_release.ltx")));
    let legacy: ReleaseManifest = serde_json::from_str("{}").unwrap();
    assert!(legacy.snapshot_tag.is_none());
    assert!(!serde_json::to_string(&legacy).unwrap().contains("snapshot_tag"));
  }

  #[test]
  #[ignore = "requires Python and the pinned public gw_addon_tool download"]
  fn pack_game_and_patch_snapshots() {
    use std::io::Read;
    use sha2::{Digest, Sha256};

    struct Local(PathBuf);
    impl PackRuntime for Local {
      fn report(&self, _: &PackProgress, _: CompressProgressPayload) {}
      fn snapshot_root(&self) -> Result<PathBuf, String> { Ok(self.0.clone()) }
    }

    let root = temp_pack_dir("snapshot-e2e");
    scopeguard::defer! { let _ = fs::remove_dir_all(&root); };
    let local = Local(root.join("private"));
    let game = root.join("game");
    let patch = root.join("patch");
    let out = root.join("out");
    for dir in [&game, &patch] {
      fs::create_dir_all(dir.join("gamedata/scripts")).unwrap();
      fs::create_dir_all(dir.join("gamedata/configs")).unwrap();
      fs::write(dir.join(pack_snapshot::MARKER), b"old").unwrap();
    }
    fs::create_dir_all(&out).unwrap();
    fs::write(game.join("gamedata/configs/system.ltx"), b"[main]\nx=1\n").unwrap();
    fs::write(game.join("gamedata/scripts/old.script"), b"local x=0").unwrap();
    fs::write(game.join("gamedata/scripts/a.script"), b"local x=1").unwrap();
    fs::write(game.join("gamedata/scripts/hidden.sh"), b"ignore").unwrap();
    fs::write(patch.join("gamedata/scripts/a.script"), b"local x=2").unwrap();

    for (source, tag, changed) in [(&game, "0.6", false), (&patch, "0.6-patch1", true)] {
      let patch_meta = changed.then(|| PatchMeta {
      reuse_snapshot: false,
        patch_name: tag.into(), base_patch: None, base_release_tag: None,
        deleted_files: vec![r"gamedata\scripts\old.script".into(), pack_snapshot::MARKER.into()],
        updated_fields: vec![], breaks_saves: false, engine_version: None,
      });
      let (manifest, skipped, _) = pack_split_archives_blocking(
        &local, &PackProgress::pack_view(), source.display().to_string(), out.display().to_string(),
        1, crate::utils::exclude::game_patterns(&[]), None, None, patch_meta, vec![], false,
        Some(Request { tag: tag.into(), base: changed.then(|| game.clone()) }),
      ).unwrap();
      assert!(skipped.is_empty());
      assert_eq!(manifest.snapshot_tag.as_deref(), Some(tag));
      assert!(!manifest.deleted_files.iter().any(|name| name == pack_snapshot::MARKER));
      assert_eq!(fs::read(source.join(pack_snapshot::MARKER)).unwrap(), b"old");
      assert!(!out.join("base_texts.tar.gz").exists());
      let raw = fs::read_to_string(out.join(MANIFEST_NAME)).unwrap();
      let job = local.0.join(pack_snapshot::job_id(&raw));
      assert!(!job.join("pending").exists());
      let json = fs::File::open(job.join("base_snapshot.json.gz")).unwrap();
      let data: serde_json::Value = serde_json::from_reader(flate2::read::GzDecoder::new(json)).unwrap();
      assert_eq!(data["game"]["tag"], tag);
      let files = data["files"].as_object().unwrap();
      assert!(files.contains_key(r"configs\system.ltx"));
      assert_eq!(files.contains_key(r"scripts\old.script"), !changed);
      assert!(!files.contains_key(r"scripts\hidden.sh"));
      let mut zip = zip::ZipArchive::new(fs::File::open(out.join("data1.zip")).unwrap()).unwrap();
      assert_eq!(zip.len(), if changed { 2 } else { 4 });
      for name in [pack_snapshot::MARKER, "gamedata/scripts/a.script"] {
        let mut bytes = vec![];
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        if name == pack_snapshot::MARKER {
          assert_eq!(bytes, format!("[release]\ntag = {tag}\n").as_bytes());
        }
        let key = name.strip_prefix("gamedata/").unwrap().replace('/', "\\");
        assert_eq!(files[&key][1], format!("{:x}", Sha256::digest(&bytes)));
      }
    }
  }

  #[test]
  #[ignore = "requires snapshot worker and GitHub CLI"]
  fn rolling_pair() {
    struct Local(PathBuf);
    impl PackRuntime for Local {
      fn report(&self, _: &PackProgress, _: CompressProgressPayload) {}
      fn snapshot_root(&self) -> Result<PathBuf, String> { Ok(self.0.clone()) }
    }
    let root = temp_pack_dir("rolling");
    let game = root.join("source");
    let local = Local(root.join("private"));
    fs::create_dir_all(game.join("gamedata/configs")).unwrap();
    fs::create_dir_all(game.join("gamedata/scripts")).unwrap();
    fs::write(game.join("gamedata/scripts/main.script"), "local a=1").unwrap();
    let mut previous = String::new();
    let live = root.join("live");
    let cache = root.join("index");
    let mut base = None;
    let old = game.join("gamedata/scripts/obsolete.script");
    fs::write(&old, "local obsolete=true").unwrap();
    for n in 1..=2 {
      if n == 2 { fs::remove_file(&old).unwrap(); }
      let tag = pack_snapshot::new_dev_build();
      assert!(pack_snapshot::dev_build(&tag) && tag > previous, "{tag}");
      let out = root.join(n.to_string());
      fs::create_dir_all(&out).unwrap();
      fs::write(game.join("gamedata/configs/system.ltx"), format!("[main]\nx={n}\n")).unwrap();
      let (manifest, skipped, _) = pack_split_archives_blocking(
        &local, &PackProgress::pack_view(), game.display().to_string(), out.display().to_string(),
        64, crate::utils::exclude::game_patterns(&[]), None, None, None, vec![], false,
        Some(Request { tag: tag.clone(), base: None }),
      ).unwrap();
      assert!(skipped.is_empty());
      assert_eq!(manifest.snapshot_tag.as_ref(), Some(&tag));
      let raw = fs::read_to_string(out.join(MANIFEST_NAME)).unwrap();
      let job = local.0.join(pack_snapshot::job_id(&raw));
      let json = fs::File::open(job.join("base_snapshot.json.gz")).unwrap();
      let data: serde_json::Value = serde_json::from_reader(flate2::read::GzDecoder::new(json)).unwrap();
      assert_eq!(data["game"]["tag"], tag);
      assert!(job.join("base_texts.tar.gz").is_file());
      use crate::service::{addon_catalog as cat, addon_install as inst, addon_slots::AddonPaths};
      use crate::utils::patch_markers::*;
      let stage = root.join(format!("stage{n}"));
      fs::create_dir_all(&stage).unwrap();
      for asset in &manifest.files {
        let zip = out.join(&asset.name);
        assert_eq!(crate::utils::hash::sha256_file(&zip, None, None).unwrap(), *asset.sha256.as_ref().unwrap());
        if asset.kind == ManifestFileKind::Raw {
          fs::copy(&zip, stage.join(asset.target.as_ref().unwrap())).unwrap();
          continue;
        }
        let job = crate::service::archive_index::Extraction::new(Some(cache.clone()), asset.sha256.as_deref(), None);
        crate::service::unpack::ServiceUnpacker::new(|_,_,_,_| {})
          .extract_download("Dev", &asset.name, &zip, &stage, None, job).unwrap();
      }
      let save = live.join("appdata/savedgames/test.sav");
      let addon = live.join("addons/my_local/addon.ltx");
      let list = live.join("appdata/addons.ltx");
      let saved = live.join(".patches/legacy.manifest.json");
      if n == 1 {
        fs::rename(&stage, &live).unwrap();
        fs::create_dir_all(save.parent().unwrap()).unwrap();
        fs::write(&save, b"save").unwrap();
        fs::create_dir_all(addon.parent().unwrap()).unwrap();
        fs::write(&addon, "[addon]\nid = my_local\nversion = 1.0.0\ntype = ui\ngame = Global-War-Dev\napi_min = 0.1.0\n").unwrap();
        fs::write(&list, "[addon.my_local]\nenabled = true\n").unwrap();
        write_patch_marker(&live, &serde_json::from_str(r#"{"name":"legacy"}"#).unwrap()).unwrap();
        fs::create_dir_all(saved.parent().unwrap()).unwrap();
        fs::write(&saved, r#"{"files":[]}"#).unwrap();
      } else {
        assert!(super::super::patch_install::needs_build(&live, &tag));
        crate::handlers::verify_install::apply_dev_build(&live, &stage, base.as_ref(), Some(&cache), &tag).unwrap();
        assert!(!saved.exists() && read_installed_patches(&live).is_empty());
        assert!(!live.join("gamedata/scripts/obsolete.script").exists());
        assert!(!super::super::patch_install::needs_build(&live, &previous));
      }
      assert!(!super::super::patch_install::needs_build(&live, &tag));
      assert_eq!(pack_snapshot::installed_dev(&live).as_ref(), Some(&tag));
      assert_eq!(fs::read(&save).unwrap(), b"save");
      assert_eq!(fs::read(live.join("gamedata/configs/system.ltx")).unwrap(), fs::read(game.join("gamedata/configs/system.ltx")).unwrap());
      let entry = serde_json::from_value(serde_json::json!({"name":"Global War Dev","path":"global-war-dev",
        "tag":"Global-War-Dev","snapshot_tag":tag,"manifest":"manifest.json"})).unwrap();
      let ctx = inst::AddonsContext {
        paths: AddonPaths { game_root: live.clone(), addons_dir: live.join("addons"), addons_ltx: list, addons_data: live.join("appdata/addons_data") },
        layout: None, engine_api: cat::parse_api("0.1.0"), game_release: Some(inst::game_release_of(&entry, &[])),
        first_party: None, dev_first_party: vec![], first_party_plugins: Default::default(), engine_algo: String::new(),
        allow_beta: false, cache_dir: cache.clone(), catalog_cache_dir: cache.clone(), cache_limit_bytes: 0,
      };
      let scan = inst::scan(&ctx);
      let item = scan.find("my_local").unwrap();
      assert!(item.enabled && item.listed);
      assert_eq!(inst::installed_compat(item, ctx.engine_api, ctx.game_release.as_ref(), false), cat::Compat::Compatible);
      base = Some(manifest);
      println!("{} {tag}", out.display());
      previous = tag;
    }
    fs::remove_dir_all(root).unwrap();
  }

  /// The addons SDK (sources, CMake setup, shared code, samples) ships with the game so a player builds the addons
  /// from the sources of the game; build outputs, the developer folders and what the masks cut stay out.
  #[test]
  fn development_files_stay_out_of_the_game() {
    let dir = temp_pack_dir("checkout");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let assets = [
      "fsgame.ltx",
      // the addons SDK
      "addons/README.md", "addons/CMakeLists.txt", "addons/CMakePresets.json",
      "addons/ci/build-all.ps1", "addons/ci/package.sh", "addons/cmake/GwPlugin.cmake",
      "addons/sdk/include/gwp/gwp_api.h", "addons/sdk/include/gwp/gwp.hpp",
      "addons/shared/gw_shared/include/gw/shared/data_bus.hpp",
      "addons/demo/AGENTS.md", "addons/demo/CMakeLists.txt", "addons/demo/bin/demo.dll", "addons/demo/src/demo.cpp",
      "addons/demo/src/start.script",
      "addons/examples/sample/addon.ltx", "addons/examples/sample/CMakeLists.txt",
      "addons/examples/sample/src/sample.cpp",
    ];
    let excluded = [
      // development folders and build outputs of the SDK
      "addons/tests/addon.ltx", "addons/tests/sample/src/a.cpp", "addons/build/demo/src/demo.obj",
      "addons/.zig/zig.exe", "addons/dist/debug.zip", "addons/releases/plugins.zip",
      "addons/examples/sample/bin/windows/x64/sample.dll", "addons/demo/src/demo.pdb",
      // developer files of the mod
      "pr50gw.ltx", "appdata/addons_merged/stale.script", "CLAUDE.md",
    ];
    for name in assets.into_iter().chain(excluded) {
      let p = dir.join(name);
      fs::create_dir_all(p.parent().unwrap()).unwrap();
      fs::write(p, b"").unwrap();
    }
    let (files, _, _) = collect_pack_files(&dir, &package_patterns(&dir, &[]), false).unwrap();
    let names = pack_names(&files);
    for name in assets { assert!(names.iter().any(|x| x == name), "{name} must be packed: {names:?}"); }
    for name in excluded { assert!(!names.iter().any(|x| x == name), "{name} must stay out: {names:?}"); }
    assert_eq!(names.len(), assets.len(), "{names:?}");
  }

  fn temp_pack_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gw_pack_{}_{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp pack dir");
    dir
  }

  #[test]
  fn packed_official_addons_are_listed() {
    // K1/E6, 11 §8.2/§8.6: addons/<folder>/addon.ltx one level deep, dot folders, broken manifests, folders a
    // catalog installed and what the masks exclude left out; a marker `source = game` for each; library hashes
    let dir = temp_pack_dir("first_party");
    for (folder, text) in [
      ("gw_npc", "[addon]\nid = gw_npc\nversion = 0.1.0\ntype = library\n[plugin]\nname = gw_npc\n"),
      ("gw_eoc", "[addon]\nid = gw_eoc\nversion = 0.2.0\ntype = library\n"),
      (".staging", "[addon]\nid = hidden\nversion = 0.1.0\ntype = library\n"),
      ("broken", "[addon\n"),
      ("from_catalog", "[addon]\nid = from_catalog\nversion = 1.0.0\ntype = ui\n"),
      ("gw_sample", "[addon]\nid = gw_sample\nversion = 0.1.0\ntype = library\n"),
    ] {
      fs::create_dir_all(dir.join("addons").join(folder)).unwrap();
      fs::write(dir.join("addons").join(folder).join("addon.ltx"), text).unwrap();
    }
    fs::create_dir_all(dir.join("addons").join("build")).unwrap();
    let lib = |root: &Path, folder: &str, os: &str, arch: &str, file: &str, body: &[u8]| {
      let d = root.join("addons").join(folder).join("bin").join(os).join(arch);
      fs::create_dir_all(&d).unwrap();
      fs::write(d.join(file), body).unwrap();
    };
    lib(&dir, "gw_npc", "windows", "x64", "gw_npc.dll", b"win dll");
    lib(&dir, "gw_npc", "linux", "x64", "gw_npc.so", b"linux so");
    lib(&dir, "gw_npc", "windows", "x64", "gw_npc.pdb", b"symbols"); // not a library
    lib(&dir, "gw_npc", "linux", "x64", "gw_npc.dll", b"wrong os"); // .dll is no library of linux
    lib(&dir, "gw_npc", "windows", "riscv", "gw_npc.dll", b"unknown arch");
    lib(&dir, "from_catalog", "windows", "x64", "from_catalog.dll", b"catalog dll");
    lib(&dir, "gw_sample", "windows", "x64", "gw_sample.dll", b"sample dll");
    // An addon a catalog installed into the developer's game is not official
    fs::write(
      dir.join("addons").join("from_catalog").join(".gw_addon.json"),
      r#"{"schema":1,"id":"from_catalog","source":"index","version":"1.0.0"}"#,
    )
    .unwrap();
    // An old marker of an official folder is replaced by the packer's
    fs::write(
      dir.join("addons").join("gw_eoc").join(".gw_addon.json"),
      r#"{"schema":1,"id":"gw_eoc","source":"game","version":"0.0.1"}"#,
    )
    .unwrap();

    let (files, total, official) = collect_pack_files(&dir, &["addons/gw_sample".to_string()], true).unwrap();
    assert_eq!(official.ids, ["gw_eoc", "gw_npc"]);
    let sha = |b: &[u8]| crate::utils::hash::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(b));
    let plugins: Vec<(&str, &str, &str, &str, String)> = official
      .plugins
      .iter()
      .map(|p| (p.id.as_str(), p.os.as_str(), p.arch.as_str(), p.path.as_str(), p.sha256.clone()))
      .collect();
    assert_eq!(
      plugins,
      [
        ("gw_npc", "linux", "x64", "addons/gw_npc/bin/linux/x64/gw_npc.so", sha(b"linux so")),
        ("gw_npc", "windows", "x64", "addons/gw_npc/bin/windows/x64/gw_npc.dll", sha(b"win dll")),
      ]
    );
    // The markers are in the pack (the old one of gw_eoc is not), the masked folder is not
    let names: Vec<String> = files.iter().map(|(_, rel, _)| rel.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(names.iter().filter(|n| n.ends_with(".gw_addon.json")).count(), 3, "{:?}", names);
    assert!(!names.iter().any(|n| n.starts_with("addons/gw_sample")), "excluded by the mask");
    assert_eq!(total, files.iter().map(|(_, _, s)| *s).sum::<u64>());
    let marker_of = |id: &str| {
      let (source, _, _) = files
        .iter()
        .find(|(_, rel, _)| *rel == Path::new("addons").join(id).join(".gw_addon.json"))
        .unwrap();
      let PackSource::Memory(bytes) = source else { panic!("the marker of {} is a file of the folder", id) };
      serde_json::from_slice::<crate::service::addon_install::Marker>(bytes).unwrap()
    };
    let eoc = marker_of("gw_eoc");
    assert_eq!((eoc.id.as_str(), eoc.source.as_str(), eoc.version.as_str()), ("gw_eoc", "game", "0.2.0"));
    assert_eq!(marker_of("gw_npc").source, "game");
    // The catalog's marker stays as it is (a file of the folder)
    let catalog_marker = Path::new("addons").join("from_catalog").join(".gw_addon.json");
    assert!(files.iter().any(|(s, rel, _)| matches!(s, PackSource::Disk(_)) && *rel == catalog_marker));

    // A patch: a changed library without its addon.ltx — the path says which library it is
    let patch = temp_pack_dir("first_party_patch");
    lib(&patch, "gw_eoc", "windows", "x64", "gw_eoc.dll", b"patched");
    let (files, _, official) = collect_pack_files(&patch, &[], false).unwrap();
    assert!(official.ids.is_empty() && official.markers.is_empty());
    assert_eq!(files.len(), 1);
    assert_eq!(official.plugins.len(), 1);
    assert_eq!(
      (official.plugins[0].id.as_str(), official.plugins[0].path.as_str(), official.plugins[0].sha256.clone()),
      ("gw_eoc", "addons/gw_eoc/bin/windows/x64/gw_eoc.dll", sha(b"patched"))
    );

    // A8: another letter case of bin\<os>\<arch>\ — the engine on Windows loads it, so it is hashed too (under the
    // spelling of the engine; the launcher compares the path without case)
    let cased = temp_pack_dir("first_party_case");
    let cased_dir = cased.join("addons").join("gw_eoc").join("Bin").join("Windows").join("X64");
    fs::create_dir_all(&cased_dir).unwrap();
    fs::write(cased_dir.join("gw_eoc.DLL"), b"cased").unwrap();
    let (_, _, official) = collect_pack_files(&cased, &[], false).unwrap();
    assert_eq!(official.plugins.len(), 1);
    assert_eq!(
      (official.plugins[0].os.as_str(), official.plugins[0].arch.as_str(), official.plugins[0].path.as_str()),
      ("windows", "x64", "addons/gw_eoc/bin/windows/x64/gw_eoc.DLL")
    );
    let hashes = crate::service::addon_install::first_party_plugin_hashes([Some(&official.plugins[..])]);
    assert_eq!(hashes.get("gw_eoc/bin/windows/x64/gw_eoc.dll"), Some(&sha(b"cased")));

    let (_, _, nothing) = collect_pack_files(&dir.join("addons").join("build"), &[], false).unwrap();
    assert!(nothing.ids.is_empty() && nothing.plugins.is_empty());

    // By default the folders of a catalog (or a zip, a copied folder) are not packed at all; the masks still apply
    let (files, _, official) = collect_pack_files(&dir, &["addons/gw_sample".to_string()], false).unwrap();
    let names: Vec<String> = files.iter().map(|(_, rel, _)| rel.to_string_lossy().replace('\\', "/")).collect();
    assert!(!names.iter().any(|n| n.starts_with("addons/from_catalog")), "{:?}", names);
    assert!(!names.iter().any(|n| n.starts_with("addons/gw_sample")));
    assert!(names.iter().any(|n| n == "addons/gw_npc/addon.ltx") && names.iter().any(|n| n == "addons/broken/addon.ltx"));
    assert_eq!(official.ids, ["gw_eoc", "gw_npc"]);
    for (source, packed) in [("zip", false), ("local", false), ("index", false), ("game", true)] {
      fs::write(
        dir.join("addons").join("from_catalog").join(".gw_addon.json"),
        format!(r#"{{"schema":1,"id":"from_catalog","source":"{}","version":"1.0.0"}}"#, source),
      )
      .unwrap();
      let (files, _, _) = collect_pack_files(&dir, &[], false).unwrap();
      let has = files.iter().any(|(_, rel, _)| rel.starts_with(Path::new("addons").join("from_catalog")));
      assert_eq!(has, packed, "source = {}", source);
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&patch);
  }

  /// The '/'-separated paths of the files of a pack.
  fn pack_names(files: &[(PackSource, PathBuf, u64)]) -> Vec<String> {
    files.iter().map(|(_, rel, _)| rel.to_string_lossy().replace('\\', "/")).collect()
  }

  fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
  }

  #[test]
  fn folders_linked_by_path_are_never_packed() {
    // 11 §8.7: a folder of development inside the game, linked by `path` of appdata\addons.ltx (relative, absolute,
    // through an alias of fsgame.ltx), is left out whatever the masks and include_catalog say
    let dir = temp_pack_dir("linked");
    put(&dir, "fsgame.ltx", "$app_data_root$ = true| false| $fs_root$| appdata\\\n$game_data$ = true| true| $fs_root$| gamedata\\\n");
    put(&dir, "gamedata/configs/system.ltx", "x");
    put(&dir, "dev/rel_addon/addon.ltx", "[addon]\nid = rel_addon\nversion = 0.1.0\ntype = ui\n");
    put(&dir, "dev/abs_addon/addon.ltx", "[addon]\nid = abs_addon\nversion = 0.1.0\ntype = ui\n");
    put(&dir, "gamedata/wip/alias_addon/addon.ltx", "[addon]\nid = alias_addon\nversion = 0.1.0\ntype = ui\n");
    put(&dir, "dev/kept/file.txt", "packed: not linked");
    put(&dir, "addons/gw_npc/addon.ltx", "[addon]\nid = gw_npc\nversion = 0.1.0\ntype = library\n");
    let abs = dir.join("dev").join("abs_addon").to_string_lossy().into_owned();
    put(
      &dir,
      "appdata/addons.ltx",
      &format!(
        "[addons]\nformat = 1\n\n[addon.gw_npc]\nenabled = true\n\n[addon.rel_addon]\npath = dev\\rel_addon\n\n\
         [addon.abs_addon]\npath = {}\n\n[addon.alias_addon]\npath = $game_data$wip\\.\\alias_addon\n\n\
         [addon.root]\npath = .\n\n[addon.addons_root]\npath = addons\n\n[addon.in_root]\npath = addons\\gw_npc\n\n\
         [addon.outside]\npath = ..\\elsewhere\n\n[addon.missing]\npath = dev\\missing\n",
        abs
      ),
    );

    for include_catalog in [false, true] {
      let (files, _, official) = collect_pack_files(&dir, &[], include_catalog).unwrap();
      let names = pack_names(&files);
      for gone in ["dev/rel_addon", "dev/abs_addon", "gamedata/wip/alias_addon"] {
        assert!(!names.iter().any(|n| n.starts_with(gone)), "{} packed: {:?}", gone, names);
      }
      // A link to the game folder, the addons root or a folder of the root excludes nothing
      for kept in ["dev/kept/file.txt", "gamedata/configs/system.ltx", "addons/gw_npc/addon.ltx", "appdata/addons.ltx"] {
        assert!(names.iter().any(|n| n == kept), "{} not packed: {:?}", kept, names);
      }
      assert_eq!(official.ids, ["gw_npc"]);
      let mut linked: Vec<(&str, &str)> = official.warnings.iter().map(|w| (w.code.as_str(), w.folder.as_str())).collect();
      linked.sort();
      assert_eq!(
        linked,
        [
          (PACK_WARN_LINKED_SKIPPED, "dev/abs_addon"),
          (PACK_WARN_LINKED_SKIPPED, "dev/rel_addon"),
          (PACK_WARN_LINKED_SKIPPED, "gamedata/wip/alias_addon"),
        ]
      );
    }

    // No list — nothing is linked
    fs::remove_file(dir.join("appdata").join("addons.ltx")).unwrap();
    let (files, _, official) = collect_pack_files(&dir, &[], false).unwrap();
    assert!(pack_names(&files).iter().any(|n| n == "dev/rel_addon/addon.ltx"));
    assert!(official.warnings.is_empty());
    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn the_addons_root_is_the_alias_of_fsgame() {
    // $game_addons$ of fsgame.ltx is the addons root: its folders are official or the launcher's; a plain addons\
    // folder is then only files
    let dir = temp_pack_dir("addons_alias");
    put(&dir, "fsgame.ltx", "$game_addons$ = false| false| $fs_root$| mods\\\n");
    put(&dir, "mods/gw_npc/addon.ltx", "[addon]\nid = gw_npc\nversion = 0.1.0\ntype = library\n[plugin]\nname = gw_npc\n");
    put(&dir, "mods/gw_npc/bin/windows/x64/gw_npc.dll", "win dll");
    put(&dir, "mods/from_catalog/addon.ltx", "[addon]\nid = from_catalog\nversion = 1.0.0\ntype = ui\n");
    put(&dir, "mods/from_catalog/.gw_addon.json", r#"{"schema":1,"id":"from_catalog","source":"index","version":"1.0.0"}"#);
    put(&dir, "addons/other/addon.ltx", "[addon]\nid = other\nversion = 1.0.0\ntype = ui\n");
    put(&dir, "addons/other/.gw_addon.json", r#"{"schema":1,"id":"other","source":"index","version":"1.0.0"}"#);

    let (files, _, official) = collect_pack_files(&dir, &[], false).unwrap();
    let names = pack_names(&files);
    assert_eq!(official.ids, ["gw_npc"]);
    assert!(names.iter().any(|n| n == "mods/gw_npc/.gw_addon.json"), "{:?}", names);
    assert!(!names.iter().any(|n| n.starts_with("mods/from_catalog")), "{:?}", names);
    // Not the addons root: packed as is, its marker not looked at
    assert!(names.iter().any(|n| n == "addons/other/.gw_addon.json") && names.iter().any(|n| n == "addons/other/addon.ltx"));
    // The manifest keeps `addons/<folder>/...` whatever the root is called
    assert_eq!(official.plugins.len(), 1);
    assert_eq!(official.plugins[0].path, "addons/gw_npc/bin/windows/x64/gw_npc.dll");

    // The addons root outside the source: no addon folders in the pack
    put(&dir, "fsgame.ltx", "$game_addons$ = false| false| $fs_root$| ..\\shared_addons\\\n");
    let (files, _, official) = collect_pack_files(&dir, &[], false).unwrap();
    assert!(official.ids.is_empty() && official.plugins.is_empty());
    assert!(pack_names(&files).iter().any(|n| n == "mods/from_catalog/.gw_addon.json"));
    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_folder_with_an_unreadable_marker_is_packed_with_a_warning() {
    let dir = temp_pack_dir("unreadable_marker");
    put(&dir, "addons/broken_marker/addon.ltx", "[addon]\nid = broken_marker\nversion = 1.0.0\ntype = ui\n");
    put(&dir, "addons/broken_marker/.gw_addon.json", "{ not json");
    for include_catalog in [false, true] {
      let (files, _, official) = collect_pack_files(&dir, &[], include_catalog).unwrap();
      let names = pack_names(&files);
      assert!(names.iter().any(|n| n == "addons/broken_marker/addon.ltx"), "{:?}", names);
      // Its own marker goes as it is, no marker `game`: not official
      let marker = Path::new("addons").join("broken_marker").join(".gw_addon.json");
      assert!(files.iter().any(|(s, rel, _)| matches!(s, PackSource::Disk(_)) && *rel == marker));
      assert!(official.ids.is_empty());
      assert_eq!(official.warnings.len(), 1, "{:?}", official.warnings);
      assert_eq!(official.warnings[0].code, PACK_WARN_MARKER_UNREADABLE);
      assert_eq!(official.warnings[0].folder, "addons/broken_marker");
    }
    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn pack_archive_name_matches_only_data_parts() {
    assert!(is_pack_archive_name("data1.zip"));
    assert!(is_pack_archive_name("data42.zip"));
    assert!(!is_pack_archive_name("data.zip"));
    assert!(!is_pack_archive_name("dataX.zip"));
    assert!(!is_pack_archive_name("gamedata1.zip"));
    assert!(!is_pack_archive_name("data1.zip.tmp"));
  }

  /// Item 72: raw files of the previous run must not survive the cleanup.
  #[test]
  fn cleanup_removes_raw_files_listed_in_the_previous_manifest() {
    let dir = temp_pack_dir("cleanup72");

    let prev = ReleaseManifest {
      snapshot_tag: None,
      schema: 2,
      total_files_count: 3,
      total_size: 3,
      compressed_size: 3,
      engine: None,
      files: vec![
        ReleaseManifestFile {
          name: "data1.zip".to_owned(),
          size: 1,
          sha256: Some("aa".to_owned()),
          kind: ManifestFileKind::Zip,
          target: None,
        },
        ReleaseManifestFile {
          name: "gamedata.db0".to_owned(),
          size: 1,
          sha256: Some(format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(b"old raw"))),
          kind: ManifestFileKind::Raw,
          target: Some("gamedata.db0".to_owned()),
        },
      ],
      exe_path: None,
      patch_name: None,
      base_patch: None,
      base_release_tag: None,
      deleted_files: vec![],
      updated_fields: vec![],
      breaks_saves: false,
      first_party_addons: vec![],
      first_party_plugins: None,
    };
    fs::write(dir.join(MANIFEST_NAME), serde_json::to_string(&prev).unwrap()).unwrap();
    fs::write(dir.join("data1.zip"), b"old").unwrap();
    fs::write(dir.join("data2.zip"), b"old").unwrap();
    fs::write(dir.join("gamedata.db0"), b"old raw").unwrap();
    fs::write(dir.join("readme.txt"), b"not ours").unwrap();

    let stage = dir.join("stage");
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join(MANIFEST_NAME), b"new").unwrap();
    publish_pack(&dir, &stage).unwrap();

    assert_eq!(fs::read(dir.join(MANIFEST_NAME)).unwrap(), b"new");
    assert!(!dir.join("data1.zip").exists(), "old part must be removed");
    assert!(!dir.join("data2.zip").exists(), "old part must be removed");
    assert!(!dir.join("gamedata.db0").exists(), "raw file from the old manifest must be removed");
    assert!(dir.join("readme.txt").exists(), "unrelated files must be kept");

    let _ = fs::remove_dir_all(&dir);
  }

  /// Cleanup must survive a corrupted previous manifest without touching
  /// unrelated files.
  #[test]
  fn cleanup_survives_broken_previous_manifest() {
    let dir = temp_pack_dir("cleanup_broken");
    fs::write(dir.join(MANIFEST_NAME), b"{ not json").unwrap();
    fs::write(dir.join("data1.zip"), b"old").unwrap();
    fs::write(dir.join("keep.me"), b"keep").unwrap();

    let stage = dir.join("stage");
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join(MANIFEST_NAME), b"new").unwrap();
    publish_pack(&dir, &stage).unwrap();

    assert_eq!(fs::read(dir.join(MANIFEST_NAME)).unwrap(), b"new");
    assert!(!dir.join("data1.zip").exists());
    assert!(dir.join("keep.me").exists());

    let _ = fs::remove_dir_all(&dir);
  }

  /// Item 88: a part that got no entries is deleted and never recorded.
  #[test]
  fn empty_archive_is_discarded_instead_of_being_recorded() {
    let dir = temp_pack_dir("close88");
    fs::write(dir.join("data3.zip"), b"PK\x05\x06").unwrap();

    let mut manifest = ReleaseManifest::default();
    let mut compressed = 0u64;
    close_archive(&dir, "data3.zip".to_owned(), 0, &mut manifest, &mut compressed, None).unwrap();

    assert!(manifest.files.is_empty(), "empty part must not reach the manifest");
    assert_eq!(compressed, 0, "empty part must not add compressed size");
    assert!(!dir.join("data3.zip").exists(), "empty part must be deleted from the pack dir");

    let _ = fs::remove_dir_all(&dir);
  }

  /// Counterpart of the test above: a non-empty part is hashed and recorded.
  #[test]
  fn non_empty_archive_is_hashed_and_recorded() {
    let dir = temp_pack_dir("close88_ok");
    fs::write(dir.join("data1.zip"), b"payload").unwrap();

    let mut manifest = ReleaseManifest::default();
    let mut compressed = 0u64;
    close_archive(&dir, "data1.zip".to_owned(), 2, &mut manifest, &mut compressed, None).unwrap();

    assert_eq!(manifest.files.len(), 1);
    assert_eq!(manifest.files[0].name, "data1.zip");
    assert_eq!(manifest.files[0].size, 7);
    assert!(manifest.files[0].sha256.is_some());
    assert_eq!(compressed, 7);
    assert!(dir.join("data1.zip").exists());

    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_release_engine_ships_with_gw_merge() {
    // Decision 63/4: the flat engine of bin/ without gw_merge beside it is reported, a masked one too; no engine — no
    // note (a content-only source), an edition dir is not looked at (the engine zips carry their own gw_merge)
    let dir = temp_pack_dir("gw_merge");
    let codes = |exclude: &[&str]| -> Vec<(String, String)> {
      let exclude: Vec<String> = exclude.iter().map(|s| s.to_string()).collect();
      gw_merge_warnings(&dir, &exclude).into_iter().map(|w| (w.code, w.path)).collect()
    };
    assert!(codes(&[]).is_empty());
    fs::create_dir_all(dir.join("bin").join("windows_amd64_debug")).unwrap();
    fs::write(dir.join("bin").join("windows_amd64_debug").join("xrCore.dll"), b"core").unwrap();
    assert!(codes(&[]).is_empty());

    fs::write(dir.join("bin").join("xrCore.dll"), b"core").unwrap();
    assert_eq!(codes(&[]), vec![(PACK_WARN_GW_MERGE_MISSING.to_string(), "bin/gw_merge.exe".to_string())]);
    fs::write(dir.join("bin").join("gw_merge.exe"), b"tool").unwrap();
    assert!(codes(&["*.pdb", "gamedata/**"]).is_empty());
    assert_eq!(codes(&["bin/GW_MERGE.*"]), vec![(PACK_WARN_GW_MERGE_EXCLUDED.to_string(), "bin/gw_merge.exe".to_string())]);
    assert_eq!(codes(&["bin"]), vec![(PACK_WARN_GW_MERGE_EXCLUDED.to_string(), "bin/gw_merge.exe".to_string())]);

    // The Linux engine: bin/xrCore.so, its gw_merge is bin/gw_merge without an extension
    fs::write(dir.join("bin").join("xrCore.so"), b"core").unwrap();
    assert_eq!(codes(&[]), vec![(PACK_WARN_GW_MERGE_MISSING.to_string(), "bin/gw_merge".to_string())]);
    // The macOS engine: bin/xrCore.dylib, the same bin/gw_merge
    fs::write(dir.join("bin").join("xrCore.dylib"), b"core").unwrap();
    assert_eq!(
      codes(&[]),
      vec![
        (PACK_WARN_GW_MERGE_MISSING.to_string(), "bin/gw_merge".to_string()),
        (PACK_WARN_GW_MERGE_MISSING.to_string(), "bin/gw_merge".to_string())
      ]
    );

    let _ = fs::remove_dir_all(&dir);
  }
}
