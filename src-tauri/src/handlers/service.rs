use fs_extra::dir::{CopyOptions, TransitProcess, TransitProcessResult, move_dir_with_progress};
use std::{fs, path::{Path, PathBuf}, sync::Arc};
use tauri::Emitter;
use tauri::Manager;
use tokio::sync::Mutex;

use crate::{
  configs::AppConfig::AppConfig,
  handlers::dto::ProgressPayload,
  providers::dto::ProviderStatus,
  service::{main::{ProviderStats, Service}, startup_state::{StartupState, StartupTracker}},
  utils::encoding::*,
};

#[tauri::command]
pub async fn ping_all_providers(
  app: tauri::AppHandle,
  stats_state: tauri::State<'_, ProviderStats>,
) -> Result<Vec<(String, ProviderStatus)>, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;

  // Clone api_client under a short lock — network I/O happens outside the mutex.
  let api_client = {
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };

  let results: Vec<(String, ProviderStatus)> = api_client
    .ping_all()
    .await
    .into_iter()
    .map(|(id, status)| (id.to_string(), status))
    .collect();

  // Rebuild stats from live provider statuses and store in the shared state.
  {
    let mut stats_guard = stats_state.lock().await;
    let fresh: Vec<_> = api_client
      .get_provider_ids()
      .iter()
      .filter_map(|id| {
        api_client
          .get_provider(id)
          .ok()
          .map(|p| (p.id(), p.status()))
      })
      .collect();
    *stats_guard = fresh;
  }

  Ok(results)
}
#[tauri::command]
pub async fn ping_current_provider(
  app: tauri::AppHandle,
  stats_state: tauri::State<'_, ProviderStats>,
) -> Result<(String, ProviderStatus), String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;

  let (api_client, provider_id) = {
    let service_guard = state.lock().await;
    let api = service_guard.api_client.current_provider().map_err(|e| e.to_string())?;
    (service_guard.api_client.clone(), api.id().to_owned())
  };

  let api = api_client.get_provider(&provider_id).map_err(|e| e.to_string())?;
  let status = api.ping().await;

  // Update shared stats from live provider statuses.
  {
    let mut stats_guard = stats_state.lock().await;
    let fresh: Vec<_> = api_client
      .get_provider_ids()
      .iter()
      .filter_map(|id| {
        api_client
          .get_provider(id)
          .ok()
          .map(|p| (p.id(), p.status()))
      })
      .collect();
    *stats_guard = fresh;
  }

  Ok((provider_id, status))
}

#[tauri::command]
pub async fn get_fastest_provider(app: tauri::AppHandle) -> Result<Option<String>, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let service_guard = state.lock().await;
  let fastest = service_guard.api_client.fastest_available();
  Ok(fastest.first().map(|(id, _)| id.to_string()))
}

/// Ping a single provider by id. Updates its live status and shared stats.
#[tauri::command]
pub async fn ping_api_provider(
  app: tauri::AppHandle,
  stats_state: tauri::State<'_, ProviderStats>,
  providerId: String,
) -> Result<(String, ProviderStatus), String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;

  let api_client = {
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };

  let api = api_client.get_provider(&providerId).map_err(|e| e.to_string())?;
  let status = api.ping().await;

  // Update shared stats from live provider statuses.
  {
    let mut stats_guard = stats_state.lock().await;
    let fresh: Vec<_> = api_client
      .get_provider_ids()
      .iter()
      .filter_map(|id| {
        api_client
          .get_provider(id)
          .ok()
          .map(|p| (p.id(), p.status()))
      })
      .collect();
    *stats_guard = fresh;
  }

  Ok((providerId, status))
}

/// The copy of the last served launcher background: read on start before any provider is chosen (`cached`).
fn bg_copy_path(app: &tauri::AppHandle) -> Option<PathBuf> {
  let base = app.path().resolve(crate::consts::BASE_DIR, tauri::path::BaseDirectory::AppConfig).ok()?;
  Some(base.parent().map(|p| p.to_path_buf()).unwrap_or(base).join("launcher-bg.bin"))
}

/// Keeps the copy in step with what was served (written only when it changed, through a temp file).
fn store_bg_copy(app: &tauri::AppHandle, bytes: &[u8]) {
  let Some(path) = bg_copy_path(app) else { return };
  if fs::read(&path).is_ok_and(|old| old == bytes) {
    return;
  }
  let tmp = path.with_extension("bin.tmp");
  if fs::write(&tmp, bytes).is_ok() && fs::rename(&tmp, &path).is_err() {
    let _ = fs::remove_file(&tmp);
  }
}

/// The launcher background as raw bytes (an ArrayBuffer in the view, not a JSON array of numbers).
/// `cached` — only the copy of the last session: no provider, no network, no wait for the service (the first paint on
/// start; the view revalidates once the providers answer). `BG_NOT_CACHED` when there is none yet.
#[tauri::command]
pub async fn get_launcher_bg(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  cached: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
  if cached.unwrap_or(false) {
    let bytes = bg_copy_path(&app).and_then(|p| fs::read(&p).or_else(|_| fs::read(p.with_extension("jpg"))).ok()).filter(|b| !b.is_empty());
    return bytes.map(tauri::ipc::Response::new).ok_or_else(|| "BG_NOT_CACHED".to_string());
  }
  let url = service.lock().await.api_client.current_provider().map_err(|e| e.to_string())?.launcher_bg_url();
  // Background commits are independent of index publication. Revalidate with If-None-Match.
  let client = &crate::utils::http_cache::SHARED_CLIENT;
  let bytes = match crate::utils::http_cache::fetch_force(client, &url).await {
    Ok(body) if valid_background(&body.bytes) => body.bytes,
    _ => {
      let legacy = url.replace("bg.webp", "bg.jpg");
      let body = crate::utils::http_cache::fetch(client, &legacy, std::time::Duration::from_secs(crate::consts::CACHE_TTL_BACKGROUND_SECS))
        .await.map_err(|e| e.to_string())?;
      if !body.bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err("BG_INVALID".into());
      }
      body.bytes
    }
  };
  store_bg_copy(&app, &bytes);
  Ok(tauri::ipc::Response::new(bytes))
}

fn valid_background(data: &[u8]) -> bool {
  (30..=1024 * 1024).contains(&data.len()) && data.starts_with(b"RIFF")
    && u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize == data.len() - 8
    && &data[8..12] == b"WEBP" && matches!(&data[12..16], b"VP8 " | b"VP8L" | b"VP8X")
}

static BG_PUBLISH_LOCK: Mutex<()> = Mutex::const_new(());

#[tauri::command]
pub async fn publish_launcher_bg(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  bytes: Vec<u8>,
) -> Result<Vec<(String, String)>, String> {
  if !valid_background(&bytes) {
    return Err("BG_INVALID".into());
  }
  let _lock = BG_PUBLISH_LOCK.lock().await;
  let client = service.lock().await.api_client.clone();
  let results = publish_background_to_mirrors(&client, &bytes).await;
  if results.iter().all(|(_, status)| status == "ok") {
    store_bg_copy(&app, &bytes);
  }
  Ok(results)
}

async fn publish_background_to_mirrors(client: &crate::providers::ApiClient::ApiClient::ApiClient, bytes: &[u8]) -> Vec<(String, String)> {
  let publish = async |id: &'static str| {
    let status = match client.get_provider(id) {
      Ok(api) if api.get_token().trim().is_empty() => "token",
      Ok(api) => match api.publish_launcher_bg(bytes).await {
        Ok(()) => "ok",
        Err(err) => {
          log::error!("Background publication failed for {}: {}", id, err);
          match err.downcast_ref::<reqwest::Error>().and_then(|e| e.status()) {
            Some(reqwest::StatusCode::UNAUTHORIZED) => "unauthorized",
            Some(reqwest::StatusCode::FORBIDDEN) => "forbidden",
            _ => "failed",
          }
        }
      },
      Err(_) => "failed",
    };
    (id.to_string(), status.to_string())
  };
  let (github, gitlab) = tokio::join!(publish(crate::consts::GITHUB_PID), publish(crate::consts::GITLAB_PID));
  vec![github, gitlab]
}

#[tauri::command]
pub async fn set_token_for_provider(app: tauri::AppHandle, token: String, providerId: String) -> Result<(), String> {
  // Validate BEFORE anything is persisted: `set_token` builds an
  // `Authorization` header and fails on a newline or a non-ASCII character (a
  // typical clipboard paste). Persisting such a token reported success to the
  // user while every request went out unauthenticated — on this launch and on
  // every launch after it.
  if !token.is_empty() && reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token)).is_err() {
    log::error!("set_token_for_provider: token for '{}' is not a valid header value", &providerId);

    return Err(crate::consts::ERR_INVALID_TOKEN.to_string());
  }

  {
    // Scoped: the Service guard must not be held across the AppConfig lock or
    // across `clear_all().await`, otherwise every command that needs Service
    // waits behind an unrelated token update.
    let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
    let service_guard = state.lock().await;
    if let Err(e) = service_guard.api_client.get_provider(&providerId) {
      let msg = format!("Cannot get api provider by id {}, error: {:?}", &providerId, e);
      log::error!("{}", msg);

      return Err(msg);
    }
  }

  // Save config FIRST; only then apply the token to the live provider so that
  // a write error does not leave the runtime and persisted state diverged.
  log::info!("set_token_for_provider: id: {}, empty: {}", &providerId, token.is_empty());
  {
    let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("AppConfig not initialized")?;
    let mut cfg_guard = state.lock().await;

    if token.is_empty() {
      cfg_guard.tokens.remove(&providerId);
    } else {
      let encoded_token = encode_token(&token).map_err(|e| e.to_string())?;
      cfg_guard.tokens.insert(providerId.clone(), encoded_token);
    }
    cfg_guard.save().map_err(|e| e.to_string())?;
    log::info!("Save set_token_for_provider");
  }

  // Invalidate disk cache so private responses are not served under the
  // wrong auth context after token change. No Service guard is held here.
  crate::utils::http_cache::clear_all().await;

  // Config persisted successfully — now apply to the live provider.
  {
    let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
    let service_guard = state.lock().await;
    match service_guard.api_client.get_provider(&providerId) {
      Ok(provider) => {
        if let Err(e) = provider.set_token(token) {
          // Non-fatal: the token is saved on disk; next launch will pick it up.
          log::warn!("set_token_for_provider: live set_token failed (will apply on next launch): {}", e);
        }
      }
      Err(e) => log::warn!("set_token_for_provider: provider '{}' is gone: {}", &providerId, e),
    }
  }

  Ok(())
}

#[tauri::command]
pub async fn get_provider_ids(app: tauri::AppHandle) -> Result<Vec<String>, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let service_guard = state.lock().await;

  Ok(service_guard.api_client.get_provider_ids())
}

fn existing_directory(path: &Path) -> Result<PathBuf, String> {
  let dir = path.ancestors().find(|p| p.is_dir()).ok_or_else(|| format!("No accessible parent for {}", path.display()))?;
  fs::canonicalize(dir).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn download_space(install: String, downloads: String) -> Result<(u64, u64, bool), String> {
  let a = existing_directory(Path::new(&install))?;
  let b = existing_directory(Path::new(&downloads))?;
  #[cfg(unix)]
  let same = {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(&a).map_err(|e| e.to_string())?.dev() == fs::metadata(&b).map_err(|e| e.to_string())?.dev()
  };
  #[cfg(windows)]
  let same = a.components().next() == b.components().next();
  Ok((fs4::available_space(&a).map_err(|e| e.to_string())?, fs4::available_space(&b).map_err(|e| e.to_string())?, same))
}

#[tauri::command]
pub async fn check_available_disk_space(path: String, needed: u64) -> Result<bool, String> {
  let path = Path::new(&path);
  let bytes = fs4::available_space(existing_directory(path)?).map_err(|e| e.to_string())?;

  if bytes > needed {
    return Ok(true);
  }

  Ok(false)
}

#[tauri::command]
pub async fn remove_download_version(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: String) -> Result<(), String> {
  let mut cfg = app_config.lock().await;
  let Some(version) = cfg.progress_download.get(&versionName) else { return Ok(()) };
  crate::service::install::cleanup_downloads(version).map_err(|e| e.to_string())?;
  let old = cfg.progress_download.remove(&versionName).unwrap();
  cfg.save().map_err(|e| {
    cfg.progress_download.insert(versionName, old);
    e.to_string()
  })
}

#[tauri::command]
pub async fn remove_install_dir(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: String) -> Result<(), String> {
  let cfg = app_config.lock().await;
  let Some(version) = cfg.progress_download.get(&versionName) else { return Ok(()) };
  let path = Path::new(&version.installed_path);
  if cfg.installed_versions.values().any(|v| Path::new(&v.installed_path).starts_with(path))
    || cfg.progress_download.values().any(|v| v.name != versionName && Path::new(&v.installed_path).starts_with(path)) {
    return Ok(());
  }
  crate::service::install::cleanup_cancelled(version)
}

#[tauri::command]
pub async fn move_version(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
  dest: String,
) -> Result<(), String> {
  let version = {
    let cfg = app_config.lock().await;
    cfg
      .installed_versions
      .get(&versionName)
      .ok_or_else(|| format!("move_version() version not found: {} !", &versionName))?
      .clone()
  };

  let mut options = CopyOptions::new();
  options.overwrite = true;
  options.content_only = true;

  // Validate the IPC-provided destination BEFORE the OverwriteAll move:
  // blocks drive roots, system directories and moving a version into itself.
  crate::utils::paths::assert_move_destination(Path::new(&version.installed_path), Path::new(&dest))?;

  // Moving gigabytes is sync IO — run it on the blocking pool so other
  // commands keep responding while the move is in progress.
  let version_name_for_progress = version.name.clone();
  let app_for_progress = app.clone();
  let src = version.installed_path.clone();
  let dest_for_move = dest.clone();
  tokio::task::spawn_blocking(move || {
    move_dir_with_progress(&src, &dest_for_move, &options, move |process_info: TransitProcess| {
      // Guard division by zero for empty dirs (Bug E fix pattern).
      let percentage = if process_info.total_bytes > 0 {
        (process_info.copied_bytes as f64 / process_info.total_bytes as f64) * 100.0
      } else {
        0.0
      };

      let payload = ProgressPayload {
        version_name: version_name_for_progress.clone(),
        file_name: process_info.file_name,
        bytes_moved: process_info.copied_bytes,
        total_bytes: process_info.total_bytes,
        percentage,
      };

      let _ = app_for_progress.emit("move-version", payload);
      TransitProcessResult::OverwriteAll
    })
  })
  .await
  .map_err(|e| e.to_string())?
  .map_err(|e| e.to_string())?;

  let payload = ProgressPayload {
    version_name: version.name.clone(),
    file_name: "".to_owned(),
    bytes_moved: 0,
    total_bytes: 0,
    percentage: 100.,
  };

  let _ = app.emit("move-version", payload);

  {
    let mut cfg = app_config.lock().await;
    let v = cfg
      .installed_versions
      .get_mut(&versionName)
      .ok_or_else(|| format!("move_version() version not found: {} !", &versionName))?;

    let old_path = v.installed_path.clone();

    // Rebase engine_path, fsgame_path, and userltx_path on the new location.
    // Comparison is done component-wise and case-insensitively on Windows:
    // a plain `strip_prefix` on the raw strings left the old location in place
    // whenever the stored paths differed only by drive letter case or by
    // separator style (`C:\x` vs `c:/x`) — and it also matched `..\v1` against
    // `..\v10`.
    let rebase = |old: &Option<String>| -> Option<String> {
      old.as_ref()
        .map(|p| rebase_path(&old_path, &dest, p).unwrap_or_else(|| p.clone()))
    };
    v.engine_path = rebase(&v.engine_path);
    v.fsgame_path = rebase(&v.fsgame_path);
    v.userltx_path = rebase(&v.userltx_path);

    v.installed_path = dest.clone();

    // The in-progress entry keeps its own copy of installed_path and it is the
    // one `remove_install_dir` reads; leaving it at the old location would make
    // the cleanup either fail or delete a directory that no longer belongs to
    // this version.
    if let Some(progress) = cfg.progress_download.get_mut(&versionName) {
      let old_progress_path = progress.installed_path.clone();
      progress.installed_path = rebase_path(&old_path, &dest, &old_progress_path)
        .unwrap_or_else(|| dest.clone());
      log::info!(
        "move_version: progress_download['{}'].installed_path {:?} -> {:?}",
        &versionName, old_progress_path, &progress.installed_path
      );
    }

    cfg.save().map_err(|e| e.to_string())?;
  };

  Ok(())
}

/// Split a path into its non-empty components, ignoring the separator style
/// (`/` and `\` are equivalent) and `.` segments.
fn path_components(path: &str) -> Vec<&str> {
  path.split(['/', '\\']).filter(|c| !c.is_empty() && *c != ".").collect()
}

/// Compare two path components. Windows file names are case-insensitive, so a
/// path stored as `C:\Games` must match `c:\games`; on Unix the comparison
/// stays case-sensitive.
fn components_match(a: &str, b: &str) -> bool {
  if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

/// Re-root `path` from `old_root` onto `new_root`.
///
/// Returns `None` when `path` is not inside `old_root`, so the caller can keep
/// the original value. The match is component-wise, which - unlike the previous
/// `str::strip_prefix` - is immune to separator style, drive-letter case and to
/// `<...>/v1` being treated as a prefix of `<...>/v10`.
fn rebase_path(old_root: &str, new_root: &str, path: &str) -> Option<String> {
  let root = path_components(old_root);
  let target = path_components(path);

  if root.is_empty() || target.len() < root.len() {
    return None;
  }
  if !root.iter().zip(target.iter()).all(|(a, b)| components_match(a, b)) {
    return None;
  }

  let mut rebased = PathBuf::from(new_root);
  for component in &target[root.len()..] {
    rebased.push(component);
  }

  Some(rebased.to_string_lossy().into_owned())
}

/// Collect release index JSON from live API data for preview.
/// Returns the JSON string to be displayed in a text area.
#[tauri::command]
pub async fn preview_index(app: tauri::AppHandle) -> Result<String, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let api_client = {
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };
  let api = api_client.current_provider().map_err(|e| e.to_string())?;

  crate::service::index_publisher::collect_index(api_client.get_provider(crate::consts::GITHUB_PID).map_err(|e| e.to_string())?, api)
    .await
    .map_err(|e| {
      log::error!("preview_index failed: {:?}", e);
      e.to_string()
    })
}

/// Commit a previously previewed index JSON to the provider's index repo.
#[tauri::command]
pub async fn commit_index(app: tauri::AppHandle, json: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let api_client = {
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };
  let api = api_client.current_provider().map_err(|e| e.to_string())?;

  crate::service::index_publisher::commit_index_json(api, &json)
    .await
    .map_err(|e| {
      log::error!("commit_index failed: {:?}", e);
      e.to_string()
    })?;

  // Invalidate AFTER the commit so a concurrent list request cannot refill
  // the cache from the pre-commit index.
  {
    let mut service_guard = state.lock().await;
    service_guard.invalidate_releases();
  }

  Ok(())
}

/// Re-publish the static release index, skipping the "fewer releases than
/// before" safety check.  Required after a release was deliberately deleted:
/// the normal (non-forced) publish refuses to shrink the index, so without
/// this every automatic publish after an upload would keep failing.
#[tauri::command]
pub async fn republish_index_force(app: tauri::AppHandle) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let api_client = {
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };
  let api = api_client.current_provider().map_err(|e| e.to_string())?;

  crate::service::index_publisher::publish_index(api_client.get_provider(crate::consts::GITHUB_PID).map_err(|e| e.to_string())?, api, true)
    .await
    .map_err(|e| {
      log::error!("republish_index_force failed: {:?}", e);
      e.to_string()
    })?;

  {
    let mut service_guard = state.lock().await;
    service_guard.invalidate_releases();
  }

  Ok(())
}

/// Names of releases that exist on the provider but are missing from the
/// published static index — i.e. created/uploaded but not yet visible to
/// players (repo still private, or the index was never re-published).
/// Dev-only: without a token the API listing is unavailable and the result is
/// an empty list.
#[tauri::command]
pub async fn get_unpublished_releases(app: tauri::AppHandle) -> Result<Vec<String>, String> {
  let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
  let api_client = {
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };
  let api = api_client.current_provider().map_err(|e| e.to_string())?;

  if api.get_token().is_empty() {
    return Ok(vec![]);
  }

  // Same normalization as the API/index merge in refresh_releases: a repo
  // without a description yields "Global-War-Dev" where the index stores
  // "Global War Dev".
  let normalize = |s: &str| s.replace('-', " ").to_lowercase();

  let indexed: std::collections::HashSet<String> = match crate::service::index::load_dev_index(api).await {
    Ok(index) => index.releases.iter().map(|r| normalize(&r.name)).collect(),
    Err(e) => {
      // No index at all — reporting every release as unpublished would be
      // noise, so report nothing and let the log explain why.
      log::warn!("get_unpublished_releases: index unavailable: {}", e);
      return Ok(vec![]);
    }
  };

  let api_releases = api.get_releases(true).await.map_err(|e| e.to_string())?;
  let missing: Vec<String> = api_releases
    .into_iter()
    // The static-index repo lives in the same org but is not a game release;
    // without this it would always be reported as "not published".
    .filter(|r| !r.name.eq_ignore_ascii_case(crate::consts::INDEX_REPO_NAME) && !r.path.eq_ignore_ascii_case(crate::consts::INDEX_REPO_NAME))
    .filter(|r| !indexed.contains(&normalize(&r.name)))
    .map(|r| r.name)
    .collect();

  if !missing.is_empty() {
    log::info!("get_unpublished_releases: {:?}", &missing);
  }

  Ok(missing)
}

/// Return the current startup state (providers, releases, user_data, profiles phases).
#[tauri::command]
pub async fn get_startup_state(tracker: tauri::State<'_, Arc<StartupTracker>>) -> Result<StartupState, String> {
  Ok(tracker.snapshot().await)
}

// ---------------------------------------------------------------------------
// Token check (Dev hub → Tokens)
// ---------------------------------------------------------------------------

/// No token is saved for the provider.
pub const TOKEN_ERR_NOT_SET: &str = "TOKEN_NOT_SET";
/// The provider rejected the token (401).
pub const TOKEN_ERR_INVALID: &str = "TOKEN_INVALID";
/// The token is valid but has no access / rate limited (403).
pub const TOKEN_ERR_FORBIDDEN: &str = "TOKEN_FORBIDDEN";
/// The request did not reach the provider.
pub const TOKEN_ERR_NETWORK: &str = "TOKEN_NETWORK";
/// Unknown provider id.
pub const TOKEN_ERR_UNKNOWN_PROVIDER: &str = "TOKEN_UNKNOWN_PROVIDER";

/// Result of `check_provider_token`. `error` is an error code (see TOKEN_ERR_*
/// or `TOKEN_HTTP_<status>`), never the token itself.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TokenCheckResult {
  pub ok: bool,
  #[serde(default)]
  pub login: Option<String>,
  #[serde(default)]
  pub scopes: Vec<String>,
  #[serde(default)]
  pub error: Option<String>,
}

impl TokenCheckResult {
  fn fail(code: &str) -> Self {
    Self {
      ok: false,
      error: Some(code.to_string()),
      ..Self::default()
    }
  }
}

/// Split a GitHub `X-OAuth-Scopes` header ("repo, read:org") into scopes.
fn parse_scopes_header(value: Option<&str>) -> Vec<String> {
  value
    .unwrap_or_default()
    .split(',')
    .map(|s| s.trim())
    .filter(|s| !s.is_empty())
    .map(|s| s.to_string())
    .collect()
}

fn token_error_code(status: u16) -> String {
  match status {
    401 => TOKEN_ERR_INVALID.to_string(),
    403 => TOKEN_ERR_FORBIDDEN.to_string(),
    s => format!("TOKEN_HTTP_{}", s),
  }
}

/// Check the saved token of a provider against its API (`GET /user`).
/// Never logs the token.
#[tauri::command]
pub async fn check_provider_token(app: tauri::AppHandle, provider_id: String) -> Result<TokenCheckResult, String> {
  use crate::consts::{GITHUB_API_HOST, GITHUB_PID, GITLAB_API_HOST, GITLAB_PID};

  if provider_id != GITHUB_PID && provider_id != GITLAB_PID {
    return Ok(TokenCheckResult::fail(TOKEN_ERR_UNKNOWN_PROVIDER));
  }

  // The live provider holds the same token as AppConfig.tokens (decoded).
  let token = {
    let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
    let guard = state.lock().await;
    match guard.api_client.get_provider(&provider_id) {
      Ok(p) => p.get_token(),
      Err(_) => return Ok(TokenCheckResult::fail(TOKEN_ERR_UNKNOWN_PROVIDER)),
    }
  };
  if token.trim().is_empty() {
    return Ok(TokenCheckResult::fail(TOKEN_ERR_NOT_SET));
  }
  let Ok(auth) = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token.trim())) else {
    return Ok(TokenCheckResult::fail(crate::consts::ERR_INVALID_TOKEN));
  };

  let client = &crate::utils::http_cache::SHARED_CLIENT;
  let is_github = provider_id == GITHUB_PID;
  let url = if is_github {
    format!("{}/user", GITHUB_API_HOST)
  } else {
    format!("{}/user", GITLAB_API_HOST)
  };

  let mut req = client.get(&url).header(reqwest::header::AUTHORIZATION, auth.clone());
  if is_github {
    req = req.header(reqwest::header::ACCEPT, "application/vnd.github+json");
  }
  let resp = match req.send().await {
    Ok(r) => r,
    Err(e) => {
      log::warn!("check_provider_token: request to '{}' failed: {}", &provider_id, e.without_url());
      return Ok(TokenCheckResult::fail(TOKEN_ERR_NETWORK));
    }
  };
  let status = resp.status();
  if !status.is_success() {
    log::info!("check_provider_token: '{}' answered {}", &provider_id, status.as_u16());
    return Ok(TokenCheckResult::fail(&token_error_code(status.as_u16())));
  }

  let mut scopes = if is_github {
    // Classic tokens list scopes here; fine-grained tokens have no header.
    parse_scopes_header(resp.headers().get("x-oauth-scopes").and_then(|v| v.to_str().ok()))
  } else {
    Vec::new()
  };

  let body: serde_json::Value = match resp.json().await {
    Ok(v) => v,
    Err(e) => {
      log::warn!("check_provider_token: bad /user body from '{}': {}", &provider_id, e.without_url());
      return Ok(TokenCheckResult::fail(TOKEN_ERR_NETWORK));
    }
  };
  let login_key = if is_github { "login" } else { "username" };
  let login = body.get(login_key).and_then(|v| v.as_str()).map(|s| s.to_string());

  if !is_github {
    // Optional: scopes of a personal access token. OAuth tokens answer 4xx
    // here, which is not an error for the check itself.
    let self_url = format!("{}/personal_access_tokens/self", GITLAB_API_HOST);
    if let Ok(r) = client.get(&self_url).header(reqwest::header::AUTHORIZATION, auth).send().await
      && r.status().is_success()
      && let Ok(v) = r.json::<serde_json::Value>().await
      && let Some(arr) = v.get("scopes").and_then(|s| s.as_array())
    {
      scopes = arr.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect();
    }
  }

  Ok(TokenCheckResult {
    ok: true,
    login,
    scopes,
    error: None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn norm(p: &str) -> String {
    PathBuf::from(p).to_string_lossy().into_owned()
  }

  #[test]
  fn rebase_path_handles_mixed_separators_and_drive_case() {
    // The regression: config.json holds `C:\Games\GW\v1\...` while the stored
    // installed_path came back from a folder dialog as `c:/games/gw/v1`.
    let out = rebase_path("c:/games/gw/v1", r"D:\Games\GW\v1", r"C:\Games\GW\v1\bin\xrEngine.exe");
    if cfg!(windows) {
      assert_eq!(out, Some(norm(r"D:\Games\GW\v1\bin\xrEngine.exe")));
    } else {
      // Case-sensitive platforms keep the old (correct) behaviour: no match.
      assert_eq!(out, None);
    }
  }

  #[test]
  fn rebase_path_handles_mixed_separators_with_same_case() {
    let out = rebase_path("C:/Games/GW/v1", r"D:\Games\GW\v1", r"C:\Games\GW\v1\bin\xrEngine.exe");
    assert_eq!(out, Some(norm(r"D:\Games\GW\v1\bin\xrEngine.exe")));
  }

  #[test]
  fn rebase_path_rejects_sibling_with_shared_string_prefix() {
    // `strip_prefix` used to rebase v10 as if it were inside v1.
    assert_eq!(rebase_path(r"C:\Games\v1", r"D:\Games\v1", r"C:\Games\v10\bin"), None);
  }

  #[test]
  fn rebase_path_returns_none_for_unrelated_path() {
    assert_eq!(rebase_path(r"C:\Games\v1", r"D:\Games\v1", r"E:\Other\file.ltx"), None);
  }

  #[test]
  fn rebase_path_maps_the_root_itself() {
    assert_eq!(rebase_path(r"C:\Games\v1", r"D:\Games\v1", "C:/Games/v1"), Some(norm(r"D:\Games\v1")));
  }

  #[test]
  fn rebase_path_ignores_trailing_separators_and_dot_segments() {
    let out = rebase_path(r"C:\Games\v1\", r"D:\Games\v1", r"C:\Games\.\v1\gamedata\configs");
    assert_eq!(out, Some(norm(r"D:\Games\v1\gamedata\configs")));
  }

  #[test]
  fn rebase_path_with_empty_root_keeps_caller_value() {
    assert_eq!(rebase_path("", r"D:\Games\v1", r"C:\Games\v1\bin"), None);
  }

  #[test]
  fn parse_scopes_header_splits_and_trims() {
    assert_eq!(parse_scopes_header(Some("repo, read:org ,  workflow")), vec!["repo", "read:org", "workflow"]);
    assert!(parse_scopes_header(Some("")).is_empty());
    assert!(parse_scopes_header(None).is_empty());
  }

  #[test]
  fn token_error_code_by_status() {
    assert_eq!(token_error_code(401), TOKEN_ERR_INVALID);
    assert_eq!(token_error_code(403), TOKEN_ERR_FORBIDDEN);
    assert_eq!(token_error_code(500), "TOKEN_HTTP_500");
  }
}

#[test]
fn checking_free_space_does_not_create_directories() {
  let volume = std::env::temp_dir();
  let dir = volume.join(uuid::Uuid::new_v4().to_string());
  let (a, b, same) = download_space(dir.join("install").display().to_string(), dir.join("downloads").display().to_string()).unwrap();
  assert!(same && a > 0 && b > 0);
  assert!(!dir.exists());
}

#[cfg(test)]
mod background_tests {
  use super::*;
  use crate::providers::{ApiClient::ApiClient::ApiClient, ApiProvider::ApiProvider, Github::Github::Github, Gitlab::Gitlab::Gitlab};
  use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

  async fn mirror(replies: Vec<(&'static str, &'static str)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
      let mut requests = Vec::new();
      for (status, body) in replies {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
          bytes.push(socket.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(bytes).unwrap();
        let length = headers.lines().filter_map(|line| line.split_once(':'))
          .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
          .map_or(0, |(_, v)| v.trim().parse::<usize>().unwrap());
        let mut data = vec![0; length];
        socket.read_exact(&mut data).await.unwrap();
        requests.push(format!("{}\n{}", headers.lines().next().unwrap(), String::from_utf8(data).unwrap()));
        let reply = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        socket.write_all(reply.as_bytes()).await.unwrap();
      }
      requests
    });
    (host, task)
  }

  #[tokio::test]
  async fn background_retry_updates_personal_repo_and_skips_identical_gitlab_copy() {
    let (gh, gh_requests) = mirror(vec![
      ("401 Unauthorized", ""), ("200 OK", "old"), ("200 OK", r#"{"sha":"abc"}"#), ("200 OK", "{}"),
    ]).await;
    let (gl, gl_requests) = mirror(vec![("404 Not Found", ""), ("201 Created", "{}"), ("200 OK", "new")]).await;
    let mut client = ApiClient::new(Arc::new(|_| {}));
    let github = Github::new(&gh, false, Arc::new(|_| {})).unwrap();
    let gitlab = Gitlab::new(&gl, true, Arc::new(|_| {})).unwrap();
    github.set_token("test".into()).unwrap();
    gitlab.set_token("test".into()).unwrap();
    for transport in [&github.client, &gitlab.client] {
      *crate::utils::locks::lock(transport) = reqwest::Client::builder().no_proxy().build().unwrap();
    }
    client.register_provider(github);
    client.register_provider(gitlab);
    let first = publish_background_to_mirrors(&client, b"new").await;
    assert_eq!(first[0].1, "unauthorized");
    assert_eq!(first[1].1, "ok");
    let retry = publish_background_to_mirrors(&client, b"new").await;
    assert!(retry.iter().all(|(_, status)| status == "ok"));
    let gh = gh_requests.await.unwrap();
    let gl = gl_requests.await.unwrap();
    assert!(gh[3].starts_with("PUT /repos/ChugunovRoman/launcher-gw/contents/src/static/bg.webp "));
    assert!(gh[3].contains(r#""sha":"abc""#));
    assert!(gl[1].starts_with("POST /projects/75545910/repository/files/data%2Fbg%2Fbg.webp "));
    for request in [&gh[3], &gl[1]] {
      assert!(request.contains(r#""content":"bmV3""#));
      assert!(request.contains(r#""branch":"master""#));
    }
  }
}
