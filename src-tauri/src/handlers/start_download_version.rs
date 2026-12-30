use crate::{
  configs::AppConfig::{AppConfig, FileProgress, VersionProgress},
  handlers::dto::{DownlaodFileStat, DownloadProgress, DownloadStatus, EngineInstallRequest, ManifestFileKind},
  service::{files::ServiceFiles, get_release::ServiceGetRelease, main::Service, unpack::ServiceUnpacker},
  utils::errors::log_full_error,
};

use anyhow::Context;
use std::{
  collections::HashMap,
  path::Path,
  sync::{Arc, Mutex as StdMutex},
};
use tauri::Emitter;
use tokio::sync::{Mutex, broadcast};

/// Cancellation handle for one running operation.
///
/// A bare broadcast channel was not enough: a receiver only sees messages sent
/// AFTER it subscribed, and `send` fails outright while no receiver exists.  A
/// cancel arriving during a preparation phase (resume re-verification, repair
/// setup) was therefore LOST, and the operation ran to completion with no way
/// to stop it.  The flag retains the state; the channel only wakes up tasks
/// that are already waiting.
#[derive(Clone)]
pub struct CancelHandle {
  pub tx: broadcast::Sender<()>,
  pub flag: Arc<std::sync::atomic::AtomicBool>,
}

impl CancelHandle {
  pub fn new() -> Self {
    let (tx, _rx) = broadcast::channel::<()>(1);
    Self { tx, flag: Arc::new(std::sync::atomic::AtomicBool::new(false)) }
  }

  pub fn cancel(&self) {
    self.flag.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = self.tx.send(());
  }

  pub fn is_cancelled(&self) -> bool {
    self.flag.load(std::sync::atomic::Ordering::SeqCst)
  }

  /// Only wrap read-only network work. Dropping a pending request also
  /// interrupts a rate-limit sleep, even before download workers start.
  pub(crate) async fn wait_for<F: std::future::Future>(&self, read: F) -> Result<F::Output, String> {
    let mut rx = self.subscribe();
    if self.is_cancelled() {
      return Err(crate::consts::ERR_USER_CANCELLED.into());
    }
    tokio::select! {
      biased;
      _ = rx.recv() => Err(crate::consts::ERR_USER_CANCELLED.into()),
      result = read => Ok(result),
    }
  }

  pub fn subscribe(&self) -> broadcast::Receiver<()> {
    self.tx.subscribe()
  }
}

pub type CancelMap = Arc<StdMutex<HashMap<String, CancelHandle>>>;

#[tauri::command]
pub async fn cancel_download_version(channel_map: tauri::State<'_, CancelMap>, releaseName: String) -> Result<(), String> {
  // Do NOT remove the entry here: removing it dropped the "already running"
  // guard (a second pipeline could start on the same files) and made every
  // further cancel a no-op.  The command that owns the handle removes it when
  // it actually finishes.
  let handle = crate::utils::locks::lock(&channel_map).get(&releaseName).cloned();
  if let Some(handle) = handle {
    handle.cancel();
    // Stop removes files as soon as this command returns. Wait for the
    // owner to finish its blocking work and release this exact session.
    while crate::utils::locks::lock(&channel_map).get(&releaseName).is_some_and(|h| Arc::ptr_eq(&h.flag, &handle.flag)) {
      tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
  }

  Ok(())
}

/// Cancels every active download, persists the config, then returns.
/// Used as a graceful-shutdown hook on window close / app exit so that partial
/// progress is saved instead of being lost by `process::exit`.
#[tauri::command]
pub async fn cancel_all_downloads_and_save(
  channel_map: tauri::State<'_, CancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
) -> Result<(), String> {
  let handles: Vec<CancelHandle> = {
    let map = crate::utils::locks::lock(&channel_map);
    map.values().cloned().collect()
  };

  // Signal every active download worker to stop (they persist .part + config on the way out).
  for handle in handles {
    handle.cancel();
  }

  // Give workers a brief moment to flush their .part files and config updates.
  tokio::time::sleep(std::time::Duration::from_millis(500)).await;

  // Final defensive save of the whole config.
  let config_guard = app_config.lock().await;
  let _ = config_guard.save();
  Ok(())
}

/// Fill sha256/kind/target of a FileProgress from the version manifest
/// (manifest v2). Old manifests simply leave the defaults (size-only checks).
pub fn enrich_file_progress(file: &mut FileProgress, manifest: Option<&crate::handlers::dto::ReleaseManifest>) {
  let Some(manifest) = manifest else { return };
  let Some(entry) = manifest.files.iter().find(|f| f.name == file.name) else {
    return;
  };
  file.sha256 = entry.sha256.clone();
  file.kind = entry.kind;
  file.target = entry.target.clone();
}

/// Can the engine `edition` (+ symbols) of a published build be installed on
/// `target` (fixes plan §1.1)? Windows + release needs no engine zip (the
/// flat `bin/` ships with the game), every other edition needs one — after
/// the distro → `generic` fallback of `select_engine_assets`. Wanted symbols
/// must be published too. Err = `ENGINE_NOT_AVAILABLE_FOR_PLATFORM`.
pub(crate) fn check_engine_available(
  assets: &[crate::service::index::EngineAsset],
  target: &crate::utils::engine::EngineTarget,
  edition: &str,
  want_symbols: bool,
) -> Result<(), &'static str> {
  let selection = crate::utils::engine::select_engine_assets(assets, target, edition);
  if !target.is_flat_edition(edition) && selection.engine.is_empty() {
    return Err(crate::handlers::engine::ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM);
  }
  if want_symbols && selection.symbols.is_empty() {
    return Err(crate::handlers::engine::ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM);
  }
  Ok(())
}

/// Engine part of a fresh download (fixes plan §1.1): None for a release
/// without an engine pin (legacy: the Windows engine is the flat `bin/` of
/// the game files). With a pin, the build must be installable on this
/// machine BEFORE anything is downloaded — otherwise a Linux/macOS install
/// would finish "successfully" with no engine at all. The artifacts come from
/// the index, else straight from the provider (`resolve_engine_artifacts`);
/// Windows + release without symbols needs no lookup at all.
async fn plan_engine_install(
  service: &Arc<Mutex<Service>>,
  version_name: &str,
  pin: Option<String>,
  edition: &'static str,
  want_symbols: bool,
) -> Result<Option<EngineInstallRequest>, String> {
  let Some(pin) = pin else {
    return Ok(None);
  };
  let target = crate::utils::engine::EngineTarget::current();
  if !target.is_flat_edition(edition) || want_symbols {
    let (_, engine) = crate::handlers::engine::resolve_engine_artifacts(service, version_name, &pin)
      .await
      .map_err(|e| {
        log_full_error(&e);
        crate::handlers::engine::engine_error_string(&e)
      })?;
    if let Err(code) = check_engine_available(&engine.assets, &target, edition, want_symbols) {
      log::error!(
        "start_download_version '{}': engine {} has no {} build (symbols: {}) for {}/{}/{:?}",
        version_name,
        &pin,
        edition,
        want_symbols,
        target.os,
        target.arch,
        target.distro
      );
      return Err(code.to_string());
    }
  }
  Ok(Some(EngineInstallRequest {
    version: pin,
    edition: edition.to_string(),
    symbols: want_symbols,
  }))
}

#[tauri::command]
pub async fn start_download_version(
  app: tauri::AppHandle,
  channel_map: tauri::State<'_, CancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  service_files: tauri::State<'_, Arc<ServiceFiles>>,
  service_unpack: tauri::State<'_, Arc<ServiceUnpacker>>,
  downloadPath: String,
  installPath: String,
  versionName: String,
  versionId: Option<u32>,
  engineEdition: Option<String>,
  engineSymbols: Option<bool>,
) -> Result<(), String> {
  // Guard before insert so a second start cannot orphan the first cancel channel.
  if crate::utils::locks::lock(&channel_map).contains_key(&versionName) {
    return Err(crate::consts::ERR_DOWNLOAD_ALREADY_RUNNING.to_string());
  }
  // A reinstall over an installed version must not race its patch install,
  // verify or engine operation (a game session of another version is fine).
  if let Some(reason) =
    crate::handlers::engine::version_busy_reason(&app, &versionName, &[crate::handlers::engine::BusyKind::OtherGames]).await
  {
    return Err(reason.to_string());
  }
  let engine_edition = match engineEdition.as_deref().filter(|e| !e.is_empty()) {
    Some(raw) => Some(crate::utils::engine::normalize_edition(raw).ok_or_else(|| format!("Unknown engine edition '{}'", raw))?),
    None => None,
  };

  // Bug C fix: single broadcast channel for the whole command. Previously there
  // were two disconnected channels: `tx`/`rx` (registered first) and `cancel_tx`
  // (created later and used by workers). Cancellation sent via `cancel_tx` never
  // reached `rx`, so the early cancel checks were dead. Now one `cancel_tx` is
  // created upfront, registered in the map, used for early checks AND subscribed
  // to by the workers.
  let cancel = CancelHandle::new();
  let cancel_flag_for_guard = cancel.flag.clone();
  {
    let mut map = crate::utils::locks::lock(&channel_map);
    if map.contains_key(&versionName) {
      return Err(crate::consts::ERR_DOWNLOAD_ALREADY_RUNNING.into());
    }
    map.insert(versionName.clone(), cancel.clone());
  }
  // Удаляем запись после завершения (успешного или нет)
  scopeguard::defer! {
    // Remove only if the map still holds OUR handle: otherwise a later command
    // for the same version would lose its cancellation entry.
    let mut map = crate::utils::locks::lock(&channel_map);
    if map.get(&versionName).is_some_and(|h| Arc::ptr_eq(&h.flag, &cancel_flag_for_guard)) {
      map.remove(&versionName);
    }
  };

  let cfg = app_config.lock().await.clone();

  if cfg.progress_download.contains_key(&versionName) {
    return Err("DOWNLOAD_RESUME_REQUIRED".into());
  }
  let selected_version = cfg
    .versions
    .iter()
    .find(|v| {
      if v.name == versionName {
        return true;
      }
      if let Some(id) = versionId {
        return v.id == id;
      }

      return false;
    })
    .ok_or_else(|| anyhow::anyhow!("Version not found, versionName: {:?} versionId: {:?}", &versionName, &versionId))
    .map_err(|e| {
      log_full_error(&e);
      e.to_string()
    })?;

  log::info!("start_download_versions, selected_version: {:?}", &selected_version);

  let mut total_file_count: u32 = 0;

  if let Some(data) = &selected_version.manifest {
    total_file_count = data.files.len() as u32;
  };

  let mut version = VersionProgress {
    publishing: None,
    repair: false,
    id: selected_version.id,
    name: selected_version.name.clone(),
    path: selected_version.path.clone(),
    installed_path: installPath.clone(),
    download_path: downloadPath.clone(),
    is_downloaded: false,
    files: HashMap::new(),
    downloaded_files_cnt: 0,
    total_file_count,
    manifest: selected_version.manifest.clone(),
    engine: None,
  };

  let _ = app.emit(
    "download-version",
    DownloadProgress {
      version_name: version.name.clone(),
      status: DownloadStatus::Init,
      file: "".to_owned(),
      progress: 0.0,
      downloaded_files_cnt: 0,
      total_file_count: version.total_file_count,
    },
  );

  let metadata = cancel.wait_for(async { service.lock().await.for_install() }).await?;
  let release = cancel.wait_for(async {
    version.manifest = Some(metadata.get_release_manifest(&selected_version.name).await
      .or_else(|e| version.manifest.clone().filter(|m| !m.files.is_empty()).ok_or(e))
      .map_err(|e| e.to_string())?);
    metadata
      .get_main_release(&selected_version.name)
      .await
      .context("Failed to get main release files")
      .map_err(|e| {
        log_full_error(&e);
        e.to_string()
      })
  }).await??;

  if cancel.is_cancelled() {
    log::info!("Download task '{}' was cancelled", &versionName);
    return Err(crate::consts::ERR_USER_CANCELLED.to_string());
  }

  // A release published before its assets finished uploading (or an API that
  // answered with an empty list) would otherwise give a version of zero files,
  // which `finalize_download` happily reports as fully installed. The resume
  // path already refuses this; the start path must too.
  if release.assets.is_empty() {
    log::error!("start_download_version: release '{}' carries no assets — refusing to start", &versionName);
    return Err(crate::consts::ERR_RELEASE_NO_ASSETS.to_string());
  }

  // Engine (fixes plan §1.1): checked BEFORE anything is downloaded, then
  // installed by the pipeline's engine stage once the game files are in
  // place (`download_worker::install_engine_stage`). The request is saved
  // with the progress, so a resume installs the same engine.
  let engine_pin = version
    .manifest
    .as_ref()
    .and_then(|m| m.engine.as_ref())
    .map(|p| p.version.clone())
    .or_else(|| release.engine.as_ref().map(|e| e.version.clone()))
    .filter(|s| !s.is_empty());
  let edition = engine_edition.unwrap_or_else(|| crate::utils::engine::edition_or_default(selected_version.engine_edition.as_deref()));
  version.engine = cancel.wait_for(plan_engine_install(service.inner(), &versionName, engine_pin, edition, engineSymbols.unwrap_or(false))).await??;
  log::info!("start_download_version '{}': engine request {:?}", &versionName, &version.engine);

  if cancel.is_cancelled() {
    log::info!("Download task '{}' was cancelled", &versionName);
    return Err(crate::consts::ERR_USER_CANCELLED.to_string());
  }

  let assets = crate::service::get_release::validated_assets(&release.assets, version.manifest.as_ref())?;
  if assets.is_empty() || assets.iter().any(|a| a.size == 0) {
    return Err(crate::consts::ERR_RELEASE_NO_ASSETS.into());
  }
  version.total_file_count = assets.len() as u32;

  let _ = app.emit(
    "download-version",
    DownloadProgress {
      version_name: version.name.clone(),
      status: DownloadStatus::Init,
      file: "".to_owned(),
      progress: 0.0,
      downloaded_files_cnt: version.downloaded_files_cnt,
      total_file_count: version.total_file_count,
    },
  );

  for file in &assets {
    let mut fp = FileProgress {
      id: file.name.clone(),
      download_link: file.download_link.clone(),
      name: file.name.clone(),
      is_downloaded: false,
      is_unpacked: false,
      size: 0,
      total_size: file.size,
      sha256: None,
      kind: ManifestFileKind::Zip,
      target: None,
      repair_entries: None,
      net_retries: 0,
      verify_retries: 0,
      last_error: None,
    };
    enrich_file_progress(&mut fp, version.manifest.as_ref());
    version.files.insert(file.name.clone(), fp);
  }

  if cancel.is_cancelled() {
    log::info!("Download task '{}' was cancelled", &versionName);
    return Err(crate::consts::ERR_USER_CANCELLED.to_string());
  }

  {
    let mut config_guard = app_config.lock().await;
    if config_guard.progress_download.contains_key(&version.name) {
      return Err(crate::consts::ERR_DOWNLOAD_ALREADY_RUNNING.into());
    }
    let dir = crate::service::install::prepare(Path::new(&installPath), Path::new(&downloadPath), false)?;
    version.download_path = dir.to_string_lossy().into_owned();
    config_guard.progress_download.insert(version.name.clone(), version.clone());
    config_guard.save().map_err(|e| {
      config_guard.progress_download.remove(&version.name);
      let _ = crate::service::install::cleanup_downloads(&version);
      let _ = crate::service::install::cleanup_cancelled(&version);
      log_full_error(&e);
      e.to_string()
    })?;
  }

  let mut file_sizes: Vec<DownlaodFileStat> = version
    .files
    .values()
    .map(|f| DownlaodFileStat {
      total_size: f.total_size,
      name: f.name.clone(),
      unpacked: false,
      size: Some(0),
    })
    .collect();
  file_sizes.sort_by(|a, b| a.name.cmp(&b.name));
  let _ = app.emit("download-version-files", (&versionName, &file_sizes));

  let _ = app.emit(
    "download-version",
    DownloadProgress {
      version_name: version.name.clone(),
      status: DownloadStatus::DownloadFiles,
      file: "".to_owned(),
      progress: 0.0,
      downloaded_files_cnt: version.downloaded_files_cnt,
      total_file_count: version.total_file_count,
    },
  );

  // The download queue is the full file list; nothing to post-process upfront.
  let files_to_download: Vec<FileProgress> = version.files.values().cloned().collect();

  let api_client = metadata.api_client;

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

#[cfg(test)]
mod tests {
  use super::*;
  use crate::handlers::engine::ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM;
  use crate::service::index::EngineAsset;
  use crate::utils::engine::EngineTarget;

  fn asset(os: &str, distro: Option<&str>, edition: &str, symbols: bool) -> EngineAsset {
    let kind = if symbols { "symbols" } else { "engine" };
    let name = match distro {
      Some(d) => format!("{}-{}-{}-amd64-{}.zip", kind, os, d, edition),
      None => format!("{}-{}-amd64-{}.zip", kind, os, edition),
    };
    EngineAsset {
      name,
      size: 1,
      url: String::new(),
      sha256: None,
      os: os.to_string(),
      distro: distro.map(str::to_string),
      arch: "amd64".to_string(),
      edition: edition.to_string(),
      symbols,
    }
  }

  const WINDOWS: EngineTarget = EngineTarget { os: "windows", distro: None, arch: "amd64" };
  const FEDORA: EngineTarget = EngineTarget { os: "linux", distro: Some("fedora"), arch: "amd64" };

  #[test]
  fn windows_release_needs_no_engine_zip() {
    assert_eq!(check_engine_available(&[], &WINDOWS, "release", false), Ok(()));
    // Symbols must be published when asked for.
    assert_eq!(check_engine_available(&[], &WINDOWS, "release", true), Err(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM));
    let assets = vec![asset("windows", None, "release", true)];
    assert_eq!(check_engine_available(&assets, &WINDOWS, "release", true), Ok(()));
  }

  #[test]
  fn other_editions_need_an_engine_zip_for_this_platform() {
    let assets = vec![asset("windows", None, "release", false), asset("linux", Some("ubuntu"), "debug", false)];
    assert_eq!(check_engine_available(&assets, &WINDOWS, "debug", false), Err(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM));
    // Another distro only: no build for this machine.
    assert_eq!(check_engine_available(&assets, &FEDORA, "debug", false), Err(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM));
    assert_eq!(check_engine_available(&assets, &FEDORA, "release", false), Err(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM));
  }

  #[test]
  fn linux_falls_back_to_the_generic_build() {
    let assets = vec![asset("linux", Some("generic"), "release", false)];
    assert_eq!(check_engine_available(&assets, &FEDORA, "release", false), Ok(()));
    // Symbols come from the same (generic) build.
    assert_eq!(check_engine_available(&assets, &FEDORA, "release", true), Err(ERR_ENGINE_NOT_AVAILABLE_FOR_PLATFORM));
    let mut assets = assets;
    assets.push(asset("linux", Some("generic"), "release", true));
    assert_eq!(check_engine_available(&assets, &FEDORA, "release", true), Ok(()));
  }
}
