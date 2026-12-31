use bytes::Bytes;
use futures_util::Stream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;
use std::{collections::HashMap, fs};
use tauri::{Emitter, Manager};
use tokio::{fs::File, sync::Mutex, sync::broadcast};
use tokio_util::io::ReaderStream;

use crate::{
  configs::AppConfig::{AppConfig, VersionProgressUpload},
  consts::{DEFAULT_BRANCH, MANIFEST_NAME},
  handlers::dto::{ReleaseManifest, ReleaseManifestFile, UploadProgressPayload},
  providers::dto::CreateReleaseAsset,
  service::get_release::{ServiceGetRelease, ReleaseSource, validate_package},
  service::main::Service,
  utils::errors::{log_full_error, upload_log},
};

// Check the complete local set before creating a tag, release, or manifest
// on either provider. A replaced ZIP can have exactly the original length.
pub(super) fn inspect_package(dir: &Path, m: &ReleaseManifest) -> Result<(), String> {
  use crate::handlers::dto::ManifestFileKind;
  if !m.files.is_empty() || m.patch_name.is_none() || m.deleted_files.is_empty() {
    validate_package(dir, m)?;
  }
  let mut entries = std::collections::HashSet::new();
  let mut bytes = 0u64;
  let mut compressed = 0u64;
  let mut add = |name: &str, size: u64| -> Result<(), String> {
    let name = name.replace('\\', "/");
    crate::utils::paths::assert_relative_target(&name)?;
    if crate::service::install::reserved(Path::new(&name)) || !entries.insert(name.to_lowercase()) {
      return Err(format!("Conflicting package path: {}", name));
    }
    bytes = bytes.checked_add(size).ok_or("package size overflow")?;
    Ok(())
  };
  for file in &m.files {
    let path = dir.join(&file.name);
    compressed = compressed.checked_add(file.size).ok_or("package size overflow")?;
    if let Some(expected) = &file.sha256 {
      let actual = crate::utils::hash::sha256_file(&path, None, None).map_err(|e| e.to_string())?;
      if !actual.eq_ignore_ascii_case(expected) { return Err(format!("Local artifact changed: {}", file.name)); }
    } else if m.schema >= 2 {
      return Err(format!("Missing SHA-256: {}", file.name));
    }
    if file.kind == ManifestFileKind::Raw {
      add(file.target.as_deref().unwrap_or(&file.name), file.size)?;
    } else {
      let input = fs::File::open(&path).map_err(|e| e.to_string())?;
      let mut zip = zip::ZipArchive::new(std::io::BufReader::new(input)).map_err(|e| format!("{}: {}", file.name, e))?;
      for i in 0..zip.len() {
        let item = zip.by_index_raw(i).map_err(|e| e.to_string())?;
        if item.is_dir() { continue; }
        if item.is_symlink() { return Err(format!("Linked ZIP entry: {}", item.name())); }
        add(item.name(), item.size())?;
      }
    }
  }
  if m.total_size != bytes || m.compressed_size != compressed || m.total_files_count as usize != entries.len() {
    return Err(format!("Invalid package totals: {} files, {} bytes, {} compressed", entries.len(), bytes, compressed));
  }
  if let Some(exe) = m.exe_path.as_deref().filter(|s| !s.is_empty()) {
    if !entries.contains(&exe.replace('\\', "/").to_lowercase()) { return Err(format!("Missing executable: {}", exe)); }
  }
  for name in &m.deleted_files {
    crate::utils::paths::assert_relative_target(name)?;
    if crate::service::install::reserved(Path::new(name)) || !entries.insert(name.replace('\\', "/").to_lowercase()) {
      return Err(format!("Invalid patch deletion: {}", name));
    }
  }
  super::compress::check_target_tree(&entries)
}

pub(super) async fn preflight(dir: &Path, manifest: &ReleaseManifest, patch: bool) -> Result<(), String> {
  if manifest.patch_name.is_some() != patch || (!patch && (!manifest.deleted_files.is_empty() || manifest.base_patch.is_some())) {
    return Err("Wrong package type".into());
  }
  let dir = dir.to_owned();
  let manifest = manifest.clone();
  tokio::task::spawn_blocking(move || inspect_package(&dir, &manifest)).await.map_err(|e| e.to_string())?
}

// Allow the provider to finish processing a newly attached file, but never
// treat a failed lookup as successful verification.
pub(super) async fn uploaded_hash(
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync),
  project: &str, tag: &str, file: &str,
) -> anyhow::Result<String> {
  for attempt in 1..=3 {
    match api.get_uploaded_asset_sha256(project, tag, file).await {
      Ok(Some(digest)) if digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()) => return Ok(digest),
      Err(e) if attempt == 3 => return Err(e),
      _ if attempt < 3 => tokio::time::sleep(std::time::Duration::from_secs(attempt)).await,
      _ => break,
    }
  }
  anyhow::bail!("Cannot verify upload of '{}': missing provider SHA-256", file)
}

/// Separate cancel map for uploads (keyed by release name). Kept distinct from the
/// download cancel map so cancelling one cannot accidentally hit the other.
pub type UploadCancelMap = Arc<StdMutex<HashMap<String, broadcast::Sender<()>>>>;

const NAMESPACE: &str = crate::consts::GENERIC_PACKAGE_NAMESPACE;

/// Cancels an in-progress upload by release name.
#[tauri::command]
pub async fn cancel_upload(cancel_map: tauri::State<'_, UploadCancelMap>, name: String) -> Result<(), String> {
  if let Some(tx) = crate::utils::locks::lock(&cancel_map).get(&name) {
    let _ = tx.send(());
  }
  Ok(())
}

/// Shared context for all upload steps. Built once, passed to each step helper.
struct UploadContext {
  app: tauri::AppHandle,
  app_config: Arc<Mutex<AppConfig>>,
  cancel_tx: broadcast::Sender<()>,
  cancel_rx: broadcast::Receiver<()>,
  resuming: bool,
  mirror_progress: Option<(usize, Arc<StdMutex<[u32; 2]>>)>,
  name: String,
  base_dir: PathBuf,
  manifest_content: String,
  snapshot_id: Option<String>,
  manifest_release: ReleaseManifest,
  tag_name: String,
  project_id: String,
  /// Asset URLs filled after `step_create_release` (template with <FILE_NAME>).
  upload_url: Arc<Mutex<String>>,
}

/// Compute the tag name from a release name (whitespace → dashes).
impl UploadContext {
  fn display_asset(&self, name: &str) -> String {
    match &self.mirror_progress {
      Some((index, _)) => format!("{} · {name}", DEV_MIRROR_NAMES[*index]),
      None => name.to_owned(),
    }
  }

  fn emit_file_count(&self, uploaded: u32, total: u32) {
    if let Some((index, counts)) = &self.mirror_progress {
      let mut counts = crate::utils::locks::lock(counts);
      counts[*index] = uploaded;
      let _ = self.app.emit("upload-files-count", (counts.iter().sum::<u32>(), total * 2));
    } else {
      let _ = self.app.emit("upload-files-count", (uploaded, total));
    }
  }

  fn check_cancelled(&self) -> Result<(), String> {
    // Subscribed before publication starts. Never drain it between files.
    if self.cancel_rx.is_empty() { Ok(()) } else { Err("USER_CANCELLED".into()) }
  }
}

pub(super) const FULL_UPLOAD: &str = "upload:full";

fn reserve_upload(map: &UploadCancelMap, name: &str) -> Result<(broadcast::Sender<()>, broadcast::Receiver<()>), String> {
  let mut map = crate::utils::locks::lock(map);
  if map.contains_key(FULL_UPLOAD) || map.contains_key(name) {
    return Err("UPLOAD_ALREADY_RUNNING".into());
  }
  let (tx, rx) = broadcast::channel(1);
  map.insert(FULL_UPLOAD.into(), tx.clone());
  map.insert(name.into(), tx.clone());
  Ok((tx, rx))
}

fn release_upload(map: &UploadCancelMap, name: &str) {
  let mut map = crate::utils::locks::lock(map);
  map.remove(name);
  map.remove(FULL_UPLOAD);
}

#[tauri::command]
pub async fn discard_upload_progress(
  cancel_map: tauri::State<'_, UploadCancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  name: String,
) -> Result<(), String> {
  let mut cfg = app_config.lock().await;
  if crate::utils::locks::lock(&cancel_map).contains_key(FULL_UPLOAD) { return Err("UPLOAD_ALREADY_RUNNING".into()); }
  if cfg.progress_upload.as_ref().is_some_and(|p| p.name == name) {
    let old = cfg.progress_upload.take();
    if let Err(e) = cfg.save() {
      cfg.progress_upload = old;
      return Err(e.to_string());
    }
  }
  Ok(())
}

pub(crate) fn make_tag_name(name: &str) -> String {
  crate::utils::parse_strings::WHITESPACE_RE.replace_all(name, "-").to_string()
}

/// Build asset URLs for a file from a template `upload_url` (with <FILE_NAME>).
/// Substituted values are percent-encoded: a file name with `#`, `?` or
/// spaces used to break the request URL (query param on GitHub, path
/// segment in GitLab generic packages).
pub(crate) fn build_asset_url(upload_template: &str, project_id: &str, namespace: &str, tag_name: &str, file_name: &str) -> String {
  upload_template
    .replace("<PROJECT_ID>", &urlencoding::encode(project_id))
    .replace("<NAME_SPACE>", &urlencoding::encode(namespace))
    .replace("<VERSION>", &urlencoding::encode(tag_name))
    .replace("<FILE_NAME>", &urlencoding::encode(file_name))
}

/// ------------------------------------------------------------------
/// Step 1: upload manifest.json into the repo.
/// ------------------------------------------------------------------
async fn step_manifest_upload(ctx: &UploadContext, api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync)) -> Result<(), String> {
  ctx.check_cancelled()?;
  upload_log(&ctx.app, format!("Uploading {} ...", MANIFEST_NAME));
  if api.read_repo_file(&ctx.project_id, MANIFEST_NAME, DEFAULT_BRANCH).await.map_err(|e| e.to_string())?.as_deref()
    != Some(ctx.manifest_content.as_bytes()) {
    api.add_file_to_repo(&ctx.project_id, MANIFEST_NAME, &ctx.manifest_content, "Upload manifest.json", DEFAULT_BRANCH)
      .await
      .map_err(|e| {
        log_full_error(&e);
        format!("add_file_to_repo (manifest) failed: {}", e)
      })?;
  }
  // Persist progress.
  if ctx.mirror_progress.is_none() {
    let mut cfg = ctx.app_config.lock().await;
    if let Some(ref mut p) = cfg.progress_upload {
      p.manifest_uploaded = true;
    }
    cfg.save().map_err(|e| e.to_string())?;
  }
  upload_log(&ctx.app, format!("File {} upload successful !", MANIFEST_NAME));
  Ok(())
}

/// ------------------------------------------------------------------
/// Step 2: create git tag.
/// ------------------------------------------------------------------
async fn step_create_tag(ctx: &UploadContext, api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync)) -> Result<(), String> {
  ctx.check_cancelled()?;
  upload_log(&ctx.app, format!("Creating tag '{}' ...", &ctx.tag_name));
  if let Err(e) = api.create_tag(&ctx.project_id, &ctx.tag_name, DEFAULT_BRANCH).await {
    let existing = api.read_repo_file(&ctx.project_id, MANIFEST_NAME, &ctx.tag_name).await.map_err(|e| e.to_string())?;
    if existing.as_deref() != Some(ctx.manifest_content.as_bytes()) {
      return Err(format!("create_tag '{}' failed: {}", ctx.tag_name, e));
    }
  }

  if ctx.mirror_progress.is_none() {
    let mut cfg = ctx.app_config.lock().await;
    if let Some(ref mut p) = cfg.progress_upload {
      p.tag_created = true;
    }
    cfg.save().map_err(|e| e.to_string())?;
  }
  upload_log(&ctx.app, format!("Tag {} created successful !", &ctx.tag_name));
  Ok(())
}

/// ------------------------------------------------------------------
async fn existing_release(
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync), project: &str, tag: &str,
) -> Result<bool, String> {
  crate::utils::http_cache::invalidate_urls_containing(&format!("{}/releases", project)).await;
  Ok(api.get_repo_releases(project).await.map_err(|e| e.to_string())?.iter().any(|r| r.tag_name == tag))
}

/// Step 3: create release on provider, store upload_url template.
/// ------------------------------------------------------------------
async fn step_create_release(ctx: &UploadContext, api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync)) -> Result<(), String> {
  // First-pass asset URLs (some providers use them to register links).
  ctx.check_cancelled()?;
  let first_assets: Vec<CreateReleaseAsset> = ctx
    .manifest_release
    .files
    .iter()
    .map(|file| {
      let url = build_asset_url(&api.get_asset_url(), &ctx.project_id, NAMESPACE, &ctx.tag_name, &file.name);
      CreateReleaseAsset { file_name: file.name.clone(), file_download_url: url }
    })
    .collect();

  upload_log(&ctx.app, format!("Creating release for tag '{}' ...", &ctx.tag_name));
  let url = if ctx.resuming && existing_release(api, &ctx.project_id, &ctx.tag_name).await? {
    let tagged = api.read_repo_file(&ctx.project_id, MANIFEST_NAME, &ctx.tag_name).await.map_err(|e| e.to_string())?;
    if tagged.as_deref() != Some(ctx.manifest_content.as_bytes()) {
      return Err("UPLOAD_MANIFEST_CHANGED".into());
    }
    api.ensure_release_asset_links(&ctx.project_id, &ctx.tag_name, &first_assets).await.map_err(|e| e.to_string())?;
    api.get_release_upload_url(&ctx.project_id, &ctx.tag_name).await.map_err(|e| e.to_string())?
  } else {
    api.create_release(&ctx.project_id, &ctx.tag_name, first_assets).await
      .map_err(|e| format!("create_release '{}' failed: {}", &ctx.tag_name, e))?.upload_url
  };

  // Persist upload_url template + total_files so resume can rebuild asset URLs.
  if ctx.mirror_progress.is_none() {
    let mut cfg = ctx.app_config.lock().await;
    if let Some(ref mut p) = cfg.progress_upload {
      p.release_created = true;
      p.upload_url = url.clone();
      p.total_files = ctx.manifest_release.files.len() as u32;
    }
    cfg.save().map_err(|e| e.to_string())?;
  }
  *ctx.upload_url.lock().await = url;

  upload_log(&ctx.app, format!("Release for {} created successful !", &ctx.tag_name));
  Ok(())
}

/// ------------------------------------------------------------------
/// Step 4: upload each asset file (skip already-uploaded in resume mode).
/// ------------------------------------------------------------------
/// Streams one asset to `asset_url` with progress events and returns the
/// number of bytes actually streamed. Used by the first attempt and by the
/// re-uploads after a server-side hash mismatch (the file is re-opened).
#[allow(clippy::too_many_arguments)]
async fn upload_asset_stream(
  app: &tauri::AppHandle,
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync),
  file_path: PathBuf,
  asset_name: String,
  asset_url: String,
  total_size: u64,
  uploaded_before: u64,
  grand_total: u64,
  cancel_rx: broadcast::Receiver<()>,
) -> Result<u64, String> {
  let asset_name_for_stream = asset_name.clone();
  let file_handle = File::open(&file_path).await.map_err(|e| {
    let err = anyhow::anyhow!(e);
    log_full_error(&err);
    format!("Failed to open file '{}': {}", &asset_name, err)
  })?;
  let file_stream = ReaderStream::new(file_handle);
  let start_time = Instant::now();

  let uploaded_for_emit = Arc::new(std::sync::atomic::AtomicU64::new(0));
  let uploaded_for_emit_in_stream = uploaded_for_emit.clone();
  let mut cancel_rx_for_stream = cancel_rx;
  // Owned handle: the stream is boxed as `dyn Stream + 'static`.
  let app_handle = app.clone();

  let progress_stream = async_stream::stream! {
    let mut uploaded = 0u64;
    for await chunk in file_stream {
      if !matches!(cancel_rx_for_stream.try_recv(), Err(broadcast::error::TryRecvError::Empty)) {
        log::info!("Upload of '{}' cancelled mid-stream", &asset_name_for_stream);
        return;
      }
      if let Ok(ref data) = chunk {
        uploaded += data.len() as u64;
        uploaded_for_emit_in_stream.store(uploaded, std::sync::atomic::Ordering::Relaxed);
        let elapsed = start_time.elapsed().as_secs_f64();
        let speed = if elapsed > 0.0 { uploaded as f64 / elapsed } else { 0.0 };
        let _ = app_handle.emit("upload-progress", UploadProgressPayload {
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
  };

  let boxed_stream: Box<dyn Stream<Item = std::io::Result<Bytes>> + Send + Unpin> = Box::new(Box::pin(progress_stream));

  log::debug!("Try upload asset: {} by url: {}", &asset_name, &asset_url);
  api.upload_release_file(&asset_url, total_size, boxed_stream).await.map_err(|e| {
    log_full_error(&e);
    format!("upload_release_file '{}' failed: {}", &asset_name, e)
  })?;

  Ok(uploaded_for_emit.load(std::sync::atomic::Ordering::Relaxed))
}

/// Upload one asset and verify its hash on the server. On a mismatch the
/// remote asset is deleted and the file re-uploaded, up to
/// MAX_UPLOAD_VERIFY_RETRIES times; after that the command fails with
/// UPLOAD_HASH_MISMATCH and the file is NOT recorded in `uploaded_files`, so
/// continue_upload_v2 re-uploads it.
async fn upload_and_verify_asset(ctx: &UploadContext, api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync), file: &ReleaseManifestFile, asset_url: &str, file_path: &Path, total_size: u64, uploaded_before: u64, grand_total: u64) -> Result<(), String> {
  let asset_name = file.name.clone();
  let mut verify_attempts: u32 = 0;

  loop {
    ctx.check_cancelled()?;
    let cancel_rx = ctx.cancel_tx.subscribe();
    ctx.check_cancelled()?;
    let actually_uploaded = upload_asset_stream(&ctx.app, api, file_path.to_path_buf(), ctx.display_asset(&asset_name), asset_url.to_string(), total_size, uploaded_before, grand_total, cancel_rx).await?;

    if actually_uploaded < total_size {
      upload_log(&ctx.app, format!("Upload of '{}' was interrupted ({} of {} bytes)", &asset_name, actually_uploaded, total_size));
      return Err("USER_CANCELLED".to_string());
    }

    let Some(expected) = file.sha256.as_deref().filter(|s| !s.is_empty()) else {
      // No hash in the manifest (old manifest / manifest.json itself).
      break;
    };

    match uploaded_hash(api, &ctx.project_id, &ctx.tag_name, &asset_name).await {
      Ok(remote) if remote.eq_ignore_ascii_case(expected) => {
        upload_log(&ctx.app, format!("File {}: sha256 verified on server", &asset_name));
        break;
      }
      Ok(remote) => {
        verify_attempts += 1;
        if verify_attempts > crate::consts::MAX_UPLOAD_VERIFY_RETRIES {
          upload_log(&ctx.app, format!("File {}: server sha256 {} != local {} after {} attempts", &asset_name, &remote, expected, crate::consts::MAX_UPLOAD_VERIFY_RETRIES));
          return Err(crate::consts::ERR_UPLOAD_HASH_MISMATCH.to_string());
        }
        upload_log(&ctx.app, format!("File {}: server sha256 {} != local {}, deleting asset and re-uploading (attempt {}/{})", &asset_name, &remote, expected, verify_attempts, crate::consts::MAX_UPLOAD_VERIFY_RETRIES));
        if let Err(e) = api.delete_release_asset(&ctx.project_id, &ctx.tag_name, &asset_name).await {
          // Fatal: GitHub rejects a re-upload under an already-existing asset
          // name (422 already_exists), so a failed delete would otherwise
          // surface downstream as an opaque upload error instead of the
          // correct UPLOAD_HASH_MISMATCH / retry-via-continue outcome.
          upload_log(&ctx.app, format!("File {}: failed to delete stale asset before re-upload: {}", &asset_name, e));
          return Err(crate::consts::ERR_UPLOAD_HASH_MISMATCH.to_string());
        }
      }
      Err(e) => return Err(e.to_string()),
    }
  }

  Ok(())
}

async fn step_upload_assets(ctx: &UploadContext, api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync)) -> Result<(), String> {
  // Recover the upload template (either from config or from context).
  let upload_template = if ctx.mirror_progress.is_none() {
    let cfg = ctx.app_config.lock().await;
    cfg.progress_upload.as_ref().map(|p| p.upload_url.clone()).unwrap_or_default()
  } else {
    String::new()
  };
  if !upload_template.is_empty() {
    *ctx.upload_url.lock().await = upload_template.clone();
  }
  let upload_template = ctx.upload_url.lock().await.clone();

  ctx.check_cancelled()?;
  // The server may have accepted the last POST just before we lost the
  // connection. Reconcile once, including unrecorded and missing assets.
  let mut already_uploaded = std::collections::HashSet::new();
  if ctx.resuming {
    let remote = api.get_release_assets_sha256(&ctx.project_id, &ctx.tag_name).await.map_err(|e| e.to_string())?;
    for file in &ctx.manifest_release.files {
      let Some(found) = remote.iter().find(|r| r.name == file.name) else { continue };
      let same = match (&file.sha256, &found.sha256) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && found.size.is_none_or(|n| n == file.size),
        (Some(_), None) => return Err(format!("Missing remote SHA-256: {}", file.name)),
        (None, _) => found.size == Some(file.size) && file.size > 0,
      };
      if same {
        already_uploaded.insert(file.name.clone());
      } else {
        ctx.check_cancelled()?;
        api.delete_release_asset(&ctx.project_id, &ctx.tag_name, &file.name).await.map_err(|e| e.to_string())?;
      }
    }
    if ctx.mirror_progress.is_none() {
      let mut cfg = ctx.app_config.lock().await;
      if let Some(p) = &mut cfg.progress_upload {
        p.uploaded_files = already_uploaded.iter().cloned().collect();
      }
      cfg.save().map_err(|e| e.to_string())?;
    }
  }

  // Grand total across all files (for progress %).
  let grand_total: u64 = ctx.manifest_release.files.iter().map(|file| file.size).sum();

  // Running bytes uploaded BEFORE the current file (across already-uploaded files
  // AND files uploaded earlier in this session). Incremented as we go.
  let mut uploaded_before: u64 = 0;

  // Counter of fully-uploaded files (already-done from resume + new ones this session).
  // Emitted via `upload-files-count` so the UI's `files=N/total` counter updates live.
  let total_count = ctx.manifest_release.files.len() as u32;
  let mut done_count = already_uploaded.len() as u32;
  ctx.emit_file_count(done_count, total_count);

  for file in &ctx.manifest_release.files {
    crate::utils::paths::safe_download_join(&ctx.base_dir, &file.name)?;
    let file_size = file.size;

    // Resume: skip files already uploaded, but emit a 100% progress event so the
    // UI shows their progress bar as complete (matching the start-from-scratch view).
    if already_uploaded.contains(&file.name) {
      log::info!("Skipping already-uploaded file: {}", &file.name);
      let _ = ctx.app.emit("upload-progress", UploadProgressPayload {
        file_name: ctx.display_asset(&file.name),
        file_uploaded_size: file_size,
        file_total_size: file_size,
        total_uploaded_size: uploaded_before + file_size,
        total_size: grand_total,
        speed: 0.0,
      });
      uploaded_before += file_size;
      continue;
    }

    // Cancel check before opening.
    ctx.check_cancelled()?;
    let asset_url = build_asset_url(&upload_template, &ctx.project_id, NAMESPACE, &ctx.tag_name, &file.name);
    let file_path = ctx.base_dir.join(&file.name);
    let verified = crate::service::download_worker::verify_downloaded_file(&file_path, file_size, file.sha256.as_deref())
      .await.map_err(|e| e.to_string())?;
    use crate::service::download_worker::VerifyResult;
    if !matches!(verified, VerifyResult::Ok | VerifyResult::Skipped) {
      return Err(format!("Local artifact changed: {}", file.name));
    }

    upload_and_verify_asset(ctx, api, file, &asset_url, &file_path, file_size, uploaded_before, grand_total).await?;

    uploaded_before += file_size;

    // Persist uploaded file name into config (guard against duplicates defensively).
    if ctx.mirror_progress.is_none() {
      let mut cfg = ctx.app_config.lock().await;
      if let Some(ref mut p) = cfg.progress_upload {
        if !p.uploaded_files.iter().any(|n| n == &file.name) {
          p.uploaded_files.push(file.name.clone());
        }
      }
      cfg.save().map_err(|e| e.to_string())?;
    }

    // Emit updated files counter so the UI shows `files=N/total` in real time.
    done_count += 1;
    ctx.emit_file_count(done_count, total_count);

    upload_log(&ctx.app, format!("File {} uploaded successful !", &file.name));
  }

  Ok(())
}

/// ------------------------------------------------------------------
/// Step 5: finalize — set release visibility, clear progress.
/// ------------------------------------------------------------------
async fn step_finalize(
  ctx: &UploadContext,
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync),
  service: &Arc<Mutex<Service>>,
  release_id: String,
) -> Result<(), String> {
  ctx.check_cancelled()?;
  api.set_release_visibility(&release_id, true).await.map_err(|e| {
    log_full_error(&e);
    format!("set_release_visibility '{}' failed: {}", &release_id, e)
  })?;

  if let Err(e) = crate::service::pack_snapshot::uploaded(&ctx.app, ctx.snapshot_id.clone()) {
    upload_log(&ctx.app, format!("WARNING: snapshot queue: {e}"));
    log::error!("Failed to queue game snapshot: {e}");
  }

  // Mark completed and clear progress_upload.
  {
    let mut cfg = ctx.app_config.lock().await;
    cfg.progress_upload = None;
    cfg.save().map_err(|e| e.to_string())?;
  }
  upload_log(&ctx.app, "FULL Upload completed successful !".to_string());
  log::info!("Full upload of version {} finish successful !", &ctx.name);

  // Best-effort: re-publish the static release index so players see the
  // new release without hitting the API.  Errors are non-fatal but visible
  // to the developer so they know the release may not appear for players.
  let api_client = service.lock().await.api_client.clone();
  let github = api_client.get_provider(crate::consts::GITHUB_PID).map_err(|e| e.to_string())?;
  if let Err(e) = crate::service::index_publisher::publish_checked(github, api, false, Some((&ctx.name, &ctx.tag_name, &ctx.manifest_release))).await {
    log::warn!("Failed to publish release index after upload: {}", e);
    upload_log(&ctx.app, format!("WARNING: Failed to publish release index: {}. The release may not appear for players until the index is re-published manually.", e));
  }

  // Invalidate AFTER publishing: a concurrent get_available_versions during
  // the publish would otherwise refill the cache from the pre-publish index
  // and keep serving it for the whole TTL window.
  {
    let mut svc = service.lock().await;
    svc.invalidate_releases();
  }

  Ok(())
}

type Provider<'a> = dyn crate::providers::ApiProvider::ApiProvider + Send + Sync + 'a;
const DEV_MIRROR_NAMES: [&str; 2] = ["GitHub", "GitLab"];

struct DevMirror<'a> {
  api: &'a Provider<'a>,
  name: String,
  project_id: String,
  release_id: String,
}

async fn dev_mirror<'a>(api: &'a Provider<'a>) -> Result<DevMirror<'a>, String> {
  use crate::service::pack_snapshot::dev_channel;
  api.load_manifest().await.map_err(|e| e.to_string())?;
  let mut releases = api.get_releases(false).await.map_err(|e| e.to_string())?;
  let root = api.get_manifest().map_err(|e| e.to_string())?.root_id;
  if !releases.iter().any(|r| dev_channel(&r.name) || dev_channel(&r.path)) {
    let root = root.ok_or("Missing release root")?;
    if api.is_suppot_subgroups() {
      api.create_group("Global War Dev", &root).await.map_err(|e| e.to_string())?;
    } else {
      api.create_repo("Global-War-Dev_main_1", "Global War Dev", &root.to_string()).await.map_err(|e| e.to_string())?;
    }
    api.invalidate_projects_cache();
    releases = api.get_releases(false).await.map_err(|e| e.to_string())?;
  }
  let release = releases.iter().find(|r| dev_channel(&r.name) || dev_channel(&r.path)).ok_or("Global War Dev release not found")?;
  let repos = api.get_release_repos_by_name(&release.name).await.map_err(|e| e.to_string())?;
  let project_id = match repos.iter().find(|p| crate::service::get_release::is_main_repo(&p.name)) {
    Some(project) if api.is_suppot_subgroups() => project.id.to_string(),
    Some(project) => project.name.clone(),
    None if api.is_suppot_subgroups() => {
      let created = api.create_repo("main_1", "main_1", &release.id.to_string()).await.map_err(|e| e.to_string())?;
      api.invalidate_projects_cache();
      created.id.to_string()
    }
    None => return Err("Global War Dev main repository not found".into()),
  };
  let release_id = if api.is_suppot_subgroups() { release.path.clone() } else { release.name.clone() };
  Ok(DevMirror { api, name: release.name.clone(), project_id, release_id })
}

async fn upload_dev_mirror(ctx: &UploadContext, api: &Provider<'_>) -> Result<(), String> {
  ctx.check_cancelled()?;
  let tagged = api.read_repo_file(&ctx.project_id, MANIFEST_NAME, &ctx.tag_name).await.map_err(|e| e.to_string())?;
  if tagged.as_deref().is_some_and(|bytes| bytes != ctx.manifest_content.as_bytes()) {
    return Err("UPLOAD_MANIFEST_CHANGED".into());
  }
  if tagged.is_none() {
    step_manifest_upload(ctx, api).await?;
    step_create_tag(ctx, api).await?;
    let tagged = api.read_repo_file(&ctx.project_id, MANIFEST_NAME, &ctx.tag_name).await.map_err(|e| e.to_string())?;
    if tagged.as_deref() != Some(ctx.manifest_content.as_bytes()) {
      return Err("UPLOAD_MANIFEST_CHANGED".into());
    }
  }
  step_create_release(ctx, api).await?;
  step_upload_assets(ctx, api).await?;

  let tagged = api.read_repo_file(&ctx.project_id, MANIFEST_NAME, &ctx.tag_name).await.map_err(|e| e.to_string())?;
  if tagged.as_deref() != Some(ctx.manifest_content.as_bytes()) {
    return Err("UPLOAD_MANIFEST_CHANGED".into());
  }
  // Existing assets are reconciled on resume. Check the complete server
  // inventory as a final gate before either index can advertise the build.
  let assets = api.get_release_assets_sha256(&ctx.project_id, &ctx.tag_name).await.map_err(|e| e.to_string())?;
  if !dev_inventory_matches(&ctx.manifest_release.files, &assets) {
    return Err(crate::consts::ERR_UPLOAD_HASH_MISMATCH.into());
  }
  Ok(())
}

fn dev_inventory_matches(files: &[ReleaseManifestFile], assets: &[crate::providers::dto::AssetSha256]) -> bool {
  assets.len() == files.len() && files.iter().all(|file| {
    assets.iter().any(|a| a.name == file.name && a.size.is_none_or(|size| size == file.size)
      && file.sha256.as_ref().is_some_and(|sha| a.sha256.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(sha))))
  })
}

#[test]
fn dev_mirror_inventory_requires_every_manifest_asset_and_digest() {
  use crate::providers::dto::AssetSha256;
  let files = vec![ReleaseManifestFile { name: "data1.zip".into(), size: 12, sha256: Some("aba".into()), kind: Default::default(), target: None }];
  let mut assets = vec![AssetSha256 { name: "data1.zip".into(), size: Some(12), sha256: Some("ABA".into()) }];
  assert!(dev_inventory_matches(&files, &assets));
  assets[0].size = Some(13);
  assert!(!dev_inventory_matches(&files, &assets));
  assets[0].size = None;
  assert!(dev_inventory_matches(&files, &assets));
  assets[0].sha256 = None;
  assert!(!dev_inventory_matches(&files, &assets));
  assert!(!dev_inventory_matches(&files, &[]));
}

/// One upload session owns both mirrors. On retry the immutable tag and
/// checksum inventory recover both mirrors without resending verified files.
async fn upload_dev_release(
  app: &tauri::AppHandle, cancel_map: &UploadCancelMap, app_config: &Arc<Mutex<AppConfig>>, service: &Arc<Mutex<Service>>,
  name: &str, path: &str, resume: bool,
) -> Result<(), String> {
  use crate::service::pack_snapshot as snapshot;
  let (cancel_tx, cancel_rx) = reserve_upload(cancel_map, name)?;
  scopeguard::defer! { release_upload(cancel_map, name); };
  let base_dir = Path::new(path);
  let _pack_lock = super::compress::PackGuard::acquire(base_dir)?;
  let manifest_content = fs::read_to_string(base_dir.join(MANIFEST_NAME)).map_err(|e| e.to_string())?;
  let manifest: ReleaseManifest = serde_json::from_str(&manifest_content).map_err(|e| e.to_string())?;
  let tag = manifest.snapshot_tag.as_deref().filter(|s| snapshot::dev_build(s)).ok_or("SNAPSHOT_INVALID_TAG")?;
  let manifest_id = snapshot::job_id(&manifest_content);
  {
    let cfg = app_config.lock().await;
    match cfg.progress_upload.as_ref().filter(|p| !p.name.is_empty() && !p.is_completed) {
      Some(p) if resume && p.name == name && p.path == path && p.manifest_id.as_deref() == Some(manifest_id.as_str()) => {}
      Some(_) if resume => return Err("UPLOAD_MANIFEST_CHANGED".into()),
      Some(_) => return Err("UPLOAD_IN_PROGRESS".into()),
      None if resume => return Err("No resume state".into()),
      None => {}
    }
  }
  preflight(base_dir, &manifest, false).await?;
  if manifest.files.iter().any(|f| f.sha256.as_deref().is_none_or(str::is_empty)) {
    return Err("Missing SHA-256 in Dev manifest".into());
  }
  let snapshot_id = snapshot::prepared(app, &manifest_content, Some(tag))?;
  let mut display_manifest = manifest.clone();
  display_manifest.files = DEV_MIRROR_NAMES.iter().flat_map(|mirror| {
    manifest.files.iter().cloned().map(move |mut f| {
      f.name = format!("{mirror} · {}", f.name);
      f
    })
  }).collect();
  let _ = app.emit("upload-progress-get-manifest", display_manifest);
  let total = manifest.files.len() as u32 * 2;
  let _ = app.emit("upload-files-count", (0, total));

  let client = service.lock().await.api_client.clone();
  let github = client.get_provider(crate::consts::GITHUB_PID).map_err(|e| e.to_string())?;
  let gitlab = client.get_provider(crate::consts::GITLAB_PID).map_err(|e| e.to_string())?;
  for api in [github, gitlab] {
    if api.get_token().trim().is_empty() {
      return Err("DEV_UPLOAD_TOKEN_REQUIRED".into());
    }
  }
  let (github, gitlab) = tokio::try_join!(
    async { dev_mirror(github).await.map_err(|e| format!("GitHub: {e}")) },
    async { dev_mirror(gitlab).await.map_err(|e| format!("GitLab: {e}")) },
  )?;
  let mirrors = [github, gitlab];
  for mirror in &mirrors {
    // Refuse to start a stale retry when a newer build already exists.
    crate::utils::http_cache::invalidate_urls_containing(&format!("{}/releases", mirror.project_id)).await;
    if mirror.api.get_repo_releases(&mirror.project_id).await.map_err(|e| e.to_string())?.iter()
      .any(|r| snapshot::dev_build(&r.tag_name) && r.tag_name.as_str() > tag)
    {
      return Err("STALE_DEV_BUILD".into());
    }
  }
  {
    let mut cfg = app_config.lock().await;
    cfg.progress_upload = Some(VersionProgressUpload {
      manifest_id: Some(manifest_id),
      snapshot_id: snapshot_id.clone(),
      name: name.into(),
      path: path.into(),
      tag_name: tag.into(),
      provider_id: None,
      project_id: String::new(),
      release_id: String::new(),
      upload_url: String::new(),
      manifest_uploaded: false,
      tag_created: false,
      release_created: false,
      uploaded_files: Vec::new(),
      total_files: total,
      is_completed: false,
    });
    cfg.save().map_err(|e| e.to_string())?;
  }
  let counts = Arc::new(StdMutex::new([0, 0]));
  let contexts = std::array::from_fn::<_, 2, _>(|index| UploadContext {
    app: app.clone(),
    app_config: app_config.clone(),
    cancel_tx: cancel_tx.clone(),
    cancel_rx: cancel_rx.resubscribe(),
    resuming: true,
    mirror_progress: Some((index, counts.clone())),
    name: name.into(),
    base_dir: base_dir.to_path_buf(),
    manifest_content: manifest_content.clone(),
    snapshot_id: snapshot_id.clone(),
    manifest_release: manifest.clone(),
    tag_name: tag.into(),
    project_id: mirrors[index].project_id.clone(),
    upload_url: Arc::new(Mutex::new(String::new())),
  });
  if !cancel_rx.is_empty() {
    return Err("USER_CANCELLED".into());
  }
  upload_log(app, format!("GitHub + GitLab · {tag}"));
  let (github, gitlab) = tokio::join!(
    upload_dev_mirror(&contexts[0], mirrors[0].api),
    upload_dev_mirror(&contexts[1], mirrors[1].api),
  );
  for (index, result) in [github, gitlab].into_iter().enumerate() {
    result.map_err(|e| format!("{}: {e}", DEV_MIRROR_NAMES[index]))?;
  }

  // Verify both sides before touching either public index.
  for mirror in &mirrors {
    if !cancel_rx.is_empty() {
      return Err("USER_CANCELLED".into());
    }
    mirror.api.set_release_visibility(&mirror.release_id, true).await.map_err(|e| format!("{}: {e}", mirror.api.id()))?;
    crate::service::index_publisher::publish_checked(mirrors[0].api, mirror.api, false, Some((&mirror.name, tag, &manifest)))
      .await.map_err(|e| format!("{} index: {e}", mirror.api.id()))?;
  }
  if let Err(e) = snapshot::tag_dev_base(app, snapshot_id.as_deref()).await {
    upload_log(app, format!("WARNING: Dev source tags: {e}"));
  }
  if let Err(e) = snapshot::uploaded(app, snapshot_id) {
    upload_log(app, format!("WARNING: snapshot queue: {e}"));
  }
  if let Err(e) = crate::service::dev_retention::cleanup(&client, tag).await {
    upload_log(app, format!("WARNING: Dev cleanup: {e}"));
    log::warn!("Dev build {tag} is published. Cleanup may be retried on the next publication: {e}");
  }
  {
    let mut cfg = app_config.lock().await;
    let previous = cfg.progress_upload.take();
    if let Err(e) = cfg.save() {
      cfg.progress_upload = previous;
      return Err(e.to_string());
    }
  }
  service.lock().await.invalidate_releases();
  upload_log(app, format!("Global War Dev {tag}: GitHub + GitLab"));
  Ok(())
}

// ==================================================================
// Command 1: upload_v2_release — start from scratch.
// ==================================================================
#[tauri::command]
pub async fn upload_v2_release(
  app: tauri::AppHandle,
  cancel_map: tauri::State<'_, UploadCancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  name: String,
  path: String,
) -> Result<(), String> {
  if crate::service::pack_snapshot::dev_channel(&name) {
    return upload_dev_release(&app, &cancel_map, app_config.inner(), service.inner(), &name, &path, false).await;
  }

  // Guard: refuse to start if an incomplete upload for this name already exists.
  {
    let cfg = app_config.lock().await;
    if let Some(ref p) = cfg.progress_upload {
      if !p.name.is_empty() && !p.is_completed {
        return Err("UPLOAD_IN_PROGRESS: use continue_upload_v2".to_string());
      }
    }
  }

  // Guard before insert — otherwise contains_key always sees our own entry.
  let (cancel_tx, cancel_rx) = reserve_upload(&cancel_map, &name)?;
  scopeguard::defer! { release_upload(&cancel_map, &name); };

  let base_dir = Path::new(&path);
  let _pack_lock = super::compress::PackGuard::acquire(base_dir)?;
  let manifest_path = base_dir.join(MANIFEST_NAME);
  let manifest_content = fs::read_to_string(&manifest_path).map_err(|e| {
    let err = anyhow::anyhow!(e);
    log_full_error(&err);
    format!("Failed to read manifest: {}", err)
  })?;
  let manifest_release: ReleaseManifest = serde_json::from_str(&manifest_content).map_err(|e| {
    let err = anyhow::anyhow!(e);
    log_full_error(&err);
    format!("Failed to parse manifest JSON: {}", err)
  })?;
  preflight(base_dir, &manifest_release, false).await?;
  let snapshot_id = crate::service::pack_snapshot::prepared(&app, &manifest_content, manifest_release.snapshot_tag.as_deref())?;
  let _ = app.emit("upload-progress-get-manifest", &manifest_release);

  // Snapshot both the provider and its release list under one lock. A
  // provider switch must never pair a project id with the wrong client.
  let (api_client, releases) = {
    let mut svc = service.lock().await;
    let releases = svc.get_releases(ReleaseSource::ApiOnly).await.map_err(|e| { log_full_error(&e); e.to_string() })?;
    (svc.api_client.clone(), releases)
  };

  let provider_manifest = {
    let api = api_client.current_provider().map_err(|e| { log_full_error(&e); e.to_string() })?;
    api.get_manifest()
  }.map_err(|e| { log_full_error(&e); e.to_string() })?;

  upload_log(&app, format!("Start upload_release, max_size: {} path: {}", &provider_manifest.max_size, &path));

  // Resolve release + project_id.
  let release = releases
    .iter()
    .find(|r| r.name == name)
    .cloned()
    .ok_or_else(|| format!("upload_release(), Release by name '{}' not found!", &name))?;

  upload_log(&app, format!("Found release: {} ({})", &release.name, &release.id));

  let api = api_client.current_provider().map_err(|e| { log_full_error(&e); e.to_string() })?;

  let main_repos = api.get_release_repos_by_name(&release.name).await.map_err(|e| { log_full_error(&e); e.to_string() })?;
  let project = main_repos.iter().find(|p| crate::service::get_release::is_main_repo(&p.name)).ok_or_else(|| format!("No repositories found for release '{}'", &release.name))?;
  let project_id = if api.is_suppot_subgroups() { project.id.to_string() } else { project.name.clone() };

  // Immutable provider tags keep the previous index usable throughout an upload.
  let tag_name = if crate::service::pack_snapshot::dev_channel(&name) {
    manifest_release.snapshot_tag.clone().filter(|s| crate::service::pack_snapshot::dev_build(s))
      .ok_or("SNAPSHOT_INVALID_TAG")?
  } else { make_tag_name(&name) };

  // Do not replace master/manifest.json underneath an existing release.
  if existing_release(api, &project_id, &tag_name).await? {
    return Err(crate::consts::ERR_RELEASE_EXISTS.to_owned());
  }

  // Compute release_id for set_release_visibility (needed at finalize step).
  let release_id = if api.is_suppot_subgroups() {
    release.path.clone()
  } else {
    release.name.clone()
  };

  // Write initial progress to config.
  {
    let mut cfg = app_config.lock().await;
    if cfg.progress_upload.as_ref().is_some_and(|p| !p.name.is_empty() && !p.is_completed) {
      return Err("UPLOAD_IN_PROGRESS".into());
    }
    cfg.progress_upload = Some(VersionProgressUpload {
      manifest_id: Some(crate::service::pack_snapshot::job_id(&manifest_content)),
      provider_id: Some(api.id().to_owned()),
      snapshot_id: snapshot_id.clone(),
      name: name.clone(),
      path: path.clone(),
      tag_name: tag_name.clone(),
      project_id: project_id.clone(),
      release_id: release_id.clone(),
      upload_url: String::new(),
      manifest_uploaded: false,
      tag_created: false,
      release_created: false,
      uploaded_files: Vec::new(),
      total_files: manifest_release.files.len() as u32,
      is_completed: false,
    });
    cfg.save().map_err(|e| e.to_string())?;
  }

  let ctx = UploadContext {
    app: app.clone(),
    app_config: app_config.inner().clone(),
    cancel_tx,
    cancel_rx,
    resuming: false,
    mirror_progress: None,
    name: name.clone(),
    base_dir: base_dir.to_path_buf(),
    manifest_content,
    snapshot_id,
    manifest_release,
    tag_name,
    project_id,
    upload_url: Arc::new(Mutex::new(String::new())),
  };

  // Run all steps in order.
  let api_ref = api_client.current_provider().map_err(|e| { log_full_error(&e); e.to_string() })?;
  step_manifest_upload(&ctx, api_ref).await?;
  step_create_tag(&ctx, api_ref).await?;
  step_create_release(&ctx, api_ref).await?;
  step_upload_assets(&ctx, api_ref).await?;
  step_finalize(&ctx, api_ref, service.inner(), release_id).await?;

  Ok(())
}

// ==================================================================
// Command 2: continue_upload_v2 — resume from saved progress.
// ==================================================================
#[tauri::command]
pub async fn continue_upload_v2(
  app: tauri::AppHandle,
  cancel_map: tauri::State<'_, UploadCancelMap>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  name: String,
) -> Result<(), String> {
  if crate::service::pack_snapshot::dev_channel(&name) {
    let path = app_config.lock().await.progress_upload.as_ref().filter(|p| p.name == name)
      .map(|p| p.path.clone()).ok_or("No resume state")?;
    return upload_dev_release(&app, &cancel_map, app_config.inner(), service.inner(), &name, &path, true).await;
  }

  // Guard: refuse if another upload command is already running for this name.
  // Without this, two concurrent resume sessions would both read the same
  // uploaded_files list and push duplicate entries for each uploaded file.
  let (cancel_tx, cancel_rx) = reserve_upload(&cancel_map, &name)?;
  scopeguard::defer! { release_upload(&cancel_map, &name); };

  // Read saved progress.
  let progress = {
    let cfg = app_config.lock().await;
    cfg.progress_upload.clone()
  };
  let progress = match progress {
    Some(p) if !p.name.is_empty() && p.name == name && !p.is_completed => p,
    _ => return Err(format!("No resume state for '{}'", &name)),
  };

  upload_log(&app, format!("Resume upload for '{}': manifest={} tag={} release={} files={}/{}", &name, progress.manifest_uploaded, progress.tag_created, progress.release_created, progress.uploaded_files.len(), progress.total_files));

  // Recover manifest from disk.
  let base_dir = Path::new(&progress.path);
  let _pack_lock = super::compress::PackGuard::acquire(base_dir)?;
  let manifest_content = fs::read_to_string(base_dir.join(MANIFEST_NAME)).map_err(|e| {
    let err = anyhow::anyhow!(e);
    log_full_error(&err);
    format!("Failed to read manifest during resume: {}", err)
  })?;
  let manifest_release: ReleaseManifest = serde_json::from_str(&manifest_content).map_err(|e| {
    let err = anyhow::anyhow!(e);
    log_full_error(&err);
    format!("Failed to parse manifest during resume: {}", err)
  })?;

  preflight(base_dir, &manifest_release, false).await?;
  let snapshot_id = crate::service::pack_snapshot::prepared(&app, &manifest_content, manifest_release.snapshot_tag.as_deref())?;
  if progress.manifest_id.as_ref().is_some_and(|id| id != &crate::service::pack_snapshot::job_id(&manifest_content)) {
    return Err("UPLOAD_MANIFEST_CHANGED".into());
  }
  if progress.snapshot_id != snapshot_id {
    return Err("SNAPSHOT_MISSING".into());
  }

  // Re-emit the manifest so the frontend rebuilds the per-file progress bars
  // (same behavior as a fresh upload_v2_release). Without this, only the
  // currently-uploading file would get a progress bar during resume.
  let _ = app.emit("upload-progress-get-manifest", &manifest_release);

  // Recover api_client.
  let api_client = {
    let state = app.try_state::<Arc<Mutex<Service>>>().ok_or("Service not initialized")?;
    let service_guard = state.lock().await;
    service_guard.api_client.clone()
  };
  let api = api_client.current_provider().map_err(|e| { log_full_error(&e); e.to_string() })?;

  // release_id is saved in progress — no need to re-fetch releases (which may not
  // include the unpublished release being uploaded).
  if progress.provider_id.as_deref().is_some_and(|id| id != api.id()) {
    return Err("UPLOAD_PROVIDER_CHANGED".into());
  }
  if progress.manifest_uploaded {
    let previous = api.read_repo_file(&progress.project_id, MANIFEST_NAME, DEFAULT_BRANCH).await.map_err(|e| e.to_string())?;
    if previous.as_deref() != Some(manifest_content.as_bytes()) {
      return Err("UPLOAD_MANIFEST_CHANGED".into());
    }
  }
  let release_id = progress.release_id.clone();

  let ctx = UploadContext {
    app: app.clone(),
    app_config: app_config.inner().clone(),
    cancel_tx,
    cancel_rx,
    resuming: true,
    mirror_progress: None,
    name: name.clone(),
    base_dir: base_dir.to_path_buf(),
    manifest_content,
    snapshot_id,
    manifest_release,
    tag_name: progress.tag_name.clone(),
    project_id: progress.project_id.clone(),
    upload_url: Arc::new(Mutex::new(progress.upload_url.clone())),
  };

  // Run only unfinished steps.
  if !progress.manifest_uploaded {
    step_manifest_upload(&ctx, api).await?;
  }
  if !progress.tag_created {
    step_create_tag(&ctx, api).await?;
  }
  if !progress.release_created {
    step_create_release(&ctx, api).await?;
  }
  step_upload_assets(&ctx, api).await?;
  step_finalize(&ctx, api, service.inner(), release_id).await?;

  Ok(())
}

#[test]
fn an_upload_cannot_replace_another_sessions_progress() {
  let map: UploadCancelMap = Default::default();
  let (tx, rx) = reserve_upload(&map, "one").unwrap();
  assert!(reserve_upload(&map, "two").is_err());
  tx.send(()).unwrap();
  assert!(!rx.is_empty());
  release_upload(&map, "one");
  assert!(reserve_upload(&map, "two").is_ok());
}

#[test]
fn validate_local_archive_before_creating_a_release() {
  let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
  fs::create_dir(&dir).unwrap();
  let mut m = ReleaseManifest::default();
  assert!(validate_package(&dir, &m).is_err());
  m.files.push(crate::handlers::dto::ReleaseManifestFile {
    name: "data.zip".into(), size: 3, sha256: None,
    kind: crate::handlers::dto::ManifestFileKind::Zip, target: None,
  });
  assert!(validate_package(&dir, &m).is_err());
  fs::write(dir.join("data.zip"), b"bad size").unwrap();
  assert!(validate_package(&dir, &m).is_err());
  fs::write(dir.join("data.zip"), b"zip").unwrap();
  validate_package(&dir, &m).unwrap();
  m.files.push(m.files[0].clone());
  assert!(validate_package(&dir, &m).is_err());
  fs::remove_dir_all(dir).unwrap();
}
