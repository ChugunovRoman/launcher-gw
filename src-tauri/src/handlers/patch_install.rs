use std::collections::HashSet;
use std::path::Path;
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
use crate::providers::dto::{Project, RepoReleaseAsset, RepoReleaseInfo};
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

fn check_cancelled(rx: &mut broadcast::Receiver<()>) -> Result<()> {
  if !matches!(rx.try_recv(), Err(broadcast::error::TryRecvError::Empty)) {
    bail!("USER_CANCELLED");
  }
  Ok(())
}

fn bad_request(error: &anyhow::Error) -> bool {
  error.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status) == Some(reqwest::StatusCode::BAD_REQUEST)
}

// A different mirror is safe only when its index identifies the same bytes.
// Never send provider credentials to a URL belonging to another service.
fn alternate_patch_url(
  entry: &crate::service::index::ReleaseIndexEntry, provider: &str, tag: &str,
  file: &str, size: u64, hash: &str,
) -> Option<String> {
  if !crate::service::addon_catalog::is_sha256(hash) { return None; }
  let patch = entry.patches.iter().find(|p| p.tag == tag)?;
  let release = indexed_patch(patch)?;
  release.assets.into_iter().find(|a| a.name == file && a.size == Some(size)
    && a.sha256.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(hash))
    && crate::providers::owns_provider_url(provider, &a.download_link)).map(|a| a.download_link)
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
  patch_tag: &str,
  asset_link: &str,
  asset_name: &str,
  total_size: u64,
  expected_sha256: Option<&str>,
  file_path: &Path,
  cancel_tx: &broadcast::Sender<()>,
  cancel_rx: &mut broadcast::Receiver<()>,
) -> Result<()> {
  let mut alternate: Option<(ApiClient, String)> = None;
  let mut net_retries: u32 = 0;
  let mut verify_retries: u32 = 0;
  let mut furthest_offset = 0;
  let part_path = format!("{}.part", file_path.display());

  for _ in 0..crate::consts::MAX_DOWNLOAD_ATTEMPTS_PER_FILE {
    check_cancelled(cancel_rx)?;
    let (client, link) = alternate.as_ref().map(|(c, u)| (c, u.as_str())).unwrap_or((api_client, asset_link));
    let seek = match resume_point(file_path, total_size, expected_sha256, link).await {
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

    furthest_offset = furthest_offset.max(seek.unwrap_or(0));
    let attempt_rx = cancel_tx.subscribe();
    check_cancelled(cancel_rx)?;
    match service_files
      .download_blob_to_file(client, version_name, link, &total_size, file_path, &seek, attempt_rx)
      .await
    {
      Err(e) if bad_request(&e) && alternate.is_none() && expected_sha256.is_some() => {
        let current = api_client.current_provider()?.id();
        let other = match current {
          crate::consts::GITHUB_PID => crate::consts::GITLAB_PID,
          crate::consts::GITLAB_PID => crate::consts::GITHUB_PID,
          _ => return Err(e),
        };
        let index = tokio::select! {
          _ = cancel_rx.recv() => bail!("USER_CANCELLED"),
          result = crate::service::index::load_index(other) => result,
        };
        let url = index.ok().and_then(|idx| {
          let entry = idx.releases.iter().find(|r| r.name == version_name || r.path == version_name)?;
          alternate_patch_url(entry, other, patch_tag, asset_name, total_size, expected_sha256?)
        });
        let Some(url) = url else { return Err(e.context(format!("{current}: no matching archive on {other}"))); };
        let mut fallback = api_client.clone();
        fallback.set_current_provider(other)?;
        install_log(app, format!("{current}: HTTP 400 for {asset_name} at byte {}. Retrying via {other}", seek.unwrap_or(0)));
        alternate = Some((fallback, url));
        net_retries = 0;
      }
      Err(e) if e.is::<std::io::Error>() || e.is::<crate::providers::Gitlab::rate_limit::RateLimitExceeded>() => return Err(e),
      failure @ (Err(_) | Ok(DownloadOutcome::RestartRequired | DownloadOutcome::ShortRead)) => {
        let detail = failure.err().map(|e| e.to_string()).unwrap_or_else(|| "incomplete response".into());
        let after = crate::service::download_worker::read_part_offset(&part_path).await;
        net_retries = crate::service::download_worker::next_net_retries(net_retries, furthest_offset, after);
        furthest_offset = furthest_offset.max(after);
        if net_retries > crate::consts::MAX_DOWNLOAD_RETRIES {
          bail!("Patch download '{}' stalled after {} attempts: {}", asset_name, net_retries, detail);
        }
        log::warn!("Patch download '{}' interrupted at {}/{}: {}", asset_name, after, total_size, detail);
        tokio::select! {
          _ = cancel_rx.recv() => bail!("USER_CANCELLED"),
          _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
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
            crate::service::download_worker::discard_corrupt(file_path, Path::new(&part_path)).await?;
            furthest_offset = 0;
            net_retries = 0;
            verify_retries += 1;
            if verify_retries >= crate::consts::MAX_VERIFY_ATTEMPTS {
              bail!("Verify of '{}' failed after {} attempts: {}", asset_name, crate::consts::MAX_VERIFY_ATTEMPTS, detail);
            }
            install_log(app, format!("Verify failed for '{}': {} — re-downloading", asset_name, detail));
            let backoff = Duration::from_secs((2u64).saturating_pow(verify_retries.min(4)).min(15));
            tokio::select! {
              _ = cancel_rx.recv() => bail!("USER_CANCELLED"),
              _ = tokio::time::sleep(backoff) => {}
            }
          }
          Err(e) => {
            verify_retries += 1;
            if verify_retries >= crate::consts::MAX_VERIFY_ATTEMPTS {
              bail!("Verify of '{}' errored after retries: {}", asset_name, e);
            }
            log::warn!("Verify of '{}' errored: {}", asset_name, e);
            tokio::select! {
              _ = cancel_rx.recv() => bail!("USER_CANCELLED"),
              _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
          }
        }
      }
    }
  }
  bail!("Download attempt limit reached for '{}'", asset_name)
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
  crate::utils::paths::check_install_path(Path::new(&installed), &Path::new(".patches").join(&patchName)).map_err(|e| e.to_string())?;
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

pub(super) fn needs_build(root: &Path, tag: &str) -> bool {
  crate::service::pack_snapshot::installed_dev(root).is_none_or(|old| old.as_str() < tag)
}

// A patch published to the pre-rolling Dev channel also carries a dated
// snapshot. Accept it only as part of the installed and indexed legacy chain.
fn legacy_dev_tip(game: &Path, entry: &crate::service::index::ReleaseIndexEntry) -> bool {
  if !crate::service::pack_snapshot::dev_channel(&entry.tag) || entry.rolling_tag().is_some() { return false; }
  let Some(local) = crate::service::pack_snapshot::installed_dev(game) else { return false; };
  let patches = read_installed_patches(game);
  patches.last().is_some_and(|p| p.name == local)
    && patches.len() <= entry.patches.len()
    && patches.iter().zip(&entry.patches).all(|(a,b)| a.name == b.tag)
}

/// The full build and its patches share one monotonic Dev tag space.
/// Never mix an older mirror's chain into a newer local installation.
fn dev_base_needed(game: &Path, entry: &crate::service::index::ReleaseIndexEntry) -> Result<bool> {
  let base = entry.rolling_tag().context("STALE_DEV_BUILD")?;
  let Some(local) = crate::service::pack_snapshot::installed_dev(game) else { return Ok(true); };
  if local.as_str() < base { return Ok(true); }
  let installed = read_installed_patches(game);
  if installed.len() > entry.patches.len()
    || !installed.iter().zip(&entry.patches).all(|(a,b)| a.name == b.tag)
    || installed.last().map(|p| p.name.as_str()).unwrap_or(base) != local {
    bail!("STALE_DEV_BUILD");
  }
  Ok(false)
}

#[test]
fn dev_legacy_then_full_then_next_patch() {
  let game = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
  let _clean = scopeguard::guard(&game, |p| { let _ = std::fs::remove_dir_all(p); });
  let marker = game.join(crate::service::pack_snapshot::MARKER);
  std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
  let stamp = |tag: &str| std::fs::write(&marker, format!("[release]\ntag = {tag}\n")).unwrap();
  let install = |tag: &str| write_patch_marker(&game, &serde_json::from_value(serde_json::json!({"name": tag})).unwrap()).unwrap();
  let mut entry: crate::service::index::ReleaseIndexEntry = serde_json::from_value(serde_json::json!({
    "name": "Global War Dev", "path": "Global-War-Dev", "tag":"Global-War-Dev", "manifest":"manifest.json",
    "patches":[{"tag":"0.5.5-patch5"},{"tag":"2026.12.31-Dev.120000001","base_patch":"0.5.5-patch5"}]
  })).unwrap();
  install("0.5.5-patch5");
  install("2026.12.31-Dev.120000001");
  stamp("2026.12.31-Dev.120000001");
  assert!(legacy_dev_tip(&game, &entry));
  entry.snapshot_tag = Some("2026.12.31-Dev.120000002".to_owned());
  entry.patches = vec![serde_json::from_value(serde_json::json!({"tag":"2026.12.31-Dev.120000003"})).unwrap()];
  assert!(dev_base_needed(&game, &entry).unwrap());
  for patch in read_installed_patches(&game) {
    std::fs::remove_file(crate::utils::patch_markers::marker_path(&game, &patch.name).unwrap()).unwrap();
  }
  stamp("2026.12.31-Dev.120000002");
  assert!(!dev_base_needed(&game, &entry).unwrap());
  install("2026.12.31-Dev.120000003");
  stamp("2026.12.31-Dev.120000003");
  assert!(!dev_base_needed(&game, &entry).unwrap());
  entry.patches.clear();
  assert!(dev_base_needed(&game, &entry).is_err());
}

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
  let has_build = installed_path.as_deref().is_some_and(|p| crate::service::pack_snapshot::installed_dev(Path::new(p)).is_some());
  let installed_count = match installed_path {
    Some(ref p) => read_installed_patches(Path::new(p)).len(),
    None => 0,
  };

  // Try static index first (0 API calls).
  let provider_id = api_client.current_provider().ok()?.id();
  if let Ok(index) = crate::service::index::load_index(provider_id).await {
    if let Some(entry) = index.releases.iter().find(|r| r.path == version_name || r.name == version_name) {
      if entry.rolling_tag().is_some() {
        let new_base = dev_base_needed(Path::new(installed_path.as_ref()?), entry).ok()?;
        return Some(if new_base { 1 + entry.patches.len() } else { entry.patches.len().saturating_sub(installed_count) });
      }
      if has_build && !legacy_dev_tip(Path::new(installed_path.as_ref()?), entry) { return None; }
      let total = entry.patches.len();
      log::info!("Auto-check '{}': {} patches from index ({} installed)", version_name, total, installed_count);
      return Some(total.saturating_sub(installed_count));
    }
  }

  if has_build { return None; }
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

// A partial sum makes multi-part patches look smaller than they are.
fn payload_size(mut sizes: impl Iterator<Item = u64>) -> Option<u64> {
  let total = sizes.try_fold(0u64, |sum, n| if n == 0 { None } else { sum.checked_add(n) })?;
  (total > 0).then_some(total)
}

fn manifest_size(m: &ReleaseManifest) -> Option<u64> {
  let payload = m.files.iter().filter(|f| f.name != MANIFEST_NAME && f.kind != crate::handlers::dto::ManifestFileKind::Manifest);
  payload_size(payload.map(|f| f.size)).or_else(|| (m.compressed_size > 0).then_some(m.compressed_size))
}

const PATCH_MANIFEST_LIMIT: u64 = 16 * 1024 * 1024;

// Older GitLab indexes list every payload with size 0. Only the detailed
// patch list needs these sizes. Keep the startup badge free of extra requests
// and bound the whole lookup so an unavailable CDN cannot block installation.
async fn fill_patch_sizes(patches: &mut [PatchInfo], pending: Vec<(usize, String)>) {
  use crate::utils::http_cache::{SHARED_CLIENT, fetch_capped};
  let mut requests = futures_util::stream::iter(pending)
    .map(|(i, url)| async move {
      let ttl = Duration::from_secs(crate::consts::CACHE_TTL_RAW_FILE_SECS);
      let body = fetch_capped(&SHARED_CLIENT, &url, Some(ttl), PATCH_MANIFEST_LIMIT).await.ok()?;
      let manifest: ReleaseManifest = serde_json::from_slice(&body.bytes).ok()?;
      Some((i, manifest))
    })
    .buffer_unordered(3);
  let _ = tokio::time::timeout(Duration::from_secs(5), async {
    while let Some(response) = requests.next().await {
      let Some((i, manifest)) = response else { continue };
      let p = &mut patches[i];
      if manifest.patch_name.as_deref().is_some_and(|tag| !tag.is_empty() && tag != p.name) {
        continue;
      }
      p.size = manifest_size(&manifest);
      p.breaks_saves |= manifest.breaks_saves;
    }
  }).await;
}

/// Detailed patch list for an installed version.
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
  let game_path;
  let mut installed_set: HashSet<String> = {
    let cfg = app_config.lock().await;
    let v = cfg
      .installed_versions
      .values()
      .find(|v| v.name == version_name)
      .ok_or_else(|| anyhow::anyhow!("Version '{}' not found in installed_versions", version_name))?;
    game_path = std::path::PathBuf::from(&v.installed_path);
    read_installed_patches(&game_path)
      .into_iter()
      .map(|p| p.name)
      .collect()
  };

  // Try the static release index first (0 API calls).
  if let Ok(index) = crate::service::index::load_index(provider_id).await {
    if let Some(entry) = index.releases.iter().find(|r| r.path == version_name || r.name == version_name) {
      let mut patches: Vec<PatchInfo> = Vec::new();
      let mut pending = Vec::new();
      if let Some(tag) = entry.rolling_tag() {
        if dev_base_needed(&game_path, entry)? {
          installed_set.clear();
          patches.push(PatchInfo {
            name: tag.to_owned(), notes: None, size: (!entry.assets.iter().any(|a| a.name == crate::service::dev_delta::MAP))
              .then_some(entry.compressed_size), is_next: true,
            updated_fields: vec![], breaks_saves: true, published_at: entry.published_at.clone(),
          });
        }
      } else if crate::service::pack_snapshot::installed_dev(&game_path).is_some() && !legacy_dev_tip(&game_path, entry) {
        bail!("STALE_DEV_BUILD");
      }
      let mut found_next = !patches.is_empty();
      for patch in &entry.patches {
        let is_installed = installed_set.contains(&patch.tag);
        let is_next = !is_installed && !found_next;
        if is_next {
          found_next = true;
        }
        let size = payload_size(patch.assets.iter().filter(|a| a.name != MANIFEST_NAME).map(|a| a.size));
        if !is_installed && size.is_none() {
          if let Some(url) = &patch.manifest {
            pending.push((patches.len(), url.clone()));
          }
        }
        patches.push(PatchInfo {
          name: patch.tag.clone(),
          notes: patch.notes.clone(),
          size,
          is_next,
          updated_fields: patch.updated_fields.clone(),
          breaks_saves: patch.breaks_saves,
          published_at: patch.published_at.clone(),
        });
      }

      fill_patch_sizes(&mut patches, pending).await;
      let missing: Vec<String> = patches.iter().filter(|p| !installed_set.contains(&p.name)).map(|p| p.name.clone()).collect();
      return Ok(PatchCheckResult { patches, missing });
    }
  }

  if crate::service::pack_snapshot::installed_dev(&game_path).is_some() { bail!("STALE_DEV_BUILD"); }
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

  let mut pending = Vec::new();
  for release in &sorted_releases {
    let name = release.tag_name.clone();
    let is_installed = installed_set.contains(&name);
    let is_next = !is_installed && !found_next;
    if is_next {
      found_next = true;
    }

    let mut size = payload_size(release.assets.iter().filter(|a| a.name != MANIFEST_NAME).map(|a| a.size.unwrap_or(0)));
    let manifest_asset = release.assets.iter().find(|a| a.name == MANIFEST_NAME);
    if !is_installed && !is_next && size.is_none() {
      if let Some(a) = manifest_asset {
        pending.push((patches.len(), a.download_link.clone()));
      }
    }

    // Unlike `updated_fields`, the save-breaking flag must not silently
    // default to false here: a missed warning on a save-breaking patch is
    // exactly the problem this flag exists for. Pull the manifest (one
    // request) for the one patch the player can actually install next; the
    // rest of the chain is not installable until its turn, and installed
    // patches no longer matter.
    let breaks_saves = if is_next {
      match manifest_asset {
        Some(a) => match download_manifest(&api_client, &a.download_link).await {
          Ok(m) => {
            size = size.or_else(|| manifest_size(&m));
            m.breaks_saves
          }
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

  fill_patch_sizes(&mut patches, pending).await;
  let missing: Vec<String> = patches.iter().filter(|p| !installed_set.contains(&p.name)).map(|p| p.name.clone()).collect();

  Ok(PatchCheckResult { patches, missing })
}

/// Downloads and parses a manifest.json from a release asset URL.
pub(crate) async fn download_manifest(api_client: &ApiClient, url: &str) -> Result<ReleaseManifest> {
  download_checked_manifest(api_client, url, None).await
}

pub(super) async fn download_checked_manifest(api_client: &ApiClient, url: &str, digest: Option<&str>) -> Result<ReleaseManifest> {
  let api = api_client.current_provider()?;
  let (mut stream, start) = api.get_blob_by_url_stream(url, &None).await?;
  if start != 0 {
    bail!("Unexpected offset {} for patch manifest", start);
  }
  // The client limits connect and read stalls per request. A GitLab
  // Retry-After pause before the headers must not consume the body timeout.
  let bytes = tokio::time::timeout(Duration::from_secs(30), async {
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
      let chunk = chunk.context("Failed to read patch manifest")?;
      if bytes.len() as u64 + chunk.len() as u64 > PATCH_MANIFEST_LIMIT {
        bail!("Patch manifest exceeds {} bytes", PATCH_MANIFEST_LIMIT);
      }
      bytes.extend_from_slice(&chunk);
    }
    Ok::<_, anyhow::Error>(bytes)
  }).await??;
  if let Some(expected) = digest {
    use sha2::{Digest, Sha256};
    let actual = format!("{:x}", Sha256::digest(&bytes));
    if !actual.eq_ignore_ascii_case(expected) {
      bail!("Patch manifest SHA-256 disagrees with the release metadata");
    }
  }
  Ok(serde_json::from_slice(&bytes)?)
}

// GitHub can transiently return 400 on a signed CDN redirect. Retry the
// original release URL so the new request can obtain a fresh redirect.
// Never retry validation failures, including a manifest digest mismatch.
async fn fetch_install_manifest<F, Fut>(mut fetch: F, cancel: &mut broadcast::Receiver<()>) -> Result<ReleaseManifest>
where
  F: FnMut() -> Fut,
  Fut: std::future::Future<Output = Result<ReleaseManifest>>,
{
  const ATTEMPTS: u32 = 3;
  for attempt in 1..=ATTEMPTS {
    let result = tokio::select! {
      biased;
      _ = cancel.recv() => bail!("USER_CANCELLED"),
      result = crate::providers::Gitlab::rate_limit::during_install(fetch()) => result,
    };
    let err = match result {
      Ok(manifest) => return Ok(manifest),
      Err(err) => {
        let retry = err.is::<tokio::time::error::Elapsed>() || err.downcast_ref::<reqwest::Error>().is_some_and(|e| match e.status() {
          Some(status) => status.is_server_error() || matches!(status.as_u16(), 400 | 408 | 429),
          None => !e.is_builder() && !e.is_redirect(),
        });
        if !retry { return Err(err); }
        err
      }
    };
    if attempt == ATTEMPTS { return Err(err); }
    log::warn!("Patch manifest request {}/{} failed, retrying: {:#}", attempt, ATTEMPTS, err);
    tokio::select! {
      _ = cancel.recv() => bail!("USER_CANCELLED"),
      _ = tokio::time::sleep(Duration::from_millis(500 * attempt as u64)) => {}
    }
  }
  unreachable!()
}

#[tokio::test]
async fn patch_manifest_retries_transient_http_errors_only_and_stops() {
  fn http_error(code: u16) -> anyhow::Error {
    let response = tauri::http::Response::builder().status(code).body(Vec::<u8>::new()).unwrap();
    reqwest::Response::from(response).error_for_status().unwrap_err().without_url().into()
  }
  let (_tx, mut rx) = broadcast::channel(1);
  let mut attempts = 0;
  let result = fetch_install_manifest(|| {
    attempts += 1;
    std::future::ready(if attempts == 1 { Err(http_error(400)) } else { serde_json::from_str(r#"{"files":[]}"#).map_err(Into::into) })
  }, &mut rx).await;
  assert!(result.is_ok(), "{:?}", result.err());
  assert_eq!(attempts, 2);
  for (code, expected) in [(503, 3), (404, 1), (0, 1)] {
    let mut attempts = 0;
    let result = fetch_install_manifest(|| {
      attempts += 1;
      std::future::ready(Err(if code == 0 { anyhow::anyhow!("SHA-256 mismatch") } else { http_error(code) }))
    }, &mut rx).await;
    assert!(result.is_err());
    assert_eq!(attempts, expected);
  }
}

#[tokio::test]
async fn patch_manifest_fetch_is_cancellable() {
  let (tx, mut rx) = broadcast::channel(1);
  tx.send(()).unwrap();
  let result = fetch_install_manifest(std::future::pending, &mut rx).await;
  assert_eq!(result.err().unwrap().to_string(), "USER_CANCELLED");
}

// A legacy package can have been finalized after its hashless manifest was
// written. Only correct ZIP sizes when the provider identifies both the
// manifest we just verified and the exact archive by SHA-256. A digest in
// the manifest is always authoritative. The full file set is checked below
// by validated_assets, even for repaired legacy metadata.
pub(crate) fn reconcile_patch_metadata(manifest: &mut ReleaseManifest, assets: &[RepoReleaseAsset], manifest_verified: bool) -> Result<()> {
  let legacy = manifest.schema == 0 && manifest_verified;
  let previous_sum = payload_size(manifest.files.iter().filter(|f| f.name != MANIFEST_NAME).map(|f| f.size));
  let mut changed = false;
  for file in &mut manifest.files {
    let Some(asset) = assets.iter().find(|a| a.name == file.name) else { continue };
    let Some(hash) = asset.sha256.as_deref() else { continue };
    if let Some(expected) = &file.sha256 {
      if !expected.eq_ignore_ascii_case(hash) {
        bail!("Patch SHA-256 disagrees with the release metadata for '{}'", file.name);
      }
      continue;
    }
    if legacy && file.kind == crate::handlers::dto::ManifestFileKind::Zip {
      if let Some(size) = asset.size.filter(|n| *n > 0 && *n != file.size) {
        log::info!("Using verified release size for legacy patch '{}': {} -> {}", file.name, file.size, size);
        file.size = size;
        changed = true;
      }
    }
    file.sha256 = Some(hash.to_owned());
  }
  if changed && (manifest.compressed_size == 0 || previous_sum == Some(manifest.compressed_size)) {
    manifest.compressed_size = manifest_size(manifest).context("Invalid legacy patch size")?;
  }
  Ok(())
}

#[test]
fn legacy_patch_size_recovery_requires_both_digests_and_preserves_existing_hashes() {
  let old: ReleaseManifest = serde_json::from_str(r#"{
    "compressed_size": 14113376, "files": [{"name": "data1.zip", "size": 14113376}]
  }"#).unwrap();
  let mut a = RepoReleaseAsset {
    name: "data1.zip".into(), size: Some(14114169), download_link: "https://github.com/x".into(), sha256: None,
  };
  let mut m = old.clone();
  reconcile_patch_metadata(&mut m, &[a.clone()], true).unwrap();
  assert_eq!(m.files[0].size, 14113376);
  a.sha256 = Some("a".repeat(64));
  reconcile_patch_metadata(&mut m, &[a.clone()], false).unwrap();
  assert_eq!(m.files[0].size, 14113376);
  let mut m = old.clone();
  m.schema = 2;
  reconcile_patch_metadata(&mut m, &[a.clone()], true).unwrap();
  assert_eq!(m.files[0].size, 14113376);
  let mut m = old;
  reconcile_patch_metadata(&mut m, &[a.clone()], true).unwrap();
  assert_eq!(m.files[0].size, 14114169);
  assert_eq!(m.compressed_size, 14114169);
  assert_eq!(m.files[0].sha256, a.sha256);
  a.sha256 = Some("b".repeat(64));
  assert!(reconcile_patch_metadata(&mut m, &[a], true).is_err());
  assert_eq!(m.files[0].sha256, Some("a".repeat(64)));
}

#[test]
fn patch_size_uses_all_payloads_and_excludes_manifest() {
  assert_eq!(payload_size([14, 0].into_iter()), None);
  assert_eq!(payload_size([u64::MAX, 1].into_iter()), None);
  let m: ReleaseManifest = serde_json::from_str(r#"{
    "files": [{"name": "manifest.json", "size": 20}, {"name": "data1.zip", "size": 14}, {"name": "data2.zip", "size": 8}]
  }"#).unwrap();
  assert_eq!(manifest_size(&m), Some(22));
  let old: ReleaseManifest = serde_json::from_str(r#"{"compressed_size": 14114217}"#).unwrap();
  assert_eq!(manifest_size(&old), Some(14114217));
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
  saves_confirmed: Option<bool>,
) -> Result<PatchInstallResult, String> {
  // Guard: only one install per version at a time.
  let cancel_key = format!("patch-install:{}", &versionName);
  let (cancel_tx, mut cancel_rx) = broadcast::channel::<()>(1);
  {
    let mut map = crate::utils::locks::lock(&cancel_map);
    if map.contains_key(&cancel_key) {
      return Err("PATCH_INSTALL_ALREADY_RUNNING".to_string());
    }
    map.insert(cancel_key.clone(), cancel_tx.clone());
  }
  scopeguard::defer! { crate::utils::locks::lock(&cancel_map).remove(&cancel_key); };

  // Not while the engine of this version is being changed, downloaded or
  // verified (fixes plan §1.6). Checked after our own key is registered, so
  // an engine operation started from now on sees the install and refuses.
  let skip = [BusyKind::PatchInstall, BusyKind::OtherGames];
  if let Some(reason) = crate::handlers::engine::version_busy_reason(&app, &versionName, &skip).await {
    log::warn!("start_install_patch '{}': refused, {}", &versionName, reason);
    return Err(reason.to_string());
  }

  // A paused repair still contains URLs and hashes of the previous patch.
  if app_config.lock().await.progress_download.get(&versionName).is_some_and(|v| v.repair) {
    return Err("REPAIR_PENDING".into());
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
    saves_confirmed.unwrap_or(false),
    &mut cancel_rx,
  )
  .await;

  if let Err(e) = &result {
    if e.to_string() != "PATCH_SAVE_CONFIRMATION_REQUIRED" {
      log_full_error(e);
    }
  }

  result.map_err(|e| e.to_string())
}

// A complete index already identifies the exact patch and all its assets.
// Avoid a group/repository enumeration (separate API quota) on every patch.
// Older indexes without a manifest digest still use the provider API.
fn indexed_patch(entry: &crate::service::index::IndexPatch) -> Option<RepoReleaseInfo> {
  let manifest = entry.assets.iter().find(|a| a.name == MANIFEST_NAME)?;
  let hash = manifest.sha256.as_deref()?;
  if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
    return None;
  }
  let mut names = HashSet::new();
  let mut assets = Vec::new();
  for a in &entry.assets {
    if !names.insert(&a.name) || crate::utils::paths::assert_download_url_allowed(&a.url).is_err() {
      return None;
    }
    assets.push(RepoReleaseAsset {
      name: a.name.clone(),
      size: (a.size > 0).then_some(a.size),
      download_link: a.url.clone(),
      sha256: a.sha256.clone(),
    });
  }
  Some(RepoReleaseInfo {
    tag_name: entry.tag.clone(), name: entry.tag.clone(), body: entry.notes.clone(),
    created_at: None, published_at: entry.published_at.clone(), assets,
  })
}

#[test]
fn patch_mirror_requires_identical_content_and_matching_provider() {
  let hash = "b".repeat(64);
  let url = "https://gitlab.com/api/v4/projects/42/packages/generic/gw_releases/v2/data1.zip";
  let entry = serde_json::from_value(serde_json::json!({
    "name":"Global War Dev", "path":"dev", "manifest":"manifest.json", "tag":"Global-War-Dev", "total_files_count":1,
    "patches":[{"tag":"v2","assets":[
      {"name":"manifest.json","size":12,"url":"https://gitlab.com/api/v4/manifest.json","sha256":"a".repeat(64)},
      {"name":"data1.zip","size":42,"url":url,"sha256":hash}
    ]}]
  })).unwrap();
  let select = |provider, tag, size, digest| alternate_patch_url(&entry, provider, tag, "data1.zip", size, digest);
  assert_eq!(select("gitlab", "v2", 42, &hash).as_deref(), Some(url));
  assert!(select("github", "v2", 42, &hash).is_none());
  assert!(select("gitlab", "v1", 42, &hash).is_none());
  assert!(select("gitlab", "v2", 41, &hash).is_none());
  assert!(select("gitlab", "v2", 42, &"c".repeat(64)).is_none());
}

#[test]
fn patch_index_needs_a_trusted_manifest_and_unique_assets() {
  let mut patch: crate::service::index::IndexPatch = serde_json::from_value(serde_json::json!({
    "tag":"v-patch1","assets":[{"name":"manifest.json","size":12,"url":"https://gitlab.com/example/manifest.json"}]
  })).unwrap();
  assert!(indexed_patch(&patch).is_none());
  patch.assets[0].sha256 = Some("a".repeat(64));
  let release = indexed_patch(&patch).unwrap();
  assert_eq!(release.tag_name, "v-patch1");
  assert_eq!(release.assets[0].sha256, patch.assets[0].sha256);
  patch.assets.push(patch.assets[0].clone());
  assert!(indexed_patch(&patch).is_none());
  patch.assets.pop();
  patch.assets[0].url = "http://example.org/manifest.json".into();
  assert!(indexed_patch(&patch).is_none());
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
  saves_confirmed: bool,
  cancel_rx: &mut broadcast::Receiver<()>,
) -> Result<PatchInstallResult> {
  // The tag comes from the updates repo and is used below as a path component
  // (`.patches/<tag>/`, `<tag>.manifest.json`, the marker, the settings
  // fragment). Reject a bad one here, before anything is downloaded or
  // unpacked — the later guards would only fire once the archives were
  // already extracted into the game folder.
  crate::utils::patch_markers::assert_safe_patch_name(patch_name)?;
  if patch_name.starts_with('.') { bail!("invalid patch tag"); }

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
  crate::service::install::recover_patches(Path::new(&installed_path))?;
  let last_installed_patch = read_installed_patches(Path::new(&installed_path))
    .last()
    .map(|p| p.name.clone());

  let game = Path::new(&installed_path);
  let index = tokio::select! {
    biased;
    _ = cancel_rx.recv() => bail!("USER_CANCELLED"),
    result = crate::service::index::load_index(api.id()) => result.ok(),
  };
  let entry = index.as_ref().and_then(|idx| idx.releases.iter().find(|r| r.name == version_name || r.path == version_name));
  let channel_base = entry.and_then(|e| e.rolling_tag());
  let rolling = channel_base.filter(|tag| *tag == patch_name);
  let (release, manifest) = if let Some(tag) = rolling {
    if tag != patch_name || !needs_build(game, tag) { bail!("STALE_DEV_BUILD"); }
    let entry = entry.unwrap();
    let manifest = crate::service::get_release::manifest_from_index_entry(entry).context("missing build manifest")?;
    let mut assets = Vec::new();
    for a in &entry.assets {
      crate::utils::paths::assert_download_url_allowed(&a.url).map_err(anyhow::Error::msg)?;
      if !a.sha256.as_deref().is_some_and(crate::service::addon_catalog::is_sha256) { bail!("missing build checksum"); }
      assets.push(RepoReleaseAsset { name: a.name.clone(), size: Some(a.size), download_link: a.url.clone(), sha256: a.sha256.clone() });
    }
    (RepoReleaseInfo { tag_name: tag.into(), name: tag.into(), body: None, created_at: None,
      published_at: entry.published_at.clone(), assets }, manifest)
  } else {
    if let Some(indexed) = entry.filter(|_| channel_base.is_some()) {
      if dev_base_needed(game, indexed)? || !indexed.patches.iter().any(|p| p.tag == patch_name) {
        bail!("STALE_DEV_BUILD");
      }
    } else if let Some(legacy) = entry.filter(|e| crate::service::pack_snapshot::dev_channel(&e.tag)) {
      if !legacy.patches.iter().any(|p| p.tag == patch_name)
        || (crate::service::pack_snapshot::installed_dev(game).is_some() && !legacy_dev_tip(game, legacy)) {
        bail!("STALE_DEV_BUILD");
      }
    } else if crate::service::pack_snapshot::installed_dev(game).is_some() {
      bail!("STALE_DEV_BUILD");
    }
    let release = tokio::select! {
      biased;
      _ = cancel_rx.recv() => bail!("USER_CANCELLED"),
      result = async {
        if let Some(index) = &index {
          if let Some(release) = index.releases.iter()
            .find(|r| r.name == version_name || r.path == version_name)
            .and_then(|r| r.patches.iter().find(|p| p.tag == patch_name))
            .and_then(indexed_patch)
          {
            log::info!("Patch '{}' resolved from the {} index", patch_name, api.id());
            return Ok(release);
          }
        }
        let updates_project = resolve_updates_project(&api_client, version_name).await?;
        let pid = project_id_for(&api_client, &updates_project)?;
        api.get_repo_releases(&pid).await?.into_iter()
          .find(|r| r.tag_name == patch_name)
          .ok_or_else(|| anyhow::anyhow!("Patch '{}' not found in updates repo", patch_name))
      } => result?,
    };

    // Download and validate manifest.
    let manifest_asset = release
      .assets
      .iter()
      .find(|a| a.name == MANIFEST_NAME)
      .ok_or_else(|| anyhow::anyhow!("Patch '{}' has no manifest.json", patch_name))?
      .clone();

    let digest = manifest_asset.sha256.as_deref();
    let mut manifest = fetch_install_manifest(
      || download_checked_manifest(&api_client, &manifest_asset.download_link, digest),
      cancel_rx,
    ).await?;
    reconcile_patch_metadata(&mut manifest, &release.assets, digest.is_some())?;
    let required_base = channel_base.or_else(|| entry.filter(|e| crate::service::pack_snapshot::dev_channel(&e.tag)
      && crate::service::pack_snapshot::dev_build(patch_name)).map(|e| e.tag.as_str()));
    if required_base.is_some() && (manifest.base_release_tag.as_deref() != required_base
      || manifest.patch_name.as_deref() != Some(patch_name) || manifest.snapshot_tag.as_deref() != Some(patch_name)) {
      bail!("STALE_DEV_BUILD");
    }

    (release, manifest)
  };
  if (rolling.is_some() || manifest.breaks_saves) && !saves_confirmed {
    bail!("PATCH_SAVE_CONFIRMATION_REQUIRED");
  }
  if manifest.patch_name.as_deref().is_some_and(|s| !s.is_empty() && s != patch_name) {
    bail!("Patch manifest tag does not match '{}'", patch_name);
  }
  check_cancelled(cancel_rx)?;

  // Validate chain: base_patch must match the last installed patch.
  let expected_base = manifest.base_patch.as_deref().unwrap_or("");
  let actual_base = last_installed_patch.as_deref().unwrap_or("");
  if rolling.is_none() && expected_base != actual_base {
    bail!(
      "Patch chain mismatch: patch '{}' expects base '{}', but last installed is '{}'",
      patch_name,
      expected_base,
      actual_base
    );
  }

  install_log(app, format!("Installing patch '{}' for version '{}' ...", patch_name, version_name));

  // Prepare download directory.
  crate::utils::paths::check_install_path(game, &Path::new(".patches").join(patch_name))?;
  let patches_dir = game.join(".patches").join(patch_name);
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

  let listed: Vec<_> = data_assets.iter().map(|a| crate::providers::dto::ReleaseAssetGit {
    name: a.name.clone(), size: a.size.unwrap_or(0), download_link: a.download_link.clone(),
    platform: crate::providers::dto::ReleasePlatform::Windows,
  }).collect();
  // Keep the staging area in the managed patch folder. Its normal cleanup
  // then removes partial staging trees from an interrupted previous attempt.
  let stage = patches_dir.join(format!(".gw-patch-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir(&stage)?;
  let _stage_guard = scopeguard::guard(&stage, |path| { let _ = std::fs::remove_dir_all(path); });
  use crate::service::dev_delta;
  let mut delta = dev_delta::Applied::default();
  let mut data_assets = crate::service::get_release::validated_assets(&listed, Some(&manifest)).map_err(anyhow::Error::msg)?;
  let incremental = rolling.is_some() && manifest.files.iter().any(|f| f.name == dev_delta::MAP
    && f.kind == crate::handlers::dto::ManifestFileKind::Raw && f.target.as_deref() == Some(dev_delta::MAP));
  if incremental { data_assets.sort_by_key(|a| a.name != dev_delta::MAP); }
  let grand_total: u64 = data_assets.iter().map(|a| a.size).sum();
  let mut downloaded_total: u64 = 0;

  // Announce the download stage immediately (0%) so the frontend can render
  // the progress bar as soon as the install reaches the download phase,
  // rather than only after the first archive finishes. The byte-level fill
  // is driven by "download-speed-status" events emitted from ServiceFiles.
  install_progress(app, "download", &version_name_owned, "", 0.0, 0.0);

  for (i, asset) in data_assets.iter().enumerate() {
    if delta.completed.contains(&asset.name) { continue; }
    let file_path = patches_dir.join(&asset.name);
    check_cancelled(cancel_rx)?;
    for suffix in ["", ".part", ".asset"] {
      crate::utils::paths::check_install_path(&patches_dir, Path::new(&format!("{}{}", asset.name, suffix)))?;
    }
    let total_size = asset.size;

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

    if actual_size == 0 { bail!("Missing size of patch file '{}'", asset.name); }
    // Size/hash-verified download with retries; on terminal failure the
    // install aborts (a partially applied patch is not acceptable).
    if let Err(e) = download_patch_asset_verified(
      app,
      service_files.inner(),
      &api_client,
      version_name,
      patch_name,
      &asset.download_link,
      &asset.name,
      actual_size,
      expected_sha.as_deref(),
      &file_path,
      cancel_tx,
      cancel_rx,
    )
    .await
    {
      let msg = format!("Failed to download '{}': {}", &asset.name, e);
      install_log(app, msg.clone());
      install_progress(app, "error", &version_name_owned, &asset.name, 0.0, 0.0);
      return Err(anyhow::anyhow!("{}", msg));
    }

    if incremental && asset.name == dev_delta::MAP {
      if let Some(cache) = crate::service::archive_index::directory(app) {
        delta = dev_delta::prepare(game, &stage, &file_path, &cache, &manifest, &data_assets, cancel_rx, |name, bytes| {
          install_log(app, format!("Dev: {name}, {bytes} bytes transferred"));
          install_progress(app, "download", &version_name_owned, name, 0.0, 0.0);
        }).await?;
        install_log(app, format!("Dev: reused {} files, {} bytes downloaded including table",
          delta.retained.len(), delta.transferred + actual_size));
        downloaded_total += data_assets.iter().filter(|a| delta.completed.contains(&a.name)).map(|a| a.size).sum::<u64>();
      }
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

  check_cancelled(cancel_rx)?;
  // Apply the archives: zip → unpack, raw → copy to install/<target>.
  install_log(app, "Unpacking archives ...".to_string());
  let mut unpack_progress = 0u32;
  data_assets.retain(|a| !delta.completed.contains(&a.name));
  let total_archives = data_assets.len() as u32;
  let svc = service_unpack.inner().clone();

  for asset in &data_assets {
    check_cancelled(cancel_rx)?;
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
        stage.join(&rel)
      }
      _ => stage.clone(),
    };

    let extract_result = match kind {
      crate::handlers::dto::ManifestFileKind::Raw => {
        let dest = extract_to.clone();
        tokio::task::spawn_blocking(move || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
          if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
          }
          std::fs::copy(&archive_path, &dest)?;
          Ok(())
        })
        .await
        .map_err(|e| anyhow::anyhow!("Raw file move task failed: {}", e))?
        .map_err(|e| anyhow::anyhow!("Raw file move failed: {}", e))
      }
      _ => {
        let dest = extract_to.clone();
        let archive = archive_path.clone();
        // Patch archives are mod content — no engine denylist.
        let job = crate::service::archive_index::Extraction::new(
          crate::service::archive_index::directory(app), entry.and_then(|e| e.sha256.as_deref()), None,
        );
        tokio::task::spawn_blocking(move || svc.extract_download(&vn, &unpack_name, &archive, &dest, None, job))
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

  check_cancelled(cancel_rx)?;
  // Faction-editor settings the patch carries, if any. The fragment was just
  // unpacked into `appdata/patches` like any other patch file; validate it now
  // so a corrupted one never reaches the "apply settings" dialog. A bad
  // fragment is dropped with a warning — it must not fail the patch install.
  let (fe_fields, fe_fragment) = {
    let fragment_name = crate::service::faction_patch::fragment_file_name(patch_name);
    let fragment_path = crate::utils::patch_markers::patches_dir(&stage).join(&fragment_name);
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

  if let Some(tag) = rolling {
    let base = app_config.lock().await.installed_version(version_name).and_then(|v| v.manifest.clone());
    let index = crate::service::archive_index::directory(app);
    let (root, staged, build) = (game.to_owned(), stage.clone(), tag.to_owned());
    check_cancelled(cancel_rx)?;
    tokio::task::spawn_blocking(move || {
      crate::handlers::verify_install::apply_dev_delta(&root, &staged, base.as_ref(), index.as_deref(), &build, &delta.retained)
    }).await??;
    let mut cfg = app_config.lock().await;
    let version = cfg.installed_version_mut(version_name).context("installed version missing")?;
    version.engine_pin = manifest.engine.as_ref().map(|pin| pin.version.clone());
    version.manifest = Some(manifest.clone());
    version.installed_updates.clear();
    cfg.save()?;
  } else {
    // Record the patch as installed via marker file.
    if entry.is_some_and(|e| crate::service::pack_snapshot::dev_channel(&e.tag))
      && crate::service::pack_snapshot::dev_build(patch_name)
      && crate::service::pack_snapshot::installed_dev(&stage).as_deref() != Some(patch_name) {
      bail!("STALE_DEV_BUILD");
    }
    write_patch_marker(&stage, &InstalledPatch {
      name: patch_name.to_string(),
      provider_id,
      installed_at: Some(chrono::Local::now().to_rfc3339()),
      notes: release.body.clone(),
      fe_fields,
      fe_fragment,
      fe_applied_at: None,
    })?;

    let marker = crate::utils::patch_markers::marker_path(Path::new(""), patch_name)?;
    let saved_manifest = Path::new(".patches").join(format!("{}.manifest.json", patch_name));
    std::fs::create_dir_all(stage.join(".patches"))?;
    let base = app_config.lock().await.installed_version(version_name).and_then(|v| v.manifest.clone());
    let saved = crate::handlers::verify_install::saved_patch_manifest(base.as_ref(), game, &stage, &manifest)?;
    std::fs::write(stage.join(&saved_manifest), saved)?;
    check_cancelled(cancel_rx)?;
    install_progress(app, "delete", version_name, "", 0.0, 90.0);
    let (root, staged, mut deletions) = (game.to_owned(), stage.clone(), manifest.deleted_files.clone());
    let index = crate::service::archive_index::directory(&app);
    tokio::task::spawn_blocking(move || {
      crate::handlers::verify_install::preserve_player_settings(&root, &staged, base.as_ref(), index.as_deref(), &mut deletions)?;
      crate::service::install::apply_staged(&root, &staged, &deletions, &marker, &saved_manifest, saves_confirmed)
    }).await??;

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
