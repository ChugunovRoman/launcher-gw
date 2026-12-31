use crate::{
  configs::AppConfig::{now_rfc3339, AppConfig, Version, VersionOrigin},
  handlers::dto::{DownlaodFileStat, ReleaseManifest},
  providers::dto::AssetSha256,
  service::{create_release::ServiceRelease, get_release::{ServiceGetRelease, ReleaseSource}, main::Service},
  utils::{errors::{log_full_error, upload_log}, git::grouping::group_files_by_size, patch_markers::{read_installed_patches, write_patch_marker}, resources::game_exe},
};
use anyhow::Context;
use std::{cmp::Reverse, fs, path::PathBuf};
use std::{path::Path, sync::Arc};
use tauri::{Emitter, Manager};
use tokio::sync::Mutex;

#[tauri::command]
pub async fn get_available_versions(app: tauri::AppHandle, app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>) -> Result<Vec<Version>, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let mut service_guard = state.lock().await;

  // load_manifest uses the GitHub Search API (anonymous rate limit ~10/min).
  // For anonymous GitHub players the static release index already provides
  // everything get_releases needs, so skip it — same guard as tauri_setup.
  // GitLab uses a hardcoded manifest (no network), token-holders have quota.
  let should_skip = {
    match service_guard.api_client.current_provider() {
      Ok(api) => !api.is_suppot_subgroups() && api.get_token().is_empty(),
      Err(_) => false,
    }
  };
  if !should_skip {
    service_guard.load_manifest().await.map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
  } else {
    log::info!("get_available_versions: skipping load_manifest (GitHub player mode, no token)");
  }

  let releases = service_guard.get_releases(ReleaseSource::Cached).await.context("Cannot get game releases").map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;

  // C7: record which provider these versions belong to.
  let provider_id = service_guard.api_client.current_provider()
    .ok().map(|api| api.id().to_string());

  {
    let mut config_guard = app_config.lock().await;
    config_guard.versions = releases.clone();
    config_guard.versions_provider_id = provider_id;
    config_guard.save().map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
  }

  Ok(releases)
}

/// Force-refresh the releases list (invalidates cache, re-fetches index).
/// Dev-only: also merges API-only releases when a token is present.
#[tauri::command]
pub async fn refresh_available_versions(app: tauri::AppHandle, app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>) -> Result<Vec<Version>, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let mut service_guard = state.lock().await;

  let releases = service_guard.refresh_releases().await.context("Cannot refresh releases").map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;

  let provider_id = service_guard.api_client.current_provider()
    .ok().map(|api| api.id().to_string());

  {
    let mut config_guard = app_config.lock().await;
    config_guard.versions = releases.clone();
    config_guard.versions_provider_id = provider_id;
    config_guard.save().map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
  }

  Ok(releases)
}

#[tauri::command]
pub async fn create_release_repos(app: tauri::AppHandle, name: String, path: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let mut service_guard = state.lock().await;

  let api = service_guard.api_client.current_provider().map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;

  let manifest = api.get_manifest().map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;
  let parent_id = manifest
    .root_id
    .ok_or_else(|| format!("root_id is not set for {} provider", api.id()))?;
  let base_dir = Path::new(&path);
  let groups = group_files_by_size(base_dir, manifest.max_size).map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;
  // let cnt: u16 = u16::try_from(groups.len()).expect("create_release_repos|groups.len() Value too large for u16");

  let main_cnt: u16 = 1;
  let updates_cnt: u16 = 1;

  let _ = service_guard
    .create_release_repos(&name, &parent_id, &main_cnt, &updates_cnt)
    .await
    .map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;

  // Invalidate in-memory cache so the new release appears on next fetch.
  service_guard.invalidate_releases();

  Ok(())
}

#[tauri::command]
pub async fn get_release_manifest(app: tauri::AppHandle, releaseName: String) -> Result<ReleaseManifest, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let service_guard = state.lock().await;
  let release = {
    let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("AppConfig not initialized")?;
    let config_guard = state.lock().await;
    config_guard
      .versions
      .iter()
      .find(|r| r.name == releaseName)
      .ok_or_else(|| "Release not found".to_string())?
      .clone()
  };
  let manifest = {
    log::info!("manifest in config for release: {:?}", &release);

    match release.manifest.clone() {
      Some(data) => data,
      None => {
        let file = service_guard.get_release_manifest(&release.name).await.map_err(|e| {
          log_full_error(&e);
          e.to_string()
        })?;
        log::info!("load manifest from Gitlab");

        {
          let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("AppConfig not initialized")?;
          let mut config_guard = state.lock().await;
          let version = config_guard
            .versions
            .iter_mut()
            .find(|r| r.name == releaseName)
            .ok_or_else(|| "Release not found".to_string())?;

          version.manifest = Some(file.clone());

          config_guard.save().map_err(|e| {
            log_full_error(&e);
            e.to_string()
          })?;
        }

        file
      }
    }
  };

  Ok(manifest)
}

#[tauri::command]
pub async fn get_local_version(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>) -> Result<Vec<Version>, String> {
  let cfg = app_config.lock().await;
  crate::service::get_release::get_local_version_from_config(&cfg)
    .await
    .map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })
}

#[tauri::command]
pub async fn get_main_version(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>) -> Result<Option<Version>, String> {
  let cfg = app_config.lock().await;
  Ok(crate::service::get_release::get_main_version_from_config(&cfg).await)
}

#[tauri::command]
pub async fn get_installed_versions(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>) -> Result<Vec<Version>, String> {
  // Collect versions that need migration (config installed_updates -> marker files).
  let mut migration_keys: Vec<String> = Vec::new();

  let versions = {
    let cfg = app_config.lock().await;
    let mut result: Vec<Version> = Vec::new();

    for (key, v) in cfg.installed_versions.iter() {
      let path = Path::new(&v.installed_path);
      let engine_path_exists = match &v.engine_path {
        Some(value) => Path::new(value).exists(),
        None => false,
      };
      let fsgame_path_exists = match &v.fsgame_path {
        Some(value) => Path::new(value).exists(),
        None => false,
      };
      log::debug!(
        "get_installed_versions, filter version: {} installed_path: {} game_exe: {}",
        &v.name,
        &v.installed_path,
        game_exe()
      );
      if !path.exists() || !(crate::utils::engine::has_game_exe(path) || (engine_path_exists && fsgame_path_exists)) || !path.is_dir() {
        continue;
      }

      // One-time migration: if config still has installed_updates, write them
      // as marker files (defer config clearing to avoid borrow conflict).
      if !v.installed_updates.is_empty() {
        log::info!("Migrating {} installed_updates from config to markers for '{}'", v.installed_updates.len(), &v.name);
        let mut complete = true;
        for patch in &v.installed_updates {
          if let Err(e) = write_patch_marker(path, patch) {
            complete = false;
            log::warn!("Migration: cannot write marker for '{}': {}", patch.name, e);
          }
        }
        if complete { migration_keys.push(key.clone()); }
      }

      let mut ver = v.clone();
      // Always read from marker files (source of truth).
      ver.installed_updates = read_installed_patches(path);
      result.push(ver);
    }

    result
  };

  // Apply migration: clear config fields and save.
  if !migration_keys.is_empty() {
    let mut cfg = app_config.lock().await;
    for key in &migration_keys {
      if let Some(version) = cfg.installed_versions.get_mut(key) {
        version.installed_updates.clear();
      }
    }
    if let Err(e) = cfg.save() {
      log::warn!("get_installed_versions: config save after migration failed: {}", e);
    }
  }

  Ok(versions)
}

/// `dir` lies strictly inside `root` (both resolved on disk; false when either is missing).
fn is_inside(dir: &Path, root: &Path) -> bool {
  match (fs::canonicalize(dir), fs::canonicalize(root)) {
    (Ok(d), Ok(r)) => d != r && d.starts_with(&r),
    _ => false,
  }
}

/// Removes an installed version from the launcher. `keep_files` — only from the launcher: the game folder stays on
/// disk (a version the player added by hand is his own install), and so does the look he gave it (`local_media`); the
/// folder goes on `hidden_version_paths`, so the scan of the versions folder does not bring it back. Without it the
/// game folder is deleted too.
/// `installed_path` (the folder the view shows) picks the exact entry: a name alone may match another install. A
/// version without a config entry (found by the scan) is deleted from disk only inside the default versions folder.
#[tauri::command]
pub async fn delete_installed_version(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
  keep_files: Option<bool>,
  installed_path: Option<String>,
) -> Result<(), String> {
  let keep_files = keep_files.unwrap_or(false);
  let installed_path = installed_path.filter(|p| !p.trim().is_empty());
  let (version, resolved_key, versions_root) = {
    let cfg = app_config.lock().await;
    let found = if let Some(ip) = &installed_path {
      // The exact folder: never another install that only shares the name.
      let mut found: Vec<_> = cfg.installed_versions.iter().filter(|(_, v)| Path::new(&v.installed_path) == Path::new(ip)).collect();
      found.sort_by(|a, b| a.0.cmp(b.0));
      found.first().map(|(k, v)| ((*v).clone(), (*k).clone()))
    } else if let Some(v) = cfg.installed_versions.get(&versionName) {
      Some((v.clone(), versionName.clone()))
    } else {
      // HashMap iteration order is arbitrary: with two entries matching the
      // same name/path `.find()` picked a different one on every run. Sort by
      // key so the resolved version (and the folder that gets deleted) is
      // always the same one.
      let mut found: Vec<_> = cfg
        .installed_versions
        .iter()
        .filter(|(_, v)| v.name == versionName || v.path == versionName || v.installed_path == versionName)
        .collect();
      found.sort_by(|a, b| a.0.cmp(b.0));
      found.first().map(|(k, v)| ((*v).clone(), (*k).clone()))
    };
    let (version, key) = match found {
      Some((v, k)) => (Some(v), Some(k)),
      None => (None, None),
    };
    (version, key, cfg.default_installed_path.clone())
  };

  // The folder to act on: the config entry's, else the one the view showed (a scan-found version).
  let folder = version.as_ref().map(|v| v.installed_path.clone()).or_else(|| installed_path.clone());
  let Some(folder) = folder else {
    // The main version without a known folder: nothing the launcher may remove.
    log::warn!("delete_installed_version: '{}' has no known folder, nothing to remove", versionName);
    return Ok(());
  };

  if keep_files {
    log::info!("delete_installed_version: '{}' removed from the launcher only, files kept in {}", versionName, folder);
  } else {
    // A folder the launcher has no entry for is deleted only inside its own versions folder (never the launcher
    // folder of the main version or an arbitrary path).
    let dir = Path::new(&folder);
    if dir.exists() {
      crate::utils::paths::assert_creatable_directory(dir)?;
      let cfg = app_config.lock().await;
      if cfg.installed_versions.values().any(|v| is_inside(Path::new(&v.installed_path), dir))
        || cfg.progress_download.values().any(|v| Path::new(&v.installed_path).starts_with(dir))
        || std::env::current_exe().is_ok_and(|exe| is_inside(&exe, dir)) {
        return Err(format!("VERSION_NOT_DELETABLE: {}", folder));
      }
    }
    if dir.exists() && !crate::service::install::managed_install(dir)
      && !(is_inside(dir, Path::new(&versions_root)) && crate::utils::engine::has_game_exe(dir)) {
      return Err(format!("VERSION_NOT_DELETABLE: {}", folder));
    }
    // Treat "not found" as success — the folder is already gone.
    match fs::remove_dir_all(Path::new(&folder)) {
      Ok(()) => {}
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
        log::info!("delete_installed_version: folder already absent: {}", &folder);
      }
      Err(e) => return Err(e.to_string()),
    }
  }

  {
    let mut config_guard = app_config.lock().await;
    if let Some(key) = resolved_key {
      let _ = config_guard.installed_versions.remove(&key);
    }
    // Kept files are hidden from the scan; a deleted folder needs no entry any more.
    config_guard.hidden_version_paths.retain(|h| Path::new(h) != Path::new(&folder));
    if keep_files {
      config_guard.hidden_version_paths.push(folder.clone());
    }
    // The stats of a removed version go with it.
    let mut stat_keys = vec![versionName.clone()];
    if let Some(v) = &version {
      stat_keys.push(v.name.clone());
      stat_keys.push(v.path.clone());
    }
    for k in &stat_keys {
      config_guard.version_stats.remove(k);
    }
    config_guard.save().map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
    emit_version_stats_changed(&app, &config_guard);
  }
  // The media the player gave the version goes with the files (the view clears it by the shown name as well).
  if !keep_files && let Some(v) = &version && let Ok(root) = crate::handlers::media::local_media_root(&app) {
    crate::service::local_media::remove(&root, &v.name);
  }

  Ok(())
}

#[tauri::command]
pub async fn has_root_version() -> Result<bool, String> {
  let curr_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
  Ok(crate::utils::engine::has_game_exe(&curr_dir))
}

/// Event `version-stats-changed`: the whole `version_stats` map after a write
/// (stage 9 A3-A5).
pub fn emit_version_stats_changed(app: &tauri::AppHandle, cfg: &AppConfig) {
  if let Err(e) = app.emit("version-stats-changed", &cfg.version_stats) {
    log::warn!("emit version-stats-changed failed: {}", e);
  }
}

/// Install date of a version folder from its modified time (RFC3339 UTC).
fn folder_mtime_rfc3339(path: &Path) -> Option<String> {
  let modified = fs::metadata(path).ok()?.modified().ok()?;
  let at: chrono::DateTime<chrono::Utc> = modified.into();
  Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Per-version stats (stage 9 A3-A5), keyed by version name. Installed
/// versions without an install date get the modified time of their folder
/// (saved once, so the date stays the same).
#[tauri::command]
pub async fn get_version_stats(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
) -> Result<std::collections::HashMap<String, crate::configs::AppConfig::VersionStats>, String> {
  let main = {
    let cfg = app_config.lock().await;
    crate::service::get_release::get_main_version_from_config(&cfg).await
  };
  let mut cfg = app_config.lock().await;
  let mut missing: Vec<(String, String)> = cfg
    .installed_versions
    .values()
    .map(|v| (v.name.clone(), v.installed_path.clone()))
    .collect();
  if let Some(m) = main {
    missing.push((m.name, m.installed_path));
  }
  let mut changed = false;
  for (name, dir) in missing {
    if name.is_empty() || cfg.version_stats.get(&name).is_some_and(|s| s.installed_at.is_some()) {
      continue;
    }
    if let Some(at) = folder_mtime_rfc3339(Path::new(&dir)) {
      cfg.stats_mut(&name).installed_at = Some(at);
      changed = true;
    }
  }
  if changed {
    if let Err(e) = cfg.save() {
      log::warn!("get_version_stats: config save failed: {}", e);
    }
  }
  Ok(cfg.version_stats.clone())
}

/// `engine_edition` / `engine_pin` of a version registered after a download.
/// A download with an engine request reaches this point only after the
/// engine stage succeeded, so its edition and pin are recorded. A repair (no
/// request) keeps what the version had; a release without a request falls
/// back to the pin of its manifest.
fn installed_engine_fields(
  request: Option<&crate::handlers::dto::EngineInstallRequest>,
  manifest: Option<&ReleaseManifest>,
  existing: Option<&Version>,
) -> (Option<String>, Option<String>) {
  if let Some(request) = request {
    return (Some(request.edition.clone()), Some(request.version.clone()));
  }
  let edition = existing.and_then(|v| v.engine_edition.clone());
  let pin = existing.and_then(|v| v.engine_pin.clone()).or_else(|| {
    manifest
      .and_then(|m| m.engine.as_ref())
      .map(|p| p.version.clone())
      .filter(|s| !s.is_empty())
  });
  (edition, pin)
}

#[tauri::command]
pub async fn add_installed_version_from_config(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
) -> Result<(), String> {
  let mut cfg = app_config.lock().await;
  let version = cfg.progress_download.get(&versionName).filter(|v| v.is_downloaded)
    .cloned().ok_or(crate::consts::ERR_DOWNLOAD_FAILED)?;
  register_install(&app, &mut cfg, &version)
}

/// Commit registration and removal of the download in a single config write.
/// There is no UI round trip during which Stop can remove a completed session.
pub(crate) fn register_install(
  app: &tauri::AppHandle,
  cfg: &mut AppConfig,
  version: &crate::configs::AppConfig::VersionProgress,
) -> Result<(), String> {
  let mut config_guard = cfg.clone();
  if !version.repair {
    let existing = config_guard.installed_versions.get(&version.path).cloned();

    // Engine bookkeeping (plans/launcher/engine-distribution-fixes-plan.md
    // §1.3): the config keeps the chosen edition and the target build only —
    // what is installed lives in `<engine_dir>/.gw_engine.json`, written by
    // the pipeline's engine stage (the flat Windows `bin/` included).
    let (engine_edition, engine_pin) = installed_engine_fields(version.engine.as_ref(), version.manifest.as_ref(), existing.as_ref());
    // Release date from the cached release list (index), else what the entry had.
    let published_at = config_guard
      .versions
      .iter()
      .find(|v| v.path == version.path || v.name == version.name)
      .and_then(|v| v.published_at.clone())
      .or_else(|| existing.as_ref().and_then(|v| v.published_at.clone()));

    config_guard.installed_versions.insert(
      version.path.clone(),
      Version {
        id: version.id,
        name: version.name.clone(),
        path: version.path.clone(),
        manifest: version.manifest.clone(),
        installed_path: version.installed_path.clone(),
        download_path: existing.as_ref().map(|v| v.download_path.clone()).unwrap_or_default(),
        engine_path: existing.as_ref().and_then(|v| v.engine_path.clone()),
        fsgame_path: existing.as_ref().and_then(|v| v.fsgame_path.clone()),
        userltx_path: existing.as_ref().and_then(|v| v.userltx_path.clone()),
        exe_path: version
          .manifest
          .as_ref()
          .and_then(|m| m.exe_path.clone())
          .or_else(|| existing.as_ref().and_then(|v| v.exe_path.clone())),
        engine_edition,
        engine_pin,
        installed_updates: existing.as_ref().map(|v| v.installed_updates.clone()).unwrap_or_default(),
        is_local: false,
        origin: VersionOrigin::Catalog,
        published_at,
      },
    );

    // A repair keeps the original install date; a fresh install records it.
    let stats = config_guard.stats_mut(&version.name);
    if existing.is_none() || stats.installed_at.is_none() {
      stats.installed_at = Some(now_rfc3339());
    }

  }
  config_guard.progress_download.remove(&version.name);
  config_guard.save().map_err(|e| e.to_string())?;
  *cfg = config_guard;
  emit_version_stats_changed(app, cfg);
  Ok(())
}

#[tauri::command]
pub async fn add_installed_version_from_local_path(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  path: String,
) -> Result<(), String> {
  let p = Path::new(&path);
  let base_name = match p.file_name() {
    Some(name) => name.to_string_lossy().to_string(),
    None => path.clone(),
  };

  let version = Version {
    id: 0,
    name: base_name.clone(),
    path: base_name,
    manifest: None,
    installed_path: path.clone(),
    download_path: path.clone(),
    engine_path: None,
    fsgame_path: None,
    userltx_path: None,
    exe_path: None,
    installed_updates: vec![],
    is_local: true,
    engine_edition: None,
    engine_pin: None,
    origin: VersionOrigin::Manual,
    published_at: None,
  };

  {
    let mut config_guard = app_config.lock().await;

    let version_name = version.name.clone();
    // Added again by hand: the folder is no longer hidden from the launcher.
    config_guard.hidden_version_paths.retain(|h| Path::new(h) != Path::new(&path));
    config_guard.installed_versions.insert(version.path.clone(), version);
    config_guard.stats_mut(&version_name).installed_at = Some(now_rfc3339());

    if let Some(ver) = config_guard.progress_download.get_mut(&version_name) {
      ver.is_downloaded = true;
    }

    config_guard.save().map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
    emit_version_stats_changed(&app, &config_guard);
  }

  Ok(())
}

#[tauri::command]
pub async fn add_installed_version_from_ui(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  name: String,
  path: String,
  enginePath: String,
  fsgamePath: String,
  userltxPath: String,
) -> Result<(), String> {
  let p = Path::new(&path);
  let base_name = match p.file_name() {
    Some(name) => name.to_string_lossy().to_string(),
    None => path.clone(),
  };

  let version = Version {
    id: 0,
    name: name.clone(),
    path: base_name,
    manifest: None,
    installed_path: path.clone(),
    download_path: path.clone(),
    engine_path: Some(enginePath),
    fsgame_path: Some(fsgamePath),
    userltx_path: Some(userltxPath),
    exe_path: None,
    installed_updates: vec![],
    is_local: true,
    engine_edition: None,
    engine_pin: None,
    origin: VersionOrigin::Manual,
    published_at: None,
  };

  {
    let mut config_guard = app_config.lock().await;

    let version_name = version.name.clone();
    // Added again by hand: the folder is no longer hidden from the launcher.
    config_guard.hidden_version_paths.retain(|h| Path::new(h) != Path::new(&path));
    config_guard.installed_versions.insert(version.path.clone(), version);
    config_guard.stats_mut(&version_name).installed_at = Some(now_rfc3339());

    if let Some(ver) = config_guard.progress_download.get_mut(&version_name) {
      ver.is_downloaded = true;
    }

    config_guard.save().map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
    emit_version_stats_changed(&app, &config_guard);
  }

  Ok(())
}

#[tauri::command]
pub async fn clear_progress_version(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: String) -> Result<(), String> {
  {
    let mut config_guard = app_config.lock().await;

    let _ = config_guard.progress_download.remove(&versionName);

    config_guard.save().map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;
  }

  Ok(())
}

#[tauri::command]
pub async fn emit_file_list_stats(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
) -> Result<(), String> {
  let mut file_sizes: Vec<DownlaodFileStat> = vec![];

  if let Some(version) = {
    let config_guard = app_config.lock().await;

    config_guard.progress_download.get(&versionName).cloned()
  } {
    for file in version.files.iter() {
      let file_path = Path::new(&version.download_path).join(&file.1.name);
      let file_part_path = Path::new(&version.download_path).join(format!("{}.part", &file.1.name));

      if file_path.exists() {
        let size = if file_part_path.exists() {
          match tokio::fs::read_to_string(&file_part_path).await {
            Ok(content) => content.trim().parse::<u64>().unwrap_or(0),
            Err(_) => 0,
          }
        } else {
          // No .part → treat as finished download; prefer on-disk size.
          match tokio::fs::metadata(&file_path).await {
            Ok(meta) => meta.len(),
            Err(_) => file.1.total_size,
          }
        };

        file_sizes.push(DownlaodFileStat {
          total_size: file.1.total_size,
          name: file.1.name.clone(),
          unpacked: file.1.is_unpacked,
          size: Some(size),
        });
      } else if file.1.is_unpacked {
        file_sizes.push(DownlaodFileStat {
          total_size: file.1.total_size,
          name: file.1.name.clone(),
          unpacked: file.1.is_unpacked,
          size: Some(file.1.total_size),
        });
      } else {
        file_sizes.push(DownlaodFileStat {
          total_size: file.1.total_size,
          name: file.1.name.clone(),
          unpacked: file.1.is_unpacked,
          size: Some(0),
        });
      }
    }
  };

  file_sizes.sort_by_key(|file| Reverse(file.size));

  let _ = app.emit("download-version-files", (&versionName, file_sizes));

  Ok(())
}

// ---------------------------------------------------------------------------
// "Get SHA" developer tool: server-side hashes of a published release's
// assets, so a manifest can be filled in without re-packing (see stage 6 of
// the download-integrity plan).
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_release_assets_sha(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  name: String,
  patch_tag: Option<String>,
) -> Result<ReleaseManifest, String> {
  let api_client = {
    let svc = service.lock().await;
    svc.api_client.clone()
  };
  let api = api_client.current_provider().map_err(|e| e.to_string())?;

  // 1. The index is the source of truth for tag + the manifest's own URL.
  let index = crate::service::index::load_dev_index(api)
    .await
    .map_err(|e| format!("Cannot load release index: {}", e))?;
  let entry = index
    .releases
    .iter()
    .find(|r| r.name == name || r.path == name)
    .ok_or_else(|| crate::consts::ERR_RELEASE_NOT_IN_INDEX.to_string())?;

  // 2. Resolve the repo that owns the assets AND fetch the manifest fresh
  // (not the possibly-stale index copy) — its file list is what gets the
  // sha256 fields filled in below.
  let (project_id, tag, mut manifest) = if let Some(patch_tag) = patch_tag.as_deref().filter(|t| !t.is_empty()) {
    let patch = entry
      .patches
      .iter()
      .find(|p| p.tag == patch_tag)
      .ok_or_else(|| format!("Patch '{}' not found in index of release '{}'", patch_tag, &name))?;
    let manifest_url = patch
      .manifest
      .as_deref()
      .ok_or_else(|| format!("Patch '{}' has no manifest URL in the index (re-run publish_index)", patch_tag))?;
    let manifest = crate::handlers::patch_install::download_manifest(&api_client, manifest_url)
      .await
      .map_err(|e| format!("Cannot fetch patch manifest: {}", e))?;
    let project = crate::handlers::patch_install::resolve_updates_project(&api_client, &entry.name)
      .await
      .map_err(|e| e.to_string())?;
    let pid = crate::handlers::patch_install::project_id_for(&api_client, &project).map_err(|e| e.to_string())?;
    (pid, patch_tag.to_string(), manifest)
  } else {
    let repos = api.get_release_repos_by_name(&entry.name).await.map_err(|e| e.to_string())?;
    let main = repos
      .iter()
      .find(|r| crate::service::get_release::is_main_repo(&r.name))
      .or_else(|| repos.first())
      .ok_or_else(|| format!("No repositories found for release '{}'", &entry.name))?;
    let pid = if api.is_suppot_subgroups() { main.id.to_string() } else { main.name.clone() };
    let manifest = {
      let service_guard = service.lock().await;
      service_guard
        .get_release_manifest(&entry.name)
        .await
        .map_err(|e| format!("Cannot fetch release manifest: {}", e))?
    };
    (pid, entry.rolling_tag().unwrap_or(&entry.tag).to_owned(), manifest)
  };

  // 3. Ask the provider for server-side hashes, then fill them into the
  // manifest's own file list (skipping the `manifest.json` asset entry
  // itself, which never gets a data hash).
  let remote = api.get_release_assets_sha256(&project_id, &tag).await.map_err(|e| e.to_string())?;
  let prefix = entry.patches.iter().find(|p| p.tag == tag && patch_tag.as_deref() == Some(&tag))
    .and_then(crate::service::index_publisher::active_prefix);
  let mut by_name: std::collections::HashMap<String, AssetSha256> = remote.into_iter().filter_map(|a| {
    let name = match &prefix {
      Some(prefix) => a.name.strip_prefix(prefix)?,
      None if a.name.starts_with("rev-") => return None,
      None => &a.name,
    };
    Some((name.to_owned(), a))
  }).collect();

  for file in manifest.files.iter_mut() {
    if file.kind == crate::handlers::dto::ManifestFileKind::Manifest {
      continue;
    }
    match by_name.remove(&file.name) {
      Some(asset) => {
        if asset.sha256.is_none() {
          upload_log(&app, format!("File '{}' has no server-side sha256 (uploaded before the provider added hash reporting)", &file.name));
        } else {
          file.sha256 = asset.sha256;
        }
      }
      None => {
        upload_log(&app, format!("Warning: file '{}' (listed in the manifest) not found on server (tag '{}')", &file.name, &tag));
      }
    }
  }
  for (_, extra) in by_name {
    upload_log(&app, format!("Warning: server has extra file '{}' not present in the manifest", extra.name));
  }

  // Bump the schema so the download side starts verifying hashes for this
  // release/patch once the developer pastes this manifest back.
  if manifest.schema < 2 {
    manifest.schema = 2;
  }

  // 4. The full, updated manifest.json — the developer pastes this over the
  // existing file (repo commit for a release, re-upload for a patch asset).
  let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
  upload_log(&app, format!("Updated manifest.json for '{}' (tag '{}') — paste this over the existing file:", &name, &tag));
  upload_log(&app, json.clone());
  log::info!("get_release_assets_sha '{}': {}", &name, &json);

  Ok(manifest)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::handlers::dto::{EngineInstallRequest, EnginePin};

  fn installed(edition: Option<&str>, pin: Option<&str>) -> Version {
    let mut v: Version = serde_json::from_str(r#"{"engine_path":null,"fsgame_path":null,"userltx_path":null,"manifest":null}"#).unwrap();
    v.engine_edition = edition.map(str::to_string);
    v.engine_pin = pin.map(str::to_string);
    v
  }

  fn manifest(pin: &str) -> ReleaseManifest {
    ReleaseManifest {
      engine: Some(EnginePin { version: pin.to_string() }),
      ..Default::default()
    }
  }

  #[test]
  fn fresh_install_records_the_engine_request() {
    let request = EngineInstallRequest {
      version: "1.2".to_string(),
      edition: "debug".to_string(),
      symbols: true,
    };
    let old = installed(Some("release"), Some("1.0"));
    assert_eq!(
      installed_engine_fields(Some(&request), Some(&manifest("1.1")), Some(&old)),
      (Some("debug".to_string()), Some("1.2".to_string()))
    );
  }

  #[test]
  fn repair_keeps_the_engine_fields_of_the_version() {
    let old = installed(Some("mixed"), Some("1.0"));
    assert_eq!(
      installed_engine_fields(None, Some(&manifest("1.1")), Some(&old)),
      (Some("mixed".to_string()), Some("1.0".to_string()))
    );
    // No pin recorded yet: the manifest pin is the target.
    let old = installed(None, None);
    assert_eq!(installed_engine_fields(None, Some(&manifest("1.1")), Some(&old)), (None, Some("1.1".to_string())));
    assert_eq!(installed_engine_fields(None, Some(&manifest("")), None), (None, None));
  }
}
