use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::Serialize;
use tauri::Emitter;
use tokio::sync::{Mutex, broadcast};

use crate::configs::AppConfig::AppConfig;
use crate::utils::patch_markers::{InstalledPatch, read_installed_patches, write_patch_marker};
use crate::consts::MANIFEST_NAME;
use crate::handlers::dto::ReleaseManifest;
use crate::handlers::engine::BusyKind;
use crate::handlers::upload_v2::UploadCancelMap;
use crate::providers::ApiClient::ApiClient::ApiClient;
use crate::providers::ApiProvider::ApiProvider;
use crate::providers::dto::Project;
use crate::service::files::{DownloadOutcome, ServiceFiles};
use crate::service::main::Service;
use crate::service::unpack::ServiceUnpacker;
use crate::utils::errors::log_full_error;

/// Patch-related events emitted to the frontend.
const EVT_PATCHES_AVAILABLE: &str = "patches-available";
const EVT_INSTALL_PROGRESS: &str = "patch-install-progress";
const EVT_INSTALL_LOG: &str = "patch-install-log";

#[derive(Debug, Clone, Serialize)]
pub struct PatchInfo {
  pub name: String,
  pub notes: Option<String>,
  pub size: Option<u64>,
  pub is_next: bool,
  /// Faction-editor props this patch changes, from the release index. Lets the
  /// UI flag a patch before it is installed; the API fallback below has no
  /// manifests at hand, so it leaves this empty.
  pub updated_fields: Vec<String>,
  /// True when the patch touches spawn/level files and old save games stop
  /// working after installing it — the UI asks for confirmation first. From
  /// the release index; the API fallback below pulls the manifest for the
  /// next-to-install patch only.
  pub breaks_saves: bool,
  /// Publish date of the patch (RFC3339, stage 9 A2); None in old indexes.
  pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PatchCheckResult {
  pub patches: Vec<PatchInfo>,
  pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PatchInstallProgress {
  /// "download" | "unpack" | "delete" | "engine" | "done" | "error".
  /// `engine` — the patch pins a new engine build and the engine is being
  /// brought to it (fixes plan §1.1): emitted at the start (`file_progress`
  /// 0) and at the end (100) with `file` = the engine version; byte progress
  /// of that step comes as `engine-download-progress`.
  pub stage: String,
  pub version: String,
  pub file: String,
  pub file_progress: f64,
  pub total_progress: f64,
  /// Engine update failure (§2 code such as `USER_CANCELLED` /
  /// `ENGINE_NOT_AVAILABLE_FOR_PLATFORM`, else the error text) on the final
  /// `engine` and `done` events. The patch itself is installed either way.
  pub error: Option<String>,
}

/// Result of `start_install_patch`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PatchInstallResult {
  /// Engine build the patch pins (`engine.version` of its manifest), or None
  /// when the patch does not touch the engine.
  pub engine_version: Option<String>,
  /// The engine dir changed (files downloaded or `.gw_engine.json` updated).
  pub engine_updated: bool,
  /// The engine update failed (same value as `PatchInstallProgress::error`).
  /// The patch stays installed and `engine_pin` already points at the new
  /// build, so `get_engine_state` reports `needs_update` and the version card
  /// offers "Update engine" (`set_engine_edition` with the current edition).
  pub engine_error: Option<String>,
}

fn install_log(app: &tauri::AppHandle, message: String) {
  let _ = app.emit(EVT_INSTALL_LOG, message);
}

fn install_progress(app: &tauri::AppHandle, stage: &str, version: &str, file: &str, file_progress: f64, total_progress: f64) {
  install_progress_with_error(app, stage, version, file, file_progress, total_progress, None);
}

fn install_progress_with_error(
  app: &tauri::AppHandle,
  stage: &str,
  version: &str,
  file: &str,
  file_progress: f64,
  total_progress: f64,
  error: Option<String>,
) {
  let _ = app.emit(
    EVT_INSTALL_PROGRESS,
    PatchInstallProgress {
      stage: stage.to_string(),
      version: version.to_string(),
      file: file.to_string(),
      file_progress,
      total_progress,
      error,
    },
  );
}

/// Download one asset with retries and manifest verification
/// (size + sha256 when present). Returns the actual file size.
/// Resumes (stage 9 A12): a paused or interrupted install leaves its files in `.patches/<patch>`, so a complete file is
/// only verified and a partial one continues from its length (the provider stream is checked to line up with it).
pub(crate) async fn download_patch_asset_verified(
  app: &tauri::AppHandle,
  service_files: &Arc<ServiceFiles>,
  api_client: &ApiClient,
  version_name: &str,
  asset_link: &str,
  asset_name: &str,
  total_size: u64,
  expected_sha256: Option<&str>,
  file_path: &Path,
  cancel_tx: &broadcast::Sender<()>,
) -> Result<()> {
  let mut net_retries: u32 = 0;
  let mut verify_retries: u32 = 0;

  loop {
    if cancel_tx.receiver_count() > 0 {
      let mut probe = cancel_tx.subscribe();
      if probe.try_recv().is_ok() {
        install_log(app, "Patch install cancelled.".to_string());
        bail!("USER_CANCELLED");
      }
    }

    let seek = match resume_point(file_path, total_size, expected_sha256, asset_link).await {
      ResumePoint::Done => {
        install_log(app, format!("'{}' is already downloaded — verified, skipping", asset_name));
        return Ok(());
      }
      ResumePoint::From(offset) => {
        install_log(app, format!("Resuming '{}' from byte {}", asset_name, offset));
        Some(offset)
      }
      ResumePoint::Fresh => None,
    };

    match service_files
      .download_blob_to_file(api_client, version_name, asset_link, &total_size, file_path, &seek, cancel_tx.subscribe())
      .await
    {
      Err(e) => {
        net_retries += 1;
        if net_retries > crate::consts::MAX_DOWNLOAD_RETRIES {
          bail!("Download of '{}' failed after {} attempts: {}", asset_name, crate::consts::MAX_DOWNLOAD_RETRIES, e);
        }
        log::warn!("Patch download of '{}' failed (attempt {}/{}): {}", asset_name, net_retries, crate::consts::MAX_DOWNLOAD_RETRIES, e);
        tokio::time::sleep(Duration::from_millis(500)).await;
      }
      Ok(DownloadOutcome::RestartRequired) => {
        // Inconsistent resume state; the partial file was dropped. Retry
        // without spending a network attempt — the next one starts from zero.
        log::warn!("Re-downloading patch asset '{}' from byte 0: resume state was inconsistent", asset_name);
      }
      Ok(DownloadOutcome::ShortRead) => {
        // The stream ended early WITHOUT a cancel signal — a real network
        // error, not a pause. Retry like a network error instead of bailing
        // out as USER_CANCELLED (same fix as the main download worker).
        net_retries += 1;
        if net_retries > crate::consts::MAX_DOWNLOAD_RETRIES {
          bail!("Download of '{}' failed after {} attempts: short read (server closed the connection early)", asset_name, crate::consts::MAX_DOWNLOAD_RETRIES);
        }
        log::warn!("Patch download of '{}' had a short read (attempt {}/{}). Retrying...", asset_name, net_retries, crate::consts::MAX_DOWNLOAD_RETRIES);
        tokio::time::sleep(Duration::from_millis(500)).await;
      }
      Ok(DownloadOutcome::Interrupted) => {
        install_log(app, "Download interrupted.".to_string());
        bail!("USER_CANCELLED");
      }
      Ok(DownloadOutcome::Completed) => {
        match crate::service::download_worker::verify_downloaded_file(file_path, total_size, expected_sha256).await {
          Ok(crate::service::download_worker::VerifyResult::Ok) | Ok(crate::service::download_worker::VerifyResult::Skipped) => return Ok(()),
          Ok(mismatch) => {
            let detail = match &mismatch {
              crate::service::download_worker::VerifyResult::SizeMismatch { expected, actual } => {
                format!("size mismatch: expected {} bytes, got {}", expected, actual)
              }
              crate::service::download_worker::VerifyResult::HashMismatch { expected, actual } => {
                format!("sha256 mismatch: expected {}, got {}", expected, actual)
              }
              _ => unreachable!(),
            };
            verify_retries += 1;
            if verify_retries > crate::consts::MAX_VERIFY_RETRIES {
              bail!("Verify of '{}' failed after {} attempts: {}", asset_name, crate::consts::MAX_VERIFY_RETRIES, detail);
            }
            install_log(app, format!("Verify failed for '{}': {} — re-downloading", asset_name, detail));
            let _ = std::fs::remove_file(file_path);
            let backoff = Duration::from_secs((2u64).saturating_pow(verify_retries.min(4)).min(15));
            tokio::time::sleep(backoff).await;
          }
          Err(e) => {
            verify_retries += 1;
            if verify_retries > crate::consts::MAX_VERIFY_RETRIES {
              bail!("Verify of '{}' errored after retries: {}", asset_name, e);
            }
            log::warn!("Verify of '{}' errored: {}", asset_name, e);
            let _ = std::fs::remove_file(file_path);
            tokio::time::sleep(Duration::from_secs(2)).await;
          }
        }
      }
    }
  }
}

#[derive(Debug, PartialEq)]
enum ResumePoint {
  /// The whole file is on disk and verified.
  Done,
  /// Continue from this byte.
  From(u64),
  /// Download from byte 0 (nothing usable on disk).
  Fresh,
}

/// Where the download of `file_path` continues (stage 9 A12).
///
/// - A `<file>.asset` marker binds the bytes on disk to this asset (its sha256, else its size and link): a leftover
///   of another build of the patch (re-uploaded under the same tag) is dropped instead of being glued to new bytes.
/// - The offset comes from the `.part` sidecar of [`ServiceFiles::download_blob_to_file`] — the bytes known to be on
///   disk; the file is cut to it (a kill can leave a longer tail of zeros). No sidecar — no resume.
/// - A full-size file is done only when it verifies and no `.part` says otherwise.
async fn resume_point(file_path: &Path, total_size: u64, expected_sha256: Option<&str>, asset_link: &str) -> ResumePoint {
  let path = file_path.to_string_lossy().to_string();
  let part_path = format!("{}.part", path);
  let marker_path = format!("{}.asset", path);
  let identity = match expected_sha256 {
    Some(sha) => format!("sha256={}", sha.to_ascii_lowercase()),
    None => format!("size={};url={}", total_size, asset_link),
  };
  let drop_all = || {
    let _ = std::fs::remove_file(file_path);
    let _ = std::fs::remove_file(&part_path);
  };

  let len = tokio::fs::metadata(file_path).await.map(|m| m.len()).unwrap_or(0);
  let same_asset = std::fs::read_to_string(&marker_path).map(|m| m == identity).unwrap_or(false);
  let part: Option<u64> = std::fs::read_to_string(&part_path).ok().and_then(|t| t.trim().parse().ok());

  let point = if len == 0 || !same_asset || total_size == 0 {
    if len > 0 {
      drop_all();
    }
    ResumePoint::Fresh
  } else if len < total_size {
    match part {
      Some(p) if p > 0 && p <= len => {
        if p < len {
          let cut = std::fs::OpenOptions::new().write(true).open(file_path).and_then(|f| f.set_len(p));
          if cut.is_err() {
            drop_all();
            return ResumePoint::Fresh;
          }
        }
        ResumePoint::From(p)
      }
      _ => {
        drop_all();
        ResumePoint::Fresh
      }
    }
  } else if len == total_size && part.is_none_or(|p| p == total_size) {
    use crate::service::download_worker::{VerifyResult, verify_downloaded_file};
    if matches!(verify_downloaded_file(file_path, total_size, expected_sha256).await, Ok(VerifyResult::Ok) | Ok(VerifyResult::Skipped)) {
      return ResumePoint::Done;
    }
    drop_all();
    ResumePoint::Fresh
  } else {
    drop_all();
    ResumePoint::Fresh
  };
  // The bytes that will be written now belong to this asset.
  let _ = std::fs::write(&marker_path, &identity);
  point
}

/// A patch download left on disk by a paused or failed install (stage 9 A12).
#[derive(Debug, Clone, serde::Serialize)]
pub struct PatchPartial {
  pub patch: String,
  /// Bytes already on disk.
  pub bytes: u64,
}

fn installed_path_of(cfg: &AppConfig, version_name: &str) -> Option<String> {
  cfg.installed_versions.values().find(|v| v.name == version_name).map(|v| v.installed_path.clone())
}

/// Patch downloads of a version that can be resumed: non-empty `.patches/<patch>` folders.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn get_patch_partials(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: String) -> Result<Vec<PatchPartial>, String> {
  let Some(installed) = installed_path_of(&*app_config.lock().await, &versionName) else {
    return Ok(vec![]);
  };
  let root = Path::new(&installed).join(".patches");
  let Ok(dirs) = std::fs::read_dir(&root) else { return Ok(vec![]) };
  let mut out = Vec::new();
  for dir in dirs.flatten().filter(|d| d.path().is_dir()) {
    let bytes: u64 = walkdir::WalkDir::new(dir.path())
      .into_iter()
      .flatten()
      .filter(|f| f.file_type().is_file())
      .filter_map(|f| f.metadata().ok().map(|m| m.len()))
      .sum();
    if bytes > 0 {
      out.push(PatchPartial { patch: dir.file_name().to_string_lossy().to_string(), bytes });
    }
  }
  out.sort_by(|a, b| a.patch.cmp(&b.patch));
  Ok(out)
}

/// Drop the downloaded files of a paused patch install (refused while an install of the version runs).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn discard_patch_download(
  cancel_map: tauri::State<'_, UploadCancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
  patchName: String,
) -> Result<(), String> {
  crate::utils::patch_markers::assert_safe_patch_name(&patchName).map_err(|e| e.to_string())?;
  if patchName.starts_with('.') {
    return Err(format!("invalid patch name '{}'", patchName));
  }
  // Hold the install key of the version while deleting: an install cannot start on files being removed.
  let key = format!("patch-install:{}", &versionName);
  {
    let mut map = crate::utils::locks::lock(&cancel_map);
    if map.contains_key(&key) {
      return Err("PATCH_INSTALL_ALREADY_RUNNING".to_string());
    }
    let (tx, _) = broadcast::channel::<()>(1);
    map.insert(key.clone(), tx);
  }
  scopeguard::defer! { crate::utils::locks::lock(&cancel_map).remove(&key); };

  let Some(installed) = installed_path_of(&*app_config.lock().await, &versionName) else {
    return Ok(());
  };
  let root = Path::new(&installed).join(".patches");
  let dir = root.join(&patchName);
  if dir.parent() != Some(root.as_path()) {
    return Err(format!("invalid patch name '{}'", patchName));
  }
  if dir.exists() {
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// Shared helper: resolve the updates repo Project for a release.
// ---------------------------------------------------------------------------

/// Resolves the updates repo for a release name using the current API provider.
///
/// For GitLab-like providers the release group id is needed; for GitHub-like
/// providers the release name is passed directly.
pub async fn resolve_updates_project(
  api_client: &ApiClient,
  release_name: &str,
) -> Result<Project> {
  let api = api_client.current_provider()?;
  if api.is_suppot_subgroups() {
    // GitLab: get_updates_repos_by_name expects the release GROUP id.
    let releases = api.get_releases(false).await?;
    let release = releases
      .iter()
      .find(|r| r.name == release_name)
      .ok_or_else(|| anyhow::anyhow!("Release '{}' not found", release_name))?;
    let repos = api.get_updates_repos_by_name(&release.id.to_string()).await?;
    repos
      .into_iter()
      .next()
      .ok_or_else(|| anyhow::anyhow!("No updates repo found for release '{}'", release_name))
  } else {
    let repos = api.get_updates_repos_by_name(release_name).await?;
    repos
      .into_iter()
      .next()
      .ok_or_else(|| anyhow::anyhow!("No updates repo found for release '{}'", release_name))
  }
}

pub fn project_id_for(api_client: &ApiClient, project: &Project) -> Result<String> {
  let api = api_client.current_provider()?;
  Ok(if api.is_suppot_subgroups() {
    project.id.to_string()
  } else {
    project.name.clone()
  })
}

// ---------------------------------------------------------------------------
// Lightweight auto-check: count available patches without downloading manifests.
// Used at startup for the update badge.
// ---------------------------------------------------------------------------

/// Checks how many patches are available for a version (lightweight: no manifest
/// downloads). Returns `Some(count)` or `None` on error.
pub(crate) async fn check_patches_available(
  api_client: &ApiClient,
  app_config: &Arc<Mutex<AppConfig>>,
  version_name: &str,
) -> Option<usize> {
  let installed_path = {
    let cfg = app_config.lock().await;
    cfg
      .installed_versions
      .values()
      .find(|v| v.name == version_name)
      .map(|v| v.installed_path.clone())
  };
  let installed_count = match installed_path {
    Some(ref p) => read_installed_patches(Path::new(p)).len(),
    None => 0,
  };

  // Try static index first (0 API calls).
  let provider_id = api_client.current_provider().ok()?.id();
  if let Ok(index) = crate::service::index::load_index(provider_id).await {
    if let Some(entry) = index.releases.iter().find(|r| r.path == version_name || r.name == version_name) {
      let total = entry.patches.len();
      log::info!("Auto-check '{}': {} patches from index ({} installed)", version_name, total, installed_count);
      return Some(total.saturating_sub(installed_count));
    }
  }

  // Fallback: original API path.
  let updates_project = match resolve_updates_project(api_client, version_name).await {
    Ok(p) => p,
    Err(e) => {
      log::warn!("Auto-check: cannot resolve updates repo for '{}': {}", version_name, e);
      return None;
    }
  };

  let pid = match project_id_for(api_client, &updates_project) {
    Ok(p) => p,
    Err(_) => return None,
  };

  let api = match api_client.current_provider() {
    Ok(p) => p,
    Err(_) => return None,
  };

  log::info!("Auto-check: querying updates repo '{}' (pid={}) for '{}'", updates_project.name, &pid, version_name);

  let releases = match api.get_repo_releases(&pid).await {
    Ok(r) => {
      log::info!("Auto-check: get_repo_releases returned {} releases for '{}'", r.len(), version_name);
      for rel in &r {
        log::info!("  release: tag='{}' name='{}' assets={}", rel.tag_name, rel.name, rel.assets.len());
      }
      r
    }
    Err(e) => {
      log::warn!("Auto-check: cannot list releases for '{}': {}", version_name, e);
      return None;
    }
  };

  let total = releases.len();
  if total > installed_count {
    Some(total - installed_count)
  } else {
    Some(0)
  }
}

// ---------------------------------------------------------------------------
// get_version_patches
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_version_patches(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
) -> Result<PatchCheckResult, String> {
  let result = get_version_patches_impl(&app, &service, &app_config, &versionName).await;

  match &result {
    Ok(check) => {
      log::info!(
        "get_version_patches '{}': {} patches, {} missing",
        &versionName,
        check.patches.len(),
        check.missing.len()
      );
      let _ = app.emit(EVT_PATCHES_AVAILABLE, (&versionName, check.missing.len()));
    }
    Err(e) => {
      log_full_error(e);
    }
  }

  result.map_err(|e| e.to_string())
}

/// Internal implementation shared by the Tauri command and the auto-check.
pub(crate) async fn get_version_patches_impl(
  app: &tauri::AppHandle,
  service: &tauri::State<'_, Arc<Mutex<Service>>>,
  app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>,
  version_name: &str,
) -> Result<PatchCheckResult> {
  let api_client = {
    let svc = service.lock().await;
    svc.api_client.clone()
  };
  let provider_id = api_client.current_provider()?.id();

  // Find the installed version and read patch markers from disk.
  let installed_set: HashSet<String> = {
    let cfg = app_config.lock().await;
    let v = cfg
      .installed_versions
      .values()
      .find(|v| v.name == version_name)
      .ok_or_else(|| anyhow::anyhow!("Version '{}' not found in installed_versions", version_name))?;
    read_installed_patches(Path::new(&v.installed_path))
      .into_iter()
      .map(|p| p.name)
      .collect()
  };

  // Try the static release index first (0 API calls).
  if let Ok(index) = crate::service::index::load_index(provider_id).await {
    if let Some(entry) = index.releases.iter().find(|r| r.path == version_name || r.name == version_name) {
      log::info!("get_version_patches '{}': loaded {} patches from index", version_name, entry.patches.len());
      let mut found_next = false;
      let mut patches: Vec<PatchInfo> = Vec::new();

      for patch in &entry.patches {
        let is_installed = installed_set.contains(&patch.tag);
        let is_next = !is_installed && !found_next;
        if is_next {
          found_next = true;
        }
        let size: u64 = patch.assets.iter().filter(|a| a.name != MANIFEST_NAME).map(|a| a.size).sum();
        patches.push(PatchInfo {
          name: patch.tag.clone(),
          notes: patch.notes.clone(),
          size: if size > 0 { Some(size) } else { None },
          is_next,
          updated_fields: patch.updated_fields.clone(),
          breaks_saves: patch.breaks_saves,
          published_at: patch.published_at.clone(),
        });
      }

      let missing: Vec<String> = patches.iter().filter(|p| !installed_set.contains(&p.name)).map(|p| p.name.clone()).collect();
      return Ok(PatchCheckResult { patches, missing });
    }
  }

  // Fallback: original API path.
  let updates_project = resolve_updates_project(&api_client, version_name).await?;
  let pid = project_id_for(&api_client, &updates_project)?;

  log::info!("get_version_patches: querying updates repo '{}' (pid={}) for '{}'", updates_project.name, &pid, version_name);

  let releases = api_client.current_provider()?.get_repo_releases(&pid).await?;

  log::info!("get_version_patches: get_repo_releases returned {} releases for '{}'", releases.len(), version_name);
  for rel in &releases {
    log::info!("  release: tag='{}' name='{}' assets={}", rel.tag_name, rel.name, rel.assets.len());
  }

  if releases.is_empty() {
    return Ok(PatchCheckResult {
      patches: vec![],
      missing: vec![],
    });
  }

  let mut sorted_releases = releases;
  sorted_releases.sort_by(|a, b| a.release_date().cmp(b.release_date()));

  let mut found_next = false;
  let mut patches: Vec<PatchInfo> = Vec::new();

  for release in &sorted_releases {
    let name = release.tag_name.clone();
    let is_installed = installed_set.contains(&name);
    let is_next = !is_installed && !found_next;
    if is_next {
      found_next = true;
    }

    let size: Option<u64> = {
      let total: u64 = release
        .assets
        .iter()
        .filter(|a| a.name != MANIFEST_NAME)
        .filter_map(|a| a.size)
        .sum();
      if total > 0 { Some(total) } else { None }
    };

    // Unlike `updated_fields`, the save-breaking flag must not silently
    // default to false here: a missed warning on a save-breaking patch is
    // exactly the problem this flag exists for. Pull the manifest (one
    // request) for the one patch the player can actually install next; the
    // rest of the chain is not installable until its turn, and installed
    // patches no longer matter.
    let breaks_saves = if is_next {
      let manifest_asset = release.assets.iter().find(|a| a.name == MANIFEST_NAME);
      match manifest_asset {
        Some(a) => match download_manifest(&api_client, &a.download_link).await {
          Ok(m) => m.breaks_saves,
          Err(e) => {
            log::warn!(
              "get_version_patches: cannot fetch manifest of next patch '{}': {} — assuming it does not break saves",
              &name,
              e
            );
            false
          }
        },
        None => false,
      }
    } else {
      false
    };

    patches.push(PatchInfo {
      name,
      notes: release.body.clone(),
      size,
      is_next,
      updated_fields: Vec::new(),
      breaks_saves,
      published_at: Some(release.release_date().to_string()).filter(|d| !d.is_empty()),
    });
  }

  let missing: Vec<String> = patches.iter().filter(|p| !installed_set.contains(&p.name)).map(|p| p.name.clone()).collect();

  Ok(PatchCheckResult { patches, missing })
}

/// Downloads and parses a manifest.json from a release asset URL.
pub(crate) async fn download_manifest(api_client: &ApiClient, url: &str) -> Result<ReleaseManifest> {
  let api = api_client.current_provider()?;
  let (stream, _stream_start) = api.get_blob_by_url_stream(url, &None).await?;
  let bytes = stream
    .fold(Vec::new(), |mut acc, chunk| async {
      if let Ok(data) = chunk {
        acc.extend_from_slice(&data);
      }
      acc
    })
    .await;
  let manifest: ReleaseManifest = serde_json::from_slice(&bytes)?;
  Ok(manifest)
}

// ---------------------------------------------------------------------------
// start_install_patch
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn start_install_patch(
  app: tauri::AppHandle,
  cancel_map: tauri::State<'_, UploadCancelMap>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service_files: tauri::State<'_, Arc<ServiceFiles>>,
  service_unpack: tauri::State<'_, Arc<ServiceUnpacker>>,
  versionName: String,
  patchName: String,
) -> Result<PatchInstallResult, String> {
  // Guard: only one install per version at a time.
  let cancel_key = format!("patch-install:{}", &versionName);
  if crate::utils::locks::lock(&cancel_map).contains_key(&cancel_key) {
    return Err("PATCH_INSTALL_ALREADY_RUNNING".to_string());
  }
  let (cancel_tx, _) = broadcast::channel::<()>(1);
  crate::utils::locks::lock(&cancel_map).insert(cancel_key.clone(), cancel_tx.clone());
  scopeguard::defer! { crate::utils::locks::lock(&cancel_map).remove(&cancel_key); };

  // Not while the engine of this version is being changed, downloaded or
  // verified (fixes plan §1.6). Checked after our own key is registered, so
  // an engine operation started from now on sees the install and refuses.
  // A running game is not a reason: it may be another version.
  let skip = [BusyKind::PatchInstall, BusyKind::Game];
  if let Some(reason) = crate::handlers::engine::version_busy_reason(&app, &versionName, &skip).await {
    log::warn!("start_install_patch '{}': refused, {}", &versionName, reason);
    return Err(reason.to_string());
  }

  let result = start_install_patch_inner(
    &app,
    &cancel_tx,
    &service,
    &app_config,
    &service_files,
    &service_unpack,
    &versionName,
    &patchName,
  )
  .await;

  if let Err(ref e) = result {
    log_full_error(e);
  }

  result.map_err(|e| e.to_string())
}

async fn start_install_patch_inner(
  app: &tauri::AppHandle,
  cancel_tx: &broadcast::Sender<()>,
  service: &tauri::State<'_, Arc<Mutex<Service>>>,
  app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service_files: &tauri::State<'_, Arc<ServiceFiles>>,
  service_unpack: &tauri::State<'_, Arc<ServiceUnpacker>>,
  version_name: &str,
  patch_name: &str,
) -> Result<PatchInstallResult> {
  // The tag comes from the updates repo and is used below as a path component
  // (`.patches/<tag>/`, `<tag>.manifest.json`, the marker, the settings
  // fragment). Reject a bad one here, before anything is downloaded or
  // unpacked — the later guards would only fire once the archives were
  // already extracted into the game folder.
  crate::utils::patch_markers::assert_safe_patch_name(patch_name)?;

  let api_client = {
    let svc = service.lock().await;
    svc.api_client.clone()
  };
  let api = api_client.current_provider()?;
  let provider_id = api.id().to_string();

  // Find version and read installed patches from marker files.
  let installed_path = {
    let cfg = app_config.lock().await;
    cfg
      .installed_versions
      .values()
      .find(|v| v.name == version_name)
      .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", version_name))?
      .installed_path
      .clone()
  };
  let last_installed_patch = read_installed_patches(Path::new(&installed_path))
    .last()
    .map(|p| p.name.clone());

  // Resolve updates repo and find the target release.
  let updates_project = resolve_updates_project(&api_client, version_name).await?;
  let pid = project_id_for(&api_client, &updates_project)?;

  let releases = api.get_repo_releases(&pid).await?;
  let release = releases
    .iter()
    .find(|r| r.tag_name == patch_name)
    .ok_or_else(|| anyhow::anyhow!("Patch '{}' not found in updates repo", patch_name))?
    .clone();

  // Download and validate manifest.
  let manifest_asset = release
    .assets
    .iter()
    .find(|a| a.name == MANIFEST_NAME)
    .ok_or_else(|| anyhow::anyhow!("Patch '{}' has no manifest.json", patch_name))?
    .clone();

  let manifest = download_manifest(&api_client, &manifest_asset.download_link).await?;

  // Validate chain: base_patch must match the last installed patch.
  let expected_base = manifest.base_patch.as_deref().unwrap_or("");
  let actual_base = last_installed_patch.as_deref().unwrap_or("");
  if expected_base != actual_base {
    bail!(
      "Patch chain mismatch: patch '{}' expects base '{}', but last installed is '{}'",
      patch_name,
      expected_base,
      actual_base
    );
  }

  install_log(app, format!("Installing patch '{}' for version '{}' ...", patch_name, version_name));

  // Prepare download directory.
  let patches_dir = Path::new(&installed_path).join(".patches").join(patch_name);
  std::fs::create_dir_all(&patches_dir).context("create patch download dir")?;

  let version_name_owned = version_name.to_string();

  // Download data assets. Manifest v2 entries carry kind = zip/raw/manifest;
  // legacy manifests have no kind — the "data" prefix filter still applies.
  let data_assets: Vec<_> = release
    .assets
    .iter()
    .filter(|a| a.name != MANIFEST_NAME)
    .filter(|a| {
      let kind = manifest.files.iter().find(|f| f.name == a.name).map(|f| f.kind);
      match kind {
        Some(crate::handlers::dto::ManifestFileKind::Manifest) => false,
        Some(_) => true,
        None => a.name.starts_with("data"),
      }
    })
    .collect();

  let grand_total: u64 = data_assets.iter().filter_map(|a| a.size).sum();
  let mut downloaded_total: u64 = 0;

  // Announce the download stage immediately (0%) so the frontend can render
  // the progress bar as soon as the install reaches the download phase,
  // rather than only after the first archive finishes. The byte-level fill
  // is driven by "download-speed-status" events emitted from ServiceFiles.
  install_progress(app, "download", &version_name_owned, "", 0.0, 0.0);

  for (i, asset) in data_assets.iter().enumerate() {
    let file_path = patches_dir.join(&asset.name);
    let total_size = asset.size.unwrap_or(0);

    // For GitLab: fetch size via HEAD if not available.
    let actual_size = if total_size == 0 {
      api.get_file_content_size(&asset.download_link).await.unwrap_or(0)
    } else {
      total_size
    };

    install_log(
      app,
      format!("Downloading {} ({}/{})", &asset.name, i + 1, data_assets.len()),
    );

    let file_name = asset.name.clone();
    let expected_sha = manifest
      .files
      .iter()
      .find(|f| f.name == asset.name)
      .and_then(|f| f.sha256.clone());

    // Size/hash-verified download with retries; on terminal failure the
    // install aborts (a partially applied patch is not acceptable).
    if let Err(e) = download_patch_asset_verified(
      app,
      service_files.inner(),
      &api_client,
      version_name,
      &asset.download_link,
      &asset.name,
      actual_size,
      expected_sha.as_deref(),
      &file_path,
      cancel_tx,
    )
    .await
    {
      let msg = format!("Failed to download '{}': {}", &asset.name, e);
      install_log(app, msg.clone());
      install_progress(app, "error", &version_name_owned, &asset.name, 0.0, 0.0);
      return Err(anyhow::anyhow!("{}", msg));
    }

    downloaded_total += actual_size;
    let _ = app.emit(
      EVT_INSTALL_PROGRESS,
      PatchInstallProgress {
        stage: "download".to_string(),
        version: version_name_owned.clone(),
        file: file_name,
        file_progress: 100.0,
        total_progress: if grand_total > 0 {
          (downloaded_total as f64 / grand_total as f64) * 50.0
        } else {
          50.0
        },
        error: None,
      },
    );
  }

  // Apply the archives: zip → unpack, raw → copy to install/<target>.
  install_log(app, "Unpacking archives ...".to_string());
  let mut unpack_progress = 0u32;
  let total_archives = data_assets.len() as u32;
  let svc = service_unpack.inner().clone();

  for asset in &data_assets {
    let archive_path = patches_dir.join(&asset.name);
    let entry = manifest.files.iter().find(|f| f.name == asset.name);
    let kind = entry.map(|f| f.kind).unwrap_or(crate::handlers::dto::ManifestFileKind::Zip);
    let target = entry.and_then(|f| f.target.clone());
    let unpack_name = asset.name.clone();
    let svc = svc.clone();
    let vn = version_name_owned.clone();

    let extract_to = match kind {
      crate::handlers::dto::ManifestFileKind::Raw => {
        let rel = target.as_deref().filter(|t| !t.is_empty()).unwrap_or(&asset.name).replace('\\', "/");
        if let Err(e) = crate::utils::paths::assert_relative_target(&rel) {
          let msg = format!("Invalid target for raw file '{}': {}", &asset.name, e);
          install_log(app, msg.clone());
          install_progress(app, "error", &vn, &asset.name, 0.0, 0.0);
          return Err(anyhow::anyhow!("{}", msg));
        }
        PathBuf::from(&installed_path).join(&rel)
      }
      _ => PathBuf::from(&installed_path),
    };

    let extract_result = match kind {
      crate::handlers::dto::ManifestFileKind::Raw => {
        let dest = extract_to.clone();
        tokio::task::spawn_blocking(move || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
          if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
          }
          match std::fs::rename(&archive_path, &dest) {
            Ok(()) => Ok(()),
            Err(_) => {
              std::fs::copy(&archive_path, &dest)?;
              std::fs::remove_file(&archive_path)?;
              Ok(())
            }
          }
        })
        .await
        .map_err(|e| anyhow::anyhow!("Raw file move task failed: {}", e))?
        .map_err(|e| anyhow::anyhow!("Raw file move failed: {}", e))
      }
      _ => {
        let dest = extract_to.clone();
        let archive = archive_path.clone();
        // Patch archives are mod content — no engine denylist.
        tokio::task::spawn_blocking(move || svc.extract_zip(&vn, &unpack_name, &archive, &dest, false))
          .await
          .map_err(|e| anyhow::anyhow!("Unpack task failed: {}", e))?
          .map_err(|e| anyhow::anyhow!("Extract failed: {}", e))
      }
    };

    if let Err(e) = extract_result {
      let msg = format!("Failed to apply '{}': {}", &asset.name, e);
      install_log(app, msg.clone());
      install_progress(app, "error", &version_name_owned, &asset.name, 0.0, 0.0);
      return Err(anyhow::anyhow!("{}", msg));
    }

    unpack_progress += 1;
    let _ = app.emit(
      EVT_INSTALL_PROGRESS,
      PatchInstallProgress {
        stage: "unpack".to_string(),
        version: version_name_owned.clone(),
        file: asset.name.clone(),
        file_progress: 100.0,
        total_progress: 50.0 + (unpack_progress as f64 / total_archives.max(1) as f64) * 40.0,
        error: None,
      },
    );
  }

  // Delete files listed in deleted_files (after successful unpack — atomicity).
  install_log(app, "Deleting removed files ...".to_string());
  for (idx, rel_path) in manifest.deleted_files.iter().enumerate() {
    // Guard against path traversal.
    let normalized = rel_path.replace('\\', "/");
    if normalized.contains("..") {
      log::warn!("Skipping deleted_file with '..': {}", rel_path);
      continue;
    }

    let abs_path = Path::new(&installed_path).join(rel_path);
    if abs_path.exists() {
      if let Err(e) = std::fs::remove_file(&abs_path) {
        install_log(app, format!("Warning: cannot delete '{}': {}", rel_path, e));
      }
    } else {
      install_log(app, format!("Note: '{}' already absent", rel_path));
    }

    let _ = app.emit(
      EVT_INSTALL_PROGRESS,
      PatchInstallProgress {
        stage: "delete".to_string(),
        version: version_name_owned.clone(),
        file: rel_path.clone(),
        file_progress: 100.0,
        total_progress: 90.0 + (idx as f64 / manifest.deleted_files.len().max(1) as f64) * 10.0,
        error: None,
      },
    );
  }

  // Faction-editor settings the patch carries, if any. The fragment was just
  // unpacked into `appdata/patches` like any other patch file; validate it now
  // so a corrupted one never reaches the "apply settings" dialog. A bad
  // fragment is dropped with a warning — it must not fail the patch install.
  let (fe_fields, fe_fragment) = {
    let fragment_name = crate::service::faction_patch::fragment_file_name(patch_name);
    let fragment_path = crate::utils::patch_markers::patches_dir(Path::new(&installed_path)).join(&fragment_name);
    match crate::service::faction_patch::read_fragment(&fragment_path) {
      Ok(Some(fragment)) => {
        install_log(app, format!("Patch carries {} faction editor setting(s)", fragment.fields.len()));
        (fragment.fields, Some(fragment_name))
      }
      Ok(None) => {
        // The manifest advertising props while the archive carries no fragment
        // means the two were not produced by the same pack run — a hand-mixed
        // release. Nothing to apply either way, but say so: without this the
        // only symptom is a missing "apply settings" button.
        if !manifest.updated_fields.is_empty() {
          log::warn!(
            "patch_install: manifest of '{}' lists {} faction editor prop(s) but the archive carries no fragment at {:?}",
            patch_name,
            manifest.updated_fields.len(),
            fragment_path
          );
          install_log(
            app,
            format!(
              "Manifest lists {} faction editor setting(s), but the archive carries none — manifest.json and data*.zip come from different builds. Re-upload the patch.",
              manifest.updated_fields.len()
            ),
          );
        }
        (Vec::new(), None)
      }
      Err(e) => {
        log::warn!("patch_install: ignoring invalid faction editor fragment {:?}: {}", fragment_path, e);
        install_log(app, format!("Faction editor settings of this patch are invalid and were skipped: {}", e));
        let _ = std::fs::remove_file(&fragment_path);
        (Vec::new(), None)
      }
    }
  };

  // Record the patch as installed via marker file.
  write_patch_marker(Path::new(&installed_path), &InstalledPatch {
    name: patch_name.to_string(),
    provider_id,
    installed_at: Some(chrono::Local::now().to_rfc3339()),
    notes: release.body.clone(),
    fe_fields,
    fe_fragment,
    fe_applied_at: None,
  })?;

  // Keep the patch manifest next to the markers: "Verify integrity" uses it
  // as the hash reference for files replaced by later patches (stage 4.1).
  // Only the inner dir with the downloaded archives is removed.
  {
    let manifest_dir = Path::new(&installed_path).join(".patches");
    let _ = std::fs::create_dir_all(&manifest_dir);
    let manifest_file = manifest_dir.join(format!("{}.manifest.json", patch_name));
    match serde_json::to_string_pretty(&manifest) {
      Ok(json) => {
        if let Err(e) = std::fs::write(&manifest_file, json) {
          log::warn!("Cannot save patch manifest {:?}: {}", manifest_file, e);
        }
      }
      Err(e) => log::warn!("Cannot serialize patch manifest: {}", e),
    }
  }

  // Cleanup: remove the patch download dir on success.
  if let Err(e) = std::fs::remove_dir_all(&patches_dir) {
    log::warn!("Cannot remove patch dir {:?}: {}", patches_dir, e);
  }

  install_log(app, format!("Patch '{}' installed successfully!", patch_name));

  // The patch is fully applied and recorded above; the engine step comes
  // last and never rolls it back (a failure only shows as "needs update").
  let mut result = PatchInstallResult::default();
  if let Some(pin) = manifest.engine.as_ref().map(|p| p.version.trim()).filter(|v| !v.is_empty()) {
    result.engine_version = Some(pin.to_string());
    match update_engine_for_patch(app, service.inner(), app_config.inner(), version_name, pin, cancel_tx).await {
      Ok(changed) => result.engine_updated = changed,
      Err(code) => result.engine_error = Some(code),
    }
  }

  install_progress_with_error(app, "done", &version_name_owned, "", 100.0, 100.0, result.engine_error.clone());
  Ok(result)
}

/// Engine step of a patch install (fixes plan §1.1): the patch pins engine
/// build `pin`. `apply_engine_pin` records the pin first, then, under the
/// `engine:<name>` lock registered with the install's own `cancel_tx` (so
/// "cancel patch install" stops the engine download too):
/// - Windows + release (flat `bin/`): the binaries came with this patch —
///   nothing is downloaded except the symbols of the new build when the
///   player had symbols; `bin/.gw_engine.json` moves to `pin`;
/// - other editions / OSes: the engine of `pin` is downloaded into the
///   edition dir (atomic swap), plus symbols when there were any.
///
/// Patches are installed one per `start_install_patch` call (the frontend
/// installs the chain one by one), so this runs once per engine-pinning
/// patch; a dir already at `pin` is not downloaded again.
///
/// Returns whether the engine dir changed, or the error for the player (§2
/// code or text).
async fn update_engine_for_patch(
  app: &tauri::AppHandle,
  service: &Arc<Mutex<Service>>,
  app_config: &Arc<Mutex<AppConfig>>,
  version_name: &str,
  pin: &str,
  cancel_tx: &broadcast::Sender<()>,
) -> std::result::Result<bool, String> {
  install_log(app, format!("Updating the engine to {} ...", pin));
  install_progress(app, "engine", version_name, pin, 0.0, 100.0);
  match crate::handlers::engine::apply_engine_pin(app, service, app_config, version_name, pin, cancel_tx).await {
    Ok(outcome) => {
      if outcome.changed {
        install_log(app, format!("Engine updated to {}", pin));
      } else {
        install_log(app, format!("Engine {} is already installed", pin));
      }
      install_progress(app, "engine", version_name, pin, 100.0, 100.0);
      Ok(outcome.changed)
    }
    Err(e) => {
      log_full_error(&e);
      let code = crate::handlers::engine::engine_error_string(&e);
      log::warn!("patch_install: engine update to '{}' for '{}' failed: {}", pin, version_name, &code);
      install_log(
        app,
        format!("Engine update to {} failed: {}. The patch is installed; use \"Update engine\" in the version card to retry.", pin, &code),
      );
      install_progress_with_error(app, "engine", version_name, pin, 100.0, 100.0, Some(code.clone()));
      Err(code)
    }
  }
}

// ---------------------------------------------------------------------------
// cancel_install_patch
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn cancel_install_patch(
  cancel_map: tauri::State<'_, UploadCancelMap>,
  versionName: String,
) -> Result<(), String> {
  let key = format!("patch-install:{}", &versionName);
  if let Some(tx) = crate::utils::locks::lock(&cancel_map).get(&key) {
    let _ = tx.send(());
  }
  Ok(())
}

#[cfg(test)]
mod resume_tests {
  use super::*;

  const LINK: &str = "https://example/data.zip";

  fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("gw_patch_resume_{}_{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("data.zip")
  }
  fn side(f: &Path, ext: &str) -> String {
    format!("{}.{}", f.to_string_lossy(), ext)
  }
  fn marker(f: &Path, identity: &str) {
    std::fs::write(side(f, "asset"), identity).unwrap();
  }

  #[tokio::test]
  async fn a_partial_file_resumes_from_its_part_sidecar() {
    let f = tmp("partial");
    std::fs::write(&f, vec![1u8; 40]).unwrap();
    std::fs::write(side(&f, "part"), "40").unwrap();
    marker(&f, &format!("size=100;url={}", LINK));
    assert_eq!(resume_point(&f, 100, None, LINK).await, ResumePoint::From(40));
  }

  #[tokio::test]
  async fn a_tail_beyond_the_sidecar_is_cut() {
    let f = tmp("tail");
    std::fs::write(&f, vec![1u8; 40]).unwrap();
    std::fs::write(side(&f, "part"), "30").unwrap();
    marker(&f, &format!("size=100;url={}", LINK));
    assert_eq!(resume_point(&f, 100, None, LINK).await, ResumePoint::From(30));
    assert_eq!(std::fs::metadata(&f).unwrap().len(), 30);
  }

  #[tokio::test]
  async fn no_sidecar_or_another_asset_starts_fresh() {
    let f = tmp("nopart");
    std::fs::write(&f, vec![1u8; 40]).unwrap();
    marker(&f, &format!("size=100;url={}", LINK));
    assert_eq!(resume_point(&f, 100, None, LINK).await, ResumePoint::Fresh);
    assert!(!f.exists());

    std::fs::write(&f, vec![1u8; 40]).unwrap();
    std::fs::write(side(&f, "part"), "40").unwrap();
    marker(&f, "sha256=00");
    assert_eq!(resume_point(&f, 100, Some("ab"), LINK).await, ResumePoint::Fresh, "another build of the asset");
    assert!(!f.exists());
    assert_eq!(std::fs::read_to_string(side(&f, "asset")).unwrap(), "sha256=ab", "the marker follows the new download");
  }

  #[tokio::test]
  async fn nothing_on_disk_starts_fresh() {
    let f = tmp("none");
    assert_eq!(resume_point(&f, 100, None, LINK).await, ResumePoint::Fresh);
  }

  #[tokio::test]
  async fn a_complete_verified_file_is_done() {
    let f = tmp("done");
    std::fs::write(&f, b"hello").unwrap();
    // sha256("hello")
    let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    marker(&f, &format!("sha256={}", sha));
    assert_eq!(resume_point(&f, 5, Some(sha), LINK).await, ResumePoint::Done);
    assert!(f.exists());
  }

  #[tokio::test]
  async fn a_full_size_file_with_a_wrong_hash_is_dropped() {
    let f = tmp("badhash");
    std::fs::write(&f, b"hello").unwrap();
    let sha = "0".repeat(64);
    marker(&f, &format!("sha256={}", sha));
    assert_eq!(resume_point(&f, 5, Some(&sha), LINK).await, ResumePoint::Fresh);
    assert!(!f.exists());
  }

  #[tokio::test]
  async fn a_bigger_file_or_an_unknown_size_is_dropped() {
    let f = tmp("bigger");
    std::fs::write(&f, vec![1u8; 200]).unwrap();
    marker(&f, &format!("size=100;url={}", LINK));
    assert_eq!(resume_point(&f, 100, None, LINK).await, ResumePoint::Fresh);
    assert!(!f.exists());
    std::fs::write(&f, vec![1u8; 10]).unwrap();
    assert_eq!(resume_point(&f, 0, None, LINK).await, ResumePoint::Fresh);
    assert!(!f.exists());
  }
}
