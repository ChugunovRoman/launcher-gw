use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Instant;
use std::fs;

use bytes::Bytes;
use futures_util::Stream;
use serde::Serialize;
use tauri::Emitter;
use tokio::{fs::File, sync::broadcast, sync::Mutex};
use tokio_util::io::ReaderStream;

use crate::consts::{DEFAULT_BRANCH, MANIFEST_NAME};
use crate::handlers::compress::{pack_split_archives_reported, PackProgress, PackProgressTag};
use crate::handlers::dto::{FilesCountPayload, LogLinePayload, PatchUploadResult, TaggedPayload};
use crate::handlers::dto::{
  PatchManifestEntry, PatchMeta, PatchRepoTaggedPayload, PatchUploadFileStatusPayload, PatchUploadFinishedPayload,
  PatchUploadManifestPayload, PatchUploadStage, ReleaseManifestFile, StageEventPayload, StageState, UploadFileStatus,
  UploadFinishedKind, UploadProgressPayload,
};
use crate::handlers::patch_install::{project_id_for, resolve_updates_project};
use crate::handlers::upload_v2::{UploadCancelMap, build_asset_url, make_tag_name};
use crate::providers::{ApiClient::ApiClient::ApiClient, ApiProvider::ApiProvider, dto::CreateReleaseAsset};
use crate::service::pack_snapshot::{dev_build, dev_channel};
use crate::service::main::Service;
use crate::utils::engine_detect;
use crate::utils::errors::log_full_error;
use crate::utils::patch_collect::{self, RepoTagReport};

/// Patch archives are tiny compared to full releases; keep the same chunk
/// limit as full releases for consistency (well below the 2 GiB asset limit).
const PATCH_CHUNK_SIZE_MB: u64 = 2000;

/// Progress event of `collect_patch` (`PatchCollectProgress`).
const EVT_PATCH_COLLECT_PROGRESS: &str = "patch-collect-progress";

/// Event names of one staged command. Patch uploads use [`PATCH_UPLOAD_EVENTS`];
/// the full release upload can get its own set later.
#[derive(Debug, Clone, Copy)]
pub struct StageEvents {
  /// Stage start/end event (`StageEventPayload`).
  pub stage: &'static str,
  /// Plain text log event (also mirrored into `launcher.log`).
  pub log: &'static str,
}

const PATCH_UPLOAD_EVENTS: StageEvents = StageEvents {
  stage: "patch-upload-stage",
  log: "patch-upload-log",
};

/// Failure of a stage: (stage, message, code). `code` is one of the
/// `consts::ERR_*` codes or `None`.
type StageFailure<S> = (S, String, Option<String>);

/// Owned routing data of a staged command, cheap to clone into streams and
/// blocking tasks: every tagged event carries `patch_tag` + `release_name`.
#[derive(Clone)]
struct StageTarget {
  app: tauri::AppHandle,
  patch_tag: String,
  release_name: String,
}

impl StageTarget {
  /// Emits `payload` with this target's routing key flattened into it.
  fn emit_tagged<T: Serialize + Clone>(&self, event: &str, payload: T) {
    let _ = self.app.emit(
      event,
      TaggedPayload {
        patch_tag: self.patch_tag.clone(),
        release_name: self.release_name.clone(),
        payload,
      },
    );
  }

  fn emit_log(&self, event: &str, message: String) {
    self.emit_tagged(event, LogLinePayload { message });
  }

  fn emit_files_count(&self, done: u32, total: u32) {
    self.emit_tagged(EVT_PATCH_UPLOAD_FILES_COUNT, FilesCountPayload { done, total });
  }
}

const EVT_PATCH_UPLOAD_FILES_COUNT: &str = "patch-upload-files-count";

/// Emits the stage events of a multi-step command and keeps the warnings it
/// reported. Generic over the stage enum so it is not tied to patches.
///
/// Rule of the event contract: a stage that got warnings ends as `Warning`
/// (message/code of the last warning), otherwise as `Done`.
struct StageReporter<S: Serialize + Copy + PartialEq + std::fmt::Debug> {
  target: StageTarget,
  events: StageEvents,
  /// Last warning (message, code) of every stage that got one.
  last_warning: StdMutex<Vec<(S, String, Option<String>)>>,
  /// All warnings in order, for the command result.
  warnings: StdMutex<Vec<String>>,
}

impl<S: Serialize + Copy + PartialEq + std::fmt::Debug> StageReporter<S> {
  fn new(target: StageTarget, events: StageEvents) -> Self {
    Self {
      target,
      events,
      last_warning: StdMutex::new(Vec::new()),
      warnings: StdMutex::new(Vec::new()),
    }
  }

  fn emit(&self, stage: S, state: StageState, message: Option<String>, code: Option<String>) {
    let _ = self.target.app.emit(
      self.events.stage,
      StageEventPayload {
        patch_tag: self.target.patch_tag.clone(),
        release_name: self.target.release_name.clone(),
        stage,
        state,
        message,
        code,
      },
    );
  }

  /// Text log line: frontend event + `launcher.log`.
  fn log(&self, message: String) {
    log::info!("{}", &message);
    self.target.emit_log(self.events.log, message);
  }

  fn start(&self, stage: S) {
    log::info!("stage {:?}: running", stage);
    self.emit(stage, StageState::Running, None, None);
  }

  /// End of a stage: `Warning` when it reported warnings, `Done` otherwise.
  fn done(&self, stage: S) {
    let last = crate::utils::locks::lock(&self.last_warning)
      .iter()
      .rev()
      .find(|(s, _, _)| *s == stage)
      .map(|(_, m, c)| (m.clone(), c.clone()));
    match last {
      Some((message, code)) => self.emit(stage, StageState::Warning, Some(message), code),
      None => self.emit(stage, StageState::Done, None, None),
    }
  }

  fn skipped(&self, stage: S, message: String, code: Option<&str>) {
    self.log(message.clone());
    self.emit(stage, StageState::Skipped, Some(message), code.map(str::to_string));
  }

  /// Non-fatal issue: `Warning` event + log + the command result's warnings.
  fn warn(&self, stage: S, message: String, code: Option<&str>) {
    log::warn!("stage {:?}: {}", stage, &message);
    self.target.emit_log(self.events.log, format!("WARNING: {}", &message));
    let code = code.map(str::to_string);
    crate::utils::locks::lock(&self.last_warning).push((stage, message.clone(), code.clone()));
    crate::utils::locks::lock(&self.warnings).push(message.clone());
    self.emit(stage, StageState::Warning, Some(message), code);
  }

  /// Fatal error: `Failed` event + log line + `log::error`. Returns the
  /// failure for `Err(..)`.
  fn fail(&self, stage: S, message: impl Into<String>, code: Option<&str>) -> StageFailure<S> {
    let message = message.into();
    log::error!("stage {:?} failed: {} (code: {:?})", stage, &message, code);
    self.target.emit_log(self.events.log, format!("ERROR: {}", &message));
    let code = code.map(str::to_string);
    self.emit(stage, StageState::Failed, Some(message.clone()), code.clone());
    (stage, message, code)
  }

  fn take_warnings(&self) -> Vec<String> {
    std::mem::take(&mut *crate::utils::locks::lock(&self.warnings))
  }
}

/// Cancel-map key of a patch upload. Both `upload_patch` and
/// `cancel_patch_upload` must derive it the same way from the raw patch name.
fn patch_cancel_key(raw: &str) -> String {
  format!("patch:{}", make_tag_name(raw.trim()))
}

fn emit_file_status(target: &StageTarget, file_name: &str, status: UploadFileStatus) {
  let _ = target.app.emit(
    "patch-upload-file-status",
    PatchUploadFileStatusPayload {
      patch_tag: target.patch_tag.clone(),
      release_name: target.release_name.clone(),
      file_name: file_name.to_string(),
      status,
    },
  );
}

/// `true` once a cancel was sent. `Lagged` also means a send happened.
fn cancel_requested(rx: &mut broadcast::Receiver<()>) -> bool {
  !matches!(rx.try_recv(), Err(broadcast::error::TryRecvError::Empty))
}

// Read either the collector's pending settings or a hand-prepared fragment.
// Never rewrite the source folder. The selected bytes are injected into the
// ZIP by the packer, even though appdata/*.ltx normally excludes these paths.
fn selected_fragment(patch_dir: &Path, tag: &str, allowed: Option<&[String]>) -> anyhow::Result<crate::service::faction_patch::FePatchFragment> {
  use crate::service::faction_patch;
  crate::utils::patch_markers::assert_safe_patch_name(tag)?;
  let dir = crate::utils::patch_markers::patches_dir(patch_dir);
  let pending = dir.join(crate::consts::FE_PATCH_FRAGMENT_STAGING);
  crate::utils::paths::check_install_path(patch_dir, pending.strip_prefix(patch_dir)?)?;
  let file = if pending.try_exists()? { pending } else { dir.join(faction_patch::fragment_file_name(tag)) };
  crate::utils::paths::check_install_path(patch_dir, file.strip_prefix(patch_dir)?)?;
  if file.try_exists()? {
    anyhow::ensure!(fs::metadata(&file)?.is_file(), "Invalid patch settings path: {}", file.display());
  }
  let fragment = faction_patch::read_fragment(&file)?.unwrap_or_default();
  Ok(match allowed {
    Some(fields) => fragment.retain_fields(fields),
    None => fragment,
  })
}

pub(super) fn pack_fragment(dir: &Path, tag: &str, fields: &[String]) -> anyhow::Result<Option<(std::path::PathBuf, Vec<u8>, Vec<String>)>> {
  use crate::service::faction_patch;
  let fragment = selected_fragment(dir, tag, Some(fields))?;
  if fragment.is_empty() { return Ok(None); }
  anyhow::ensure!(fragment.fields == fields, "Patch settings changed during packaging");
  let name = crate::utils::patch_markers::patches_dir(Path::new("")).join(faction_patch::fragment_file_name(tag));
  Ok(Some((name, faction_patch::render_fragment(&fragment), fragment.fields)))
}

/// Exclude both the staging fragment and the packer's own output directory.
/// Only the selected, named fragment is injected into the archive.
fn patch_pack_excludes() -> Vec<String> {
  use crate::consts::{APPDATA_DIR, FE_PATCH_FRAGMENT_STAGING, PATCHES_DIR_NAME, PATCH_ARCHIVE_DIR};
  vec![
    format!("{}/{}/{}", APPDATA_DIR, PATCHES_DIR_NAME, FE_PATCH_FRAGMENT_STAGING),
    PATCH_ARCHIVE_DIR.to_string(),
    format!("{}/**", PATCH_ARCHIVE_DIR),
  ]
}

/// Write `sha256.txt` listing every asset of the packed patch, in the format
/// `sha256sum -c` and `certutil -hashfile` output can be checked against.
/// The per-part hashes are already in the manifest; this is for the developer
/// verifying a hand-made re-upload, so it covers `manifest.json` too.
pub(super) fn write_pack_checksums(pack_dir: &Path, assets: &[ReleaseManifestFile]) -> anyhow::Result<()> {
  let mut out = String::new();
  for asset in assets {
    let path = pack_dir.join(&asset.name);
    // Reuse the hash the packer already computed; only the manifest needs one.
    let sha = match &asset.sha256 {
      Some(sha) => sha.clone(),
      None => crate::utils::hash::sha256_file(&path, None, None)?,
    };
    out.push_str(&format!("{} *{}\n", sha, asset.name));
  }
  let sha = crate::utils::hash::sha256_file(&pack_dir.join(MANIFEST_NAME), None, None)?;
  out.push_str(&format!("{} *{}\n", sha, MANIFEST_NAME));
  std::fs::write(pack_dir.join(crate::consts::PATCH_ARCHIVE_SHA_FILE), out)?;
  Ok(())
}

/// `true` when the collector left a staging fragment in this folder.
fn fe_fragment_staged(patch_dir: &Path) -> bool {
  crate::utils::patch_markers::patches_dir(patch_dir).join(crate::consts::FE_PATCH_FRAGMENT_STAGING).is_file()
}

/// Streams one patch asset to `asset_url` with `patch-upload-progress` events;
/// returns the number of bytes actually streamed. Re-used by the re-uploads
/// after a server-side hash mismatch (the file is re-opened each attempt).
///
/// Emits `patch-upload-file-status` = `waiting_server` once the body has been
/// handed over completely (the HTTP client polled past the last chunk).
/// Returns `Err(USER_CANCELLED)` when the stream was stopped by a cancel.
#[allow(clippy::too_many_arguments)]
async fn upload_patch_asset_stream(
  target: &StageTarget,
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync),
  file_path: &Path,
  asset_name: String,
  asset_url: String,
  total_size: u64,
  uploaded_before: u64,
  grand_total: u64,
  cancel_rx: broadcast::Receiver<()>,
) -> Result<u64, String> {
  let asset_name_for_stream = asset_name.clone();
  let file_handle = File::open(file_path).await.map_err(|e| {
    let err = anyhow::anyhow!(e);
    log_full_error(&err);
    format!("Failed to open file '{}': {}", &asset_name, err)
  })?;
  let file_stream = ReaderStream::new(file_handle);
  let start_time = Instant::now();

  let uploaded_for_emit = Arc::new(std::sync::atomic::AtomicU64::new(0));
  let uploaded_for_emit_in_stream = uploaded_for_emit.clone();
  let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
  let cancelled_in_stream = cancelled.clone();
  let mut cancel_rx_for_stream = cancel_rx;
  // Owned handle: the stream is boxed as `dyn Stream + 'static`.
  let target_for_stream = target.clone();

  let progress_stream = async_stream::stream! {
    let mut uploaded = 0u64;
    for await chunk in file_stream {
      if let Ok(()) = cancel_rx_for_stream.try_recv() {
        log::info!("Patch upload of '{}' cancelled mid-stream", &asset_name_for_stream);
        cancelled_in_stream.store(true, std::sync::atomic::Ordering::Relaxed);
        return;
      }
      if let Ok(ref data) = chunk {
        uploaded += data.len() as u64;
        uploaded_for_emit_in_stream.store(uploaded, std::sync::atomic::Ordering::Relaxed);
        let elapsed = start_time.elapsed().as_secs_f64();
        let speed = if elapsed > 0.0 { uploaded as f64 / elapsed } else { 0.0 };
        target_for_stream.emit_tagged("patch-upload-progress", UploadProgressPayload {
          file_name: asset_name_for_stream.clone(),
          file_uploaded_size: uploaded,
          file_total_size: total_size,
          total_uploaded_size: uploaded_before + uploaded,
          total_size: grand_total,
          speed,
        });
      }
      yield chunk;
    }
    // The client asked for more after the last chunk: the whole body is sent.
    emit_file_status(&target_for_stream, &asset_name_for_stream, UploadFileStatus::WaitingServer);
  };
  let boxed_stream: Box<dyn Stream<Item = std::io::Result<Bytes>> + Send + Unpin> = Box::new(Box::pin(progress_stream));

  log::debug!("upload_patch: asset: {} by url: {}", &asset_name, &asset_url);
  let result = api.upload_release_file(&asset_url, total_size, boxed_stream).await;
  if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
    return Err(crate::consts::ERR_USER_CANCELLED.to_string());
  }
  result.map_err(|e| {
    log_full_error(&e);
    format!("upload_release_file '{}' failed: {}", &asset_name, e)
  })?;

  Ok(uploaded_for_emit.load(std::sync::atomic::Ordering::Relaxed))
}

const DEV_PROVIDERS: [&str; 2] = [crate::consts::GITHUB_PID, crate::consts::GITLAB_PID];

#[derive(Debug, PartialEq, Eq)]
struct DevIndexHead {
  base: String,
  rolling: bool,
  patch: Option<String>,
}

impl DevIndexHead {
  fn expected_git_tag(&self) -> &str {
    self.patch.as_deref().unwrap_or(&self.base)
  }
}

async fn dev_index_head(client: &ApiClient, exclude: Option<&str>) -> anyhow::Result<DevIndexHead> {
  let load = async |id| -> anyhow::Result<_> {
    let index = crate::service::index::load_dev_index(client.get_provider(id)?).await?;
    let entry = index.releases.into_iter().find(|r| dev_channel(&r.tag) || dev_channel(&r.name) || dev_channel(&r.path))
      .ok_or_else(|| anyhow::anyhow!("Global War Dev not found on {id}"))?;
    let rolling = entry.rolling_tag();
    let base = rolling.unwrap_or(&entry.tag).to_owned();
    let is_rolling = rolling.is_some();
    let links = entry.patches.into_iter().filter(|p| Some(p.tag.as_str()) != exclude)
      .map(|p| (p.tag, p.base_patch)).collect();
    Ok(DevIndexHead { base, rolling: is_rolling, patch: chain_tip(links)? })
  };
  let (github, gitlab) = tokio::try_join!(load(DEV_PROVIDERS[0]), load(DEV_PROVIDERS[1]))?;
  anyhow::ensure!(github == gitlab, "DEV_PATCH_INDEX_MISMATCH");
  Ok(github)
}

/// Stable patch identity for retries, including after a launcher restart.
#[tauri::command]
pub fn dev_patch_tag(patch_dir: String) -> Result<String, String> {
  let source = Path::new(&patch_dir);
  let root = source.join(crate::consts::PATCH_ARCHIVE_DIR);
  crate::utils::paths::check_install_path(source, &Path::new(crate::consts::PATCH_ARCHIVE_DIR).join(PUBLISHED)).map_err(|e| e.to_string())?;
  if let Some(receipt) = read_receipt(&root).map_err(|e| e.to_string())? {
    if dev_build(&receipt.tag) {
      return Ok(receipt.tag);
    }
  }
  Ok(crate::service::pack_snapshot::new_dev_build())
}

#[tauri::command]
pub async fn patch_rebuild_tags(service: tauri::State<'_, Arc<Mutex<Service>>>, name: String) -> Result<Vec<String>, String> {
  let client = service.lock().await.api_client.clone();
  let api = client.current_provider().map_err(|e| e.to_string())?;
  let index = crate::service::index_publisher::live_index(api).await.map_err(|e| e.to_string())?;
  let entry = index.releases.iter().find(|r| r.name == name).ok_or("PATCH_REBUILD_STALE")?;
  Ok(entry.patches.iter().rev().filter(|p| crate::service::index_publisher::patch_digest(p).is_ok())
    .map(|p| p.tag.clone()).collect())
}

#[tauri::command]
pub fn patch_rebuild_info(patch_dir: String) -> Result<Option<String>, String> {
  Ok(patch_collect::PatchSource::load(Path::new(&patch_dir)).map_err(|e| e.to_string())?
    .and_then(|s| s.rebuild).map(|r| r.tag))
}

async fn rebuild_target(client: &ApiClient, name: &str, tag: &str) -> anyhow::Result<patch_collect::Rebuild> {
  use crate::service::index_publisher::{live_index, patch_digest};
  let index = live_index(client.current_provider()?).await?;
  let entry = index.releases.iter().find(|r| r.name == name).ok_or_else(|| anyhow::anyhow!("PATCH_REBUILD_STALE"))?;
  let patch = entry.patches.iter().find(|p| p.tag == tag).ok_or_else(|| anyhow::anyhow!("PATCH_REBUILD_STALE"))?;
  let hash = patch_digest(patch)?;
  let url = patch.manifest.as_deref().ok_or_else(|| anyhow::anyhow!("Missing patch manifest"))?;
  anyhow::ensure!(crate::providers::owns_provider_url(client.current_provider()?.id(), url), "Unexpected manifest host");
  let old = super::patch_install::download_checked_manifest(client, url, Some(hash)).await?;
  anyhow::ensure!(old.patch_name.as_deref() == Some(tag) && old.base_patch == patch.base_patch, "PATCH_REBUILD_STALE");
  Ok(patch_collect::Rebuild {
    release: name.into(), tag: tag.into(), previous: patch.base_patch.clone(),
    base: old.base_release_tag.unwrap_or_else(|| entry.rolling_tag().unwrap_or(&entry.tag).to_string()),
    original_hash: hash.into(), engine: old.engine.map(|e| e.version), snapshot: old.snapshot_tag.is_some(),
  })
}

/// Collects a partial-update patch from the game source folder.
///
/// Git mode (at least one repository under `source_dir`): committed changes
/// (latest reachable tag -> HEAD) of every repo found under the selected
/// folder. Folder mode (no git at all): every file under the folder is copied
/// — for prepared patch trees. Heavy git/fs work runs on a blocking thread.
/// Progress goes out as `patch-collect-progress`.
#[tauri::command]
pub async fn collect_patch(
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  app: tauri::AppHandle,
  source_dir: String,
  exclude_patterns: Vec<String>,
  release_name: Option<String>,
  rebuild_tag: Option<String>,
) -> Result<patch_collect::PatchCollectResult, String> {
  log::info!("collect_patch: source_dir: {}, exclude_patterns: {}", source_dir, exclude_patterns.len());

  let is_dev = release_name.as_deref().is_some_and(dev_channel);
  let rebuild = if let Some(tag) = rebuild_tag {
    let client = service.lock().await.api_client.clone();
    Some(rebuild_target(&client, release_name.as_deref().unwrap_or_default(), &tag).await.map_err(|e| e.to_string())?)
  } else { None };
  let (expected, offline) = if is_dev && rebuild.is_none() {
    let client = service.lock().await.api_client.clone();
    match tokio::time::timeout(std::time::Duration::from_secs(3), dev_index_head(&client, None)).await {
      Ok(Ok(head)) if dev_build(head.expected_git_tag()) || head.expected_git_tag() == "0.5.5-patch5" => {
        (Some(head.expected_git_tag().to_owned()), false)
      }
      _ => (None, true),
    }
  } else {
    (None, false)
  };
  let result = tokio::task::spawn_blocking(move || {
    let on_progress = |progress: crate::handlers::dto::PatchCollectProgress| {
      let _ = app.emit(EVT_PATCH_COLLECT_PROGRESS, progress);
    };
    let source = PathBuf::from(source_dir);
    if let Some(target) = rebuild {
      patch_collect::rebuild_patch(source, exclude_patterns, &on_progress, target)
    } else if let Some(expected) = expected {
      patch_collect::collect_dev_patch(source, exclude_patterns, &on_progress, &expected)
    } else if offline {
      patch_collect::collect_dev_patch_offline(source, exclude_patterns, &on_progress)
    } else {
      patch_collect::collect_patch(source, exclude_patterns, &on_progress)
    }
  })
  .await
  .map_err(|e| e.to_string())?
  .map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;

  log::info!(
    "collect_patch done: mode: {:?}, repos: {}, changed: {}, deleted: {}",
    result.collect_mode,
    result.repos.len(),
    result.changed,
    result.deleted
  );

  Ok(result)
}

/// Returns `"git"` or `"folder"` for the selected source path, so the collect
/// form can show the automatic mode before anything is collected.
#[tauri::command]
pub async fn detect_patch_source_mode(source_dir: String) -> Result<String, String> {
  let path = std::path::PathBuf::from(&source_dir);
  if !path.is_dir() {
    return Err(format!("source dir does not exist: {}", source_dir));
  }
  let mode = patch_collect::detect_collect_mode(&path);
  Ok(
    match mode {
      patch_collect::CollectMode::Git => "git",
      patch_collect::CollectMode::Folder => "folder",
    }
    .to_string(),
  )
}

/// Cancels an in-progress patch upload by patch name (raw, as typed).
#[tauri::command]
pub async fn cancel_patch_upload(cancel_map: tauri::State<'_, UploadCancelMap>, patchName: String) -> Result<(), String> {
  let key = patch_cancel_key(&patchName);
  match crate::utils::locks::lock(&cancel_map).get(&key) {
    Some(tx) => {
      log::info!("cancel_patch_upload: cancelling '{}'", &key);
      let _ = tx.send(());
    }
    None => log::warn!("cancel_patch_upload: no running upload for '{}'", &key),
  }
  Ok(())
}

/// `true` when `resolve_updates_project` failed because the release or its
/// updates repo does not exist (as opposed to a network/API error).
fn is_updates_repo_missing(message: &str) -> bool {
  message.starts_with("No updates repo found") || (message.starts_with("Release '") && message.ends_with("' not found"))
}

/// Skip reason for `Stage::TagRepos` when `tag_game_repos` found no repository
/// under a provided `game_source_dir` (folder-mode collect source). Distinct
/// from [`crate::consts::SKIP_NO_GAME_SOURCE_DIR`] so the UI hint matches the
/// actual cause.
fn empty_tag_repos_skip() -> (String, &'static str) {
  (
    "No git repositories under the game source dir: nothing was tagged. Next git-mode collect may pick up duplicates.".to_string(),
    crate::consts::SKIP_NO_GAME_REPOS,
  )
}

/// Uploads a patch into the updates repo of a game release.
///
/// Flow: find the updates repo -> detect `base_patch` (latest existing patch
/// release) -> pack the patch folder into split archives with a patch
/// manifest (data*.zip + manifest.json as release assets) -> create tag +
/// release -> upload assets -> tag the changed game git repositories with the
/// patch tag (anchors the diff base for the next patch).
///
/// The release index is NOT re-published here: the index carries the release
/// notes, which the developer writes on the provider's site after the upload,
/// and then republishes the index by hand.
///
/// Every stage is reported as `patch-upload-stage`; `patch-upload-finished`
/// is emitted exactly once, whatever the outcome. The returned `Err` keeps
/// the previous shape: the bare code for USER_CANCELLED /
/// PATCH_UPLOAD_ALREADY_RUNNING / UPLOAD_HASH_MISMATCH, the error text otherwise.
///
/// Retries verify local and remote artifacts using the receipt in the patch folder.
#[tauri::command]
pub async fn upload_patch(
  app: tauri::AppHandle,
  cancel_map: tauri::State<'_, UploadCancelMap>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  name: String,
  patchName: String,
  patchDir: String,
  replace_tag: Option<String>,
  gameSourceDir: Option<String>,
  // Independent of the git source: folder-mode patches need a full base too.
  snapshot_source_dir: Option<String>,
  deletedFiles: Vec<String>,
  baseReleaseTag: Option<String>,
  // `None` — the frontend has no selection for this folder (collected in an
  // earlier session); everything staged then travels.
  updatedFields: Option<Vec<String>>,
  // Engine build pin for patches that touched the engine (plan §4.9).
  engineVersion: Option<String>,
) -> Result<PatchUploadResult, String> {
  let target = StageTarget {
    app: app.clone(),
    patch_tag: make_tag_name(patchName.trim()),
    release_name: name.clone(),
  };
  let reporter = StageReporter::new(target.clone(), PATCH_UPLOAD_EVENTS);

  let outcome = run_upload_patch(
    &reporter,
    cancel_map.inner(),
    service.inner(),
    &name,
    &patchName,
    &patchDir,
    replace_tag.as_deref(),
    gameSourceDir,
    snapshot_source_dir,
    deletedFiles,
    baseReleaseTag,
    updatedFields,
    engineVersion,
  )
  .await;

  let mut finished = PatchUploadFinishedPayload {
    patch_tag: target.patch_tag.clone(),
    release_name: target.release_name.clone(),
    kind: UploadFinishedKind::Done,
    stage: None,
    message: None,
    code: None,
    result: None,
  };
  let reply = match outcome {
    Ok(result) => {
      finished.result = Some(result.clone());
      Ok(result)
    }
    Err((stage, message, code)) => {
      let is_cancel = code.as_deref() == Some(crate::consts::ERR_USER_CANCELLED);
      finished.kind = if is_cancel { UploadFinishedKind::Cancelled } else { UploadFinishedKind::Failed };
      finished.stage = Some(stage);
      // The frontend matches these codes on the bare `Err` string.
      let reply = match code.as_deref() {
        Some(
          c @ (crate::consts::ERR_USER_CANCELLED
          | crate::consts::ERR_PATCH_UPLOAD_ALREADY_RUNNING
          | crate::consts::ERR_UPLOAD_HASH_MISMATCH),
        ) => c.to_string(),
        _ => message.clone(),
      };
      finished.message = Some(message);
      finished.code = code;
      Err(reply)
    }
  };

  log::info!(
    "upload_patch finished: release: {} patch: {} kind: {:?} stage: {:?} code: {:?}",
    &finished.release_name,
    &finished.patch_tag,
    finished.kind,
    finished.stage,
    finished.code
  );
  let _ = app.emit("patch-upload-finished", finished);
  reply
}

const PUBLISHED: &str = ".gw-patch-published.json";

#[derive(Serialize, serde::Deserialize)]
struct PublishedPatch {
  tag: String,
  manifest_sha256: String,
  // Recorded only after create_release succeeded. A retry may fill missing
  // assets in this release, never adopt a pre-existing remote release.
  #[serde(default)]
  pending: Option<(String, String)>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  mirrors: Vec<(String, String)>,
}

fn previous_patch(dir: &Path, tag: &str) -> anyhow::Result<Option<crate::handlers::dto::ReleaseManifest>> {
  let rel = Path::new(crate::consts::PATCH_ARCHIVE_DIR).join(MANIFEST_NAME);
  crate::utils::paths::check_install_path(dir, &rel)?;
  let path = dir.join(rel);
  if !path.try_exists()? { return Ok(None); }
  let m: crate::handlers::dto::ReleaseManifest = serde_json::from_slice(&fs::read(path)?)?;
  Ok((m.patch_name.as_deref() == Some(tag)).then_some(m))
}

// A directory already published under this tag must produce the exact same
// manifest and archives on the second mirror. Keep its known-good pack on
// disk when a changed checkout or another selection would change the bytes.
pub(super) fn check_published(dir: &Path, tag: &str, json: &str) -> Result<(), String> {
  let path = dir.join(PUBLISHED);
  if !path.try_exists().map_err(|e| e.to_string())? { return Ok(()); }
  crate::utils::paths::check_install_path(dir, Path::new(PUBLISHED)).map_err(|e| e.to_string())?;
  let prior: PublishedPatch = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
    .map_err(|e| e.to_string())?;
  if prior.tag == tag && prior.manifest_sha256 != crate::service::pack_snapshot::job_id(json) {
    return Err("UPLOAD_MANIFEST_CHANGED".into());
  }
  Ok(())
}

fn remember_published(dir: &Path, tag: &str, json: &[u8]) -> anyhow::Result<()> {
  save_receipt(dir, tag, json, None, Vec::new())
}

fn save_receipt(dir: &Path, tag: &str, json: &[u8], pending: Option<(String, String)>, mirrors: Vec<(String, String)>) -> anyhow::Result<()> {
  let receipt = PublishedPatch {
    tag: tag.to_owned(),
    manifest_sha256: crate::service::pack_snapshot::job_id(std::str::from_utf8(json)?),
    pending,
    mirrors,
  };
  crate::utils::paths::check_install_path(dir, Path::new(PUBLISHED))?;
  let path = dir.join(format!(".gw-patch-{}.tmp", uuid::Uuid::new_v4()));
  fs::write(&path, serde_json::to_vec_pretty(&receipt)?)?;
  crate::service::unpack::replace_file(&path, &dir.join(PUBLISHED))?;
  Ok(())
}

fn read_receipt(dir: &Path) -> anyhow::Result<Option<PublishedPatch>> {
  let path = dir.join(PUBLISHED);
  if !path.try_exists()? { return Ok(None); }
  crate::utils::paths::check_install_path(dir, Path::new(PUBLISHED))?;
  Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
}

fn verified_receipt(
  dir: &Path, tag: &str, prior: Option<&crate::handlers::dto::ReleaseManifest>,
) -> anyhow::Result<Option<PublishedPatch>> {
  let Some(receipt) = read_receipt(dir)?.filter(|r| r.tag == tag) else { return Ok(None) };
  let manifest = prior.ok_or_else(|| anyhow::anyhow!("UPLOAD_MANIFEST_CHANGED"))?;
  let json = serde_json::to_string_pretty(manifest)?;
  anyhow::ensure!(receipt.manifest_sha256 == crate::service::pack_snapshot::job_id(&json), "UPLOAD_MANIFEST_CHANGED");
  Ok(Some(receipt))
}

fn can_resume(dir: &Path, tag: &str, provider: &str, project: &str) -> anyhow::Result<bool> {
  Ok(read_receipt(dir)?.is_some_and(|receipt| {
    receipt.tag == tag && receipt.pending.iter().chain(&receipt.mirrors).any(|(p, id)| p == provider && id == project)
  }))
}

// Publication dates change when a release is re-created. Follow base_patch
// links instead. Do not extend an incomplete or branching release chain.
fn chain_tip(links: Vec<(String, Option<String>)>) -> anyhow::Result<Option<String>> {
  let mut children = std::collections::HashMap::new();
  let mut tags = std::collections::HashSet::new();
  for (tag, base) in links {
    anyhow::ensure!(!tag.is_empty() && tags.insert(tag.clone()), "Duplicate patch tag: {}", tag);
    anyhow::ensure!(children.insert(base.unwrap_or_default(), tag).is_none(), "Ambiguous patch chain");
  }
  let mut tip = String::new();
  while let Some(next) = children.remove(&tip) { tip = next; }
  anyhow::ensure!(children.is_empty(), "Missing or circular patch dependency");
  Ok((!tip.is_empty()).then_some(tip))
}

fn matching_uploads(
  expected: &[ReleaseManifestFile], remote: &[crate::providers::dto::AssetSha256],
) -> anyhow::Result<std::collections::HashSet<String>> {
  let mut matched = std::collections::HashSet::new();
  for asset in remote {
    let same = expected.iter().any(|f| f.name == asset.name && asset.size.is_none_or(|n| n == f.size)
      && f.sha256.as_ref().zip(asset.sha256.as_ref()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)));
    anyhow::ensure!(same && matched.insert(asset.name.clone()), "Unexpected remote patch asset: {}", asset.name);
  }
  Ok(matched)
}

fn restore_inputs(
  saved: &patch_collect::PatchSource,
  previous: Option<&crate::handlers::dto::ReleaseManifest>,
  base_patch: Option<&str>,
  deleted: &mut Vec<String>,
  base_tag: &mut Option<String>,
  fields: &mut Option<Vec<String>>,
) -> anyhow::Result<()> {
  if let Some(old) = previous {
    anyhow::ensure!(old.base_patch.as_deref() == base_patch, "Patch chain mismatch: expected {:?}, found {:?}", old.base_patch, base_patch);
    if fields.is_none() { *fields = Some(old.updated_fields.clone()); }
    if deleted.is_empty() { *deleted = old.deleted_files.clone(); }
    if base_tag.is_none() { *base_tag = old.base_release_tag.clone(); }
  }
  if !saved.deleted_files.is_empty() {
    if !deleted.is_empty() {
      deleted.sort();
      anyhow::ensure!(*deleted == saved.deleted_files, "Conflicting patch deletions");
    }
    *deleted = saved.deleted_files.clone();
  }
  if let Some(tag) = &saved.base_tag {
    anyhow::ensure!(base_tag.as_ref().is_none_or(|v| v == tag), "Conflicting patch source tag");
    *base_tag = Some(tag.clone());
  }
  Ok(())
}

async fn dev_updates_project(client: &ApiClient, id: &str, name: &str) -> anyhow::Result<String> {
  let api = client.get_provider(id)?;
  api.load_manifest().await?;
  anyhow::ensure!(!api.get_token().trim().is_empty(), "DEV_UPLOAD_TOKEN_REQUIRED");
  let releases = api.get_releases(false).await?;
  let release = releases.into_iter().find(|r| r.name == name || dev_channel(&r.name) || dev_channel(&r.path))
    .ok_or_else(|| anyhow::anyhow!("Global War Dev not found on {id}"))?;
  let key = if api.is_suppot_subgroups() { release.id.to_string() } else { release.name.clone() };
  let repos = api.get_updates_repos_by_name(&key).await?;
  if let Some(repo) = repos.into_iter().next() {
    return Ok(if api.is_suppot_subgroups() { repo.id.to_string() } else { repo.name });
  }
  let created = if api.is_suppot_subgroups() {
    api.create_repo("updates_1", "updates_1", &key).await?
  } else {
    let repo_name = format!("{}_updates_1", make_tag_name(&release.name));
    api.create_repo(&repo_name, &release.name, "").await?
  };
  api.invalidate_projects_cache();
  Ok(if api.is_suppot_subgroups() { created.id.to_string() } else { created.name })
}

async fn retry_asset<F: std::future::Future<Output = Result<bool, String>> + Send>(
  stop: &mut broadcast::Receiver<()>, delay: std::time::Duration,
  mut send: impl FnMut(bool) -> F,
  mut report: impl FnMut(u32, &str),
) -> Result<bool, String> {
  for attempt in 0..=3 {
    let result = tokio::select! {
      biased;
      _ = stop.recv() => return Err(crate::consts::ERR_USER_CANCELLED.into()),
      result = send(attempt > 0) => result,
    };
    match result {
      Err(e) if attempt < 3 && e != crate::consts::ERR_USER_CANCELLED => {
        report(attempt + 1, &e);
        tokio::select! {
          _ = stop.recv() => return Err(crate::consts::ERR_USER_CANCELLED.into()),
          _ = tokio::time::sleep(delay * (1 << attempt)) => {}
        }
      }
      result => return result,
    }
  }
  unreachable!()
}

#[allow(clippy::too_many_arguments)]
async fn publish_patch_assets(
  reporter: &StageReporter<PatchUploadStage>, api: &(dyn ApiProvider + Send + Sync),
  project_id: &str, tag_name: &str, pack_dir: &Path, files: &[ReleaseManifestFile], json: &[u8],
  cancel_tx: &broadcast::Sender<()>, cancel_rx: &mut broadcast::Receiver<()>,
  prefix: &str, already_exists: bool, first_patch: bool, dev: bool, done: &std::sync::atomic::AtomicU32,
) -> Result<(), StageFailure<PatchUploadStage>> {
  use PatchUploadStage as Stage;
  // ------------------------------------------------------------------
  // 5. Create tag + release.
  // ------------------------------------------------------------------
  reporter.start(Stage::CreateRelease);
  if cancel_requested(cancel_rx) {
    return Err(reporter.fail(Stage::CreateRelease, "Upload cancelled", Some(crate::consts::ERR_USER_CANCELLED)));
  }
  let physical: Vec<_> = files.iter().cloned().map(|mut f| {
    f.name = format!("{prefix}{}", f.name);
    f
  }).collect();
  let files = physical.as_slice();
  let first_assets: Vec<CreateReleaseAsset> = files
    .iter()
    .map(|file| {
      let url = crate::handlers::upload_v2::build_asset_url(&api.get_asset_url(), project_id, "gw_releases", tag_name, &file.name);
      CreateReleaseAsset {
        file_name: file.name.clone(),
        file_download_url: url,
      }
    })
    .collect();

  let inventory = async || -> anyhow::Result<_> {
    let mut list = api.get_release_assets_sha256(project_id, tag_name).await?;
    if !prefix.is_empty() { list.retain(|a| a.name.starts_with(prefix)); }
    Ok(list)
  };
  let mut uploaded = std::collections::HashSet::new();
  let upload_template = if already_exists {
    let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
    api.clear_upload_starters(project_id, tag_name, &names).await
      .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
    let remote = inventory().await
      .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
    uploaded = matching_uploads(files, &remote)
      .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
    api.ensure_release_asset_links(project_id, tag_name, &first_assets).await
      .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
    api.get_release_upload_url(project_id, tag_name).await
      .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?
  } else {
    if first_patch {
      let _ = api.add_file_to_repo(project_id, ".gitkeep", "", "Initialize updates repo", DEFAULT_BRANCH).await;
    }
    reporter.log(format!("Creating tag '{}' in updates repo ...", tag_name));
    if let Err(e) = api.create_tag(project_id, tag_name, DEFAULT_BRANCH).await {
      reporter.warn(Stage::CreateRelease, format!("create_tag '{}' failed (may already exist): {}", tag_name, e), None);
    }
    reporter.log(format!("Creating release '{}' ...", tag_name));
    let created = api.create_release(project_id, tag_name, first_assets).await
      .map_err(|e| reporter.fail(Stage::CreateRelease, format!("create_release '{}' failed: {}", tag_name, e), None))?;

    if !dev {
      save_receipt(pack_dir, tag_name, json, Some((api.id().to_owned(), project_id.to_owned())), Vec::new())
        .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
    }
    created.upload_url
  };
  reporter.done(Stage::CreateRelease);

  // ------------------------------------------------------------------
  // 6. Upload every asset (with server-side hash verification).
  // ------------------------------------------------------------------
  reporter.start(Stage::Upload);
  let grand_total: u64 = files.iter().map(|f| f.size).sum();
  let total_count = files.len() as u32 * if dev { 2 } else { 1 };
  let mut uploaded_before: u64 = 0;

  for file in files {
    let asset_url = build_asset_url(&upload_template, project_id, "gw_releases", tag_name, &file.name);
    let asset_name = file.name.clone();
    let logical = asset_name.strip_prefix(prefix).unwrap_or(&asset_name);
    let display = if dev { format!("{} · {}", api.id(), logical) } else { logical.to_owned() };
    let total_size = file.size;
    let file_path = pack_dir.join(logical);

    // Upload + server-side hash verification loop: on a mismatch the remote
    // asset is deleted and re-uploaded, up to MAX_UPLOAD_VERIFY_RETRIES times.
    let mut verify_attempts: u32 = 0;
    if uploaded.contains(&asset_name) {
      reporter.log(format!("File {} already verified on server", &asset_name));
    }
    while !uploaded.contains(&asset_name) {
      // Cancel check before each attempt.
      if cancel_requested(cancel_rx) {
        return Err(reporter.fail(
          Stage::Upload,
          format!("Patch upload cancelled before file: {}", &file.name),
          Some(crate::consts::ERR_USER_CANCELLED),
        ));
      }

      let send = |retry: bool| {
        let (asset_name, display, file_path, asset_url) = (&asset_name, &display, &file_path, &asset_url);
        async move {
          if retry {
            // A lost response can mean the entire file is already on the server.
            api.clear_upload_starters(project_id, tag_name, &[asset_name.as_str()]).await.map_err(|e| e.to_string())?;
            let remote = inventory().await.map_err(|e| e.to_string())?;
            let matches = matching_uploads(files, &remote).map_err(|e| e.to_string())?;
            if matches.contains(asset_name) { return Ok(true); }
          }
          emit_file_status(&reporter.target, display, UploadFileStatus::Uploading);
          let sent = upload_patch_asset_stream(
            &reporter.target, api, file_path, display.clone(), asset_url.clone(),
            total_size, uploaded_before, grand_total, cancel_tx.subscribe(),
          ).await?;
          if sent != total_size { return Err(format!("Interrupted upload: {sent}/{total_size}")); }
          Ok(false)
        }
      };
      let result = retry_asset(cancel_rx, std::time::Duration::from_secs(2), send, |attempt, error| {
        emit_file_status(&reporter.target, &display, UploadFileStatus::Retrying);
        reporter.log(format!("{display}: {error}. Retry {attempt}/3"));
      }).await.map_err(|e| {
        let code = (e == crate::consts::ERR_USER_CANCELLED).then_some(crate::consts::ERR_USER_CANCELLED);
        reporter.fail(Stage::Upload, format!("{display}: {e}"), code)
      })?;
      if result { break; }

      let Some(expected) = file.sha256.as_deref().filter(|s| !s.is_empty()) else {
        break;
      };

      emit_file_status(&reporter.target, &display, UploadFileStatus::Verifying);
      match super::upload_v2::uploaded_hash(api, project_id, tag_name, &asset_name).await {
        Ok(remote) if remote.eq_ignore_ascii_case(expected) => {
          reporter.log(format!("File {}: sha256 verified on server", &asset_name));
          break;
        }
        Ok(remote) => {
          verify_attempts += 1;
          if verify_attempts > crate::consts::MAX_UPLOAD_VERIFY_RETRIES {
            return Err(reporter.fail(
              Stage::Upload,
              format!("File {}: server sha256 {} != local {} after {} attempts", &asset_name, &remote, expected, crate::consts::MAX_UPLOAD_VERIFY_RETRIES),
              Some(crate::consts::ERR_UPLOAD_HASH_MISMATCH),
            ));
          }
          reporter.log(format!("File {}: server sha256 {} != local {}, deleting asset and re-uploading (attempt {}/{})", &asset_name, &remote, expected, verify_attempts, crate::consts::MAX_UPLOAD_VERIFY_RETRIES));
          if let Err(e) = api.delete_release_asset(project_id, tag_name, &asset_name).await {
            // Fatal: see the identical comment in upload_v2.rs — GitHub
            // rejects a re-upload under an existing asset name, so a failed
            // delete must not be swallowed as a warning.
            return Err(reporter.fail(
              Stage::Upload,
              format!("File {}: failed to delete stale asset before re-upload: {}", &asset_name, e),
              Some(crate::consts::ERR_UPLOAD_HASH_MISMATCH),
            ));
          }
          emit_file_status(&reporter.target, &display, UploadFileStatus::Retrying);
        }
        Err(e) => return Err(reporter.fail(Stage::Upload, e.to_string(), None)),
      }
    }

    uploaded_before += total_size;
    let done_count = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    emit_file_status(&reporter.target, &display, UploadFileStatus::Done);
    reporter.target.emit_files_count(done_count, total_count);
    reporter.log(format!("File {} uploaded successful !", &asset_name));
  }

  if dev || !prefix.is_empty() {
    let remote = inventory().await
      .map_err(|e| reporter.fail(Stage::Upload, e.to_string(), None))?;
    let matched = matching_uploads(files, &remote).map_err(|e| reporter.fail(Stage::Upload, e.to_string(), None))?;
    if matched.len() != files.len() {
      return Err(reporter.fail(Stage::Upload, "Incomplete remote patch inventory", Some(crate::consts::ERR_UPLOAD_HASH_MISMATCH.into())));
    }
  }
  Ok(())
}

/// Body of [`upload_patch`], split into stages. Every failure is reported by
/// `reporter.fail` (stage event + log) before it is returned.
#[allow(clippy::too_many_arguments)]
async fn run_upload_patch(
  reporter: &StageReporter<PatchUploadStage>,
  cancel_map: &UploadCancelMap,
  service: &Arc<Mutex<Service>>,
  name: &str,
  patch_name: &str,
  patch_dir: &str,
  replace_tag: Option<&str>,
  game_source_dir: Option<String>,
  snapshot_source_dir: Option<String>,
  mut deleted_files: Vec<String>,
  mut base_release_tag: Option<String>,
  mut updated_fields: Option<Vec<String>>,
  engine_version: Option<String>,
) -> Result<PatchUploadResult, StageFailure<PatchUploadStage>> {
  use PatchUploadStage as Stage;
  let app = &reporter.target.app;
  let tag_name = reporter.target.patch_tag.clone();
  let dev = dev_channel(name);
  // Reopening a collected patch after restart loses the collector form.
  // The full game selected for Dev snapshots also anchors the Git tags.
  let game_source_dir = if dev && game_source_dir.as_deref().is_none_or(|p| p.trim().is_empty() || Path::new(p) == Path::new(patch_dir)) {
    snapshot_source_dir.clone()
  } else {
    game_source_dir
  };

  // ------------------------------------------------------------------
  // 1. Prepare: validate, find the updates repo, detect base_patch.
  // ------------------------------------------------------------------
  // Cancel map guard (keyed distinctly from full-release uploads). The
  // receiver is subscribed before the key is visible, so a cancel sent at any
  // later point is seen by the check before each file.
  let cancel_key = patch_cancel_key(patch_name);
  let (cancel_tx, mut cancel_rx) = broadcast::channel::<()>(1);
  let already_running = {
    let mut map = crate::utils::locks::lock(cancel_map);
    if map.contains_key(&cancel_key) || (dev && map.contains_key(super::upload_v2::FULL_UPLOAD)) {
      true
    } else {
      map.insert(cancel_key.clone(), cancel_tx.clone());
      if dev { map.insert(super::upload_v2::FULL_UPLOAD.into(), cancel_tx.clone()); }
      false
    }
  };
  if already_running {
    // Checked BEFORE the first stage event: a duplicate start must not emit
    // `prepare running`, which the frontend treats as the start of a new
    // upload of that release. Only `patch-upload-finished` reports it.
    let message = format!("Upload of patch '{}' is already running", &tag_name);
    log::warn!("upload_patch: {}", &message);
    return Err((Stage::Prepare, message, Some(crate::consts::ERR_PATCH_UPLOAD_ALREADY_RUNNING.to_string())));
  }
  scopeguard::defer! {
    let mut map = crate::utils::locks::lock(cancel_map);
    map.remove(&cancel_key);
    if dev { map.remove(super::upload_v2::FULL_UPLOAD); }
  };

  reporter.start(Stage::Prepare);

  if patch_name.trim().is_empty() {
    return Err(reporter.fail(Stage::Prepare, "Patch name must not be empty", None));
  }
  if !Path::new(patch_dir).is_dir() {
    return Err(reporter.fail(Stage::Prepare, format!("Patch dir does not exist: {}", patch_dir), None));
  }
  crate::utils::patch_markers::assert_safe_patch_name(&tag_name)
    .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
  if tag_name.starts_with('.') || !git2::Reference::is_valid_name(&format!("refs/tags/{}", tag_name)) {
    return Err(reporter.fail(Stage::Prepare, "Invalid patch tag", None));
  }
  let _source_guard = super::compress::PackGuard::acquire(Path::new(patch_dir))
    .map_err(|e| reporter.fail(Stage::Prepare, e, None))?;
  let saved = patch_collect::PatchSource::load(Path::new(patch_dir))
    .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?.unwrap_or_default();
  let replacement = saved.rebuild.as_ref();
  if replace_tag != replacement.map(|r| r.tag.as_str())
    || replacement.is_some_and(|r| r.release != name || r.tag != tag_name || saved.commits.is_empty()) {
    return Err(reporter.fail(Stage::Prepare, "PATCH_REBUILD_STALE", None));
  }
  let prior = previous_patch(Path::new(patch_dir), &tag_name)
    .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
  // A hand-typed pin becomes a tag lookup and a cache dir name on the
  // player's side: reject anything that cannot be one.
  let prior_pin = prior.as_ref().and_then(|m| m.engine.as_ref()).map(|e| e.version.as_str());
  let requested_pin = match replacement {
    Some(target) => target.engine.as_deref(),
    None => engine_version.as_deref().filter(|v| !v.trim().is_empty()).or(prior_pin),
  };
  let manual_engine_pin = engine_detect::normalize_manual_pin(requested_pin).map_err(|code| {
    reporter.fail(
      Stage::Prepare,
      format!("Invalid engine version '{}'", engine_version.as_deref().unwrap_or("")),
      Some(code),
    )
  })?;


  // Get api_client (drop Service guard immediately, mirrors upload_v2).
  let api_client = {
    let service_guard = service.lock().await;
    service_guard.api_client.clone()
  };
  reporter.log(format!("Uploading patch '{}' for release '{}' ...", &tag_name, name));
  let dev_head = if dev && replacement.is_none() {
    if !dev_build(&tag_name) || snapshot_source_dir.is_none() || game_source_dir.as_deref().is_none_or(str::is_empty) || saved.commits.is_empty() {
      return Err(reporter.fail(Stage::Prepare, "DEV_PATCH_SOURCE_REQUIRED", Some("DEV_PATCH_SOURCE_REQUIRED".into())));
    }
    let head = dev_index_head(&api_client, Some(&tag_name)).await.map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    let expected = head.expected_git_tag();
    if saved.base_tag.as_deref() != Some(expected) || tag_name.as_str() <= expected {
      return Err(reporter.fail(Stage::Prepare, "STALE_DEV_BUILD", Some("STALE_DEV_BUILD".into())));
    }
    Some(head)
  } else {
    None
  };
  let projects = if dev {
    let (github, gitlab) = tokio::try_join!(
      dev_updates_project(&api_client, DEV_PROVIDERS[0], name),
      dev_updates_project(&api_client, DEV_PROVIDERS[1], name),
    ).map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    vec![(DEV_PROVIDERS[0].to_owned(), github), (DEV_PROVIDERS[1].to_owned(), gitlab)]
  } else {
    let updates_project = resolve_updates_project(&api_client, name).await.map_err(|e| {
      log_full_error(&e);
      let message = e.to_string();
      let code = is_updates_repo_missing(&message).then_some(crate::consts::ERR_UPDATES_REPO_NOT_FOUND);
      reporter.fail(Stage::Prepare, message, code)
    })?;
    let project_id = project_id_for(&api_client, &updates_project).map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    let api = api_client.current_provider().map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    vec![(api.id().to_owned(), project_id)]
  };
  let pack_dir = Path::new(patch_dir).join(crate::consts::PATCH_ARCHIVE_DIR);
  let mut already_exists_on = Vec::new();
  let mut base_patch = None;
  for (provider, project_id) in &projects {
    let api = api_client.get_provider(provider).map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    reporter.log(format!("{} updates repository: {}", api.id(), project_id));
    crate::utils::http_cache::invalidate_urls_containing(&format!("{}/releases", project_id)).await;
    let repo_releases = api.get_repo_releases(project_id).await.map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    let already_exists = repo_releases.iter().any(|r| r.tag_name == tag_name);
    if let Some(target) = replacement {
      let live = crate::service::index_publisher::live_index(api).await
        .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
      let row = live.releases.iter().find(|r| r.name == name)
        .and_then(|r| r.patches.iter().find(|p| p.tag == tag_name));
      let current = row.and_then(|p| crate::service::index_publisher::patch_digest(p).ok());
      let receipt = read_receipt(&pack_dir).map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
      if !already_exists || row.is_none_or(|p| p.base_patch != target.previous)
        || current.is_none_or(|hash| hash != target.original_hash && !receipt.as_ref().is_some_and(|r| r.tag == tag_name && r.manifest_sha256 == hash))
      {
        return Err(reporter.fail(Stage::Prepare, "PATCH_REBUILD_STALE", None));
      }
      already_exists_on.push(true);
      base_patch = target.previous.clone();
      continue;
    }
    if already_exists && !can_resume(&pack_dir, &tag_name, api.id(), project_id)
      .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?
    {
      return Err(reporter.fail(Stage::Prepare, format!("Release '{}' already exists on {}", tag_name, api.id()), Some(crate::consts::ERR_RELEASE_EXISTS)));
    }
    already_exists_on.push(already_exists);
    let mut links = Vec::new();
    for release in repo_releases.iter().filter(|r| r.tag_name != tag_name) {
      if let Some(head) = &dev_head
        && head.rolling && (!dev_build(&release.tag_name) || release.tag_name <= head.base)
      {
        continue;
      }
      let (m, _) = crate::service::index_publisher::checked_patch(api, project_id, &release.tag_name, &release.assets)
        .await.map_err(|e| reporter.fail(Stage::Prepare, format!("{}: {:#}", release.tag_name, e), None))?;
      if dev_head.as_ref().is_none_or(|head| !head.rolling || m.base_release_tag.as_ref() == Some(&head.base)) {
        links.push((release.tag_name.clone(), m.base_patch));
      }
    }
    let tip = chain_tip(links).map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
    if let Some(head) = &dev_head
      && tip.as_deref() != head.patch.as_deref()
    {
      return Err(reporter.fail(Stage::Prepare, "DEV_PATCH_INDEX_MISMATCH", Some("DEV_PATCH_INDEX_MISMATCH".into())));
    }
    base_patch = tip;
  }
  if let Some(head) = &dev_head {
    // Collected Git diff points to the chain tip. The wire manifest pins the
    // full build separately, including when a previous patch is its parent.
    base_release_tag = saved.base_tag.clone();
    if prior.as_ref().is_some_and(|p| p.base_release_tag.as_ref() != Some(&head.base)) {
      return Err(reporter.fail(Stage::Prepare, "STALE_DEV_BUILD", Some("STALE_DEV_BUILD".into())));
    }
  }
  if replacement.is_some() { base_release_tag = saved.base_tag.clone(); }
  restore_inputs(&saved, prior.as_ref(), base_patch.as_deref(), &mut deleted_files, &mut base_release_tag, &mut updated_fields)
    .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
  if let Some(head) = dev_head {
    base_release_tag = Some(head.base);
  }
  if let Some(target) = replacement {
    base_release_tag = Some(target.base.clone());
  }
  if let Some(bp) = &base_patch {
    reporter.log(format!("Base patch: {}", bp));
  } else {
    reporter.log("First patch after full release".to_string());
  }

  let pack_dir_str = pack_dir.to_string_lossy().into_owned();
  let resume = verified_receipt(&pack_dir, &tag_name, prior.as_ref())
    .map_err(|e| reporter.fail(Stage::Prepare, e.to_string(), None))?;
  let mut manifest = if let Some(receipt) = &resume {
    let packaged = prior.as_ref().cloned().ok_or_else(|| reporter.fail(Stage::Prepare, "UPLOAD_MANIFEST_CHANGED", None))?;
    if packaged.snapshot_tag.is_some() {
      deleted_files.retain(|p| !p.replace('\\', "/").eq_ignore_ascii_case(crate::service::pack_snapshot::MARKER));
    }
    for path in &mut deleted_files { *path = path.replace('\\', "/"); }
    deleted_files.sort();
    if (dev && receipt.mirrors != projects)
      || (replacement.map_or(dev, |t| t.snapshot) && packaged.snapshot_tag.as_deref() != Some(&tag_name))
      || manual_engine_pin.as_deref() != prior_pin
      || updated_fields.as_ref().is_some_and(|fields| fields != &packaged.updated_fields)
      || deleted_files != packaged.deleted_files
      || base_release_tag != packaged.base_release_tag
    {
      return Err(reporter.fail(Stage::Prepare, "UPLOAD_MANIFEST_CHANGED", None));
    }
    reporter.done(Stage::Prepare);
    for stage in [Stage::FeFragment, Stage::SaveBreakScan] {
      reporter.skipped(stage, format!("Reusing packaged patch {tag_name}"), None);
    }
    if packaged.breaks_saves {
      reporter.warn(Stage::SaveBreakScan, "This patch breaks existing save games".to_string(), Some(crate::consts::WARN_SAVE_BREAKING));
    }
    reporter.start(Stage::Packing);
    reporter.log(format!("Checking existing patch archives: {pack_dir_str}"));
    packaged
  } else {
    if replacement.is_none() && let Some(base) = &snapshot_source_dir {
      crate::service::pack_snapshot::Plan::new(tag_name.clone(), Path::new(base))
        .map_err(|e| reporter.fail(Stage::Prepare, e, None))?;
    }
    // Engine pin (fixes plan §1.2): a patch that changes engine binaries
    // (`bin/*.dll|exe`) is checked against the xray-16 tags — xrCore of the
    // patch (else of the game source folder) carries its commit. Detected and
    // no pin passed → the detected build is the pin; a pin passed by hand is
    // kept and only compared.
    let engine_version = if let Some(target) = replacement { target.engine.clone() } else {
      let touches_engine = engine_detect::has_engine_binaries(Path::new(patch_dir));
      let game_source = game_source_dir.as_deref().filter(|s| !s.is_empty()).map(Path::new);
      let mut sources: Vec<&Path> = vec![Path::new(patch_dir)];
      sources.extend(game_source);
      let outcome = engine_detect::detect_for_upload(service, &sources, touches_engine, Some(name)).await;
      if let engine_detect::DetectOutcome::Detected(d) = &outcome {
        reporter.log(format!(
          "Engine build detected: {} (commit {}, published in engine_1: {})",
          d.version.as_deref().unwrap_or("not an xray-16 release"),
          d.commit.as_deref().unwrap_or("unknown"),
          if d.published_checked { if d.published { "yes" } else { "no" } } else { "not checked" }
        ));
      }
      let (pin, warnings) = engine_detect::decide_engine_pin(manual_engine_pin.as_deref(), &outcome);
      for w in warnings {
        reporter.warn(Stage::Prepare, w.message, Some(w.code));
      }
      match (&pin, &manual_engine_pin) {
        (Some(p), None) => reporter.log(format!("Engine pin (detected): {}", p)),
        (Some(p), Some(_)) => reporter.log(format!("Engine pin: {}", p)),
        _ => {}
      }
      pin
    };
    reporter.done(Stage::Prepare);

    // ------------------------------------------------------------------
    // 2. Faction editor settings fragment.
    // ------------------------------------------------------------------
    // Name the faction-editor fragment after the patch and drop the props the
    // developer unticked. The collector could not do this: the patch tag only
    // exists here. Invalid settings must not be silently dropped.
    reporter.start(Stage::FeFragment);
    let fe_updated_fields = match selected_fragment(Path::new(patch_dir), &tag_name, updated_fields.as_deref()).map(|fragment| fragment.fields) {
      Ok(fields) => {
        if !fields.is_empty() {
          reporter.log(format!("Faction editor settings in this patch: {}", fields.join(", ")));
          reporter.done(Stage::FeFragment);
        } else if fe_fragment_staged(Path::new(patch_dir)) {
          // Only reachable now when the developer unticked every prop, since an
          // absent selection ships everything. Still worth saying out loud.
          reporter.skipped(
            Stage::FeFragment,
            "A faction editor settings fragment is staged in this folder, but every prop was unticked — the patch ships without settings.".to_string(),
            None,
          );
        } else {
          reporter.skipped(Stage::FeFragment, "No faction editor settings in this patch".to_string(), None);
        }
        fields
      }
      Err(e) => {
        return Err(reporter.fail(Stage::FeFragment, e.to_string(), None));
      }
    };

    // ------------------------------------------------------------------
    // 3. Save-breaking scan.
    // ------------------------------------------------------------------
    // Source of truth for the save-breaking flag: re-scan the actual folder and
    // the delete list. `upload_patch` receives a folder the collector may have
    // built in an earlier session (or that was touched by hand), so the collect
    // result cannot be trusted here. The walk is cheap — the packer reads the
    // same files right after.
    reporter.start(Stage::SaveBreakScan);
    let save_breaking_files = patch_collect::scan_save_breaking(Path::new(patch_dir), &deleted_files);
    let breaks_saves = !save_breaking_files.is_empty();
    if breaks_saves {
      let shown = save_breaking_files.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
      reporter.warn(
        Stage::SaveBreakScan,
        format!(
          "This patch breaks existing save games, marker files ({}): {}",
          save_breaking_files.len(),
          shown
        ),
        Some(crate::consts::WARN_SAVE_BREAKING),
      );
    }
    reporter.done(Stage::SaveBreakScan);

    // ------------------------------------------------------------------
    // 4. Pack the patch folder into split archives + patch manifest.
    // ------------------------------------------------------------------
    reporter.start(Stage::Packing);
    // Next to the patch, not in %TEMP%: a failed or partial upload then leaves
    // a ready archive the developer can re-upload by hand.


    let patch_meta = PatchMeta {
      reuse_snapshot: replacement.is_some_and(|t| t.snapshot),
      patch_name: tag_name.clone(),
      base_patch: base_patch.clone(),
      base_release_tag: base_release_tag.filter(|s| !s.is_empty()),
      deleted_files,
      updated_fields: fe_updated_fields,
      breaks_saves,
      engine_version: engine_version.filter(|s| !s.is_empty()),
    };

    reporter.log("Packing patch archives ...".to_string());
    let (manifest, skipped_files, addon_warnings) = pack_split_archives_reported(
      app,
      PackProgress {
        event: crate::consts::EVT_PATCH_PACK_PROGRESS,
        tag: Some(PackProgressTag {
          patch_tag: reporter.target.patch_tag.clone(),
          release_name: reporter.target.release_name.clone(),
        }),
        hash_progress: true,
      },
      patch_dir.to_string(),
      pack_dir_str.clone(),
      PATCH_CHUNK_SIZE_MB,
      patch_pack_excludes(),
      None,
      None,
      Some(patch_meta),
      Vec::new(),
      // A patch never ships the addons the launcher installed (decision 59/3)
      false,
      snapshot_source_dir.filter(|_| replacement.is_none()).map(|dir| crate::service::pack_snapshot::Request {
        tag: tag_name.clone(),
        base: Some(dir.into()),
      }),
    )
    .await
    .map_err(|e| reporter.fail(Stage::Packing, e, None))?;

    if replacement.is_some() && !skipped_files.is_empty() { return Err(reporter.fail(Stage::Packing, "PATCH_REBUILD_INCOMPLETE", None)); }
    if !skipped_files.is_empty() {
      reporter.warn(
        Stage::Packing,
        format!(
          "{} unreadable file(s) were left out of the patch: {}",
          skipped_files.len(),
          skipped_files.join(", ")
        ),
        Some(crate::consts::WARN_PACK_SKIPPED_FILES),
      );
    }
    // Linked folders of development left out, unreadable markers (packed): the log of the upload only
    for w in &addon_warnings {
      reporter.log(format!("Pack: {} '{}': {}", w.code, w.folder, w.detail));
    }

    manifest
  };

  let snapshot_id = if replacement.is_none() && manifest.snapshot_tag.is_some() {
    let json = fs::read_to_string(pack_dir.join(MANIFEST_NAME))
      .map_err(|e| reporter.fail(Stage::Packing, e.to_string(), None))?;
    crate::service::pack_snapshot::prepared(app, &json, manifest.snapshot_tag.as_deref())
      .map_err(|e| reporter.fail(Stage::Packing, e, None))?
  } else {
    None
  };

  // Check the exact bytes that are about to be published, including the manifest.
  let _pack_lock = super::compress::PackGuard::acquire(&pack_dir)
    .map_err(|e| reporter.fail(Stage::Packing, e, None))?;
  let json = fs::read(pack_dir.join(MANIFEST_NAME)).map_err(|e| reporter.fail(Stage::Packing, e.to_string(), None))?;
  if serde_json::to_vec_pretty(&manifest).map_err(|e| reporter.fail(Stage::Packing, e.to_string(), None))? != json {
    return Err(reporter.fail(Stage::Packing, "UPLOAD_MANIFEST_CHANGED", None));
  }
  super::upload_v2::preflight(&pack_dir, &manifest, true).await
    .map_err(|e| reporter.fail(Stage::Packing, e, None))?;
  manifest.files.push(ReleaseManifestFile {
    name: MANIFEST_NAME.to_string(),
    size: json.len() as u64,
    sha256: Some(format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&json))),
    kind: crate::handlers::dto::ManifestFileKind::Manifest,
    target: None,
  });

  reporter.log(format!("Patch archive: {}", pack_dir_str));

  let _ = app.emit(
    "patch-upload-manifest",
    PatchUploadManifestPayload {
      patch_tag: tag_name.clone(),
      release_name: name.to_string(),
      files: projects.iter().flat_map(|(id, _)| manifest.files.iter().map(move |f| PatchManifestEntry {
        name: if dev { format!("{id} · {}", f.name) } else { f.name.clone() },
        size: f.size,
      })).collect(),
    },
  );
  reporter.done(Stage::Packing);

  if resume.is_none() {
    save_receipt(&pack_dir, &tag_name, &json, None, if dev { projects.clone() } else { Vec::new() })
      .map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
  }
  let digest = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&json));
  let prefix = replacement.map(|_| crate::service::index_publisher::revision_prefix(&digest)).unwrap_or_default();
  let done = std::sync::atomic::AtomicU32::new(0);
  reporter.target.emit_files_count(0, manifest.files.len() as u32 * projects.len() as u32);
  let publish = async |i: usize| {
    let (provider, project_id) = &projects[i];
    let mut stop = cancel_tx.subscribe();
    if !cancel_rx.is_empty() {
      return Err(reporter.fail(Stage::CreateRelease, "Upload cancelled", Some(crate::consts::ERR_USER_CANCELLED)));
    }
    let api = api_client.get_provider(provider).map_err(|e| reporter.fail(Stage::CreateRelease, e.to_string(), None))?;
    reporter.log(format!("{} · {}", api.id(), tag_name));
    publish_patch_assets(reporter, api, project_id, &tag_name, &pack_dir, &manifest.files, &json,
      &cancel_tx, &mut stop, &prefix, already_exists_on[i], base_patch.is_none(), dev, &done).await
  };
  if dev {
    // A failure on one provider must never drop the other in-flight body.
    let (github, gitlab) = tokio::join!(publish(0), publish(1));
    github?;
    gitlab?;
  } else {
    publish(0).await?;
  }
  if cancel_requested(&mut cancel_rx) {
    return Err(reporter.fail(Stage::Upload, "Upload cancelled", Some(crate::consts::ERR_USER_CANCELLED)));
  }
  if !dev {
    remember_published(&pack_dir, &tag_name, &json)
      .map_err(|e| reporter.fail(Stage::Upload, e.to_string(), None))?;
  }
  reporter.log(format!("Patch '{}' uploaded successful !", &tag_name));
  reporter.done(Stage::Upload);

  if let Some(target) = replacement {
    reporter.start(Stage::PublishIndex);
    for (provider, project_id) in &projects {
      let api = api_client.get_provider(provider).map_err(|e| reporter.fail(Stage::PublishIndex, e.to_string(), None))?;
      crate::service::index_publisher::switch_patch_revision(api, project_id, target, &digest).await
        .map_err(|e| reporter.fail(Stage::PublishIndex, format!("{provider}: {e:#}"), None))?;
    }
    reporter.done(Stage::PublishIndex);
    reporter.skipped(Stage::TagRepos, format!("Keeping existing Git tag {}", tag_name), None);
    service.lock().await.invalidate_releases();
    return Ok(PatchUploadResult { repos: Vec::new(), warnings: reporter.take_warnings() });
  }
  if dev {
    reporter.start(Stage::PublishIndex);
    let base = manifest.base_release_tag.as_deref().ok_or_else(|| reporter.fail(Stage::PublishIndex, "Missing Dev base", None))?;
    let digest = crate::service::pack_snapshot::job_id(std::str::from_utf8(&json)
      .map_err(|e| reporter.fail(Stage::PublishIndex, e.to_string(), None))?);
    let github = api_client.get_provider(crate::consts::GITHUB_PID).map_err(|e| reporter.fail(Stage::PublishIndex, e.to_string(), None))?;
    for (provider, project_id) in &projects {
      let api = api_client.get_provider(provider).map_err(|e| reporter.fail(Stage::PublishIndex, e.to_string(), None))?;
      if !api.is_repo_public(project_id).await.map_err(|e| reporter.fail(Stage::PublishIndex, e.to_string(), None))? {
        api.set_repo_public(project_id, true).await.map_err(|e| reporter.fail(Stage::PublishIndex, e.to_string(), None))?;
      }
      crate::service::index_publisher::publish_dev_patch(github, api, name, base, &tag_name, &digest).await
        .map_err(|e| reporter.fail(Stage::PublishIndex, format!("{}: {e}", api.id()), None))?;
    }
    reporter.done(Stage::PublishIndex);
  } else {
    reporter.skipped(
      Stage::PublishIndex,
      "Release index was not re-published: add the release notes on the provider's site, then press \"Republish index\"".to_string(),
      Some(crate::consts::SKIP_INDEX_PUBLISH_MANUAL),
    );
  }
  if let Err(e) = crate::service::pack_snapshot::uploaded(app, snapshot_id) {
    reporter.warn(Stage::Upload, format!("Snapshot queue: {e}"), None);
  }
  service.lock().await.invalidate_releases();

  // ------------------------------------------------------------------
  // 8. Tag the game git repositories with the patch tag (anchors the
  //    diff base for the NEXT patch). Never aborts the finished upload.
  // ------------------------------------------------------------------
  reporter.start(Stage::TagRepos);
  let mut extra_warnings: Vec<String> = Vec::new();
  let repos: Vec<RepoTagReport> = match game_source_dir.as_deref().filter(|s| !s.is_empty()) {
    Some(source) => {
      reporter.log(format!("Tagging game repositories with '{}' ...", &tag_name));
      let source = source.to_string();
      let tag = tag_name.clone();
      let target = reporter.target.clone();
      let repos = tokio::task::spawn_blocking(move || {
        let on_repo = |report: &RepoTagReport| {
          let _ = target.app.emit(
            "patch-upload-repo-tagged",
            PatchRepoTaggedPayload {
              patch_tag: target.patch_tag.clone(),
              release_name: target.release_name.clone(),
              report: report.clone(),
            },
          );
        };
        if dev {
          patch_collect::tag_dev_repos(Path::new(&source), &tag, &saved.commits, &on_repo)
        } else {
          patch_collect::tag_game_repos(Path::new(&source), &tag, &saved.commits, &on_repo)
        }
      })
      .await
      .map_err(|e| reporter.fail(Stage::TagRepos, e.to_string(), None))?;

      if repos.is_empty() {
        // Path given but no git root under it (folder-mode collect source).
        // Nothing to tag — do not claim success on an empty run.
        let (message, code) = empty_tag_repos_skip();
        reporter.skipped(Stage::TagRepos, message.clone(), Some(code));
        extra_warnings.push(message);
      } else {
        for repo in &repos {
          if !repo.pushed && !repo.skipped {
            reporter.warn(
              Stage::TagRepos,
              format!("repo '{}': {}", repo.repo_rel_path, repo.message.clone().unwrap_or_else(|| "not pushed".to_string())),
              Some(crate::consts::WARN_TAG_PUSH_FAILED),
            );
          }
        }
        reporter.done(Stage::TagRepos);
      }
      repos
    }
    None => {
      let message = "Game source dir not provided: game repositories were not tagged. Next patch may collect duplicates.".to_string();
      reporter.skipped(Stage::TagRepos, message.clone(), Some(crate::consts::SKIP_NO_GAME_SOURCE_DIR));
      extra_warnings.push(message);
      Vec::new()
    }
  };

  // The pack dir is deliberately NOT removed: it is the archive the developer
  // re-uploads by hand when a release ends up half-published. The next pack of
  // this folder cleans it (`cleanup_previous_pack`).
  reporter.log(format!("Archive kept for manual re-upload: {}", pack_dir_str));

  log::info!("upload_patch done: release: {} patch: {} repos tagged: {}", name, &tag_name, repos.len());
  let total_count = manifest.files.len() as u32 * projects.len() as u32;
  reporter.target.emit_files_count(total_count, total_count);

  let mut warnings = reporter.take_warnings();
  warnings.extend(extra_warnings);
  Ok(PatchUploadResult { repos, warnings })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn only_interrupted_mirror_retries_and_cancel_stops_backoff() {
    use std::time::Duration;
    let (tx, mut github) = broadcast::channel(1);
    let mut gitlab = tx.subscribe();
    let calls = std::sync::atomic::AtomicU32::new(0);
    let other = std::sync::atomic::AtomicU32::new(0);
    let (failed, ok) = tokio::join!(
      retry_asset(&mut github, Duration::ZERO, |_| async {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err("offline".into())
      }, |_, _| {}),
      retry_asset(&mut gitlab, Duration::ZERO, |_| async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        other.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(false)
      }, |_, _| panic!()),
    );
    assert!(failed.is_err() && ok.is_ok());
    assert_eq!((calls.into_inner(), other.into_inner()), (4, 1));
    let cancelled = retry_asset(&mut github, Duration::from_secs(60), |_| async {
      Err("reset".into())
    }, |_, _| { tx.send(()).unwrap(); }).await;
    assert_eq!(cancelled.unwrap_err(), crate::consts::ERR_USER_CANCELLED);
  }

  #[tokio::test]
  async fn lost_response_checks_remote_before_resending() {
    let (_tx, mut stop) = broadcast::channel(1);
    let sent = std::sync::atomic::AtomicU32::new(0);
    let sent = &sent;
    let verified = retry_asset(&mut stop, std::time::Duration::ZERO, |retry| async move {
      if retry { return Ok(true); }
      sent.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
      Err("lost response".into())
    }, |_, _| {}).await.unwrap();
    assert!(verified && sent.load(std::sync::atomic::Ordering::Relaxed) == 1);
  }

  #[test]
  fn choose_base_by_dependencies_even_if_a_release_was_recreated() {
    let link = |a: &str, b: &str| (a.to_string(), Some(b.to_string()));
    let first = ("a".to_string(), None);
    assert_eq!(chain_tip(vec![link("b", "a"), first.clone()]).unwrap().as_deref(), Some("b"));
    assert!(chain_tip(vec![first, link("b", "a"), link("c", "a")]).is_err());
    assert!(chain_tip(vec![link("b", "a")]).is_err());
    assert!(chain_tip(vec![link("b", "a"), link("a", "b")]).is_err());
  }

  #[test]
  fn resume_only_our_own_verified_partial_patch() {
    let dir = staged_dir("resume");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    save_receipt(&dir, "v2", b"{}", Some(("gh".into(), "project".into())), Vec::new()).unwrap();
    assert!(can_resume(&dir, "v2", "gh", "project").unwrap());
    assert!(!can_resume(&dir, "v2", "gl", "project").unwrap());
    assert!(!can_resume(&dir, "v2", "gh", "other").unwrap());
    let file = ReleaseManifestFile {
      name: "data1.zip".into(), size: 12, sha256: Some("a".repeat(64)),
      kind: crate::handlers::dto::ManifestFileKind::Zip, target: None,
    };
    let assets = [file];
    let mut remote = crate::providers::dto::AssetSha256 {
      name: "data1.zip".into(), size: Some(12), sha256: Some("A".repeat(64)),
    };
    assert!(matching_uploads(&assets, std::slice::from_ref(&remote)).unwrap().contains("data1.zip"));
    remote.sha256 = Some("b".repeat(64));
    assert!(matching_uploads(&assets, &[remote]).is_err());
    remember_published(&dir, "v2", b"{}").unwrap();
    assert!(!can_resume(&dir, "v2", "gh", "project").unwrap());
  }

  #[test]
  fn dev_patch_retry_keeps_its_tag_and_both_repository_ids() {
    let dir = staged_dir("dev-mirror-resume");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let archive = dir.join(crate::consts::PATCH_ARCHIVE_DIR);
    fs::create_dir_all(&archive).unwrap();
    let tag = dev_patch_tag(dir.to_string_lossy().into_owned()).unwrap();
    assert!(dev_build(&tag));
    save_receipt(&archive, &tag, b"{}", None, vec![
      ("github".into(), "gw_updates_1".into()),
      ("gitlab".into(), "42".into()),
    ]).unwrap();
    assert_eq!(dev_patch_tag(dir.to_string_lossy().into_owned()).unwrap(), tag);
    assert!(can_resume(&archive, &tag, "github", "gw_updates_1").unwrap());
    assert!(can_resume(&archive, &tag, "gitlab", "42").unwrap());
    assert!(!can_resume(&archive, &tag, "gitlab", "43").unwrap());
    assert!(check_published(&archive, &tag, "[]").is_err());
  }

  #[tokio::test]
  async fn reuse_verified_patch_without_sources_and_reject_corruption() {
    use crate::handlers::dto::{ManifestFileKind, ReleaseManifest};
    let dir = staged_dir("cached-upload");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let archive = dir.join(crate::consts::PATCH_ARCHIVE_DIR);
    fs::create_dir_all(&archive).unwrap();
    let data = archive.join("data1.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&data).unwrap());
    writer.start_file("game.txt", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut writer, b"abc").unwrap();
    drop(writer.finish().unwrap());
    let size = fs::metadata(&data).unwrap().len();
    let mut manifest = ReleaseManifest {
      patch_name: Some("v2".into()), total_files_count: 1, total_size: 3, compressed_size: size,
      files: vec![ReleaseManifestFile {
        name: "data1.zip".into(), size, kind: ManifestFileKind::Zip, target: None,
        sha256: Some(crate::utils::hash::sha256_file(&data, None, None).unwrap()),
      }],
      ..Default::default()
    };
    let json = serde_json::to_vec_pretty(&manifest).unwrap();
    fs::write(archive.join(MANIFEST_NAME), &json).unwrap();
    save_receipt(&archive, "v2", &json, None, vec![]).unwrap();
    let old = previous_patch(&dir, "v2").unwrap();
    assert!(verified_receipt(&archive, "v2", old.as_ref()).unwrap().is_some());
    assert!(verified_receipt(&archive, "v3", None).unwrap().is_none());
    manifest.breaks_saves = true;
    assert!(verified_receipt(&archive, "v2", Some(&manifest)).is_err());
    let old = old.unwrap();
    super::super::upload_v2::preflight(&archive, &old, true).await.unwrap();
    fs::write(&data, vec![0; size as usize]).unwrap();
    assert!(super::super::upload_v2::preflight(&archive, &old, true).await.is_err());
    fs::remove_file(data).unwrap();
    assert!(super::super::upload_v2::preflight(&archive, &old, true).await.is_err());
  }

  #[test]
  fn reopened_patch_keeps_deletions_tag_and_selected_fields() {
    let dir = staged_dir("published");
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    let archive = dir.join(crate::consts::PATCH_ARCHIVE_DIR);
    fs::create_dir_all(&archive).unwrap();
    let saved = patch_collect::PatchSource {
      base_tag: Some("v1".to_owned()), deleted_files: vec!["a".into(), "b".into()], ..Default::default()
    };
    let old = crate::handlers::dto::ReleaseManifest {
      patch_name: Some("v3".into()), base_patch: Some("v2".into()), updated_fields: vec!["prop".into()],
      ..Default::default()
    };
    let json = serde_json::to_string_pretty(&old).unwrap();
    fs::write(archive.join(MANIFEST_NAME), &json).unwrap();
    remember_published(&archive, "v3", json.as_bytes()).unwrap();
    check_published(&archive, "v3", &json).unwrap();
    assert!(check_published(&archive, "v3", "{}").is_err());
    let prior = previous_patch(&dir, "v3").unwrap().unwrap();
    let (mut deleted, mut tag, mut fields) = (Vec::new(), None, None);
    restore_inputs(&saved, Some(&prior), Some("v2"), &mut deleted, &mut tag, &mut fields).unwrap();
    assert_eq!(deleted, ["a", "b"]);
    assert_eq!(tag.as_deref(), Some("v1"));
    assert_eq!(fields.as_deref(), Some(prior.updated_fields.as_slice()));
    assert!(restore_inputs(&saved, Some(&prior), None, &mut deleted, &mut tag, &mut fields).is_err());
    deleted.pop();
    assert!(restore_inputs(&saved, Some(&prior), Some("v2"), &mut deleted, &mut tag, &mut fields).is_err());
  }


  /// Empty `tag_game_repos` must skip with its own code — reusing
  /// `NO_GAME_SOURCE_DIR` would show a contradictory "folder is not set" hint
  /// when the folder *was* provided but has no git root (folder-mode source).
  #[test]
  fn empty_tag_repos_uses_distinct_skip_code() {
    let (message, code) = empty_tag_repos_skip();
    assert_eq!(code, crate::consts::SKIP_NO_GAME_REPOS);
    assert_ne!(code, crate::consts::SKIP_NO_GAME_SOURCE_DIR);
    assert!(!message.is_empty());
  }

  /// The staging fragment is kept out of the archive by an exclude pattern
  /// spelled with `/`, while `pack_split_archives` matches it against paths
  /// WalkDir yields with the platform separator. globset normalizes `\` on
  /// Windows — this pins that down, because a silent miss would ship
  /// `_pending.faction_editor_patch.ltx` into every player's appdata/patches.
  fn staged_dir(name: &str) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("gw_finalize_{}_{}_{}", name, std::process::id(), n));
    let _ = fs::remove_dir_all(&root);
    let dir = crate::utils::patch_markers::patches_dir(&root);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
      dir.join(crate::consts::FE_PATCH_FRAGMENT_STAGING),
      concat!(
        "[alfa]
        power = 15
        spot_color_r = 200
",
        "
[alfa_veteran]
        fire_wound_immunity = 0.36
",
      ),
    )
    .unwrap();
    root
  }

  #[test]
  fn absent_selection_ships_everything_staged() {
    let root = staged_dir("none");
    let fields = selected_fragment(&root, "0.5.6-patch1", None).unwrap().fields;
    assert_eq!(fields, vec!["fire_wound_immunity", "power", "spot_color_r"]);
    let (path, bytes, _) = pack_fragment(&root, "0.5.6-patch1", &fields).unwrap().unwrap();
    assert_eq!(path, Path::new("appdata/patches/0.5.6-patch1.faction_editor_patch.ltx"));
    let written = String::from_utf8(bytes).unwrap();
    assert!(written.contains("power                            = 15"));
    assert!(written.contains("fire_wound_immunity              = 0.36"));
    assert!(fe_fragment_staged(&root));
    assert!(!root.join(path).exists());
    fs::remove_dir_all(&root).unwrap();
  }

  #[test]
  fn explicit_selection_filters_and_empty_selection_ships_nothing() {
    let root = staged_dir("some");
    let (_, bytes, fields) = pack_fragment(&root, "0.5.6-patch1", &["power".to_string()]).unwrap().unwrap();
    assert_eq!(fields, vec!["power"]);
    let written = String::from_utf8(bytes).unwrap();
    assert!(written.contains("power"));
    assert!(!written.contains("fire_wound_immunity"));
    assert!(pack_fragment(&root, "0.5.6-patch2", &[]).unwrap().is_none());
    assert!(fe_fragment_staged(&root));
    fs::remove_dir_all(&root).unwrap();
  }

  /// The excludes are spelled with `/`, while `pack_split_archives` matches
  /// them against paths WalkDir yields with the platform separator. globset
  /// normalizes the separator on Windows — this pins that down, because a
  /// silent miss would ship the staging fragment into every player's
  /// appdata/patches, or bundle the previous archive into the next one.
  #[test]
  fn pack_excludes_match_platform_paths() {
    use globset::{GlobBuilder, GlobSetBuilder};
    use std::path::{Path, PathBuf};

    let mut builder = GlobSetBuilder::new();
    for pattern in patch_pack_excludes() {
      builder.add(GlobBuilder::new(&pattern).case_insensitive(true).build().unwrap());
    }
    let set = builder.build().unwrap();

    for excluded in [
      "appdata/patches/_pending.faction_editor_patch.ltx",
      "_archive",
      "_archive/data1.zip",
      "_archive/manifest.json",
      "_archive/sha256.txt",
    ] {
      assert!(set.is_match(Path::new(excluded)), "{} must be excluded", excluded);
    }
    if cfg!(windows) {
      assert!(set.is_match(Path::new("appdata\\patches\\_pending.faction_editor_patch.ltx")));
      assert!(set.is_match(Path::new("_archive\\data1.zip")));
    }

    for shipped in [
      "appdata/patches/0.5.6-patch1.faction_editor_patch.ltx",
      "appdata/patches/0.5.6-patch1.json",
      "gamedata/configs/faction_editor_default_config.ltx",
    ] {
      assert!(!set.is_match(Path::new(shipped)), "{} must travel", shipped);
    }
  }
}
