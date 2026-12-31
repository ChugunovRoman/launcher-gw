// "Verify integrity" of an installed version (stage 4 of the download
// integrity plan) + "Repair" (re-download of broken files through the normal
// download pipeline).
//
// Raw files use the manifest hash. ZIP members use a local reference built
// during verified extraction, keyed by the archive digest and overlaid in
// patch order. Old installations without these indexes stay raw-only.
//
// The engine dir of the chosen edition is checked against its
// `.gw_engine.json` (sha256 of every extracted engine file, presence of the
// symbols) and reported separately: it is repaired by `repair_engine`
// (re-download of the target build), not by the file repair.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

use anyhow::{Context, bail};

use serde::Serialize;
use tauri::Emitter;
use tokio::sync::Mutex;

use crate::configs::AppConfig::{AppConfig, FileProgress, VersionProgress};
use crate::consts::{ERR_DOWNLOAD_ALREADY_RUNNING, ERR_USER_CANCELLED, ERR_VERIFY_ALREADY_RUNNING};
use crate::handlers::dto::{ManifestFileKind, ReleaseManifest, ReleaseManifestFile};
use crate::handlers::start_download_version::CancelMap;
use crate::service::files::ServiceFiles;
use crate::service::get_release::ServiceGetRelease;
use crate::service::main::Service;
use crate::service::unpack::ServiceUnpacker;
use crate::utils::engine::{EngineDirState, EngineTarget, edition_or_default, engine_dir_for, read_engine_state};
use crate::utils::errors::log_full_error;

#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
  pub checked: u32,
  pub ok: u32,
  pub missing: Vec<String>,
  pub size_mismatch: Vec<String>,
  pub hash_mismatch: Vec<String>,
  pub skipped_no_hash: u32,
  /// Engine entries (relative to the install root) that do not match the
  /// `.gw_engine.json` of the current edition: engine files missing or with
  /// another sha256, symbol files missing. Repaired by `repair_engine`, not
  /// by `start_repair_version`.
  pub engine_files: Vec<String>,
  /// The release pins an engine build and the current edition's engine dir
  /// lacks it (no engine, or another build installed) — same rule as
  /// `EngineState::needs_update`. Repaired by `repair_engine`.
  pub engine_needs_update: bool,
}

#[derive(Debug, Clone, Serialize)]
struct VerifyInstalledProgress {
  version_name: String,
  file: String,
  done_files: u32,
  total_files: u32,
  done_bytes: u64,
  total_bytes: u64,
}

/// One reference entry together with the manifest it came from.
///
/// The source matters for "Repair": a file whose hash comes from a patch
/// manifest must be re-downloaded from THAT patch's assets. Taking the release
/// copy instead means the file is verified against the patch hash — a
/// guaranteed HASH_MISMATCH on every one of the three attempts, and the file
/// can never be repaired.
#[derive(Debug, Clone)]
struct FileReference {
  file: ReleaseManifestFile,
  /// Patch tag whose manifest supplied this entry; `None` = release manifest.
  patch: Option<String>,
  archive: Option<Arc<ReleaseManifestFile>>,
}

impl FileReference {
  fn asset(&self) -> &ReleaseManifestFile {
    self.archive.as_deref().unwrap_or(&self.file)
  }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedPatchManifest {
  #[serde(flatten)]
  manifest: ReleaseManifest,
  // Local bookkeeping only. Older saved manifests have no entry list for zips.
  #[serde(default)]
  replaced_raw: Vec<String>,
}

fn target(file: &ReleaseManifestFile) -> String {
  file.target.as_deref().filter(|t| !t.is_empty()).unwrap_or(&file.name).replace('\\', "/")
}

fn key(path: &str) -> String {
  let path = path.replace('\\', "/");
  if cfg!(windows) { path.to_lowercase() } else { path }
}

fn label(file: &ReleaseManifestFile) -> String {
  let path = target(file);
  if path == file.name { file.name.clone() } else { format!("{} ({})", file.name, path) }
}

fn overlay(map: &mut HashMap<String, FileReference>, manifest: &ReleaseManifest, patch: Option<&str>) {
  for f in manifest.files.iter().filter(|f| f.kind == ManifestFileKind::Raw) {
    map.insert(key(&target(f)), FileReference { file: f.clone(), patch: patch.map(str::to_owned), archive: None });
  }
  for path in &manifest.deleted_files {
    map.remove(&key(path));
  }
}

fn overlay_archives(
  map: &mut HashMap<String, FileReference>, manifest: &ReleaseManifest, patch: Option<&str>, dir: &Path,
) -> Option<()> {
  for archive in manifest.files.iter().filter(|f| f.kind == ManifestFileKind::Zip) {
    let members = crate::service::archive_index::read(dir, archive.sha256.as_deref()?)?;
    let source = Arc::new(archive.clone());
    for m in members {
      // Player settings and saves are mutable. Patch bookkeeping is not
      // game content and must never be repaired as a loose player file.
      if m.path.split('/').next().is_some_and(|p| p.eq_ignore_ascii_case("appdata")) {
        continue;
      }
      let file = ReleaseManifestFile {
        name: m.path.clone(), size: m.size, sha256: Some(m.sha256),
        kind: ManifestFileKind::Raw, target: Some(m.path),
      };
      map.insert(key(&file.name), FileReference { file, archive: Some(source.clone()), patch: patch.map(str::to_owned) });
    }
  }
  Some(())
}

// Legacy archives also shipped mutable faction settings. Keep the original
// hashes available for upgrading untouched defaults, but never offer the
// player's copy for repair, including when a stale UI submits it directly.
fn player_file(path: &str) -> bool {
  static SETTINGS: std::sync::LazyLock<globset::GlobSet> = std::sync::LazyLock::new(|| {
    let patterns = crate::utils::exclude::DEFAULT_EXCLUDE_PATTERNS.iter()
      .filter(|s| s.starts_with("gamedata/configs/")).map(|s| s.to_string()).collect::<Vec<_>>();
    crate::utils::exclude::build_set(&patterns).expect("built-in player file patterns")
  });
  let path = path.replace('\\', "/");
  let mut parts = path.split('/');
  if parts.next().is_some_and(|p| p.eq_ignore_ascii_case("appdata")) {
    return !parts.next().is_some_and(|p| p.eq_ignore_ascii_case("patches"));
  }
  SETTINGS.is_match(&path)
}

/// Retire only known, unchanged shipped files. Never infer ownership from
/// directory contents, especially when upgrading a legacy install without hashes.
pub(crate) fn apply_dev_build(
  root: &Path, stage: &Path, base: Option<&ReleaseManifest>, index: Option<&Path>, tag: &str,
) -> anyhow::Result<()> {
  apply_dev_delta(root, stage, base, index, tag, &Default::default())
}

pub(crate) fn apply_dev_delta(
  root: &Path, stage: &Path, base: Option<&ReleaseManifest>, index: Option<&Path>, tag: &str,
  retained: &std::collections::HashSet<String>,
) -> anyhow::Result<()> {
  use crate::service::pack_snapshot::{installed_dev, MARKER};
  anyhow::ensure!(installed_dev(stage).as_deref() == Some(tag)
    && installed_dev(root).is_none_or(|old| old.as_str() < tag), "STALE_DEV_BUILD");
  let mut deleted = Vec::new();
  for old in build_file_reference(base, root, index).values() {
    let path = target(&old.file);
    let rel = Path::new(&path);
    crate::utils::paths::check_install_path(root, rel)?;
    if retained.contains(&key(&path)) || stage.join(rel).try_exists()? || !root.join(rel).is_file() { continue; }
    if let Some(hash) = &old.file.sha256 {
      if crate::utils::hash::sha256_file(&root.join(rel), None, None)?.eq_ignore_ascii_case(hash) {
        deleted.push(path);
      }
    }
  }
  preserve_player_settings(root, stage, base, index, &mut deleted)?;
  let patches = crate::utils::patch_markers::read_installed_patches(root);
  for patch in &patches {
    let marker = crate::utils::patch_markers::marker_path(Path::new(""), &patch.name)?;
    let fragment = crate::service::faction_patch::fragment_path(marker.parent().unwrap(), &patch.name);
    if root.join(&fragment).is_file() { deleted.push(fragment.to_string_lossy().into_owned()); }
    deleted.push(marker.to_string_lossy().into_owned());
  }
  let marker = Path::new(MARKER);
  crate::service::install::apply_staged(root, stage, &deleted, marker, marker, true)?;
  for patch in patches {
    let rel = Path::new(".patches").join(format!("{}.manifest.json", patch.name));
    if crate::utils::paths::check_install_path(root, &rel).is_ok() {
      if let Err(e) = std::fs::remove_file(root.join(rel)) {
        if e.kind() != std::io::ErrorKind::NotFound { log::warn!("old patch manifest: {e}"); }
      }
    }
  }
  Ok(())
}

fn build_file_reference(
  release_manifest: Option<&ReleaseManifest>, installed_path: &Path, dir: Option<&Path>,
) -> HashMap<String, FileReference> {
  let mut files = layered_reference(release_manifest, installed_path, dir);
  files.retain(|rel, _| !player_file(rel));
  files
}

/// Only a byte-identical shipped default may be upgraded by a legacy patch.
/// Without a trusted reference, keep the player's file. Only discard staged
/// copies, so the existing rollback journal remains the sole live writer.
pub(crate) fn preserve_player_settings(
  game: &Path, stage: &Path, base: Option<&ReleaseManifest>, index: Option<&Path>, deleted: &mut Vec<String>,
) -> anyhow::Result<()> {
  let mut originals = None;
  deleted.retain(|path| !player_file(path));
  for entry in walkdir::WalkDir::new(stage) {
    let entry = entry?;
    if !entry.file_type().is_file() { continue; }
    let rel = entry.path().strip_prefix(stage)?;
    let path = rel.to_string_lossy();
    if !player_file(&path) { continue; }
    crate::utils::paths::check_install_path(game, rel)?;
    let dest = game.join(rel);
    let appdata = path.split(['/', '\\']).next().is_some_and(|p| p.eq_ignore_ascii_case("appdata"));
    if !appdata {
      if !dest.try_exists()? { continue; }
      let files = originals.get_or_insert_with(|| layered_reference(base, game, index));
      if let Some(expected) = files.get(&key(&path)).and_then(|r| r.file.sha256.as_ref()) {
        if crate::utils::hash::sha256_file(&dest, None, None).is_ok_and(|hash| hash.eq_ignore_ascii_case(expected)) {
          continue;
        }
      }
    }
    log::info!("Preserving player settings {:?}", rel);
    std::fs::remove_file(entry.path())?;
  }
  Ok(())
}

fn layered_reference(
  release_manifest: Option<&ReleaseManifest>, installed_path: &Path, mut dir: Option<&Path>,
) -> HashMap<String, FileReference> {
  let mut map = HashMap::new();
  if let Some(m) = release_manifest {
    dir = dir.filter(|d| overlay_archives(&mut map, m, None, d).is_some());
    overlay(&mut map, m, None);
  }
  for patch in crate::utils::patch_markers::read_installed_patches(installed_path) {
    if crate::utils::patch_markers::assert_safe_patch_name(&patch.name).is_err() { dir = None; continue; }
    let path = installed_path.join(".patches").join(format!("{}.manifest.json", patch.name));
    let Ok(content) = std::fs::read_to_string(&path) else { dir = None; continue };
    let Ok(m) = serde_json::from_str::<SavedPatchManifest>(&content) else {
      log::warn!("Cannot parse patch manifest {:?}", path);
      dir = None;
      continue;
    };
    for rel in m.replaced_raw {
      map.remove(&key(&rel));
    }
    dir = dir.filter(|d| overlay_archives(&mut map, &m.manifest, Some(&patch.name), d).is_some());
    overlay(&mut map, &m.manifest, Some(&patch.name));
  }
  // With even one layer missing, a base member could incorrectly replace
  // a newer patched file. Keep only the independently recorded raw files.
  if dir.is_none() {
    map.retain(|_, entry| entry.archive.is_none());
  }
  map
}

pub(crate) fn saved_patch_manifest(
  base: Option<&ReleaseManifest>, game: &Path, stage: &Path, manifest: &ReleaseManifest,
) -> anyhow::Result<Vec<u8>> {
  let replaced_raw = build_file_reference(base, game, None).into_values().map(|r| target(&r.file))
    .filter(|rel| crate::utils::paths::assert_relative_target(rel).is_ok() && stage.join(rel).is_file()).collect();
  Ok(serde_json::to_vec_pretty(&SavedPatchManifest { manifest: manifest.clone(), replaced_raw })?)
}

/// Engine entries of `dir` that do not match its `state`: engine files
/// (`state.files`) missing or with another sha256, symbol entries
/// (`state.symbols`) missing. Labels are `<label_prefix>/<entry>`. None =
/// cancelled through `cancel`. Blocking (hashes the files).
fn check_engine_dir(dir: &Path, label_prefix: &str, state: &EngineDirState, cancel: &AtomicBool) -> Option<Vec<String>> {
  let mut bad = Vec::new();
  for (rel, expected) in &state.files {
    if cancel.load(Ordering::Relaxed) {
      return None;
    }
    let label = format!("{}/{}", label_prefix, rel);
    let Some(path) = crate::utils::engine::safe_relative_path(rel).map(|p| dir.join(p)) else {
      log::warn!("verify: unsafe engine entry '{}' in {:?}", rel, dir);
      bad.push(label);
      continue;
    };
    if !path.is_file() {
      bad.push(label);
      continue;
    }
    match crate::utils::hash::sha256_file(&path, None, Some(cancel)) {
      Ok(hash) if hash.eq_ignore_ascii_case(expected) => {}
      Ok(hash) => {
        log::warn!("verify: engine file '{}' hash mismatch: expected {}, got {}", &label, expected, hash);
        bad.push(label);
      }
      Err(e) => {
        if cancel.load(Ordering::Relaxed) {
          return None;
        }
        log::warn!("verify: hashing of engine file '{}' errored: {:#}", &label, e);
        bad.push(label);
      }
    }
  }
  for rel in &state.symbols {
    let present = crate::utils::engine::safe_relative_path(rel).is_some_and(|p| dir.join(p).exists());
    if !present {
      bad.push(format!("{}/{}", label_prefix, rel));
    }
  }
  Some(bad)
}

/// `EngineState::needs_update` for a verify report: the version pins a build
/// and the edition's engine dir has no engine or another build.
fn engine_needs_update(target_version: Option<&str>, state: Option<&EngineDirState>, exe_present: bool) -> bool {
  target_version.is_some() && (!exe_present || state.map(|s| s.version.as_str()) != target_version)
}

#[tauri::command]
pub async fn verify_installed_version(
  app: tauri::AppHandle,
  channel_map: tauri::State<'_, CancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
) -> Result<VerifyReport, String> {
  // One verify per version.
  let verify_key = format!("verify:{}", &versionName);
  if crate::utils::locks::lock(&channel_map).contains_key(&verify_key) {
    return Err(ERR_VERIFY_ALREADY_RUNNING.to_string());
  }
  // Refuse while the game runs (files may be locked / changing), or a
  // download, patch install or engine operation of this version is active
  // (same files).
  if let Some(reason) = crate::handlers::engine::version_busy_reason(&app, &versionName, &[crate::handlers::engine::BusyKind::Verify]).await {
    return Err(reason.to_string());
  }

  let version = {
    let cfg = app_config.lock().await;
    cfg
      .installed_version(&versionName)
      .cloned()
      .ok_or_else(|| format!("Version '{}' not found in installed_versions", &versionName))?
  };
  let installed_path = version.installed_path.clone();
  crate::service::install::recover_patches(Path::new(&installed_path)).map_err(|e| e.to_string())?;
  let release_manifest = version.manifest.clone();

  // Engine of the current edition (fixes plan §1.3).
  let engine_target_version = crate::handlers::engine::engine_target_version(&version);
  let engine_edition = edition_or_default(version.engine_edition.as_deref());
  let engine_dir = engine_dir_for(Path::new(&installed_path), engine_edition);
  let engine_state = read_engine_state(&engine_dir);
  let engine_exe_present = engine_dir.join(crate::utils::resources::game_exe()).is_file();

  let reference = build_file_reference(release_manifest.as_ref(), Path::new(&installed_path), crate::service::archive_index::directory(&app).as_deref());
  let raw_files: Vec<&ReleaseManifestFile> = reference.values().map(|r| &r.file).filter(|f| f.kind == ManifestFileKind::Raw).collect();
  let engine_file_count = engine_state.as_ref().map_or(0, |s| s.files.len()) as u32;
  let total_files = raw_files.len() as u32 + engine_file_count;
  let total_bytes: u64 = raw_files.iter().map(|f| f.size).sum();

  let mut report = VerifyReport {
    checked: 0,
    ok: 0,
    missing: vec![],
    size_mismatch: vec![],
    hash_mismatch: vec![],
    skipped_no_hash: 0,
    engine_files: vec![],
    engine_needs_update: engine_needs_update(engine_target_version.as_deref(), engine_state.as_ref(), engine_exe_present),
  };

  let cancel = crate::handlers::start_download_version::CancelHandle::new();
  {
    let mut map = crate::utils::locks::lock(&channel_map);
    if map.contains_key(&verify_key) {
      return Err(ERR_VERIFY_ALREADY_RUNNING.into());
    }
    map.insert(verify_key.clone(), cancel.clone());
  }
  scopeguard::defer! {
    crate::utils::locks::lock(&channel_map).remove(&verify_key);
  };

  // Hashing runs in spawn_blocking; the handle's flag lets a cancel abort a
  // long hash.  It is the SAME flag the cancel command sets, so a cancel that
  // arrives before any receiver exists is no longer lost.
  let cancel_flag = cancel.flag.clone();

  let mut done_files: u32 = 0;
  let mut done_bytes: u64 = 0;

  let mut last_emit = std::time::Instant::now();
  for file in raw_files {
    if cancel_flag.load(Ordering::Relaxed) {
      return Err(ERR_USER_CANCELLED.to_string());
    }

    let rel = file.target.as_deref().filter(|t| !t.is_empty()).unwrap_or(&file.name).replace('\\', "/");
    if crate::utils::paths::assert_relative_target(&rel).is_err() {
      // Such an entry cannot be checked at all — but silently skipping it left
      // the progress short of 100% and the file invisible in the report, so
      // the player read a broken install as a clean one. Count it and list it
      // among the broken files instead.
      log::warn!("verify: entry with invalid target '{}' cannot be checked", &rel);
      report.checked += 1;
      report.missing.push(if rel != file.name { format!("{} ({})", &file.name, &rel) } else { file.name.clone() });
      done_files += 1;
      done_bytes += file.size;
      continue;
    }
    let path = Path::new(&installed_path).join(&rel);

    report.checked += 1;

    let label = if rel != file.name { format!("{} ({})", &file.name, &rel) } else { file.name.clone() };
    if done_files == 0 || last_emit.elapsed() >= std::time::Duration::from_millis(150) {
      last_emit = std::time::Instant::now();
      let _ = app.emit("verify-installed-progress", VerifyInstalledProgress {
        version_name: versionName.clone(), file: label.clone(), done_files, total_files, done_bytes, total_bytes,
      });
    }

    let meta = match tokio::fs::metadata(&path).await {
      Ok(m) => m,
      Err(_) => {
        report.missing.push(label);
        done_files += 1;
        done_bytes += file.size;
        continue;
      }
    };

    if meta.len() != file.size {
      report.size_mismatch.push(label);
      done_files += 1;
      done_bytes += file.size;
      continue;
    }

    let Some(expected) = file.sha256.as_deref() else {
      // Old manifest without hashes: the size check is all we can do.
      report.skipped_no_hash += 1;
      report.ok += 1;
      done_files += 1;
      done_bytes += file.size;
      continue;
    };

    let p = path.clone();
    let flag = cancel_flag.clone();
    let actual = tokio::task::spawn_blocking(move || crate::utils::hash::sha256_file(&p, None, Some(&flag))).await;
    match actual {
      Ok(Ok(hash)) if hash.eq_ignore_ascii_case(expected) => {
        report.ok += 1;
      }
      Ok(Ok(hash)) => {
        log::warn!("verify: hash mismatch for '{}': expected {}, got {}", &label, expected, hash);
        report.hash_mismatch.push(label.clone());
      }
      Ok(Err(_)) => {
        // sha256_file() returns Err both when the cancel flag aborted it and
        // on a genuine read error (locked/unreadable file) — only the former
        // is a real user cancel; the latter must be reported as a mismatch,
        // not silently turned into USER_CANCELLED.
        if cancel_flag.load(Ordering::Relaxed) {
          return Err(ERR_USER_CANCELLED.to_string());
        }
        log::warn!("verify: hashing of '{}' errored (file locked or unreadable)", &label);
        report.hash_mismatch.push(label.clone());
      }
      Err(e) => {
        log::error!("verify: hashing task failed: {}", e);
        report.hash_mismatch.push(label.clone());
      }
    }

    done_files += 1;
    done_bytes += file.size;

  }

  if let Some(state) = engine_state.filter(|s| !s.files.is_empty() || !s.symbols.is_empty()) {
    let label_prefix = EngineTarget::current().engine_dir_rel(engine_edition);
    let _ = app.emit(
      "verify-installed-progress",
      VerifyInstalledProgress {
        version_name: versionName.clone(),
        file: label_prefix.clone(),
        done_files,
        total_files,
        done_bytes,
        total_bytes,
      },
    );
    let flag = cancel_flag.clone();
    let dir = engine_dir.clone();
    let prefix = label_prefix.clone();
    let checked = tokio::task::spawn_blocking(move || check_engine_dir(&dir, &prefix, &state, &flag))
      .await
      .map_err(|e| format!("engine verify task failed: {}", e))?;
    let Some(bad) = checked else {
      return Err(ERR_USER_CANCELLED.to_string());
    };
    report.engine_files = bad;
    done_files += engine_file_count;
    let _ = app.emit(
      "verify-installed-progress",
      VerifyInstalledProgress {
        version_name: versionName.clone(),
        file: label_prefix,
        done_files,
        total_files,
        done_bytes,
        total_bytes,
      },
    );
  }

  let _ = app.emit("verify-installed-progress", VerifyInstalledProgress {
    version_name: versionName.clone(), file: String::new(), done_files, total_files, done_bytes, total_bytes,
  });
  log::info!(
    "verify_installed_version '{}': checked={}, ok={}, missing={}, size_mismatch={}, hash_mismatch={}, skipped_no_hash={}, engine_files={}, engine_needs_update={}",
    &versionName,
    report.checked,
    report.ok,
    report.missing.len(),
    report.size_mismatch.len(),
    report.hash_mismatch.len(),
    report.skipped_no_hash,
    report.engine_files.len(),
    report.engine_needs_update
  );

  // Stage 9 A4: remember the outcome for the version page.
  {
    let broken = (report.size_mismatch.len() + report.hash_mismatch.len() + report.engine_files.len()) as u32;
    let missing = report.missing.len() as u32;
    let stat = crate::configs::AppConfig::VerifyStat {
      at: crate::configs::AppConfig::now_rfc3339(),
      ok: broken == 0 && missing == 0 && !report.engine_needs_update,
      total: total_files,
      broken,
      missing,
    };
    let mut cfg = app_config.lock().await;
    // Legacy ZIP-only installations may lack local references. A
    // successful no-op must not become a green integrity result on restart.
    cfg.stats_mut(&version.name).last_verify = (total_files != 0 || !stat.ok).then_some(stat);
    if let Err(e) = cfg.save() {
      log::warn!("verify_installed_version: config save failed: {}", e);
    }
    crate::handlers::release::emit_version_stats_changed(&app, &cfg);
  }

  Ok(report)
}

#[tauri::command]
pub async fn cancel_verify_installed_version(channel_map: tauri::State<'_, CancelMap>, versionName: String) -> Result<(), String> {
  let key = format!("verify:{}", &versionName);
  let handle = crate::utils::locks::lock(&channel_map).get(&key).cloned();
  if let Some(handle) = handle {
    handle.cancel();
  }
  Ok(())
}

/// Repair an installed version: re-download ONLY the broken/missing files
/// through the regular download pipeline (hash-verified, raw files copied
/// back into place). Called by the "Repair" button of the verify report.
#[tauri::command]
pub async fn start_repair_version(
  app: tauri::AppHandle,
  channel_map: tauri::State<'_, CancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  service_files: tauri::State<'_, Arc<ServiceFiles>>,
  service_unpack: tauri::State<'_, Arc<ServiceUnpacker>>,
  versionName: String,
  files: Vec<String>,
) -> Result<(), String> {
  if files.is_empty() {
    return Ok(());
  }
  if crate::utils::locks::lock(&channel_map).contains_key(&versionName) {
    return Err(ERR_DOWNLOAD_ALREADY_RUNNING.to_string());
  }
  // Same files as a patch install, verify or engine operation of this
  // version (another version's game session is fine).
  if let Some(reason) = crate::handlers::engine::version_busy_reason(&app, &versionName, &[crate::handlers::engine::BusyKind::OtherGames]).await {
    return Err(reason.to_string());
  }

  let cancel = crate::handlers::start_download_version::CancelHandle::new();
  let cancel_flag_for_guard = cancel.flag.clone();
  {
    let mut map = crate::utils::locks::lock(&channel_map);
    if map.contains_key(&versionName) {
      return Err(ERR_DOWNLOAD_ALREADY_RUNNING.into());
    }
    map.insert(versionName.clone(), cancel.clone());
  }
  scopeguard::defer! {
    let mut map = crate::utils::locks::lock(&channel_map);
    if map.get(&versionName).is_some_and(|h| Arc::ptr_eq(&h.flag, &cancel_flag_for_guard)) {
      map.remove(&versionName);
    }
  };

  use crate::handlers::engine::{BusyKind, version_busy_reason};
  if let Some(reason) = version_busy_reason(&app, &versionName, &[BusyKind::OtherGames, BusyKind::Download]).await {
    return Err(reason.to_string());
  }

  let (version_id, version_path, installed_path, release_manifest) = {
    let cfg = app_config.lock().await;
    let v = cfg
      .installed_versions
      .values()
      .find(|v| v.name == versionName)
      .ok_or_else(|| format!("Version '{}' not found in installed_versions", &versionName))?;
    (v.id, v.path.clone(), v.installed_path.clone(), v.manifest.clone())
  };

  // The reference (kind/target/sha256) may come from a patch manifest.
  let reference = build_file_reference(release_manifest.as_ref(), Path::new(&installed_path), crate::service::archive_index::directory(&app).as_deref());

  // Download links are kept per source: the release assets on one side, every
  // patch's assets on the other. The link MUST match the manifest the hash
  // came from — a file replaced by a patch lives in the updates repo, and the
  // release copy would fail the patch hash on every attempt.
  let metadata = cancel.wait_for(async { service.lock().await.for_install() }).await?;
  let release = cancel.wait_for(metadata.get_main_release(&versionName)).await?
    .map_err(|e| format!("Failed to get main release files: {}", e))?;
  let release_links: HashMap<String, String> = release.assets.into_iter().map(|a| (a.name, a.download_link)).collect();

  let api_client = metadata.api_client;
  // Patch files are bound to their exact tag.
  let mut patch_links: HashMap<String, HashMap<String, String>> = HashMap::new();
  if let Ok(api) = api_client.current_provider() {
    if let Ok(index) = cancel.wait_for(crate::service::index::load_index(api.id())).await? {
      if let Some(entry) = index.releases.iter().find(|r| r.name == versionName || r.path == versionName) {
        for patch in &entry.patches {
          let per_patch = patch_links.entry(patch.tag.clone()).or_default();
          for asset in &patch.assets {
            per_patch.insert(asset.name.clone(), asset.url.clone());
          }
        }
      }
    }
  }

  // Group by supplying patch AND asset. Different patches reuse data1.zip.
  // Never unpack unselected neighbours over later patches or local changes.
  let by_label: HashMap<_, _> = reference.values().map(|r| (label(&r.file), r)).collect();
  let mut requested = HashMap::new();
  for value in &files {
    let r = by_label.get(value).copied()
      .or_else(|| reference.values().find(|r| r.archive.is_none() && r.file.name == *value))
      .ok_or_else(|| format!("Unknown file to repair: {}", value))?;
    let asset = r.asset();
    let (_, entries) = requested.entry((r.patch.clone(), asset.name.clone()))
      .or_insert_with(|| (asset, r.archive.as_ref().map(|_| Vec::new())));
    if let Some(entries) = entries {
      entries.push(target(&r.file));
    }
  }
  if requested.keys().any(|(tag, asset)| tag.as_ref().is_some_and(|tag| !patch_links.get(tag).is_some_and(|m| m.contains_key(asset)))) {
    let project = cancel.wait_for(crate::handlers::patch_install::resolve_updates_project(&api_client, &versionName)).await?.map_err(|e| e.to_string())?;
    let pid = crate::handlers::patch_install::project_id_for(&api_client, &project).map_err(|e| e.to_string())?;
    let api = api_client.current_provider().map_err(|e| e.to_string())?;
    for release in cancel.wait_for(api.get_repo_releases(&pid)).await?.map_err(|e| e.to_string())? {
      let per_patch = patch_links.entry(release.tag_name).or_default();
      for asset in release.assets {
        per_patch.insert(asset.name, asset.download_link);
      }
    }
  }

  // Temp download dir next to the install dir; removed by the usual
  // download-unpack-version cleanup after the repair finishes.
  let install_dir = PathBuf::from(&installed_path);
  let download_path = crate::service::install::prepare(&install_dir, &install_dir, true)?;
  let cleanup = scopeguard::guard(download_path.clone(), |dir| { let _ = std::fs::remove_dir(dir); });

  let mut version = VersionProgress {
    publishing: None,
    repair: true,
    id: version_id,
    name: versionName.clone(),
    path: version_path,
    installed_path: installed_path.clone(),
    download_path: download_path.to_string_lossy().into_owned(),
    is_downloaded: false,
    files: HashMap::new(),
    downloaded_files_cnt: 0,
    total_file_count: requested.len() as u32,
    manifest: release_manifest.clone(),
    // A repair never touches the engine (see `repair_engine`).
    engine: None,
  };

  for (i, ((patch, _), (entry, repair_entries))) in requested.into_iter().enumerate() {
    let link = match patch.as_ref() {
      Some(tag) => patch_links.get(tag).and_then(|m| m.get(&entry.name)),
      None => release_links.get(&entry.name),
    }.cloned().ok_or_else(|| format!("No download link for '{}'", label(entry)))?;
    // Two patches may legitimately use the same asset name for different targets.
    let name = format!("repair-{}-{}", i, entry.name);
    let mut fp = FileProgress {
      id: name.clone(),
      download_link: link.clone(),
      name: name.clone(),
      is_downloaded: false,
      is_unpacked: false,
      size: 0,
      total_size: entry.size,
      sha256: entry.sha256.clone(),
      kind: entry.kind,
      target: Some(target(entry)),
      repair_entries,
      net_retries: 0,
      verify_retries: 0,
      last_error: None,
    };
    if fp.total_size == 0 {
      // Fall back to a HEAD request when the manifest entry is missing.
      if let Ok(api) = api_client.current_provider() {
        if let Ok(size) = cancel.wait_for(api.get_file_content_size(&link)).await? {
          fp.total_size = size;
        }
      }
    }
    version.files.insert(name.clone(), fp);
  }

  let files_to_download: Vec<FileProgress> = version.files.values().cloned().collect();

  let _ = app.emit(
    "download-version",
    crate::handlers::dto::DownloadProgress {
      version_name: versionName.clone(),
      status: crate::handlers::dto::DownloadStatus::DownloadFiles,
      file: String::new(),
      progress: 0.0,
      downloaded_files_cnt: 0,
      total_file_count: version.total_file_count,
    },
  );

  {
    let mut cfg = app_config.lock().await;
    if cfg.progress_download.contains_key(&versionName) {
      return Err(ERR_DOWNLOAD_ALREADY_RUNNING.into());
    }
    cfg.progress_download.insert(versionName.clone(), version.clone());
    cfg.save().map_err(|e| {
      cfg.progress_download.remove(&versionName);
      e.to_string()
    })?;
    scopeguard::ScopeGuard::into_inner(cleanup);
  }

  if cancel.is_cancelled() {
    return Err(ERR_USER_CANCELLED.to_string());
  }

  crate::service::download_worker::run_version_pipeline(
    &app,
    &app_config.inner().clone(),
    &service_files.inner().clone(),
    &service_unpack.inner().clone(),
    api_client,
    &version,
    files_to_download,
    Vec::new(),
    cancel,
  )
  .await
}

/// Repair the engine of an installed version (verify report: `engine_files`
/// / `engine_needs_update`): re-download the target build of the current
/// edition through `ensure_engine_version`. An edition dir is reinstalled
/// atomically (with its symbols, when it had them); the flat Windows `bin/`
/// gets its symbols re-downloaded and its record brought to the target —
/// its binaries are game files, repaired by `start_repair_version`. Runs
/// under the `engine:<name>` lock (op `update`; `cancel_engine_operation`
/// stops it). Errors are §2 codes where one applies.
#[tauri::command]
pub async fn repair_engine(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: String,
) -> Result<(), String> {
  let lock = crate::handlers::engine::lock_engine_operation(&app, &versionName, crate::handlers::engine::EngineOp::Update).await?;
  repair_engine_inner(&app, &app_config, &service, &versionName, lock.cancel_tx()).await.map_err(|e| {
    log_full_error(&e);
    crate::handlers::engine::engine_error_string(&e)
  })
}

async fn repair_engine_inner(
  app: &tauri::AppHandle,
  app_config: &Arc<Mutex<AppConfig>>,
  service: &Arc<Mutex<Service>>,
  version_name: &str,
  cancel_tx: &tokio::sync::broadcast::Sender<()>,
) -> anyhow::Result<()> {
  let version = app_config
    .lock()
    .await
    .installed_version(version_name)
    .cloned()
    .ok_or_else(|| anyhow::anyhow!("Version '{}' not found in installed_versions", version_name))?;
  let Some(target_version) = crate::handlers::engine::engine_target_version(&version) else {
    bail!(crate::handlers::engine::ERR_ENGINE_NOT_SUPPORTED);
  };
  let install = Path::new(&version.installed_path);
  let edition = edition_or_default(version.engine_edition.as_deref());
  let dir = engine_dir_for(install, edition);
  let state = read_engine_state(&dir);
  let had_symbols = state.as_ref().is_some_and(|s| s.has_symbols());

  let req = crate::handlers::engine::EngineRequest {
    version_name,
    install,
    target_version: &target_version,
    edition,
    force_reinstall: true,
    want_symbols: had_symbols,
  };
  let outcome = crate::handlers::engine::ensure_engine_version(app, service, &req, cancel_tx).await?;
  log::info!(
    "repair_engine '{}': {} {} reinstalled ({} files, {} symbols)",
    version_name,
    edition,
    &outcome.state.version,
    outcome.state.files.len(),
    outcome.state.symbols.len()
  );

  let mut cfg = app_config.lock().await;
  if let Some(v) = cfg.installed_version_mut(version_name) {
    v.engine_pin.get_or_insert(target_version);
  }
  cfg.save().context("save config")
}

#[cfg(test)]
mod tests {
  use super::*;

  fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gw_verify_engine_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
  }

  #[test]
  fn patch_overlays_and_deletions_follow_installed_paths() {
    let first: ReleaseManifest = serde_json::from_str(r#"{"files":[
      {"name":"old.db","kind":"raw","target":"gamedata/a.db"},
      {"name":"b.db","kind":"raw","target":"gamedata/b.db"}]}"#).unwrap();
    let next: ReleaseManifest = serde_json::from_str(r#"{"files":[
      {"name":"new.db","kind":"raw","target":"gamedata\\a.db"}],"deleted_files":["gamedata/b.db"]}"#).unwrap();
    let mut map = HashMap::new();
    overlay(&mut map, &first, None);
    overlay(&mut map, &next, Some("p1"));
    assert_eq!(map.len(), 1);
    assert_eq!(map["gamedata/a.db"].file.name, "new.db");
    assert_eq!(map["gamedata/a.db"].patch.as_deref(), Some("p1"));
  }

  #[test]
  fn verify_overlays_reused_zip_names_and_never_uses_an_incomplete_index() {
    let dir = temp_dir("zip-layers");
    let game = dir.join("game");
    let markers = game.join("appdata/patches");
    let metadata = game.join(".patches");
    std::fs::create_dir_all(&markers).unwrap();
    std::fs::create_dir_all(&metadata).unwrap();
    let first = "a".repeat(64);
    let next = "b".repeat(64);
    let member = |path: &str, hash: &str| serde_json::json!({"path":path,"size":1,"sha256":hash});
    let source = |hash: &str| serde_json::json!({"name":"data1.zip","size":10,"kind":"zip","sha256":hash});
    let base: ReleaseManifest = serde_json::from_value(serde_json::json!({"files":[source(&first)]})).unwrap();
    let patch = serde_json::json!({"files":[source(&next)],"deleted_files":["deleted.db"]});
    let before = vec![member("same.db", &first), member("deleted.db", &first),
                      member("keep.db", &first), member("appdata/user.ltx", &first)];
    std::fs::write(dir.join(format!("{first}.json")), serde_json::to_vec(&before).unwrap()).unwrap();
    std::fs::write(markers.join("p1.json"), br#"{"name":"p1"}"#).unwrap();
    std::fs::write(metadata.join("p1.manifest.json"), patch.to_string()).unwrap();
    let lookup = || build_file_reference(Some(&base), &game, Some(&dir));
    assert!(lookup().is_empty());
    let index = dir.join(format!("{next}.json"));
    std::fs::write(&index, serde_json::to_vec(&[member("same.db", &next)]).unwrap()).unwrap();
    let map = lookup();
    assert_eq!(map.len(), 2);
    assert_eq!(map["same.db"].patch.as_deref(), Some("p1"));
    assert_eq!(map["same.db"].asset().sha256.as_ref(), Some(&next));
    assert_eq!(map["keep.db"].asset().sha256.as_ref(), Some(&first));
    assert!(map["keep.db"].patch.is_none());
    std::fs::write(&index, b"[{").unwrap();
    assert!(lookup().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
  }

  #[test]
  fn legacy_patch_preserves_player_settings_but_upgrades_pristine_defaults() {
    let dir = temp_dir("player-settings");
    let game = dir.join("game");
    let stage = dir.join("stage");
    let edited = "gamedata/configs/faction_editor_config.ltx";
    let pristine = "gamedata/configs/faction_editor_config.write.ltx";
    let user = "appdata/user.ltx";
    for rel in [edited, pristine, user] {
      for parent in [&game, &stage] {
        let path = parent.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"default").unwrap();
      }
    }
    let sha = crate::utils::hash::sha256_file(&game.join(pristine), None, None).unwrap();
    let raw = |name| serde_json::json!({"name":name, "kind":"raw", "sha256":sha, "size":7});
    let base: ReleaseManifest = serde_json::from_value(serde_json::json!({"files":[raw(edited),raw(pristine),raw(user)]})).unwrap();
    std::fs::write(game.join(edited), b"changed").unwrap();
    let mut deleted = vec![edited.to_owned(), "appdata/savedgames/mine.scop".into(), "obsolete.db".into()];
    preserve_player_settings(&game, &stage, Some(&base), None, &mut deleted).unwrap();
    assert_eq!(deleted, ["obsolete.db"]);
    assert!(!stage.join(edited).exists());
    assert!(!stage.join(user).exists());
    assert!(stage.join(pristine).exists());
    assert_eq!(std::fs::read(game.join(edited)).unwrap(), b"changed");
    assert!(build_file_reference(Some(&base), &game, None).is_empty());
    assert!(!player_file("appdata/patches/v1.faction_editor_patch.ltx"));
    assert!(!player_file("gamedata/configs/faction_editor_default_config.ltx"));
    assert!(player_file(r"GAMEDATA\configs\creatures\game_relations_custom.ltx"));
    preserve_player_settings(&game, &stage, None, None, &mut deleted).unwrap();
    assert!(!stage.join(pristine).exists());
    let set = crate::utils::exclude::build_set(&crate::utils::exclude::game_patterns(&[])).unwrap();
    assert!(set.is_match("appdata/imgui.ini") && set.is_match("appdata/profiles/p1/config.json"));
    std::fs::remove_dir_all(dir).unwrap();
  }

  #[test]
  fn engine_dir_check_reports_missing_and_changed_files() {
    let dir = temp_dir("check");
    std::fs::write(dir.join("xr_3da"), b"engine").unwrap();
    std::fs::write(dir.join("libxrCore.so"), b"core").unwrap();
    std::fs::write(dir.join("xr_3da.debug"), b"sym").unwrap();
    let mut state = EngineDirState::new("1.0", "debug", None);
    for name in ["xr_3da", "libxrCore.so"] {
      state.files.insert(name.to_string(), crate::utils::hash::sha256_file(&dir.join(name), None, None).unwrap());
    }
    state.files.insert("libxrGame.so".to_string(), "00".repeat(32));
    state.symbols = vec!["xr_3da.debug".to_string(), "libxrCore.so.debug".to_string()];
    let flag = AtomicBool::new(false);

    let bad = check_engine_dir(&dir, "bin/linux_amd64_debug", &state, &flag).unwrap();
    assert_eq!(bad, vec!["bin/linux_amd64_debug/libxrGame.so", "bin/linux_amd64_debug/libxrCore.so.debug"]);

    // A file changed on disk is caught by its sha256.
    std::fs::write(dir.join("libxrCore.so"), b"patched").unwrap();
    let bad = check_engine_dir(&dir, "e", &state, &flag).unwrap();
    assert!(bad.contains(&"e/libxrCore.so".to_string()));

    flag.store(true, Ordering::Relaxed);
    assert_eq!(check_engine_dir(&dir, "e", &state, &flag), None, "a cancel stops the check");
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn engine_needs_update_follows_the_target_build() {
    let state = EngineDirState::new("1.0", "release", None);
    assert!(!engine_needs_update(None, None, false), "no pin: nothing to update");
    assert!(!engine_needs_update(Some("1.0"), Some(&state), true));
    assert!(engine_needs_update(Some("1.1"), Some(&state), true));
    assert!(engine_needs_update(Some("1.0"), Some(&state), false), "engine binary missing");
    assert!(engine_needs_update(Some("1.0"), None, true), "no record of the build");
  }
}
