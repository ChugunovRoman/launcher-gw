//! Dev flow «Залить движок» (publish engine artifacts, plan §4.5 variant 1):
//! copy the canonical engine/symbols zips of an xray-16 GitHub release into
//! the `engine_1` repo of a game release on the CURRENT provider.
//!
//! Steps, both transfer phases emitting per-file progress
//! (`engine-publish-progress`):
//! 1. read the selected xray-16 release (asset list paginated, not cached)
//!    and canonicalize the artifact names (one asset per platform tuple);
//! 2. resolve `engine_1` (created when missing, after `main_1` was found) and
//!    its server-side state: an artifact whose sha256 already equals the
//!    GitHub `digest` of the source is neither downloaded nor uploaded;
//! 3. download from the public xray-16 releases into a Temp cache
//!    (`<TEMP>/gw-engine-cache/<version>/`, reused for the second provider,
//!    verified against the GitHub `digest`);
//! 4. upload into `engine_1` under the canonical name with server-side sha256
//!    verification (re-upload on mismatch), then make sure the release lists
//!    every asset (GitLab release links);
//! 5. best-effort re-publish of the release index of the current provider
//!    (the index publisher resolves `engine_1` from the manifest's engine pin).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tauri::Emitter;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;
use tokio_util::io::ReaderStream;
use tokio_util::sync::CancellationToken;

use crate::configs::AppConfig::AppConfig;
use crate::consts::{
  DEFAULT_BRANCH, ERR_USER_CANCELLED, GENERIC_PACKAGE_NAMESPACE, GITHUB_API_HOST, MAX_DOWNLOAD_RETRIES, MAX_UPLOAD_VERIFY_RETRIES,
  XRAY16_GITHUB_REPO,
};
use crate::providers::ApiProvider::ApiProvider;
use crate::providers::dto::{CreateReleaseAsset, Project};
use crate::service::index::canonical_engine_asset_name;
use crate::service::main::{LogCallback, Service};
use crate::utils::engine::parse_engine_asset_name;
use crate::utils::errors::log_full_error;

/// Per-file progress of the engine publish flow.
const EVT_ENGINE_PUBLISH_PROGRESS: &str = "engine-publish-progress";
/// Log lines of the engine publish flow (`EnginePublishLog`).
const EVT_ENGINE_PUBLISH_LOG: &str = "engine-publish-log";

/// Error code of a second publish while one is running (this or another
/// launcher process).
const ERR_ENGINE_PUBLISH_ALREADY_RUNNING: &str = "ENGINE_PUBLISH_ALREADY_RUNNING";

/// Throttle of progress events during a transfer (the frontend rebuilds
/// per-file state on every event, same as the download worker).
const EMIT_INTERVAL: Duration = Duration::from_millis(200);

/// Releases shown in the dev dialog (newest first). The `/releases` listing
/// embeds every asset of every release (~150 each), so keep the page short.
const SOURCE_LIST_PER_PAGE: u32 = 30;
/// In-memory lifetime of the dialog listing (anonymous GitHub API: 60 req/h).
const SOURCE_LIST_TTL: Duration = Duration::from_secs(10 * 60);
/// Page size / page cap of the asset listing of the selected release.
const ASSETS_PER_PAGE: usize = 100;
const ASSETS_MAX_PAGES: u32 = 20;

/// Temp cache root and its bookkeeping files.
const CACHE_ROOT_DIR: &str = "gw-engine-cache";
const CACHE_LAST_USED_FILE: &str = ".last_used";
const CACHE_LOCK_FILE: &str = ".publish.lock";
/// Engine versions kept in the Temp cache (the most recently used ones): the
/// current one plus one more, enough for publishing to the second provider.
const CACHE_KEEP_VERSIONS: usize = 2;

/// One engine publish at a time in this process (a second run would fight
/// over the cache); other processes are kept out by the cache lock file.
static ENGINE_PUBLISH_RUNNING: AtomicBool = AtomicBool::new(false);

/// Cancellation of the running publish (`cancel_engine_publish`).
static ENGINE_PUBLISH_CANCEL: LazyLock<std::sync::Mutex<Option<CancellationToken>>> = LazyLock::new(|| std::sync::Mutex::new(None));

/// Last dialog listing (`list_engine_source_versions`).
static SOURCE_LIST_CACHE: LazyLock<Mutex<Option<(Instant, Vec<EngineSourceVersion>)>>> = LazyLock::new(|| Mutex::new(None));

// ---------------------------------------------------------------------------
// DTOs (frontend contract, see src/typing.d.ts)
// ---------------------------------------------------------------------------

/// One canonical artifact (`engine-*.zip` / `symbols-*.zip`) of an xray-16 release.
#[derive(Debug, Clone, Serialize)]
pub struct EngineSourceAsset {
  /// Canonical name — the name the artifact is published under.
  pub name: String,
  pub size: u64,
}

/// One xray-16 release that carries engine artifacts.
#[derive(Debug, Clone, Serialize)]
pub struct EngineSourceVersion {
  pub version: String,
  pub assets: Vec<EngineSourceAsset>,
}

/// Phase of the engine publish flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EnginePublishPhase {
  Download,
  Upload,
}

/// Payload of `engine-publish-progress`: per-file progress of one phase.
#[derive(Debug, Clone, Serialize)]
pub struct EnginePublishProgress {
  /// Game release the engine is published into (event routing key).
  pub release_name: String,
  pub phase: EnginePublishPhase,
  /// File this progress update belongs to.
  pub name: String,
  /// Files finished so far in this phase (counts `name` once it is complete
  /// AND verified).
  pub done: u32,
  /// Files in this phase.
  pub total: u32,
  /// Bytes of `name` transferred so far.
  pub bytes_done: u64,
  /// Size of `name`.
  pub bytes_total: u64,
}

/// Payload of `engine-publish-log`: one log line of the publish (all of them,
/// including the final cancelled / failed one). Kept out of `upload-log`, the
/// release upload log.
#[derive(Debug, Clone, Serialize)]
pub struct EnginePublishLog {
  /// Game release the engine is published into (event routing key).
  pub release_name: String,
  pub message: String,
}

/// Result of `publish_engine_assets`: outcome of the automatic re-publish of
/// the release index after the upload (the publish itself has succeeded).
#[derive(Debug, Clone, Serialize)]
pub struct EnginePublishResult {
  pub index_republished: bool,
  /// Error text of the failed re-publish (None when it succeeded).
  pub index_error: Option<String>,
}

fn publish_log(app: &tauri::AppHandle, release_name: &str, msg: String) {
  log::info!("{}", &msg);
  let _ = app.emit(EVT_ENGINE_PUBLISH_LOG, EnginePublishLog { release_name: release_name.to_string(), message: msg });
}

/// `LogCallback` of the service helpers (`ensure_engine_repo`) routed into
/// `engine-publish-log`.
fn publish_logger(app: &tauri::AppHandle, release_name: &str) -> LogCallback {
  let app = app.clone();
  let release_name = release_name.to_string();
  Arc::new(move |msg: &str| publish_log(&app, &release_name, msg.to_string()))
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(app: &tauri::AppHandle, release_name: &str, phase: EnginePublishPhase, name: &str, done: u32, total: u32, bytes_done: u64, bytes_total: u64) {
  let _ = app.emit(
    EVT_ENGINE_PUBLISH_PROGRESS,
    EnginePublishProgress {
      release_name: release_name.to_string(),
      phase,
      name: name.to_string(),
      done,
      total,
      bytes_done,
      bytes_total,
    },
  );
}

// ---------------------------------------------------------------------------
// xray-16 release listing (GitHub provider, independent of the destination mirror)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
  name: String,
  size: u64,
  browser_download_url: String,
  /// `sha256:<hex>` (GitHub computes it for assets uploaded since mid-2025;
  /// older assets have none).
  #[serde(default)]
  digest: Option<String>,
}

impl GithubAsset {
  /// Lowercase hex sha256 from `digest`, None when absent or not sha256.
  fn sha256(&self) -> Option<String> {
    let hex = self.digest.as_deref()?.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
  }
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
  #[serde(default)]
  draft: bool,
  id: u64,
  tag_name: String,
  #[serde(default)]
  assets: Vec<GithubAsset>,
}

/// One source artifact under its canonical name.
#[derive(Debug, Clone)]
struct SourceAsset {
  /// Canonical name: cache file name and published asset name.
  canonical: String,
  symbols: bool,
  source: GithubAsset,
}

pub(crate) fn xray16_api_url(path: &str) -> String {
  format!("{}/repos/{}{}", GITHUB_API_HOST, XRAY16_GITHUB_REPO, path)
}

/// GET + parse a GitHub API JSON document. Deliberately bypasses the disk
/// cache: a release listing embeds hundreds of assets (beyond the cache's
/// per-entry limit) and the dev flow needs the current state.
pub(crate) async fn github_get_json<T: DeserializeOwned>(github: &(dyn ApiProvider + Send + Sync), url: &str) -> Result<T> {
  let resp = crate::providers::dev_http(github, url)
    .get(url)
    .header(reqwest::header::ACCEPT, "application/vnd.github+json")
    .send()
    .await
    .with_context(|| format!("GET {}", url))?;
  let status = resp.status();
  let body = resp.bytes().await.with_context(|| format!("read body of {}", url))?;
  if !status.is_success() {
    let preview: String = String::from_utf8_lossy(&body).chars().take(crate::consts::JSON_ERROR_BODY_PREVIEW_LEN).collect();
    bail!("GitHub API error {} for {}: {}", status, url, preview);
  }
  serde_json::from_slice(&body).with_context(|| format!("parse JSON of {}", url))
}

/// Newest xray-16 releases for the dialog (one short page).
async fn fetch_xray16_release_page(github: &(dyn ApiProvider + Send + Sync)) -> Result<Vec<GithubRelease>> {
  github_get_json(github, &xray16_api_url(&format!("/releases?per_page={}", SOURCE_LIST_PER_PAGE)))
    .await
    .context("fetch xray-16 releases")
}

/// One xray-16 release by tag with its COMPLETE asset list (the embedded
/// list of a release document is not guaranteed to be complete).
async fn fetch_xray16_release(github: &(dyn ApiProvider + Send + Sync), tag: &str) -> Result<GithubRelease> {
  let mut release: GithubRelease = github_get_json(github, &xray16_api_url(&format!("/releases/tags/{}", urlencoding::encode(tag))))
    .await
    .with_context(|| format!("xray-16 release '{}' not found", tag))?;

  anyhow::ensure!(!release.draft, "Cannot publish a draft engine release");
  let mut assets: Vec<GithubAsset> = Vec::new();
  let mut page: u32 = 1;
  loop {
    if page > ASSETS_MAX_PAGES {
      log::warn!("engine publish: asset listing of '{}' hit the page cap ({})", tag, ASSETS_MAX_PAGES);
      break;
    }
    let url = xray16_api_url(&format!("/releases/{}/assets?per_page={}&page={}", release.id, ASSETS_PER_PAGE, page));
    let chunk: Vec<GithubAsset> = github_get_json(github, &url).await.with_context(|| format!("list assets of xray-16 release '{}'", tag))?;
    let len = chunk.len();
    assets.extend(chunk);
    if len < ASSETS_PER_PAGE {
      break;
    }
    page += 1;
  }
  release.assets = assets;
  Ok(release)
}

/// Canonical artifacts of a source asset list, in listing order, one per
/// canonical name: the asset already named canonically wins over a synonym
/// (`x64`, `-Release.zip`), otherwise the first listed one. Returns the kept
/// assets and the names of the dropped duplicates.
fn canonical_assets(assets: &[GithubAsset]) -> (Vec<SourceAsset>, Vec<String>) {
  let mut out: Vec<SourceAsset> = Vec::new();
  let mut index_by_name: HashMap<String, usize> = HashMap::new();
  let mut dropped: Vec<String> = Vec::new();

  for asset in assets {
    let Some(id) = parse_engine_asset_name(&asset.name) else {
      continue;
    };
    let canonical = canonical_engine_asset_name(&id);
    match index_by_name.get(&canonical) {
      Some(&i) => {
        if out[i].source.name != canonical && asset.name == canonical {
          dropped.push(std::mem::replace(&mut out[i].source, asset.clone()).name);
        } else {
          dropped.push(asset.name.clone());
        }
      }
      None => {
        index_by_name.insert(canonical.clone(), out.len());
        out.push(SourceAsset {
          canonical,
          symbols: id.symbols,
          source: asset.clone(),
        });
      }
    }
  }
  (out, dropped)
}

fn to_source_version(release: &GithubRelease) -> Option<EngineSourceVersion> {
  if release.draft { return None; }
  let (assets, _) = canonical_assets(&release.assets);
  // Keep only releases that carry engine binaries — a symbols-only release
  // has nothing to install.
  if !assets.iter().any(|a| !a.symbols) {
    return None;
  }
  Some(EngineSourceVersion {
    version: release.tag_name.clone(),
    assets: assets
      .into_iter()
      .map(|a| EngineSourceAsset {
        name: a.canonical,
        size: a.source.size,
      })
      .collect(),
  })
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Dev dialog source: the newest xray-16 releases that carry engine binaries,
/// with the canonical artifacts that would be published. Kept in memory for
/// a few minutes; `force` re-reads it.
#[tauri::command]
pub async fn list_engine_source_versions(service: tauri::State<'_, Arc<Mutex<Service>>>, force: Option<bool>) -> Result<Vec<EngineSourceVersion>, String> {
  let client = service.lock().await.api_client.clone();
  let github = client.get_provider(crate::consts::GITHUB_PID).map_err(|e| e.to_string())?;
  list_engine_source_versions_inner(github, force.unwrap_or(false)).await.map_err(|e| {
    log_full_error(&e);
    format!("{:#}", e)
  })
}

async fn list_engine_source_versions_inner(github: &(dyn ApiProvider + Send + Sync), force: bool) -> Result<Vec<EngineSourceVersion>> {
  let mut cache = SOURCE_LIST_CACHE.lock().await;
  if !force {
    if let Some((at, list)) = cache.as_ref() {
      if at.elapsed() < SOURCE_LIST_TTL {
        return Ok(list.clone());
      }
    }
  }
  let releases = fetch_xray16_release_page(github).await?;
  let list: Vec<EngineSourceVersion> = releases.iter().filter_map(to_source_version).collect();
  *cache = Some((Instant::now(), list.clone()));
  Ok(list)
}

/// Cancel the running engine publish (no-op when none is running). The
/// publish then fails with `USER_CANCELLED`.
#[tauri::command]
pub async fn cancel_engine_publish() -> Result<(), String> {
  let token = crate::utils::locks::lock(&ENGINE_PUBLISH_CANCEL).clone();
  if let Some(token) = token {
    log::info!("engine publish: cancel requested");
    token.cancel();
  }
  Ok(())
}

/// Publish the xray-16 release `engine_version` into the `engine_1` repo of
/// the game release `version_name` on the current provider (plan §4.5).
#[tauri::command]
pub async fn publish_engine_assets(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  version_name: String,
  engine_version: String,
) -> Result<EnginePublishResult, String> {
  if !is_safe_version(&engine_version) {
    return Err(format!("Invalid engine version '{}'", engine_version));
  }
  if ENGINE_PUBLISH_RUNNING.swap(true, Ordering::SeqCst) {
    return Err(ERR_ENGINE_PUBLISH_ALREADY_RUNNING.to_string());
  }
  // Always released, also when the publish future is dropped on cancel.
  scopeguard::defer! { ENGINE_PUBLISH_RUNNING.store(false, Ordering::SeqCst); };

  let token = CancellationToken::new();
  *crate::utils::locks::lock(&ENGINE_PUBLISH_CANCEL) = Some(token.clone());
  scopeguard::defer! { *crate::utils::locks::lock(&ENGINE_PUBLISH_CANCEL) = None; };

  // Another launcher process publishing into the same Temp cache.
  let _cache_lock = match lock_cache() {
    Ok(Some(file)) => file,
    Ok(None) => return Err(ERR_ENGINE_PUBLISH_ALREADY_RUNNING.to_string()),
    Err(e) => {
      log_full_error(&e);
      return Err(format!("{:#}", e));
    }
  };

  let service = service.inner().clone();
  let app_config = app_config.inner().clone();
  let result = tokio::select! {
    r = publish_engine_assets_inner(&app, &service, &app_config, &version_name, &engine_version) => r,
    _ = token.cancelled() => {
      publish_log(&app, &version_name, format!("Publish of engine '{}' cancelled", engine_version));
      return Err(ERR_USER_CANCELLED.to_string());
    }
  };
  result.map_err(|e| {
    log_full_error(&e);
    publish_log(&app, &version_name, format!("Publish of engine '{}' failed: {:#}", engine_version, e));
    format!("{:#}", e)
  })
}

/// The version is a directory name of the Temp cache and a tag name: no path
/// separators or dot-only components.
pub(crate) fn is_safe_version(version: &str) -> bool {
  !version.is_empty()
    && version != "."
    && version != ".."
    && !version.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
}

/// `project_id` argument of provider API calls (GitHub: repo name, GitLab:
/// numeric id).
fn project_id_of(api: &(dyn ApiProvider + Send + Sync), project: &Project) -> String {
  if api.is_suppot_subgroups() { project.id.to_string() } else { project.name.clone() }
}

async fn publish_engine_assets_inner(
  app: &tauri::AppHandle,
  service: &Arc<Mutex<Service>>,
  app_config: &Arc<Mutex<AppConfig>>,
  version_name: &str,
  engine_version: &str,
) -> Result<EnginePublishResult> {
  let provider_label = {
    let cfg = app_config.lock().await;
    cfg.selected_provider_id.clone().unwrap_or_else(|| "unknown".to_string())
  };
  publish_log(
    app,
    version_name,
    format!(
      "Publish engine '{}' into release '{}' (provider: {}) ...",
      engine_version, version_name, provider_label
    ),
  );

  // The Service mutex is held only to clone the provider client: the UI reads
  // the release list through it, the network calls below take minutes.
  let api_client = {
    let service_guard = service.lock().await;
    service_guard.api_client.clone()
  };
  let logger = publish_logger(app, version_name);
  let api = api_client.current_provider()?;

  // ---- Source: canonical artifacts of the selected xray-16 release ----
  let github = api_client.get_provider(crate::consts::GITHUB_PID)?;
  let release = fetch_xray16_release(github, engine_version).await?;
  let (assets, dropped) = canonical_assets(&release.assets);
  for name in &dropped {
    publish_log(app, version_name, format!("Skipping '{}': duplicates another artifact of the same platform", name));
  }
  if !assets.iter().any(|a| !a.symbols) {
    bail!("xray-16 release '{}' has no canonical engine artifacts", engine_version);
  }

  // ---- Target: engine_1 repo of the release (main_1 must exist) ----
  let engine_project = crate::service::create_release::ensure_engine_repo(api, &logger, version_name).await?;
  let project_id = project_id_of(api, &engine_project);
  publish_log(app, version_name, format!("Engine repo: {}", project_id));

  // The release listing is cached on disk — re-read it fresh so a release
  // created seconds ago is visible (same as the patch upload flow).
  crate::utils::http_cache::invalidate_urls_containing(&format!("{}/releases", &project_id)).await;
  let repo_releases = api.get_repo_releases(&project_id).await.context("get engine repo releases")?;
  let already_exists = repo_releases.iter().any(|r| r.tag_name == engine_version);

  // Fresh server-side state of the assets: an artifact whose hash already
  // matches is skipped, a stale one is deleted and re-uploaded.
  let remote_sha: HashMap<String, Option<String>> = if already_exists {
    match api.get_release_assets_sha256(&project_id, engine_version).await {
      Ok(list) => list.into_iter().map(|a| (a.name, a.sha256)).collect(),
      // GitLab: the generic package does not exist until the first file is
      // uploaded, and a duplicate package file is harmless (the newest wins).
      Err(e) if api.is_suppot_subgroups() => {
        publish_log(app, version_name, format!("Cannot read server files of '{}' ({:#}) — every asset is uploaded", engine_version, e));
        HashMap::new()
      }
      // GitHub rejects an upload under an existing asset name (422), so
      // without the list the stale assets could not be replaced.
      Err(e) => {
        return Err(e.context(format!("cannot read the assets of the existing release '{}' in {}", engine_version, project_id)));
      }
    }
  } else {
    HashMap::new()
  };

  // An artifact whose server sha256 equals the GitHub digest of the source
  // is already published: neither downloaded nor uploaded.
  let on_server: Vec<bool> = assets
    .iter()
    .map(|a| match (remote_sha.get(&a.canonical).and_then(|s| s.as_deref()), a.source.sha256()) {
      (Some(remote), Some(digest)) => remote.eq_ignore_ascii_case(&digest),
      _ => false,
    })
    .collect();

  // ---- Phase 1: download into the Temp cache ----
  let cache_dir = engine_cache_dir(engine_version);
  std::fs::create_dir_all(&cache_dir).with_context(|| format!("create cache dir {:?}", cache_dir))?;
  mark_cache_used(&cache_dir);
  prune_engine_cache(&cache_root(), engine_version);

  let total = assets.len() as u32;
  for (i, asset) in assets.iter().enumerate() {
    let size = asset.source.size;
    if on_server[i] {
      publish_log(app, version_name, format!("File {} already published (sha256 matches the source digest)", asset.canonical));
      emit_progress(app, version_name, EnginePublishPhase::Download, &asset.canonical, i as u32 + 1, total, size, size);
      continue;
    }
    let dest = cache_dir.join(&asset.canonical);
    if cache_entry_valid(&dest, &asset.source).await {
      publish_log(app, version_name, format!("Cache hit: {} ({} bytes)", asset.canonical, size));
      emit_progress(app, version_name, EnginePublishPhase::Download, &asset.canonical, i as u32 + 1, total, size, size);
      continue;
    }
    let _ = tokio::fs::remove_file(&dest).await;
    if asset.source.name == asset.canonical {
      publish_log(app, version_name, format!("Downloading {} ({} bytes) ...", asset.canonical, size));
    } else {
      publish_log(app, version_name, format!("Downloading {} as {} ({} bytes) ...", asset.source.name, asset.canonical, size));
    }
    download_asset(github, app, version_name, asset, &dest, i as u32, total).await?;
    publish_log(app, version_name, format!("File {} downloaded", asset.canonical));
  }

  // ---- Phase 2: upload into engine_1 ----
  let upload_template = if already_exists {
    publish_log(app, version_name, format!("Release '{}' already exists in {}, skipping creation", engine_version, project_id));
    api.get_release_upload_url(&project_id, engine_version).await.context("get release upload URL")?
  } else {
    if repo_releases.is_empty() {
      // A freshly created repo needs one commit before tags/releases work;
      // on a repo that already has one the call fails harmlessly.
      if let Err(e) = api.add_file_to_repo(&project_id, ".gitkeep", "", "Initialize engine repo", DEFAULT_BRANCH).await {
        publish_log(app, version_name, format!("Add .gitkeep to {} failed (the repo may be initialized already): {:#}", project_id, e));
      }
    }
    if let Err(e) = api.create_tag(&project_id, engine_version, DEFAULT_BRANCH).await {
      publish_log(app, version_name, format!("create_tag '{}' failed (may already exist): {:#}", engine_version, e));
    }
    publish_log(app, version_name, format!("Creating release '{}' ...", engine_version));
    // No release links yet: GitLab links are added once the files are really
    // uploaded (ensure_release_asset_links below), never pointing at nothing.
    api.create_release(&project_id, engine_version, Vec::new())
      .await
      .with_context(|| format!("create_release '{}'", engine_version))?
      .upload_url
  };

  for (i, asset) in assets.iter().enumerate() {
    if on_server[i] {
      emit_progress(app, version_name, EnginePublishPhase::Upload, &asset.canonical, i as u32 + 1, total, asset.source.size, asset.source.size);
      continue;
    }
    let file_path = cache_dir.join(&asset.canonical);
    let size = std::fs::metadata(&file_path)
      .with_context(|| format!("cached file '{}' is missing", asset.canonical))?
      .len();
    // The cached bytes were checked against the digest when present.
    let local_sha = match asset.source.sha256() {
      Some(digest) => digest,
      None => sha256_of(&file_path).await?,
    };

    if let Some(remote) = remote_sha.get(&asset.canonical).and_then(|s| s.as_deref()) {
      if remote.eq_ignore_ascii_case(&local_sha) {
        publish_log(app, version_name, format!("File {} already uploaded (sha256 verified on server)", asset.canonical));
        emit_progress(app, version_name, EnginePublishPhase::Upload, &asset.canonical, i as u32 + 1, total, size, size);
        continue;
      }
      // Stale or corrupted bytes from a previous attempt. GitHub rejects a
      // re-upload under an existing asset name, so delete first.
      publish_log(app, version_name, format!("File {}: server sha256 {} != local {}, deleting stale asset", asset.canonical, remote, local_sha));
      api.delete_release_asset(&project_id, engine_version, &asset.canonical)
        .await
        .with_context(|| format!("delete stale asset '{}'", asset.canonical))?;
    } else if remote_sha.contains_key(&asset.canonical) {
      // Present on the server but without a usable hash: re-upload to end up
      // with verified bytes (the name is freed first).
      publish_log(app, version_name, format!("File {}: server has no sha256, deleting and re-uploading", asset.canonical));
      if let Err(e) = api.delete_release_asset(&project_id, engine_version, &asset.canonical).await {
        publish_log(app, version_name, format!("Delete of '{}' before re-upload failed: {:#}", asset.canonical, e));
      }
    }

    upload_and_verify_asset(app, api, version_name, &project_id, engine_version, &file_path, &asset.canonical, size, &local_sha, &upload_template, i as u32, total).await?;
    publish_log(app, version_name, format!("File {} uploaded", asset.canonical));
  }

  // GitLab lists release files through links: add the missing ones (a
  // re-publish into an existing release, an earlier interrupted run).
  let links: Vec<CreateReleaseAsset> = assets
    .iter()
    .map(|asset| CreateReleaseAsset {
      file_name: asset.canonical.clone(),
      file_download_url: crate::handlers::upload_v2::build_asset_url(
        &api.get_asset_url(),
        &project_id,
        GENERIC_PACKAGE_NAMESPACE,
        engine_version,
        &asset.canonical,
      ),
    })
    .collect();
  api.ensure_release_asset_links(&project_id, engine_version, &links)
    .await
    .with_context(|| format!("add release links of '{}'", engine_version))?;

  publish_log(app, version_name, format!("Engine '{}' published into '{}' ({}) successful !", engine_version, version_name, project_id));

  // Best-effort: re-publish the release index so the engine section reaches
  // players (same as upload_v2::step_finalize). A failure does not undo the
  // publish, but the developer must see it to re-publish by hand.
  publish_log(app, version_name, "Re-publishing the release index ...".to_string());
  let result = match crate::service::index_publisher::publish_index(github, api, false).await {
    Ok(()) => {
      publish_log(app, version_name, "Release index re-published".to_string());
      EnginePublishResult { index_republished: true, index_error: None }
    }
    Err(e) => {
      log_full_error(&e);
      publish_log(
        app,
        version_name,
        format!(
          "WARNING: Failed to publish release index: {:#}. Players will not get engine '{}' until the index is re-published manually.",
          e, engine_version
        ),
      );
      EnginePublishResult { index_republished: false, index_error: Some(format!("{:#}", e)) }
    }
  };
  // Invalidate AFTER publishing (see upload_v2::step_finalize).
  {
    let mut svc = service.lock().await;
    svc.invalidate_releases();
  }

  Ok(result)
}

// ---------------------------------------------------------------------------
// Temp cache
// ---------------------------------------------------------------------------

fn cache_root() -> PathBuf {
  std::env::temp_dir().join(CACHE_ROOT_DIR)
}

/// `<TEMP>/gw-engine-cache/<engine_version>` — the cache is reused when the
/// same engine version is published to the second provider (plan §4.5).
fn engine_cache_dir(engine_version: &str) -> PathBuf {
  cache_root().join(engine_version)
}

/// Exclusive lock of the cache root against another launcher process.
/// `Ok(None)` = held by someone else. Released when the file is dropped.
fn lock_cache() -> Result<Option<std::fs::File>> {
  use fs4::fs_std::FileExt;

  let root = cache_root();
  std::fs::create_dir_all(&root).with_context(|| format!("create cache dir {:?}", root))?;
  let path = root.join(CACHE_LOCK_FILE);
  let file = std::fs::OpenOptions::new()
    .create(true)
    .truncate(false)
    .write(true)
    .open(&path)
    .with_context(|| format!("open {:?}", path))?;
  match file.try_lock_exclusive() {
    Ok(true) => Ok(Some(file)),
    Ok(false) => Ok(None),
    Err(e) => Err(anyhow::anyhow!(e).context(format!("lock {:?}", path))),
  }
}

fn unix_now() -> u64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Record the use of a cached version (pruning keeps the most recent ones).
fn mark_cache_used(dir: &Path) {
  if let Err(e) = std::fs::write(dir.join(CACHE_LAST_USED_FILE), unix_now().to_string()) {
    log::warn!("engine publish: cannot mark {:?} as used: {}", dir, e);
  }
}

/// Last use of a cached version: the marker, else the directory mtime.
fn cache_last_used(dir: &Path) -> u64 {
  if let Some(t) = std::fs::read_to_string(dir.join(CACHE_LAST_USED_FILE)).ok().and_then(|s| s.trim().parse::<u64>().ok()) {
    return t;
  }
  std::fs::metadata(dir)
    .and_then(|m| m.modified())
    .ok()
    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    .map(|d| d.as_secs())
    .unwrap_or(0)
}

/// Versions to delete: everything but `current` and the most recently used
/// others, `keep` versions in total.
fn versions_to_prune(mut entries: Vec<(String, u64)>, keep: usize, current: &str) -> Vec<String> {
  entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
  let mut kept = usize::from(entries.iter().any(|(name, _)| name == current));
  let mut out = Vec::new();
  for (name, _) in entries {
    if name == current {
      continue;
    }
    if kept < keep {
      kept += 1;
    } else {
      out.push(name);
    }
  }
  out
}

/// Delete cached versions beyond the `CACHE_KEEP_VERSIONS` most recently
/// used ones (each version is hundreds of MB). Best-effort.
fn prune_engine_cache(root: &Path, current: &str) {
  let Ok(read) = std::fs::read_dir(root) else {
    return;
  };
  let entries: Vec<(String, u64)> = read
    .filter_map(|e| e.ok())
    .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
    .filter_map(|e| {
      let name = e.file_name().to_str()?.to_string();
      Some((name, cache_last_used(&e.path())))
    })
    .collect();
  for name in versions_to_prune(entries, CACHE_KEEP_VERSIONS, current) {
    let dir = root.join(&name);
    match std::fs::remove_dir_all(&dir) {
      Ok(()) => log::info!("engine publish: removed old cache {:?}", dir),
      Err(e) => log::warn!("engine publish: cannot remove old cache {:?}: {}", dir, e),
    }
  }
}

/// A cached file is reused only with the source size and, when GitHub
/// reports a digest, the same sha256.
async fn cache_entry_valid(path: &Path, source: &GithubAsset) -> bool {
  let size_ok = std::fs::metadata(path).map(|m| m.len() == source.size && source.size > 0).unwrap_or(false);
  if !size_ok {
    return false;
  }
  match source.sha256() {
    Some(digest) => match sha256_of(path).await {
      Ok(local) => {
        let ok = local.eq_ignore_ascii_case(&digest);
        if !ok {
          log::warn!("engine publish: cached {:?} sha256 {} != digest {}, re-downloading", path, local, digest);
        }
        ok
      }
      Err(e) => {
        log::warn!("engine publish: cannot hash cached {:?}: {:#}", path, e);
        false
      }
    },
    None => true,
  }
}

// ---------------------------------------------------------------------------
// Download phase
// ---------------------------------------------------------------------------

/// Download one asset into the cache with retries, a size check and a digest
/// check; emits byte-level `engine-publish-progress` events (phase `download`).
async fn download_asset(github: &(dyn ApiProvider + Send + Sync), app: &tauri::AppHandle, release_name: &str, asset: &SourceAsset, dest: &Path, done_before: u32, total: u32) -> Result<()> {
  let max_attempts = MAX_DOWNLOAD_RETRIES + 1;
  let mut attempt: u32 = 1;
  loop {
    match download_asset_once(github, app, release_name, asset, dest, done_before, total).await {
      Ok(()) => return Ok(()),
      Err(e) if attempt >= max_attempts => {
        return Err(e.context(format!("Download of '{}' failed after {} attempts", asset.source.name, attempt)));
      }
      Err(e) => {
        log::warn!("Engine download of '{}' failed (attempt {}/{}): {:#}", asset.source.name, attempt, max_attempts, e);
        tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
        attempt += 1;
      }
    }
  }
}

async fn download_asset_once(github: &(dyn ApiProvider + Send + Sync), app: &tauri::AppHandle, release_name: &str, asset: &SourceAsset, dest: &Path, done_before: u32, total: u32) -> Result<()> {
  let source = &asset.source;
  crate::utils::paths::assert_download_url_allowed(&source.browser_download_url)?;

  // The client's stall (read) timeout bounds a dead connection; the total
  // deadline is only a backstop for multi-hundred-MB archives.
  let response = crate::providers::dev_http(github, &source.browser_download_url)
    .get(&source.browser_download_url)
    .timeout(Duration::from_secs(crate::consts::DOWNLOAD_TOTAL_TIMEOUT_SECS))
    .send()
    .await
    .context("send download request")?;
  crate::utils::paths::assert_download_url_allowed(response.url().as_str())?;
  if !response.status().is_success() {
    bail!("download '{}': HTTP {}", source.name, response.status());
  }

  // `.part` suffix keeps a partial payload out of the cache: the cache-hit
  // check trusts the final file name.
  let part_path = dest.with_file_name(format!("{}.part", asset.canonical));
  let mut file = tokio::fs::File::create(&part_path).await?;
  let mut downloaded: u64 = 0;
  let mut last_emit = Instant::now();
  let mut stream = response.bytes_stream();

  while let Some(chunk) = stream.next().await {
    let chunk = chunk.context("read download chunk")?;
    file.write_all(&chunk).await?;
    downloaded += chunk.len() as u64;
    if last_emit.elapsed() >= EMIT_INTERVAL {
      emit_progress(app, release_name, EnginePublishPhase::Download, &asset.canonical, done_before, total, downloaded, source.size);
      last_emit = Instant::now();
    }
  }
  file.flush().await?;
  drop(file);

  // A short read or corrupted bytes must never enter the cache.
  if source.size > 0 && downloaded != source.size {
    let _ = tokio::fs::remove_file(&part_path).await;
    bail!("short read for '{}': got {} of {} bytes", source.name, downloaded, source.size);
  }
  if let Some(digest) = source.sha256() {
    let local = sha256_of(&part_path).await?;
    if !local.eq_ignore_ascii_case(&digest) {
      let _ = tokio::fs::remove_file(&part_path).await;
      bail!("sha256 of '{}' is {}, GitHub digest is {}", source.name, local, digest);
    }
  }

  tokio::fs::rename(&part_path, dest).await?;
  // "File ready" only after the checks above.
  emit_progress(app, release_name, EnginePublishPhase::Download, &asset.canonical, done_before + 1, total, downloaded, source.size);
  Ok(())
}

// ---------------------------------------------------------------------------
// Upload phase (mechanics mirror upload_v2 / patches)
// ---------------------------------------------------------------------------

/// SHA-256 of a cached file (blocking hash, off the async runtime).
async fn sha256_of(path: &Path) -> Result<String> {
  let p = path.to_path_buf();
  tokio::task::spawn_blocking(move || crate::utils::hash::sha256_file(&p, None, None))
    .await
    .context("sha256 task join")?
}

/// Streams one cached asset to `asset_url`, emitting byte-level
/// `engine-publish-progress` events (phase `upload`; the file is counted as
/// done by the caller, after the server-side check). Returns the number of
/// bytes actually streamed.
#[allow(clippy::too_many_arguments)]
async fn upload_asset_stream(
  app: &tauri::AppHandle,
  api: &(dyn ApiProvider + Send + Sync),
  file_path: &Path,
  asset_name: &str,
  asset_url: &str,
  total_size: u64,
  release_name: &str,
  done_before: u32,
  total: u32,
) -> Result<u64> {
  let file_handle = tokio::fs::File::open(file_path)
    .await
    .with_context(|| format!("Failed to open file '{}'", asset_name))?;
  let file_stream = ReaderStream::new(file_handle);

  let uploaded_for_emit = Arc::new(AtomicU64::new(0));
  let uploaded_in_stream = uploaded_for_emit.clone();
  let app_handle = app.clone();
  let name_for_stream = asset_name.to_string();
  let release_for_stream = release_name.to_string();

  let progress_stream = async_stream::stream! {
    let mut uploaded = 0u64;
    let mut last_emit = Instant::now();
    for await chunk in file_stream {
      if let Ok(ref data) = chunk {
        uploaded += data.len() as u64;
        uploaded_in_stream.store(uploaded, Ordering::Relaxed);
        if last_emit.elapsed() >= EMIT_INTERVAL {
          emit_progress(&app_handle, &release_for_stream, EnginePublishPhase::Upload, &name_for_stream, done_before, total, uploaded, total_size);
          last_emit = Instant::now();
        }
      }
      yield chunk;
    }
    emit_progress(&app_handle, &release_for_stream, EnginePublishPhase::Upload, &name_for_stream, done_before, total, uploaded, total_size);
  };

  let boxed_stream: Box<dyn Stream<Item = std::io::Result<Bytes>> + Send + Unpin> = Box::new(Box::pin(progress_stream));

  log::debug!("engine publish: upload '{}' to {}", asset_name, asset_url);
  api.upload_release_file(asset_url, total_size, boxed_stream)
    .await
    .with_context(|| format!("upload_release_file '{}' failed", asset_name))?;

  Ok(uploaded_for_emit.load(Ordering::Relaxed))
}

/// Upload one cached asset and verify its hash on the server. On a mismatch
/// the remote asset is deleted and the file re-uploaded, up to
/// MAX_UPLOAD_VERIFY_RETRIES times (same contract as upload_v2 / patches).
#[allow(clippy::too_many_arguments)]
async fn upload_and_verify_asset(
  app: &tauri::AppHandle,
  api: &(dyn ApiProvider + Send + Sync),
  release_name: &str,
  project_id: &str,
  tag_name: &str,
  file_path: &Path,
  asset_name: &str,
  total_size: u64,
  expected_sha256: &str,
  upload_template: &str,
  done_before: u32,
  total: u32,
) -> Result<()> {
  let asset_url = crate::handlers::upload_v2::build_asset_url(upload_template, project_id, GENERIC_PACKAGE_NAMESPACE, tag_name, asset_name);
  let mut uploads: u32 = 0;

  loop {
    uploads += 1;
    let actually_uploaded =
      upload_asset_stream(app, api, file_path, asset_name, &asset_url, total_size, release_name, done_before, total).await?;

    if actually_uploaded < total_size {
      bail!("Upload of '{}' was interrupted ({} of {} bytes)", asset_name, actually_uploaded, total_size);
    }

    match api.get_uploaded_asset_sha256(project_id, tag_name, asset_name).await {
      Ok(Some(remote)) if remote.eq_ignore_ascii_case(expected_sha256) => {
        publish_log(app, release_name, format!("File {}: sha256 verified on server", asset_name));
        break;
      }
      Ok(Some(remote)) => {
        if uploads > MAX_UPLOAD_VERIFY_RETRIES {
          bail!(
            "File {}: server sha256 {} != local {} after {} uploads",
            asset_name,
            remote,
            expected_sha256,
            uploads
          );
        }
        publish_log(
          app,
          release_name,
          format!(
            "File {}: server sha256 {} != local {}, deleting asset and re-uploading (upload {}/{})",
            asset_name,
            remote,
            expected_sha256,
            uploads + 1,
            MAX_UPLOAD_VERIFY_RETRIES + 1
          ),
        );
        api.delete_release_asset(project_id, tag_name, asset_name)
          .await
          // Fatal: GitHub rejects a re-upload under an existing asset name,
          // so a failed delete must not be swallowed (same as upload_v2).
          .with_context(|| format!("delete stale asset '{}'", asset_name))?;
      }
      Ok(None) => {
        publish_log(app, release_name, format!("File {}: server returned no sha256, verification skipped", asset_name));
        break;
      }
      Err(e) => {
        publish_log(app, release_name, format!("Cannot fetch server sha256 of '{}': {:#} — verification skipped", asset_name, e));
        break;
      }
    }
  }

  // "File ready" only after the server-side check.
  emit_progress(app, release_name, EnginePublishPhase::Upload, asset_name, done_before + 1, total, total_size, total_size);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn asset(name: &str, size: u64) -> GithubAsset {
    GithubAsset {
      name: name.to_string(),
      size,
      browser_download_url: format!("https://x/{}", name),
      digest: None,
    }
  }

  #[test]
  fn canonical_assets_accept_only_parsable_names() {
    let (canonical, dropped) = canonical_assets(&[
      asset("engine-windows-amd64-release.zip", 10),
      asset("symbols-linux-ubuntu-arm64-debug.zip", 20),
      asset("source.tar.gz", 30),
    ]);
    let names: Vec<&str> = canonical.iter().map(|a| a.canonical.as_str()).collect();
    assert_eq!(names, ["engine-windows-amd64-release.zip", "symbols-linux-ubuntu-arm64-debug.zip"]);
    assert!(dropped.is_empty());
    assert!(canonical[1].symbols);
  }

  #[test]
  fn canonical_assets_rename_synonyms() {
    let (canonical, _) = canonical_assets(&[asset("engine-windows-x64-Release.zip", 10)]);
    assert_eq!(canonical.len(), 1);
    assert_eq!(canonical[0].canonical, "engine-windows-amd64-release.zip");
    // The download still uses the source asset.
    assert_eq!(canonical[0].source.name, "engine-windows-x64-Release.zip");
  }

  #[test]
  fn canonical_assets_dedup_prefers_canonical_source() {
    let (canonical, dropped) = canonical_assets(&[
      asset("engine-windows-x64-Release.zip", 10),
      asset("engine-linux-generic-amd64-debug.zip", 30),
      asset("engine-windows-amd64-release.zip", 11),
      asset("engine-windows-x86_64-release.zip", 12),
    ]);
    let names: Vec<(&str, &str)> = canonical.iter().map(|a| (a.canonical.as_str(), a.source.name.as_str())).collect();
    assert_eq!(
      names,
      [
        ("engine-windows-amd64-release.zip", "engine-windows-amd64-release.zip"),
        ("engine-linux-generic-amd64-debug.zip", "engine-linux-generic-amd64-debug.zip"),
      ]
    );
    assert_eq!(dropped, ["engine-windows-x64-Release.zip", "engine-windows-x86_64-release.zip"]);
  }

  #[test]
  fn digest_is_parsed_as_lowercase_sha256() {
    let mut a = asset("engine-windows-amd64-release.zip", 1);
    let hex = "AB".repeat(32);
    a.digest = Some(format!("sha256:{}", hex));
    assert_eq!(a.sha256(), Some("ab".repeat(32)));
    a.digest = Some("md5:abc".to_string());
    assert_eq!(a.sha256(), None);
    a.digest = Some("sha256:xyz".to_string());
    assert_eq!(a.sha256(), None);
  }

  #[test]
  fn source_version_requires_engine_binaries() {
    let release = GithubRelease {
      draft: false,
      id: 1,
      tag_name: "1.6.02".to_string(),
      assets: vec![asset("symbols-windows-amd64-release.zip", 1)],
    };
    assert!(to_source_version(&release).is_none());
  }

  #[test]
  fn prune_keeps_current_and_most_recent() {
    let entries = vec![
      ("a".to_string(), 100),
      ("b".to_string(), 300),
      ("c".to_string(), 200),
      ("cur".to_string(), 50),
    ];
    let mut pruned = versions_to_prune(entries, 2, "cur");
    pruned.sort();
    assert_eq!(pruned, ["a", "c"]);
  }

  #[test]
  fn prune_without_current_dir_keeps_two_newest() {
    let entries = vec![("a".to_string(), 100), ("b".to_string(), 300), ("c".to_string(), 200)];
    assert_eq!(versions_to_prune(entries, 2, "cur"), ["a"]);
  }

  #[test]
  fn unsafe_versions_are_rejected() {
    assert!(is_safe_version("1.6.02"));
    assert!(is_safe_version("v2026.11.03-rc1"));
    assert!(!is_safe_version(""));
    assert!(!is_safe_version(".."));
    assert!(!is_safe_version("../x"));
    assert!(!is_safe_version("a\\b"));
  }
}
