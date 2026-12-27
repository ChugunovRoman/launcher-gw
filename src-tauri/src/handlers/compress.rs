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
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::Emitter;
use walkdir::WalkDir;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

/// What the Pack view gets back from a finished pack run.
///
/// A pack can succeed and still be incomplete: unreadable source files are
/// skipped (R2) and only logged. Their names are reported here so the UI can
/// warn the maintainer instead of showing a plain "done" (item 33).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackResult {
  /// Source files (relative paths) left out of the pack because they could not
  /// be opened. Empty on a fully successful run.
  pub skipped_files: Vec<String>,
  /// Same semantics as `ReleaseManifest::total_files_count` — the number of
  /// source files a player ends up with after unpacking.
  pub total_files_count: u32,
  /// Engine pin written into the manifest (`engine.version`): the one passed
  /// in, else the detected build; None = no pin.
  pub engine_version: Option<String>,
  /// Detection of `<sourceDir>/bin/xrCore.dll` (None when the source has no
  /// engine or the detection failed — see `engine_warnings`).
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

/// `bin/` holds an engine (`xrCore.dll` / `libxrCore.so`), but no `gw_merge`
/// beside it: the launcher of the players finds no `gw_merge` and shows no
/// conflicts of files, no merge forecast and no patch editor (decision 63/4,
/// there is no fallback). Put it there with `GlobalWar/utils/release/put_gw_merge.py`.
pub const PACK_WARN_GW_MERGE_MISSING: &str = "gwMergeMissing";
/// `bin/gw_merge` is there, but the exclusion masks of the pack drop it.
pub const PACK_WARN_GW_MERGE_EXCLUDED: &str = "gwMergeExcluded";

/// The engine cores of `bin/` and the `gw_merge` the launcher looks for beside
/// each (`addon_conflicts::find_merge_tool`: the folder of the engine exe).
const ENGINE_MERGE_TOOLS: [(&str, &str); 2] = [("xrCore.dll", "gw_merge.exe"), ("libxrCore.so", "gw_merge")];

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
  // Empty/None = detect it from `bin/xrCore.dll` (fixes plan §1.2); nothing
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
  let excludePatterns = crate::utils::exclude::with_defaults(&excludePatterns);
  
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
}

impl PackRuntime for tauri::AppHandle {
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
  let excludePatterns = crate::utils::exclude::with_defaults(&excludePatterns);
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

/// Remove the output of a previous pack run from `out_dir`.
///
/// Besides `data<N>.zip` and `manifest.json` this also deletes every raw file
/// the previous manifest lists (`kind = Raw`): those are named after their
/// target, survived the old cleanup and shipped to players as garbage (item 72).
///
/// Must be called only after the input has been validated and the source file
/// list collected — a failed validation must not destroy a finished pack
/// (item 80).
fn cleanup_previous_pack(out_dir: &Path) {
  let manifest_path = out_dir.join(MANIFEST_NAME);
  let mut stale_raw: HashSet<String> = HashSet::new();

  match fs::read_to_string(&manifest_path) {
    Ok(text) => match serde_json::from_str::<ReleaseManifest>(&text) {
      Ok(prev) => {
        for file in prev.files.iter().filter(|f| matches!(f.kind, ManifestFileKind::Raw)) {
          // Manifest names are flat file names; go through file_name() anyway so
          // a hand-edited manifest cannot point the cleanup outside out_dir.
          if let Some(name) = Path::new(&file.name).file_name().and_then(|n| n.to_str()) {
            stale_raw.insert(name.to_owned());
          }
        }
      }
      Err(e) => log::warn!("Previous {} is not readable ({}), raw leftovers are not cleaned", MANIFEST_NAME, e),
    },
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
    Err(e) => log::warn!("Cannot read previous {:?}: {}", &manifest_path, e),
  }

  let entries = match fs::read_dir(out_dir) {
    Ok(entries) => entries,
    Err(e) => {
      log::warn!("Cannot list target dir {:?}: {}", out_dir, e);
      return;
    }
  };

  for entry in entries.flatten() {
    let name = entry.file_name();
    let name_str = name.to_string_lossy();
    let is_stale = is_pack_archive_name(&name_str) || name_str == MANIFEST_NAME || stale_raw.contains(name_str.as_ref());
    if !is_stale {
      continue;
    }
    if entry.path().is_dir() {
      continue;
    }
    if let Err(e) = fs::remove_file(entry.path()) {
      log::warn!("Failed to remove stale file {:?}: {}", entry.path(), e);
    }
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
  let max_size = chunkSize * 1024 * 1024;

  // Input validation happens BEFORE the target dir is touched: pointing the
  // packer at the wrong source folder used to wipe the previous finished pack
  // and only then report "No files found" (item 80).
  if !src_dir.is_dir() {
    return Err(format!("{}: {}", consts::PACK_ERR_SOURCE_NOT_FOUND, &sourceDir));
  }
  if chunkSize == 0 {
    return Err(consts::PACK_ERR_INVALID_CHUNK_SIZE.to_owned());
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
  let (mut all_files, mut total_size, official) = collect_pack_files(src_dir, &excludePatterns, include_catalog_addons)?;
  let snapshot_tag = snapshot.as_ref().map(|s| s.tag.clone());
  let mut plan = match snapshot {
    None => None,
    Some(req) => {
      let mut plan = Plan::new(req.tag, req.base.as_deref().unwrap_or(src_dir))?;
      if let Some(base) = req.base {
        if fs::canonicalize(&base).map_err(|e| e.to_string())? == fs::canonicalize(src_dir).map_err(|e| e.to_string())? {
          return Err("SNAPSHOT_FULL_GAME_REQUIRED".into());
        }
        // Use the full game's filters; the delta's _archive mask has no meaning here.
        let (base_files, _, _) = collect_pack_files(&base, &crate::utils::exclude::with_defaults(&[]), false)?;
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
      total_size = all_files.iter().map(|(_, _, n)| n).sum();
      Some(plan)
    }
  };
  log::debug!(
    "Search files completed ! all_files: {} total_size: {}",
    &all_files.len(),
    total_size
  );

  if all_files.is_empty() {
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
    if !src.is_file() {
      return Err(format!("extra_raw_files source is not a file: {:?}", &src));
    }
    raw_plan.push((src, normalized_target, flat_name));
  }

  if plan.is_some() {
    // Resolve Python and verify the pinned builder before replacing a previous
    // pack or spending time compressing a full game.
    pack_snapshot::check_setup(&app.snapshot_root()?)?;
  }

  // Only now the target dir may be created and cleaned.
  fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
  // Clean up the previous (possibly failed) pack so that a new one never ships
  // with leftover sha256 or leftover raw files from an old run.
  cleanup_previous_pack(out_dir);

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
  manifest.exe_path = exePath.as_ref().filter(|s| !s.is_empty()).and_then(|abs| {
    let p = Path::new(abs);
    match p.strip_prefix(Path::new(&sourceDir)) {
      Ok(rel) => Some(rel.to_string_lossy().replace('\\', "/")),
      Err(_) => {
        log::warn!("exe_path '{abs}' is not under packPath '{sourceDir}'; using basename");
        p.file_name().map(|n| n.to_string_lossy().into_owned())
      }
    }
  });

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
  let mut skipped_files: Vec<String> = Vec::new();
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
    .compression_level(Some(3));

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

  let all_files_count = all_files.len();
  for (source, entry_name, size) in all_files {
    // The per-file chunk limit is already validated above, before the cleanup.

    let current_archive_size = *crate::utils::locks::lock(&current_archive_size_ref);

    // Rollover to the next archive BEFORE adding the file so that no single
    // part exceeds the configured chunk size.
    if current_archive_size + size > max_size && current_group_entries > 0 {
      zip.finish().map_err(|e| e.to_string())?;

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
    }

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
        Err(e) => {
          log::warn!("Cannot open '{}', skipping: {}", full_path.display(), e);
          total_size = total_size.saturating_sub(size);
          skipped_files.push(str_file_name.clone());
          continue;
        }
      },
      PackSource::Memory(bytes) => Box::new(std::io::Cursor::new(bytes.as_slice())),
    };

    let str_file_name = entry_name.to_string_lossy().replace('\\', "/");
    zip.start_file(&str_file_name, options).map_err(|e| e.to_string())?;

    if let Some(plan) = &mut plan {
      let disk_path = match &source {
        PackSource::Disk(path) => path.as_path(),
        PackSource::Memory(_) => Path::new(""),
      };
      if plan.copy(&entry_name, disk_path, &mut reader, &mut zip)? != size {
        return Err(format!("SNAPSHOT_INCOMPLETE: {}", entry_name.display()));
      }
    } else {
      std::io::copy(&mut reader, &mut zip).map_err(|e| e.to_string())?;
    }

    processed_size += size;
    current_group_entries += 1;
    packed_files_count += 1;
  }

  zip.finish().map_err(|e| e.to_string())?;

  let archive_name = format!("data{}.zip", part_number);
  emit_hashing_progress(app, progress, &archive_name, total_size, processed_size);
  *hashing_archive.borrow_mut() = archive_name.clone();
  last_hash_emit.set(std::time::Instant::now());
  // An empty last part (rollover happened and every remaining file was skipped)
  // is discarded here instead of being hashed into the manifest (item 88).
  close_archive(out_dir, archive_name, current_group_entries, &mut manifest, &mut compressed_size, hash_progress)?;

  if manifest.files.is_empty() {
    return Err(format!(
      "{}: {} of {} source files could not be read",
      consts::PACK_ERR_NOTHING_PACKED,
      skipped_files.len(),
      all_files_count
    ));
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
    if plan.is_some() {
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

  let manifest_path = Path::new(&targetPath).join(MANIFEST_NAME);
  let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
  if let Some(plan) = plan {
    if !skipped_files.is_empty() {
      return Err(format!("SNAPSHOT_INCOMPLETE: {}", skipped_files.join(", ")));
    }
    progress.emit(app, CompressProgressPayload {
      status: 3, current_file: String::new(), total_size, processed_size, percentage: 100.0,
    });
    plan.build(&app.snapshot_root()?, &json)?;
  }
  // Atomic write: dump into a temp file next to the target, then rename over it.
  // A crash mid-write can no longer leave a truncated manifest.json.
  let tmp_path = manifest_path.with_extension(format!("json.{}.tmp", std::process::id()));
  fs::write(&tmp_path, &json).map_err(|e| e.to_string())?;
  fs::rename(&tmp_path, &manifest_path).map_err(|e| e.to_string())?;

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

  if !skipped_files.is_empty() {
    log::warn!(
      "Pack finished with {} skipped file(s): {}",
      skipped_files.len(),
      skipped_files.join(", ")
    );
  }

  Ok((manifest, skipped_files, official.warnings))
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
  let walker = WalkDir::new(src_dir).follow_links(true).into_iter().filter_entry(|e| {
    match e.path().strip_prefix(src_dir) {
      Ok(rel) => {
        !setter.is_match(rel)
          && !layout.is_linked(rel)
          && (include_catalog || !catalog_installed(e.path(), rel, layout.root.as_deref()))
      }
      Err(_) => true,
    }
  });
  for entry in walker {
    // A swallowed walk error (no permissions, too long a path, a symlink loop —
    // follow_links is on) silently drops files from both the archives and the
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

    if entry.file_type().is_file() {
      let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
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
  /// Notes about the addon folders of the source (linked folders of
  /// development, unreadable markers) for the Pack view.
  warnings: Vec<PackAddonWarning>,
}

/// `(os, ext)` of the engine's `kPluginOs` / `kLibraryExt`, and its archs.
const PLUGIN_PLATFORMS: [(&str, &str); 3] = [("windows", "dll"), ("linux", "so"), ("macos", "dylib")];
const PLUGIN_ARCHS: [&str; 3] = ["x64", "x86", "arm64"];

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
  let installed_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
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
        patch_name: tag.into(), base_patch: None, base_release_tag: None,
        deleted_files: vec![r"gamedata\scripts\old.script".into(), pack_snapshot::MARKER.into()],
        updated_fields: vec![], breaks_saves: false, engine_version: None,
      });
      let (manifest, skipped, _) = pack_split_archives_blocking(
        &local, &PackProgress::pack_view(), source.display().to_string(), out.display().to_string(),
        1, crate::utils::exclude::with_defaults(&[]), None, None, patch_meta, vec![], false,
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
          sha256: Some("bb".to_owned()),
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

    cleanup_previous_pack(&dir);

    assert!(!dir.join(MANIFEST_NAME).exists(), "manifest must be removed");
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

    cleanup_previous_pack(&dir);

    assert!(!dir.join(MANIFEST_NAME).exists());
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

    // The Linux engine: bin/gw_merge without an extension
    fs::write(dir.join("bin").join("libxrCore.so"), b"core").unwrap();
    assert_eq!(codes(&[]), vec![(PACK_WARN_GW_MERGE_MISSING.to_string(), "bin/gw_merge".to_string())]);

    let _ = fs::remove_dir_all(&dir);
  }
}
