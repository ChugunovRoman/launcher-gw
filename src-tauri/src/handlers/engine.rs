//! Engine editions, engine updates and debug symbols of installed versions
//! (plans/launcher/engine-distribution-fixes-plan.md §1, §2).
//!
//! What is installed lives on disk (`<engine_dir>/.gw_engine.json`,
//! `utils::engine::EngineDirState`); the config keeps only the player's
//! choice (`engine_edition`) and the target build (`engine_pin`).
//! Windows + release is the flat `bin/` shipped with the game — only its
//! symbols are ever downloaded; every other edition lives in its own dir and
//! is replaced atomically (`service::unpack::install_engine_dir_atomic`).
//!
//! API for the install pipeline (A2) and patches (A3):
//! - `ensure_engine_version` — bring an engine dir to a version (download +
//!   atomic install + `.gw_engine.json`);
//! - `apply_engine_pin` — record a new pin, then `ensure_engine_version`
//!   for the chosen edition under the `engine:<name>` lock;
//! - `version_busy_reason` / `lock_engine_operation` / `EngineLock` —
//!   mutual exclusion with the game, downloads, patches, verify;
//! - `engine_error_string` — anyhow error → command error (keeps §2 codes).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::Serialize;
use tauri::{Emitter, Manager};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, broadcast};

use crate::configs::AppConfig::{AppConfig, Version};
use crate::consts::{ERR_DOWNLOAD_ALREADY_RUNNING, ERR_USER_CANCELLED};
use crate::handlers::start_download_version::CancelMap;
use crate::handlers::upload_v2::UploadCancelMap;
use crate::providers::ApiClient::ApiClient::ApiClient;
use crate::service::get_release::ServiceGetRelease;
use crate::service::index::{EngineAsset, EngineIndex};
use crate::service::main::Service;
use crate::utils::engine::{
  ENGINE_EDITIONS, EngineDirState, EngineTarget, delete_listed_files, dir_size, edition_or_default, engine_dir_for, normalize_edition,
  read_engine_state, select_engine_assets, write_engine_state,
};
use crate::utils::errors::log_full_error;
use crate::utils::resources::game_exe;

/// Byte progress of engine downloads / extraction (contract §2).
pub(crate) const EVT_ENGINE_PROGRESS: &str = "engine-download-progress";

/// Scratch folder (under the install root) for downloaded engine zips.
const ENGINE_SCRATCH_DIR: &str = ".engine";

// Error codes of the engine commands (contract §2; the frontend translates them).
pub(crate) const ERR_ENGINE_OPERATION_ALREADY_RUNNING: &str = "ENGINE_OPERATION_ALREADY_RUNNING";
pub(crate) const ERR_GAME_IS_RUNNING: &str = "GAME_IS_RUNNING";
pub(crate) const ERR_PATCH_INSTALL_IS_RUNNING: &str = "PATCH_INSTALL_IS_RUNNING";
pub(crate) const ERR_VERIFY_IS_RUNNING: &str = "VERIFY_IS_RUNNING";
pub(crate) const ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM: &str = "ENGINE_NOT_AVAILABLE_FOR_PLATFORM";
pub(crate) const ERR_ENGINE_NOT_SUPPORTED: &str = "ENGINE_NOT_SUPPORTED";

const ENGINE_ERROR_CODES: &[&str] = &[
  ERR_ENGINE_OPERATION_ALREADY_RUNNING,
  ERR_GAME_IS_RUNNING,
  ERR_DOWNLOAD_ALREADY_RUNNING,
  ERR_PATCH_INSTALL_IS_RUNNING,
  ERR_VERIFY_IS_RUNNING,
  ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM,
  ERR_ENGINE_NOT_SUPPORTED,
  ERR_USER_CANCELLED,
];

/// Command error of an engine operation: the §2 code when one is anywhere in
/// the chain (codes are raised as root errors and may get context on top),
/// else the full chain (`{:#}`).
pub(crate) fn engine_error_string(e: &anyhow::Error) -> String {
  for cause in e.chain() {
    let text = cause.to_string();
    if let Some(code) = ENGINE_ERROR_CODES.iter().find(|c| text == **c) {
      return code.to_string();
    }
  }
  format!("{:#}", e)
}

/// `engine-download-progress` payload (contract §2).
#[derive(Debug, Clone, Serialize)]
pub struct EngineDownloadProgress {
  pub version_name: String,
  /// Artifact being processed (`engine-*.zip` / `symbols-*.zip`).
  pub file: String,
  /// 0-based index of `file` among the artifacts of this run.
  pub file_index: u32,
  pub file_count: u32,
  /// Download: bytes received; extract: entries extracted.
  pub bytes: u64,
  /// Download: artifact size; extract: entries in the archive.
  pub total_bytes: u64,
  /// `download` | `extract`
  pub stage: &'static str,
}

fn emit_progress(app: &tauri::AppHandle, version_name: &str, file: &str, file_index: usize, file_count: usize, bytes: u64, total_bytes: u64, stage: &'static str) {
  let _ = app.emit(
    EVT_ENGINE_PROGRESS,
    EngineDownloadProgress {
      version_name: version_name.to_string(),
      file: file.to_string(),
      file_index: file_index as u32,
      file_count: file_count as u32,
      bytes,
      total_bytes,
      stage,
    },
  );
}

// ---------------------------------------------------------------------------
// Mutual exclusion (fixes plan §1.6)
// ---------------------------------------------------------------------------

/// Kind of a running engine operation (`EngineState::busy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EngineOp {
  Edition,
  SymbolsDownload,
  SymbolsDelete,
  /// Engine update to a new pin (patch install, repair, "update" button).
  Update,
  DeleteEdition,
}

impl EngineOp {
  pub(crate) fn as_str(self) -> &'static str {
    match self {
      EngineOp::Edition => "edition",
      EngineOp::SymbolsDownload => "symbols-download",
      EngineOp::SymbolsDelete => "symbols-delete",
      EngineOp::Update => "update",
      EngineOp::DeleteEdition => "delete-edition",
    }
  }
}

/// Key of the engine lock in `UploadCancelMap`.
pub(crate) fn engine_lock_key(version_name: &str) -> String {
  format!("engine:{}", version_name)
}

/// Running engine operations by lock key (for `EngineState::busy`).
fn engine_ops() -> &'static StdMutex<HashMap<String, EngineOp>> {
  static OPS: OnceLock<StdMutex<HashMap<String, EngineOp>>> = OnceLock::new();
  OPS.get_or_init(|| StdMutex::new(HashMap::new()))
}

/// Something that can hold a version busy (see `version_busy_reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BusyKind {
  /// A different game session is running (`GameTracker`).
  OtherGames,
  /// Version download/repair: `CancelMap[<name>]`.
  Download,
  /// `UploadCancelMap["patch-install:<name>"]`.
  PatchInstall,
  /// `CancelMap["verify:<name>"]`.
  Verify,
  /// `UploadCancelMap["engine:<name>"]`.
  Engine,
}

/// Why `version_name` cannot start an engine operation right now (§2 error
/// code), or None. `skip` lists the caller's own kind (e.g. a patch install
/// passes `PatchInstall`). The version is also looked up under its config
/// aliases (name / path), since commands receive either.
pub(crate) async fn version_busy_reason(app: &tauri::AppHandle, version_name: &str, skip: &[BusyKind]) -> Option<&'static str> {
  let checks = |kind: BusyKind| !skip.contains(&kind);

  let mut aliases = vec![version_name.to_string()];
  if let Some(cfg) = app.try_state::<Arc<Mutex<AppConfig>>>() {
    if let Some(v) = cfg.lock().await.installed_version(version_name) {
      for alias in [&v.name, &v.path] {
        if !alias.is_empty() && !aliases.contains(alias) {
          aliases.push(alias.clone());
        }
      }
    }
  }

  if let Some(tracker) = app.try_state::<Arc<crate::service::game_tracker::GameTracker>>() {
    let status = tracker.status().await;
    // try_claim reserves the slot with a blank name until the process starts.
    if status.running && (checks(BusyKind::OtherGames)
      || status.version_name.as_ref().is_none_or(|name| name.is_empty() || aliases.contains(name))) {
      return Some(ERR_GAME_IS_RUNNING);
    }
  }

  if let Some(map) = app.try_state::<CancelMap>() {
    let map = crate::utils::locks::lock(&map);
    for alias in &aliases {
      if checks(BusyKind::Download) && map.contains_key(alias) {
        return Some(ERR_DOWNLOAD_ALREADY_RUNNING);
      }
      if checks(BusyKind::Verify) && map.contains_key(&format!("verify:{}", alias)) {
        return Some(ERR_VERIFY_IS_RUNNING);
      }
    }
  }
  if let Some(map) = app.try_state::<UploadCancelMap>() {
    let map = crate::utils::locks::lock(&map);
    for alias in &aliases {
      if checks(BusyKind::PatchInstall) && map.contains_key(&format!("patch-install:{}", alias)) {
        return Some(ERR_PATCH_INSTALL_IS_RUNNING);
      }
      if checks(BusyKind::Engine) && map.contains_key(&engine_lock_key(alias)) {
        return Some(ERR_ENGINE_OPERATION_ALREADY_RUNNING);
      }
    }
  }
  None
}

/// Held `engine:<name>` lock: registered in `UploadCancelMap` (so
/// `cancel_engine_operation` reaches its `cancel_tx`) and in the busy table.
/// Released on drop.
pub(crate) struct EngineLock {
  map: UploadCancelMap,
  key: String,
  tx: broadcast::Sender<()>,
}

impl EngineLock {
  /// Take the engine lock of `version_name` for `op`. `tx` = the caller's
  /// cancel channel (a patch install passes its own, so one cancel stops
  /// both); None creates a new one. Fails with
  /// `ENGINE_OPERATION_ALREADY_RUNNING` when held.
  pub(crate) fn acquire(map: &UploadCancelMap, version_name: &str, op: EngineOp, tx: Option<broadcast::Sender<()>>) -> Result<Self, &'static str> {
    let key = engine_lock_key(version_name);
    let tx = tx.unwrap_or_else(|| broadcast::channel::<()>(1).0);
    {
      let mut guard = crate::utils::locks::lock(map);
      if guard.contains_key(&key) {
        return Err(ERR_ENGINE_OPERATION_ALREADY_RUNNING);
      }
      guard.insert(key.clone(), tx.clone());
    }
    crate::utils::locks::lock(engine_ops()).insert(key.clone(), op);
    Ok(Self { map: map.clone(), key, tx })
  }

  pub(crate) fn cancel_tx(&self) -> &broadcast::Sender<()> {
    &self.tx
  }
}

impl Drop for EngineLock {
  fn drop(&mut self) {
    let mut map = crate::utils::locks::lock(&self.map);
    // Remove only our own entry.
    if map.get(&self.key).is_some_and(|tx| tx.same_channel(&self.tx)) {
      map.remove(&self.key);
    }
    drop(map);
    crate::utils::locks::lock(engine_ops()).remove(&self.key);
  }
}

/// Guard of an engine command (the `with_engine_lock` of the plan): refuse
/// when anything holds the version (`version_busy_reason`), then take the
/// `engine:<name>` lock. Errors are §2 codes.
pub(crate) async fn lock_engine_operation(app: &tauri::AppHandle, version_name: &str, op: EngineOp) -> Result<EngineLock, String> {
  if let Some(reason) = version_busy_reason(app, version_name, &[]).await {
    return Err(reason.to_string());
  }
  let map = app
    .try_state::<UploadCancelMap>()
    .ok_or_else(|| "Cancel map not initialized".to_string())?;
  let lock = EngineLock::acquire(&map, version_name, op, None).map_err(str::to_string)?;
  if let Some(reason) = version_busy_reason(app, version_name, &[BusyKind::Engine]).await {
    return Err(reason.to_string());
  }
  Ok(lock)
}

fn is_cancelled(rx: &mut broadcast::Receiver<()>) -> bool {
  matches!(
    rx.try_recv(),
    Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_))
  )
}

// ---------------------------------------------------------------------------
// Config helpers
// ---------------------------------------------------------------------------

/// Snapshot of the installed version known as `version_name`.
async fn installed_snapshot(app_config: &Arc<Mutex<AppConfig>>, version_name: &str) -> Result<Version> {
  app_config
    .lock()
    .await
    .installed_version(version_name)
    .cloned()
    .ok_or_else(|| anyhow::anyhow!("Version '{}' not found in installed_versions", version_name))
}

/// Apply `update` to the installed version known as `version_name` and save.
async fn update_installed(app_config: &Arc<Mutex<AppConfig>>, version_name: &str, update: impl FnOnce(&mut Version)) -> Result<()> {
  let mut cfg = app_config.lock().await;
  let v = cfg
    .installed_version_mut(version_name)
    .ok_or_else(|| anyhow::anyhow!("Version '{}' not found in installed_versions", version_name))?;
  update(v);
  cfg.save().context("save config")
}

/// Target engine build of a version: its `engine_pin`, else the pin of the
/// installed main manifest. None = the release has no engine pin (legacy).
pub(crate) fn engine_target_version(v: &Version) -> Option<String> {
  v.engine_pin
    .clone()
    .or_else(|| v.manifest.as_ref().and_then(|m| m.engine.as_ref()).map(|p| p.version.clone()))
    .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Artifact resolution and download
// ---------------------------------------------------------------------------

/// Engine artifacts of build `engine_version` for the release `version_name`
/// (fixes plan §1.1): the index (`release.engine`, then `patches[].engine`),
/// else straight from the release's `engine_1` repo through the current
/// provider's API. Fails when the build is published nowhere.
pub(crate) async fn resolve_engine_artifacts(service: &Arc<Mutex<Service>>, version_name: &str, engine_version: &str) -> Result<(ApiClient, EngineIndex)> {
  let metadata = service.lock().await.for_install();
  let release = metadata.get_main_release(version_name).await;
  let api_client = metadata.api_client;
  let release_name = match &release {
    Ok(r) => {
      if let Some(engine) = r.engine.as_ref().filter(|e| e.version == engine_version) {
        return Ok((api_client, engine.clone()));
      }
      r.name.clone()
    }
    Err(e) => {
      log::warn!("engine '{}': cannot get main release: {:#}", version_name, e);
      version_name.to_string()
    }
  };

  let api = api_client.current_provider()?;
  if let Ok(index) = crate::service::index::load_index(api.id()).await {
    let entry = index
      .releases
      .iter()
      .find(|r| r.path == version_name || r.name == version_name || r.name == release_name);
    if let Some(engine) = entry.and_then(|e| e.patches.iter().rev().filter_map(|p| p.engine.as_ref()).find(|e| e.version == engine_version)) {
      return Ok((api_client.clone(), engine.clone()));
    }
  }

  // API fallback: the engine_1 key is the release group id on GitLab and the
  // release name on GitHub (same as the index publisher).
  log::info!("engine '{}': build {} is not in the index, asking the provider", version_name, engine_version);
  let releases = api.get_releases(true).await.context("get_releases")?;
  let release = releases
    .iter()
    .find(|r| r.name == release_name || r.name == version_name || r.path == version_name)
    .ok_or_else(|| anyhow::anyhow!("Release '{}' not found at the provider", version_name))?;
  let engine_key = if api.is_suppot_subgroups() { release.id.to_string() } else { release.name.clone() };
  let engine = crate::service::index_publisher::resolve_engine_index(api, &engine_key, engine_version)
    .await?
    .ok_or_else(|| anyhow::anyhow!("Engine {} is not published for '{}'", engine_version, version_name))?;
  Ok((api_client.clone(), engine))
}

/// Download one engine artifact into `dest` with retries, byte progress
/// (`engine-download-progress`, stage `download`) and size + sha256
/// verification. Cancellation via `cancel_tx` → `USER_CANCELLED`.
async fn download_engine_asset(
  app: &tauri::AppHandle,
  api_client: &ApiClient,
  version_name: &str,
  asset: &EngineAsset,
  dest: &Path,
  file_index: usize,
  file_count: usize,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<()> {
  const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);
  let api = api_client.current_provider()?;
  let mut rx = cancel_tx.subscribe();

  let mut total = asset.size;
  if total == 0 {
    // Some providers omit the size in the index; ask the server.
    total = tokio::select! {
      _ = rx.recv() => bail!(ERR_USER_CANCELLED),
      result = api.get_file_content_size(&asset.url) => result.unwrap_or(0),
    };
  }

  let mut attempt: u32 = 0;
  loop {
    attempt += 1;
    if is_cancelled(&mut rx) {
      bail!(ERR_USER_CANCELLED);
    }
    let result: Result<()> = async {
      let (mut stream, _) = tokio::select! {
        _ = rx.recv() => bail!(ERR_USER_CANCELLED),
        result = crate::providers::Gitlab::rate_limit::during_install(api.get_blob_by_url_stream(&asset.url, &None)) => result?,
      };
      let mut file = tokio::fs::File::create(dest).await.with_context(|| format!("create {:?}", dest))?;
      let mut received: u64 = 0;
      let mut last_emit = Instant::now();
      emit_progress(app, version_name, &asset.name, file_index, file_count, 0, total, "download");
      while let Some(chunk) = stream.next().await {
        if is_cancelled(&mut rx) {
          bail!(ERR_USER_CANCELLED);
        }
        let chunk = chunk.context("read chunk")?;
        if total > 0 && chunk.len() as u64 > total.saturating_sub(received) {
          bail!("Engine asset exceeds declared size");
        }
        file.write_all(&chunk).await.context("write chunk")?;
        received += chunk.len() as u64;
        if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
          emit_progress(app, version_name, &asset.name, file_index, file_count, received, total, "download");
          last_emit = Instant::now();
        }
      }
      file.flush().await?;
      emit_progress(app, version_name, &asset.name, file_index, file_count, received, total.max(received), "download");
      Ok(())
    }
    .await;

    let failure = match result {
      Err(e) if engine_error_string(&e) == ERR_USER_CANCELLED || e.is::<crate::providers::Gitlab::rate_limit::RateLimitExceeded>() => {
        let _ = tokio::fs::remove_file(dest).await;
        return Err(e);
      }
      Err(e) => format!("{:#}", e),
      Ok(()) => {
        // Unknown size (no index size, HEAD failed): check what came in.
        let expected = if total > 0 { total } else { tokio::fs::metadata(dest).await.map(|m| m.len()).unwrap_or(0) };
        use crate::service::download_worker::{VerifyResult, verify_downloaded_file};
        match verify_downloaded_file(dest, expected, asset.sha256.as_deref()).await {
          Ok(VerifyResult::Ok) | Ok(VerifyResult::Skipped) => return Ok(()),
          Ok(VerifyResult::SizeMismatch { expected, actual }) => format!("size mismatch: expected {} bytes, got {}", expected, actual),
          Ok(VerifyResult::HashMismatch { expected, actual }) => format!("sha256 mismatch: expected {}, got {}", expected, actual),
          Err(e) => format!("verify failed: {:#}", e),
        }
      }
    };
    let _ = tokio::fs::remove_file(dest).await;
    if attempt > crate::consts::MAX_DOWNLOAD_RETRIES {
      bail!("Download of '{}' failed after {} attempts: {}", asset.name, attempt, failure);
    }
    log::warn!("Engine download of '{}' failed (attempt {}): {}", asset.name, attempt, failure);
    tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
  }
}

/// Download `assets` into `scratch` (in order), returning the local paths.
async fn download_engine_assets(
  app: &tauri::AppHandle,
  api_client: &ApiClient,
  version_name: &str,
  assets: &[&EngineAsset],
  scratch: &Path,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<Vec<PathBuf>> {
  std::fs::create_dir_all(scratch).with_context(|| format!("create engine scratch dir {:?}", scratch))?;
  let mut paths = Vec::with_capacity(assets.len());
  for (i, asset) in assets.iter().enumerate() {
    log::info!("Engine artifact '{}' ({}/{}) for '{}'", asset.name, i + 1, assets.len(), version_name);
    let dest = crate::utils::paths::safe_download_join(scratch, &asset.name).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(!dest.try_exists()?, "duplicate engine artifact: {}", asset.name);
    download_engine_asset(app, api_client, version_name, asset, &dest, i, assets.len(), cancel_tx).await?;
    paths.push(dest);
  }
  Ok(paths)
}

/// Extraction progress closure for a blocking task: maps zip names to their
/// index among the downloaded artifacts.
fn extract_progress(app: tauri::AppHandle, version_name: String, zips: &[PathBuf]) -> impl FnMut(&str, usize, usize) + Send + 'static {
  let names: Vec<String> = zips
    .iter()
    .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
    .collect();
  move |file: &str, done: usize, total: usize| {
    let index = names.iter().position(|n| n == file).unwrap_or(0);
    emit_progress(&app, &version_name, file, index, names.len(), done as u64, total as u64, "extract");
  }
}

// ---------------------------------------------------------------------------
// ensure_engine_version
// ---------------------------------------------------------------------------

/// What `ensure_engine_version` should bring an engine dir to.
#[derive(Debug, Clone)]
pub(crate) struct EngineRequest<'a> {
  /// Release name/path (index lookup and progress events).
  pub version_name: &'a str,
  /// Install root of the version.
  pub install: &'a Path,
  /// Engine build (xray-16 tag) to have in the edition's engine dir.
  pub target_version: &'a str,
  /// Canonical edition (`normalize_edition`).
  pub edition: &'static str,
  /// Symbols must be present afterwards. Symbols already installed are kept
  /// regardless (re-downloaded for the new build when the version changes);
  /// removal is `delete_engine_symbols`.
  pub want_symbols: bool,
  pub force_reinstall: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct EnsureOutcome {
  /// Something was downloaded / changed on disk.
  pub changed: bool,
  /// State of the engine dir afterwards (also in its `.gw_engine.json`).
  pub state: EngineDirState,
}

/// Bring the engine dir of `req.edition` to `req.target_version` (fixes plan
/// §1.1, §1.3, §1.4):
/// - Windows + release (flat `bin/`): the binaries come with the game /
///   patch archives; only symbols are downloaded (when wanted or already
///   present for an older build — the stale ones are removed first);
/// - other editions/OSes: when the dir lacks the engine or holds another
///   build, the engine (+ symbols) zips of the target build are downloaded
///   and installed atomically; same build → only missing symbols are added.
///
/// Writes `.gw_engine.json`, never the config. Does NOT take the
/// `engine:<name>` lock — callers hold it (`lock_engine_operation`,
/// `EngineLock`). Errors: `ENGINE_NOT_AVAILABLE_FOR_PLATFORM` (no artifacts
/// for this platform/edition), `USER_CANCELLED`, anything else as context.
/// The scratch dir `<install>/.engine/<session>` is removed in every case.
pub(crate) async fn ensure_engine_version(
  app: &tauri::AppHandle,
  service: &Arc<Mutex<Service>>,
  req: &EngineRequest<'_>,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<EnsureOutcome> {
  crate::utils::paths::check_install_path(req.install, Path::new(ENGINE_SCRATCH_DIR))?;
  let parent = req.install.join(ENGINE_SCRATCH_DIR);
  std::fs::create_dir_all(&parent)?;
  let scratch = parent.join(uuid::Uuid::new_v4().to_string());
  std::fs::create_dir(&scratch)?;
  let result = ensure_engine_version_inner(app, service, req, &scratch, cancel_tx).await;
  if scratch.exists() {
    if let Err(e) = std::fs::remove_dir_all(&scratch) {
      log::warn!("Cannot remove engine scratch dir {:?}: {}", scratch, e);
    }
  }
  // `.engine/` itself when no other edition is mid-download.
  let _ = std::fs::remove_dir(req.install.join(ENGINE_SCRATCH_DIR));
  result
}

async fn ensure_engine_version_inner(
  app: &tauri::AppHandle,
  service: &Arc<Mutex<Service>>,
  req: &EngineRequest<'_>,
  scratch: &Path,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<EnsureOutcome> {
  let target = EngineTarget::current();
  let dir = engine_dir_for(req.install, req.edition);
  let flat = target.is_flat_edition(req.edition);
  let current = read_engine_state(&dir);
  let same_build = !req.force_reinstall && current.as_ref().is_some_and(|s| s.version == req.target_version);
  let had_symbols = current.as_ref().is_some_and(|s| s.has_symbols());
  let exe_ok = dir.join(game_exe()).is_file();

  let need_engine = !flat && !(same_build && exe_ok);
  // Symbols to download: wanted (or kept from an older build) and not
  // already there for this very build.
  let need_symbols = (req.want_symbols || had_symbols) && !(same_build && had_symbols && !need_engine);

  if flat && !exe_ok {
    // The flat engine comes with the game files: nothing to download here.
    bail!("Engine binaries are missing in {:?}: repair the game files first", dir);
  }
  if !need_engine && !need_symbols {
    if let Some(state) = current.filter(|_| same_build) {
      log::info!("engine '{}': {} {} already in {:?}", req.version_name, req.edition, req.target_version, dir);
      return Ok(EnsureOutcome { changed: false, state });
    }
    // Flat `bin/` without symbols: the binaries came with the game / patch,
    // only the record is behind (or missing on a legacy install).
    let state = EngineDirState::new(req.target_version, req.edition, None);
    write_engine_state(&dir, &state)?;
    return Ok(EnsureOutcome { changed: true, state });
  }

  let mut lookup_cancel = cancel_tx.subscribe();
  let (api_client, engine) = tokio::select! {
    _ = lookup_cancel.recv() => bail!(ERR_USER_CANCELLED),
    result = resolve_engine_artifacts(service, req.version_name, req.target_version) => result?,
  };
  let selection = select_engine_assets(&engine.assets, &target, req.edition);
  if need_engine && selection.engine.is_empty() {
    log::error!(
      "engine '{}': no {} build {} for {}/{}/{:?}",
      req.version_name,
      req.edition,
      req.target_version,
      target.os,
      target.arch,
      target.distro
    );
    bail!(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM);
  }
  let mut symbols: Vec<&EngineAsset> = Vec::new();
  if need_symbols {
    if !selection.symbols.is_empty() {
      symbols = selection.symbols.clone();
    } else if req.want_symbols {
      bail!(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM);
    } else {
      log::warn!("engine '{}': build {} has no symbols for this platform, dropping them", req.version_name, req.target_version);
    }
  }

  if need_engine {
    let engine_assets: Vec<&EngineAsset> = selection.engine.clone();
    let all: Vec<&EngineAsset> = engine_assets.iter().chain(symbols.iter()).copied().collect();
    let paths = download_engine_assets(app, &api_client, req.version_name, &all, scratch, cancel_tx).await?;
    let (engine_zips, symbols_zips) = paths.split_at(engine_assets.len());
    let (engine_zips, symbols_zips) = (engine_zips.to_vec(), symbols_zips.to_vec());

    let mut state = EngineDirState::new(req.target_version, req.edition, selection.distro.clone());
    // Addons API of the build (K1): the launcher filters the addon catalog by it
    state.api_version = engine.api_version.clone();
    let mut progress = extract_progress(app.clone(), req.version_name.to_string(), &paths);
    let dir_task = dir.clone();
    let state = tokio::task::spawn_blocking(move || -> Result<EngineDirState> {
      crate::service::unpack::install_engine_dir_atomic(&dir_task, &engine_zips, &symbols_zips, &mut state, &mut progress)?;
      Ok(state)
    })
    .await
    .context("engine install task")??;
    return Ok(EnsureOutcome { changed: true, state });
  }

  // Symbols only: into the existing dir (flat `bin/` or an up-to-date
  // edition dir). Symbols of an older build go first.
  let paths = if symbols.is_empty() {
    Vec::new()
  } else {
    download_engine_assets(app, &api_client, req.version_name, &symbols, scratch, cancel_tx).await?
  };
  let mut state = match current {
    Some(s) if same_build => s,
    Some(s) => {
      delete_listed_files(&dir, &s.symbols).with_context(|| format!("delete stale symbols in {:?}", dir))?;
      let mut fresh = EngineDirState::new(req.target_version, req.edition, s.distro.clone());
      fresh.files = s.files;
      fresh
    }
    None => EngineDirState::new(req.target_version, req.edition, selection.distro.clone()),
  };
  if engine.api_version.is_some() {
    state.api_version = engine.api_version.clone();
  }
  if !symbols.is_empty() {
    let mut progress = extract_progress(app.clone(), req.version_name.to_string(), &paths);
    let dir_task = dir.clone();
    let added = tokio::task::spawn_blocking(move || crate::service::unpack::add_engine_symbols(&dir_task, &paths, &mut progress))
      .await
      .context("engine symbols task")??;
    state.symbols = added;
  } else {
    state.symbols.clear();
  }
  write_engine_state(&dir, &state)?;
  Ok(EnsureOutcome { changed: true, state })
}

/// A new engine pin for an installed version (patch install, plan §1.1):
/// record `engine_pin` in the config BEFORE downloading (a failure stays
/// visible as "needs update"), then `ensure_engine_version` for the chosen
/// edition under the `engine:<name>` lock (registered with `cancel_tx`, so
/// `cancel_engine_operation` cancels it too). Symbols present before are
/// re-downloaded for the new build. The caller checks `version_busy_reason`
/// for everything else (skipping its own kind).
pub(crate) async fn apply_engine_pin(
  app: &tauri::AppHandle,
  service: &Arc<Mutex<Service>>,
  app_config: &Arc<Mutex<AppConfig>>,
  version_name: &str,
  pin_version: &str,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<EnsureOutcome> {
  update_installed(app_config, version_name, |v| v.engine_pin = Some(pin_version.to_string())).await?;
  let v = installed_snapshot(app_config, version_name).await?;
  let map = app.try_state::<UploadCancelMap>().ok_or_else(|| anyhow::anyhow!("Cancel map not initialized"))?;
  let _lock = EngineLock::acquire(&map, version_name, EngineOp::Update, Some(cancel_tx.clone())).map_err(|code| anyhow::anyhow!(code))?;
  let req = EngineRequest {
    version_name,
    install: Path::new(&v.installed_path),
    target_version: pin_version,
    edition: edition_or_default(v.engine_edition.as_deref()),
    force_reinstall: false,
    want_symbols: false,
  };
  ensure_engine_version(app, service, &req, cancel_tx).await
}

// ---------------------------------------------------------------------------
// Commands (contract §2)
// ---------------------------------------------------------------------------

/// One engine dir on disk (`EngineState::editions_on_disk`).
#[derive(Debug, Clone, Serialize)]
pub struct EngineEditionOnDisk {
  pub edition: String,
  pub version: Option<String>,
  pub symbols: bool,
  pub size_bytes: u64,
  pub current: bool,
  /// `delete_engine_edition` accepts it: not the current edition and not the
  /// flat `bin/` (the game files themselves).
  pub deletable: bool,
}

/// Mirror of the refusals of `delete_engine_edition_inner`.
fn edition_deletable(target: EngineTarget, edition: &str, current: &str) -> bool {
  edition != current && !target.is_flat_edition(edition)
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineState {
  /// The release pins an engine build (else the UI hides the engine block).
  pub supported: bool,
  pub edition: String,
  pub target_version: Option<String>,
  pub installed_version: Option<String>,
  /// No engine of the chosen edition on disk, or another build than the target.
  pub needs_update: bool,
  pub symbols: bool,
  pub editions_on_disk: Vec<EngineEditionOnDisk>,
  /// Running engine operation (`EngineOp::as_str`), or None.
  pub busy: Option<&'static str>,
}

fn engine_state_of(v: &Version, version_name: &str) -> EngineState {
  let install = Path::new(&v.installed_path);
  let edition = edition_or_default(v.engine_edition.as_deref());
  let target_version = engine_target_version(v);
  let target = EngineTarget::current();

  let mut editions_on_disk = Vec::new();
  let mut current_state: Option<EngineDirState> = None;
  for e in ENGINE_EDITIONS.iter().copied() {
    let dir = engine_dir_for(install, e);
    let state = read_engine_state(&dir);
    let exe = dir.join(game_exe()).is_file();
    if e == edition {
      current_state = state.clone();
    }
    if !exe && state.is_none() {
      continue;
    }
    // The flat `bin/` is the game itself: count only its symbols.
    let size_bytes = if target.is_flat_edition(e) {
      state
        .as_ref()
        .map(|s| s.symbols.iter().filter_map(|rel| std::fs::metadata(dir.join(rel)).ok()).map(|m| m.len()).sum())
        .unwrap_or(0)
    } else {
      dir_size(&dir)
    };
    editions_on_disk.push(EngineEditionOnDisk {
      edition: e.to_string(),
      version: state.as_ref().map(|s| s.version.clone()),
      symbols: state.as_ref().is_some_and(|s| s.has_symbols()),
      size_bytes,
      current: e == edition,
      deletable: edition_deletable(target, e, edition),
    });
  }

  let installed_version = current_state.as_ref().map(|s| s.version.clone());
  let exe_ok = engine_dir_for(install, edition).join(game_exe()).is_file();
  let needs_update = target_version.is_some() && (!exe_ok || installed_version != target_version);
  let busy = crate::utils::locks::lock(engine_ops()).get(&engine_lock_key(version_name)).map(|op| op.as_str());

  EngineState {
    supported: target_version.is_some(),
    edition: edition.to_string(),
    target_version,
    installed_version,
    needs_update,
    symbols: current_state.as_ref().is_some_and(|s| s.has_symbols()),
    editions_on_disk,
    busy,
  }
}

/// Engine block of the installed-version card (contract §2).
#[tauri::command]
pub async fn get_engine_state(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: String) -> Result<EngineState, String> {
  let v = installed_snapshot(&app_config, &versionName).await.map_err(|e| format!("{:#}", e))?;
  // Fs work (dir sizes) off the async runtime.
  tauri::async_runtime::spawn_blocking(move || engine_state_of(&v, &versionName))
    .await
    .map_err(|e| e.to_string())
}

/// Log + map the result of an engine command.
fn finish(result: Result<()>) -> Result<(), String> {
  result.map_err(|e| {
    log_full_error(&e);
    engine_error_string(&e)
  })
}

/// Switch the engine edition (or, for the current edition, update it to the
/// target build). The edition is recorded only after its engine is on disk.
#[tauri::command]
pub async fn set_engine_edition(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: String,
  edition: String,
) -> Result<(), String> {
  let edition = normalize_edition(&edition).ok_or_else(|| format!("Unknown engine edition '{}'", &edition))?;
  let v = installed_snapshot(&app_config, &versionName).await.map_err(|e| format!("{:#}", e))?;
  let op = if edition_or_default(v.engine_edition.as_deref()) == edition { EngineOp::Update } else { EngineOp::Edition };
  let lock = lock_engine_operation(&app, &versionName, op).await?;
  finish(set_engine_edition_inner(&app, &app_config, &service, &versionName, edition, lock.cancel_tx()).await)
}

async fn set_engine_edition_inner(
  app: &tauri::AppHandle,
  app_config: &Arc<Mutex<AppConfig>>,
  service: &Arc<Mutex<Service>>,
  version_name: &str,
  edition: &'static str,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<()> {
  let v = installed_snapshot(app_config, version_name).await?;
  let Some(target_version) = engine_target_version(&v) else {
    bail!(ERR_ENGINE_NOT_SUPPORTED);
  };
  let req = EngineRequest {
    version_name,
    install: Path::new(&v.installed_path),
    target_version: &target_version,
    edition,
    force_reinstall: false,
    want_symbols: false,
  };
  let outcome = ensure_engine_version(app, service, &req, cancel_tx).await?;
  log::info!(
    "set_engine_edition '{}': {} {} ready (changed: {})",
    version_name,
    edition,
    outcome.state.version,
    outcome.changed
  );
  update_installed(app_config, version_name, |v| {
    v.engine_edition = Some(edition.to_string());
    v.engine_pin.get_or_insert(target_version.clone());
  })
  .await
}

/// Download the debug symbols of the current edition (for the build on disk;
/// an outdated engine is updated to the target build first).
#[tauri::command]
pub async fn download_engine_symbols(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: String,
) -> Result<(), String> {
  let lock = lock_engine_operation(&app, &versionName, EngineOp::SymbolsDownload).await?;
  finish(download_engine_symbols_inner(&app, &app_config, &service, &versionName, lock.cancel_tx()).await)
}

async fn download_engine_symbols_inner(
  app: &tauri::AppHandle,
  app_config: &Arc<Mutex<AppConfig>>,
  service: &Arc<Mutex<Service>>,
  version_name: &str,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<()> {
  let v = installed_snapshot(app_config, version_name).await?;
  let Some(target_version) = engine_target_version(&v) else {
    bail!(ERR_ENGINE_NOT_SUPPORTED);
  };
  let req = EngineRequest {
    version_name,
    install: Path::new(&v.installed_path),
    target_version: &target_version,
    edition: edition_or_default(v.engine_edition.as_deref()),
    force_reinstall: false,
    want_symbols: true,
  };
  ensure_engine_version(app, service, &req, cancel_tx).await?;
  Ok(())
}

/// Delete exactly the symbol entries recorded in the current edition's
/// `.gw_engine.json` — nothing else in the dir (the flat `bin/` also holds
/// the mod's own files).
#[tauri::command]
pub async fn delete_engine_symbols(app: tauri::AppHandle, app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: String) -> Result<(), String> {
  let _lock = lock_engine_operation(&app, &versionName, EngineOp::SymbolsDelete).await?;
  finish(delete_engine_symbols_inner(&app_config, &versionName).await)
}

async fn delete_engine_symbols_inner(app_config: &Arc<Mutex<AppConfig>>, version_name: &str) -> Result<()> {
  let v = installed_snapshot(app_config, version_name).await?;
  let dir = engine_dir_for(Path::new(&v.installed_path), edition_or_default(v.engine_edition.as_deref()));
  let Some(mut state) = read_engine_state(&dir) else {
    log::info!("delete_engine_symbols '{}': no engine state in {:?}, nothing to delete", version_name, dir);
    return Ok(());
  };
  let removed = delete_listed_files(&dir, &state.symbols).with_context(|| format!("delete symbols in {:?}", dir))?;
  log::info!("delete_engine_symbols '{}': removed {} of {} symbol entries from {:?}", version_name, removed, state.symbols.len(), dir);
  state.symbols.clear();
  write_engine_state(&dir, &state)
}

/// Delete the engine dir of a non-current edition (never the flat `bin/`).
#[tauri::command]
pub async fn delete_engine_edition(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
  edition: String,
) -> Result<(), String> {
  let edition = normalize_edition(&edition).ok_or_else(|| format!("Unknown engine edition '{}'", &edition))?;
  let _lock = lock_engine_operation(&app, &versionName, EngineOp::DeleteEdition).await?;
  finish(delete_engine_edition_inner(&app_config, &versionName, edition).await)
}

async fn delete_engine_edition_inner(app_config: &Arc<Mutex<AppConfig>>, version_name: &str, edition: &'static str) -> Result<()> {
  let v = installed_snapshot(app_config, version_name).await?;
  if edition_or_default(v.engine_edition.as_deref()) == edition {
    bail!("Edition '{}' is in use by '{}' and cannot be deleted", edition, version_name);
  }
  if EngineTarget::current().is_flat_edition(edition) {
    bail!("The '{}' engine is part of the game files and cannot be deleted", edition);
  }
  let dir = engine_dir_for(Path::new(&v.installed_path), edition);
  if dir.exists() {
    std::fs::remove_dir_all(&dir).with_context(|| format!("remove {:?}", dir))?;
  }
  log::info!("delete_engine_edition '{}': removed {:?}", version_name, dir);
  Ok(())
}

/// Cancel the running engine operation of a version (no-op when none).
#[tauri::command]
pub async fn cancel_engine_operation(cancel_map: tauri::State<'_, UploadCancelMap>, versionName: String) -> Result<(), String> {
  if let Some(tx) = crate::utils::locks::lock(&cancel_map).get(&engine_lock_key(&versionName)) {
    let _ = tx.send(());
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn engine_error_string_keeps_codes_under_context() {
    let e = anyhow::anyhow!(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM).context("ensure engine");
    assert_eq!(engine_error_string(&e), ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM);
    let e = anyhow::anyhow!("disk full").context("install");
    assert_eq!(engine_error_string(&e), "install: disk full");
  }

  #[test]
  fn engine_lock_is_exclusive_and_released_on_drop() {
    let map: UploadCancelMap = Arc::new(StdMutex::new(HashMap::new()));
    let name = format!("lock-test-{}", std::process::id());
    let lock = EngineLock::acquire(&map, &name, EngineOp::Update, None).unwrap();
    assert_eq!(
      EngineLock::acquire(&map, &name, EngineOp::Edition, None).err(),
      Some(ERR_ENGINE_OPERATION_ALREADY_RUNNING)
    );
    assert_eq!(crate::utils::locks::lock(engine_ops()).get(&engine_lock_key(&name)), Some(&EngineOp::Update));
    drop(lock);
    assert!(crate::utils::locks::lock(&map).is_empty());
    assert!(crate::utils::locks::lock(engine_ops()).get(&engine_lock_key(&name)).is_none());

    // A caller-provided channel is the one cancel_engine_operation reaches.
    let (tx, mut rx) = broadcast::channel::<()>(1);
    let _lock = EngineLock::acquire(&map, &name, EngineOp::Update, Some(tx)).unwrap();
    let _ = crate::utils::locks::lock(&map).get(&engine_lock_key(&name)).unwrap().send(());
    assert!(rx.try_recv().is_ok());
  }

  #[test]
  fn engine_target_version_prefers_the_pin() {
    let mut v: Version = serde_json::from_str(r#"{"engine_path":null,"fsgame_path":null,"userltx_path":null,"manifest":null}"#).unwrap();
    assert_eq!(engine_target_version(&v), None);
    v.manifest = Some(crate::handlers::dto::ReleaseManifest {
      engine: Some(crate::handlers::dto::EnginePin { version: "1.0".into() }),
      ..Default::default()
    });
    assert_eq!(engine_target_version(&v).as_deref(), Some("1.0"));
    v.engine_pin = Some("1.1".into());
    assert_eq!(engine_target_version(&v).as_deref(), Some("1.1"));
  }

  #[test]
  fn edition_deletable_mirrors_delete_refusals() {
    let windows = EngineTarget { os: "windows", distro: None, arch: "amd64" };
    let linux = EngineTarget { os: "linux", distro: Some("generic"), arch: "amd64" };
    // The current edition is never deletable.
    assert!(!edition_deletable(windows, "debug", "debug"));
    assert!(!edition_deletable(linux, "release", "release"));
    // Windows + release is the flat game bin/.
    assert!(!edition_deletable(windows, "release", "debug"));
    assert!(edition_deletable(linux, "release", "debug"));
    assert!(edition_deletable(windows, "mixed", "release"));
  }
}
