// "Verify integrity" of an installed version (stage 4 of the download
// integrity plan) + "Repair" (re-download of broken files through the normal
// download pipeline).
//
// Only `kind = Raw` files can be verified: for them the manifest hash is the
// hash of the installed file itself. Files unpacked from zips carry the
// ARCHIVE hash, not the content hash — the UI explains this limitation.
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
}

/// Hash reference for the installed files: release manifest overlaid with the
/// manifests of the installed patches in install order (a file replaced by a
/// later patch is verified against THAT patch's entry).
fn build_file_reference(release_manifest: Option<&ReleaseManifest>, installed_path: &Path) -> HashMap<String, FileReference> {
  let mut map: HashMap<String, FileReference> = HashMap::new();
  if let Some(m) = release_manifest {
    for f in &m.files {
      map.insert(f.name.clone(), FileReference { file: f.clone(), patch: None });
    }
  }
  for patch in crate::utils::patch_markers::read_installed_patches(installed_path) {
    let path = installed_path.join(".patches").join(format!("{}.manifest.json", patch.name));
    let Ok(content) = std::fs::read_to_string(&path) else {
      continue;
    };
    let Ok(m) = serde_json::from_str::<ReleaseManifest>(&content) else {
      log::warn!("Cannot parse patch manifest {:?}", path);
      continue;
    };
    for f in &m.files {
      map.insert(f.name.clone(), FileReference { file: f.clone(), patch: Some(patch.name.clone()) });
    }
  }
  map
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
  let release_manifest = version.manifest.clone();

  // Engine of the current edition (fixes plan §1.3).
  let engine_target_version = crate::handlers::engine::engine_target_version(&version);
  let engine_edition = edition_or_default(version.engine_edition.as_deref());
  let engine_dir = engine_dir_for(Path::new(&installed_path), engine_edition);
  let engine_state = read_engine_state(&engine_dir);
  let engine_exe_present = engine_dir.join(crate::utils::resources::game_exe()).is_file();

  let reference = build_file_reference(release_manifest.as_ref(), Path::new(&installed_path));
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
    crate::utils::locks::lock(&channel_map).insert(verify_key.clone(), cancel.clone());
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
    let _ = app.emit(
      "verify-installed-progress",
      VerifyInstalledProgress {
        version_name: versionName.clone(),
        file: label.clone(),
        done_files,
        total_files,
        done_bytes,
        total_bytes,
      },
    );

    let meta = match tokio::fs::metadata(&path).await {
      Ok(m) => m,
      Err(_) => {
        report.missing.push(label);
        done_files += 1;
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

    let _ = app.emit(
      "verify-installed-progress",
      VerifyInstalledProgress {
        version_name: versionName.clone(),
        file: label,
        done_files,
        total_files,
        done_bytes,
        total_bytes,
      },
    );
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
    cfg.stats_mut(&version.name).last_verify = Some(stat);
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
  if let Some(reason) = crate::handlers::engine::version_busy_reason(&app, &versionName, &[crate::handlers::engine::BusyKind::Game]).await {
    return Err(reason.to_string());
  }

  let cancel = crate::handlers::start_download_version::CancelHandle::new();
  let cancel_flag_for_guard = cancel.flag.clone();
  {
    crate::utils::locks::lock(&channel_map).insert(versionName.clone(), cancel.clone());
  }
  scopeguard::defer! {
    let mut map = crate::utils::locks::lock(&channel_map);
    if map.get(&versionName).is_some_and(|h| Arc::ptr_eq(&h.flag, &cancel_flag_for_guard)) {
      map.remove(&versionName);
    }
  };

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
  let reference = build_file_reference(release_manifest.as_ref(), Path::new(&installed_path));

  // Download links are kept per source: the release assets on one side, every
  // patch's assets on the other. The link MUST match the manifest the hash
  // came from — a file replaced by a patch lives in the updates repo, and the
  // release copy would fail the patch hash on every attempt.
  let release = {
    let service_guard = service.lock().await;
    service_guard
      .get_main_release(&versionName)
      .await
      .map_err(|e| format!("Failed to get main release files: {}", e))?
  };
  let release_links: HashMap<String, String> = release.assets.into_iter().map(|a| (a.name, a.download_link)).collect();

  let api_client = {
    let service_guard = service.lock().await;
    service_guard.api_client.clone()
  };
  // `patch_links[tag][file]` — the asset of that exact patch; `any_patch_links`
  // is the last-patch-wins fallback for a tag the index no longer lists.
  let mut patch_links: HashMap<String, HashMap<String, String>> = HashMap::new();
  let mut any_patch_links: HashMap<String, String> = HashMap::new();
  if let Ok(api) = api_client.current_provider() {
    if let Ok(index) = crate::service::index::load_index(api.id()).await {
      if let Some(entry) = index.releases.iter().find(|r| r.name == versionName || r.path == versionName) {
        for patch in &entry.patches {
          let per_patch = patch_links.entry(patch.tag.clone()).or_default();
          for asset in &patch.assets {
            per_patch.insert(asset.name.clone(), asset.url.clone());
            any_patch_links.insert(asset.name.clone(), asset.url.clone());
          }
        }
      }
    }
  }

  // Pick the link that belongs to the manifest the reference entry came from.
  let resolve_link = |name: &str, source: Option<&str>| -> Option<String> {
    let Some(tag) = source else {
      return release_links.get(name).cloned();
    };
    if let Some(url) = patch_links.get(tag).and_then(|m| m.get(name)) {
      return Some(url.clone());
    }
    if let Some(url) = any_patch_links.get(name) {
      log::warn!("repair: patch '{}' is not in the index, taking '{}' from a later patch", tag, name);
      return Some(url.clone());
    }
    log::warn!("repair: no patch asset for '{}' (patch '{}'), falling back to the release copy", name, tag);
    release_links.get(name).cloned()
  };

  // Temp download dir next to the install dir; removed by the usual
  // download-unpack-version cleanup after the repair finishes.
  let install_dir = PathBuf::from(&installed_path);
  let folder = install_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| versionName.clone());
  let download_path = install_dir
    .parent()
    .map(|p| p.join(format!("{}_repair_data", folder)))
    .unwrap_or_else(|| PathBuf::from(format!("{}_repair_data", installed_path)));
  let _ = std::fs::create_dir_all(&download_path);

  let mut version = VersionProgress {
    id: version_id,
    name: versionName.clone(),
    path: version_path,
    installed_path: installed_path.clone(),
    download_path: download_path.to_string_lossy().into_owned(),
    is_downloaded: false,
    files: HashMap::new(),
    downloaded_files_cnt: 0,
    total_file_count: files.len() as u32,
    manifest: release_manifest.clone(),
    // A repair never touches the engine (see `repair_engine`).
    engine: None,
  };

  for name in &files {
    let reference_entry = reference.get(name);
    let Some(link) = resolve_link(name, reference_entry.and_then(|r| r.patch.as_deref())) else {
      return Err(format!("No download link found for file '{}'", name));
    };
    if let Some(tag) = reference_entry.and_then(|r| r.patch.as_deref()) {
      log::info!("repair: '{}' is verified against patch '{}' — downloading the patched copy", name, tag);
    }
    let entry = reference_entry.map(|r| &r.file);
    let total_size = entry.map(|e| e.size).unwrap_or(0);
    let mut fp = FileProgress {
      id: name.clone(),
      download_link: link.clone(),
      name: name.clone(),
      is_downloaded: false,
      is_unpacked: false,
      size: 0,
      total_size,
      sha256: entry.and_then(|e| e.sha256.clone()),
      kind: entry.map(|e| e.kind).unwrap_or(ManifestFileKind::Raw),
      target: entry.and_then(|e| e.target.clone()),
      net_retries: 0,
      verify_retries: 0,
      last_error: None,
    };
    if fp.total_size == 0 {
      // Fall back to a HEAD request when the manifest entry is missing.
      if let Ok(api) = api_client.current_provider() {
        if let Ok(size) = api.get_file_content_size(&link).await {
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
    cfg.progress_download.insert(versionName.clone(), version.clone());
    let _ = cfg.save();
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

  // Forget what the record claims, so `ensure_engine_version` downloads the
  // build again instead of trusting it.
  if let Some(mut state) = state {
    if EngineTarget::current().is_flat_edition(edition) {
      crate::utils::engine::delete_listed_files(&dir, &state.symbols).with_context(|| format!("delete symbols in {:?}", dir))?;
      state.symbols.clear();
      crate::utils::engine::write_engine_state(&dir, &state)?;
    } else {
      let path = dir.join(crate::utils::engine::ENGINE_STATE_FILE);
      std::fs::remove_file(&path).with_context(|| format!("remove {:?}", path))?;
    }
  }

  let req = crate::handlers::engine::EngineRequest {
    version_name,
    install,
    target_version: &target_version,
    edition,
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
