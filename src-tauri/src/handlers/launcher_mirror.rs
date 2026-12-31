//! Dev tool: mirror the launcher release artifacts from GitHub into GitLab.
//!
//! GitLab CI minutes are limited, so a launcher release may exist on GitHub while the
//! GitLab launcher project has no build of that tag. This flow copies the SELECTED assets
//! of a GitHub release of `launcher-gw` into the GitLab launcher project: the Generic
//! Packages namespace `stalker-gw`, the release links (the launcher reads the asset names
//! there and in the index) — and re-publishes the release index, so players on the GitLab
//! provider get the new launcher.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::Emitter;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::consts::{
  DEFAULT_BRANCH, GITHUB_API_HOST, GITHUB_LAUNCHER_REPO_NAME, GITHUB_PID, MAIN_DEVELOPER_NAME, REPO_LAUNCGER_ID_2,
};
use crate::handlers::engine_publish::{github_get_json, is_safe_version};
use crate::providers::ApiProvider::ApiProvider;
use crate::providers::dto::{parse_launcher_asset, AssetSha256, CreateReleaseAsset};
use crate::service::main::Service;
use crate::utils::errors::log_full_error;

/// Generic Packages namespace of the launcher project (launcher-new/.gitlab-ci.yml).
pub(crate) const LAUNCHER_PACKAGE_NAMESPACE: &str = "stalker-gw";
/// Temp cache root of the downloaded artifacts.
const CACHE_ROOT_DIR: &str = "gw-launcher-cache";
/// Releases shown in the dialog (newest first).
const SOURCE_LIST_PER_PAGE: u32 = 30;
/// In-memory lifetime of the dialog listing (anonymous GitHub API: 60 req/h).
const SOURCE_LIST_TTL: Duration = Duration::from_secs(10 * 60);
/// Throttle of the progress events during a transfer.
const EMIT_INTERVAL: Duration = Duration::from_millis(200);

/// Log lines of the mirror flow (`LauncherMirrorLog`).
pub(crate) const EVT_LAUNCHER_MIRROR_LOG: &str = "launcher-mirror-log";
/// Per-file progress (`LauncherMirrorProgress`).
pub(crate) const EVT_LAUNCHER_MIRROR_PROGRESS: &str = "launcher-mirror-progress";
/// A second mirror run started while one is in progress.
pub(crate) const ERR_LAUNCHER_MIRROR_ALREADY_RUNNING: &str = "LAUNCHER_MIRROR_ALREADY_RUNNING";
/// The current provider is not GitLab: there is nowhere to mirror the artifacts to.
pub(crate) const ERR_LAUNCHER_MIRROR_NEEDS_GITLAB: &str = "LAUNCHER_MIRROR_NEEDS_GITLAB";

/// One mirror run at a time in this process.
static MIRROR_RUNNING: AtomicBool = AtomicBool::new(false);
/// Last dialog listing.
static SOURCE_LIST_CACHE: LazyLock<Mutex<Option<(Instant, Vec<LauncherSourceVersion>)>>> = LazyLock::new(|| Mutex::new(None));

// ---------------------------------------------------------------------------
// DTOs (frontend contract)
// ---------------------------------------------------------------------------

/// One asset of a launcher GitHub release.
#[derive(Debug, Clone, Serialize)]
pub struct LauncherSourceAsset {
  pub name: String,
  pub size: u64,
  /// sha256 from the GitHub asset digest, None for older uploads.
  pub sha256: Option<String>,
  /// `windows` / `linux` / `macos`.
  pub platform: String,
  /// `arm64` / `x86_64`, None for the universal macOS binary.
  pub arch: Option<String>,
  /// The GitLab release of the same tag already lists this asset with the same size.
  pub on_gitlab: bool,
}

/// One GitHub release of the launcher that carries recognized launcher binaries.
#[derive(Debug, Clone, Serialize)]
pub struct LauncherSourceVersion {
  pub version: String,
  pub assets: Vec<LauncherSourceAsset>,
  /// The tag exists as a release of the GitLab launcher project.
  pub gitlab_release: bool,
}

/// Result of a mirror run.
#[derive(Debug, Clone, Serialize)]
pub struct LauncherMirrorResult {
  pub uploaded: u32,
  pub skipped: u32,
  pub index_republished: bool,
  pub index_error: Option<String>,
}

/// Payload of `launcher-mirror-log`.
#[derive(Debug, Clone, Serialize)]
pub struct LauncherMirrorLog {
  pub tag: String,
  pub line: String,
}

/// Payload of `launcher-mirror-progress`.
#[derive(Debug, Clone, Serialize)]
pub struct LauncherMirrorProgress {
  pub tag: String,
  pub name: String,
  /// `download` | `upload`.
  pub phase: &'static str,
  pub done: u64,
  pub total: u64,
  pub file_index: u32,
  pub files_total: u32,
}

// ---------------------------------------------------------------------------
// GitHub listing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
  name: String,
  size: u64,
  browser_download_url: String,
  /// `sha256:<hex>` — GitHub computes it for the assets uploaded since mid-2025.
  #[serde(default)]
  digest: Option<String>,
}

impl GithubAsset {
  fn sha256(&self) -> Option<String> {
    let hex = self.digest.as_deref()?.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
  }
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
  #[serde(default)]
  draft: bool,
  tag_name: String,
  #[serde(default)]
  assets: Vec<GithubAsset>,
}

fn launcher_api_url(path: &str) -> String {
  format!("{}/repos/{}/{}{}", GITHUB_API_HOST, MAIN_DEVELOPER_NAME, GITHUB_LAUNCHER_REPO_NAME, path)
}

/// Recognized launcher binary of a release asset, None for anything else (checksums,
/// archives, older stray files) — the same classifier the self-update uses.
fn describe_asset(asset: &GithubAsset, published: &[AssetSha256]) -> Option<LauncherSourceAsset> {
  let (platform, arch) = parse_launcher_asset(&asset.name)?;
  Some(LauncherSourceAsset {
    name: asset.name.clone(),
    size: asset.size,
    sha256: asset.sha256(),
    platform: format!("{:?}", platform).to_lowercase(),
    arch: arch.map(|a| format!("{:?}", a).to_lowercase()),
    on_gitlab: is_published(asset, published),
  })
}

/// The GitLab release of the same tag already carries this file. GitLab keeps no
/// digest of older package files, so a missing digest on either side falls back to
/// the file name.
fn is_published(asset: &GithubAsset, published: &[AssetSha256]) -> bool {
  let Some(remote) = published.iter().find(|a| a.name == asset.name) else {
    return false;
  };
  match (asset.sha256(), remote.sha256.as_deref()) {
    (Some(local), Some(remote)) => local.eq_ignore_ascii_case(remote),
    _ => true,
  }
}

/// Package files of the GitLab launcher releases: tag -> files (name, size, sha256).
/// The release links carry no size, so the files of the packages are read instead.
/// A provider failure yields an empty list: the dialog still works, it just cannot
/// show what is already published.
async fn gitlab_release_assets(api: &(dyn ApiProvider + Send + Sync)) -> HashMap<String, Vec<AssetSha256>> {
  let project_id = REPO_LAUNCGER_ID_2.to_string();
  let releases = match api.get_repo_releases(&project_id).await {
    Ok(list) => list,
    Err(e) => {
      log::warn!("launcher mirror: cannot read GitLab launcher releases: {:#}", e);
      return HashMap::new();
    }
  };
  let mut out = HashMap::new();
  for release in releases {
    // A release without links has no published files: skip the extra requests.
    if release.assets.is_empty() {
      out.insert(release.tag_name, Vec::new());
      continue;
    }
    match api.get_release_assets_sha256(&project_id, &release.tag_name).await {
      Ok(files) => {
        out.insert(release.tag_name, files);
      }
      Err(e) => {
        log::warn!("launcher mirror: cannot read files of GitLab release '{}': {:#}", release.tag_name, e);
        out.insert(release.tag_name, Vec::new());
      }
    }
  }
  out
}

async fn fetch_source_versions(
  github: &(dyn ApiProvider + Send + Sync),
  api: &(dyn ApiProvider + Send + Sync),
) -> Result<Vec<LauncherSourceVersion>> {
  let releases: Vec<GithubRelease> = github_get_json(github, &launcher_api_url(&format!("/releases?per_page={}", SOURCE_LIST_PER_PAGE)))
    .await
    .context("list launcher releases")?;
  let gitlab = gitlab_release_assets(api).await;

  let mut out = Vec::new();
  for release in releases {
    if release.draft {
      continue;
    }
    let empty: Vec<AssetSha256> = Vec::new();
    let published = gitlab.get(&release.tag_name).unwrap_or(&empty);
    let assets: Vec<LauncherSourceAsset> = release.assets.iter().filter_map(|a| describe_asset(a, published)).collect();
    if assets.is_empty() {
      continue;
    }
    out.push(LauncherSourceVersion {
      version: release.tag_name.clone(),
      assets,
      gitlab_release: gitlab.contains_key(&release.tag_name),
    });
  }
  Ok(out)
}

/// GitHub releases of the launcher with the assets this flow can mirror.
#[tauri::command]
pub async fn list_launcher_source_versions(
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  force: Option<bool>,
) -> Result<Vec<LauncherSourceVersion>, String> {
  let api_client = {
    let service_guard = service.lock().await;
    service_guard.api_client.clone()
  };
  let github = api_client.get_provider(GITHUB_PID).map_err(|e| format!("{:#}", e))?;
  let api = api_client.current_provider().map_err(|e| format!("{:#}", e))?;

  if !force.unwrap_or(false) {
    let guarded = SOURCE_LIST_CACHE.lock().await;
    if let Some((at, list)) = guarded.as_ref() {
      if at.elapsed() < SOURCE_LIST_TTL {
        return Ok(list.clone());
      }
    }
  }

  let list = fetch_source_versions(github, api).await.map_err(|e| {
    log_full_error(&e);
    format!("{:#}", e)
  })?;
  *SOURCE_LIST_CACHE.lock().await = Some((Instant::now(), list.clone()));
  Ok(list)
}

// ---------------------------------------------------------------------------
// Mirror: GitHub -> GitLab launcher project
// ---------------------------------------------------------------------------

fn mirror_log(app: &tauri::AppHandle, tag: &str, line: impl Into<String>) {
  let line = line.into();
  log::info!("launcher mirror '{}': {}", tag, line);
  let _ = app.emit(EVT_LAUNCHER_MIRROR_LOG, LauncherMirrorLog { tag: tag.to_string(), line });
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(
  app: &tauri::AppHandle,
  tag: &str,
  name: &str,
  phase: &'static str,
  done: u64,
  total: u64,
  file_index: u32,
  files_total: u32,
) {
  let _ = app.emit(
    EVT_LAUNCHER_MIRROR_PROGRESS,
    LauncherMirrorProgress {
      tag: tag.to_string(),
      name: name.to_string(),
      phase,
      done,
      total,
      file_index,
      files_total,
    },
  );
}

fn cache_root() -> PathBuf {
  std::env::temp_dir().join(CACHE_ROOT_DIR)
}

async fn sha256_of(path: &PathBuf) -> Result<String> {
  let p = path.clone();
  tokio::task::spawn_blocking(move || crate::utils::hash::sha256_file(&p, None, None))
    .await
    .context("sha256 task join")?
}

/// Downloads one release asset into `dest` (through a `.part` file) and checks its size
/// and digest against the GitHub release metadata.
async fn download_asset(
  app: &tauri::AppHandle,
  github: &(dyn ApiProvider + Send + Sync),
  tag: &str,
  asset: &GithubAsset,
  dest: &PathBuf,
  file_index: u32,
  files_total: u32,
) -> Result<()> {
  crate::utils::paths::assert_download_url_allowed(&asset.browser_download_url)?;
  let response = crate::providers::dev_http(github, &asset.browser_download_url)
    .get(&asset.browser_download_url)
    .timeout(Duration::from_secs(crate::consts::DOWNLOAD_TOTAL_TIMEOUT_SECS))
    .send()
    .await
    .context("send download request")?;
  crate::utils::paths::assert_download_url_allowed(response.url().as_str())?;
  if !response.status().is_success() {
    bail!("download '{}': HTTP {}", asset.name, response.status());
  }

  let part_path = dest.with_extension("part");
  let mut file = tokio::fs::File::create(&part_path).await?;
  let mut downloaded: u64 = 0;
  let mut last_emit = Instant::now();
  let mut stream = response.bytes_stream();
  while let Some(chunk) = stream.next().await {
    let chunk = chunk.context("read download chunk")?;
    file.write_all(&chunk).await?;
    downloaded += chunk.len() as u64;
    if last_emit.elapsed() >= EMIT_INTERVAL {
      emit_progress(app, tag, &asset.name, "download", downloaded, asset.size, file_index, files_total);
      last_emit = Instant::now();
    }
  }
  file.flush().await?;
  drop(file);

  if asset.size > 0 && downloaded != asset.size {
    let _ = tokio::fs::remove_file(&part_path).await;
    bail!("short read for '{}': got {} of {} bytes", asset.name, downloaded, asset.size);
  }
  if let Some(digest) = asset.sha256() {
    let local = sha256_of(&part_path).await?;
    if !local.eq_ignore_ascii_case(&digest) {
      let _ = tokio::fs::remove_file(&part_path).await;
      bail!("sha256 mismatch for '{}': got {}, expected {}", asset.name, local, digest);
    }
  }
  tokio::fs::rename(&part_path, dest).await?;
  emit_progress(app, tag, &asset.name, "download", asset.size, asset.size, file_index, files_total);
  Ok(())
}

/// Streams a cached file to `asset_url`, emitting byte-level progress.
async fn upload_file(
  app: &tauri::AppHandle,
  api: &(dyn ApiProvider + Send + Sync),
  tag: &str,
  name: &str,
  path: &PathBuf,
  asset_url: &str,
  file_index: u32,
  files_total: u32,
) -> Result<u64> {
  let size = tokio::fs::metadata(path).await.with_context(|| format!("cached file '{}' is missing", name))?.len();
  let file = tokio::fs::File::open(path).await.with_context(|| format!("open '{}'", name))?;
  let reader = tokio_util::io::ReaderStream::new(file);

  let app_handle = app.clone();
  let tag_for_stream = tag.to_string();
  let name_for_stream = name.to_string();
  let stream = async_stream::stream! {
    let mut done: u64 = 0;
    let mut last_emit = Instant::now();
    for await chunk in reader {
      if let Ok(ref data) = chunk {
        done += data.len() as u64;
        if last_emit.elapsed() >= EMIT_INTERVAL {
          emit_progress(&app_handle, &tag_for_stream, &name_for_stream, "upload", done, size, file_index, files_total);
          last_emit = Instant::now();
        }
      }
      yield chunk;
    }
    emit_progress(&app_handle, &tag_for_stream, &name_for_stream, "upload", size, size, file_index, files_total);
  };
  let boxed: Box<dyn futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send + Unpin> = Box::new(Box::pin(stream));
  api
    .upload_release_file(asset_url, size, boxed)
    .await
    .with_context(|| format!("upload '{}' failed", name))?;
  Ok(size)
}

/// Copies the selected assets of the GitHub launcher release `tag` into the GitLab
/// launcher project and re-publishes the release index.
#[tauri::command]
pub async fn mirror_launcher_assets(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  tag: String,
  names: Vec<String>,
) -> Result<LauncherMirrorResult, String> {
  if !is_safe_version(&tag) {
    return Err(format!("Invalid release tag '{}'", tag));
  }
  if names.is_empty() {
    return Err("No assets selected".to_string());
  }
  if MIRROR_RUNNING.swap(true, Ordering::SeqCst) {
    return Err(ERR_LAUNCHER_MIRROR_ALREADY_RUNNING.to_string());
  }
  scopeguard::defer! { MIRROR_RUNNING.store(false, Ordering::SeqCst); };

  let service_guard = service.inner().clone();
  let result = mirror_inner(&app, &service_guard, &tag, &names).await;
  result.map_err(|e| {
    log_full_error(&e);
    let text = format!("{:#}", e);
    mirror_log(&app, &tag, format!("Failed: {}", text));
    text
  })
}

async fn mirror_inner(
  app: &tauri::AppHandle,
  service: &Arc<Mutex<Service>>,
  tag: &str,
  names: &[String],
) -> Result<LauncherMirrorResult> {
  let api_client = {
    let guard = service.lock().await;
    guard.api_client.clone()
  };
  let api = api_client.current_provider()?;
  if !api.is_suppot_subgroups() {
    bail!(ERR_LAUNCHER_MIRROR_NEEDS_GITLAB);
  }
  let github = api_client.get_provider(GITHUB_PID)?;

  // ---- Source: the selected assets of the GitHub release ----
  let release: GithubRelease = github_get_json(github, &launcher_api_url(&format!("/releases/tags/{}", urlencoding::encode(tag))))
    .await
    .with_context(|| format!("GitHub release '{}' not found", tag))?;
  let mut files: Vec<GithubAsset> = Vec::new();
  for name in names {
    let asset = release
      .assets
      .iter()
      .find(|a| a.name == *name)
      .with_context(|| format!("asset '{}' is not in the GitHub release '{}'", name, tag))?;
    if parse_launcher_asset(&asset.name).is_none() {
      bail!("'{}' is not a launcher binary", name);
    }
    files.push(asset.clone());
  }
  mirror_log(app, tag, format!("Mirroring {} asset(s) of '{}' into GitLab ...", files.len(), tag));

  // ---- Target: the GitLab launcher project release ----
  let project_id = REPO_LAUNCGER_ID_2.to_string();
  let repo_releases = api.get_repo_releases(&project_id).await.context("get GitLab launcher releases")?;
  let remote_shas: HashMap<String, Option<String>> = match repo_releases.iter().find(|r| r.tag_name == tag) {
    Some(_) => match api.get_release_assets_sha256(&project_id, tag).await {
      Ok(list) => list.into_iter().map(|a| (a.name, a.sha256)).collect(),
      Err(e) => {
        mirror_log(app, tag, format!("Cannot read GitLab release files ({:#}), every asset is uploaded", e));
        HashMap::new()
      }
    },
    None => {
      if let Err(e) = api.create_tag(&project_id, tag, DEFAULT_BRANCH).await {
        mirror_log(app, tag, format!("create_tag '{}' failed (may already exist): {:#}", tag, e));
      }
      mirror_log(app, tag, format!("Creating the GitLab release '{}' ...", tag));
      api
        .create_release(&project_id, tag, Vec::new())
        .await
        .with_context(|| format!("create_release '{}'", tag))?;
      HashMap::new()
    }
  };

  let asset_template = api.get_asset_url();
  let cache_dir = cache_root().join(tag);
  std::fs::create_dir_all(&cache_dir).with_context(|| format!("create cache dir {:?}", cache_dir))?;

  let total = files.len() as u32;
  let mut uploaded = 0u32;
  let mut skipped = 0u32;
  let mut links: Vec<CreateReleaseAsset> = Vec::new();

  for (i, asset) in files.iter().enumerate() {
    let asset_url =
      crate::handlers::upload_v2::build_asset_url(&asset_template, &project_id, LAUNCHER_PACKAGE_NAMESPACE, tag, &asset.name);
    links.push(CreateReleaseAsset { file_name: asset.name.clone(), file_download_url: asset_url.clone() });

    if let (Some(remote), Some(digest)) = (remote_shas.get(&asset.name).and_then(|s| s.as_deref()), asset.sha256()) {
      if remote.eq_ignore_ascii_case(&digest) {
        mirror_log(app, tag, format!("File {} already published (sha256 matches)", asset.name));
        emit_progress(app, tag, &asset.name, "upload", asset.size, asset.size, i as u32 + 1, total);
        skipped += 1;
        continue;
      }
    }

    let dest = cache_dir.join(&asset.name);
    let cached = match (tokio::fs::metadata(&dest).await, asset.sha256()) {
      (Ok(meta), _) if meta.len() != asset.size => false,
      (Ok(_), Some(digest)) => sha256_of(&dest).await.map(|s| s.eq_ignore_ascii_case(&digest)).unwrap_or(false),
      (Ok(_), None) => true,
      _ => false,
    };
    if cached {
      mirror_log(app, tag, format!("Cache hit: {}", asset.name));
    } else {
      let _ = tokio::fs::remove_file(&dest).await;
      mirror_log(app, tag, format!("Downloading {} ({} bytes) ...", asset.name, asset.size));
      download_asset(app, github, tag, asset, &dest, i as u32, total).await?;
    }

    let local_sha = match asset.sha256() {
      Some(digest) => digest,
      None => sha256_of(&dest).await?,
    };
    mirror_log(app, tag, format!("Uploading {} to GitLab ({}) ...", asset.name, asset_url));
    upload_file(app, api, tag, &asset.name, &dest, &asset_url, i as u32, total).await?;
    match api.get_uploaded_asset_sha256(&project_id, tag, &asset.name).await {
      Ok(Some(remote)) if remote.eq_ignore_ascii_case(&local_sha) => {
        mirror_log(app, tag, format!("File {}: sha256 verified on server", asset.name));
      }
      Ok(Some(remote)) => {
        bail!("File {}: server sha256 {} != local {}", asset.name, remote, local_sha);
      }
      Ok(None) => mirror_log(app, tag, format!("File {}: server returned no sha256, verification skipped", asset.name)),
      Err(e) => mirror_log(app, tag, format!("File {}: cannot read server sha256 ({:#}), verification skipped", asset.name, e)),
    }
    emit_progress(app, tag, &asset.name, "upload", asset.size, asset.size, i as u32 + 1, total);
    mirror_log(app, tag, format!("File {} uploaded", asset.name));
    uploaded += 1;
  }

  // GitLab lists the release files through links named after the asset: the launcher
  // picks the binary by that name.
  api
    .ensure_release_asset_links(&project_id, tag, &links)
    .await
    .with_context(|| format!("add release links of '{}'", tag))?;

  // Best-effort: re-publish the release index so players on the GitLab provider get the
  // mirrored binaries. A failure does not undo the upload, but the developer must see it.
  mirror_log(app, tag, "Re-publishing the release index ...".to_string());
  let (index_republished, index_error) = match crate::service::index_publisher::publish_index(github, api, false).await {
    Ok(()) => {
      mirror_log(app, tag, "Release index re-published".to_string());
      (true, None)
    }
    Err(e) => {
      log_full_error(&e);
      let text = format!("{:#}", e);
      mirror_log(app, tag, format!("WARNING: failed to publish the release index: {}", text));
      (false, Some(text))
    }
  };
  {
    let mut svc = service.lock().await;
    svc.invalidate_releases();
  }

  mirror_log(app, tag, format!("Done: {} uploaded, {} already published", uploaded, skipped));
  Ok(LauncherMirrorResult { uploaded, skipped, index_republished, index_error })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn asset(name: &str, size: u64) -> GithubAsset {
    GithubAsset { name: name.to_string(), size, browser_download_url: format!("https://x/{}", name), digest: None }
  }

  #[test]
  fn only_launcher_binaries_are_offered() {
    let with = |name: &str| describe_asset(&asset(name, 1), &[]).map(|a| (a.platform, a.arch));
    assert_eq!(with("Launcher.exe"), Some(("windows".to_string(), Some("x86_64".to_string()))));
    assert_eq!(with("Launcher-arm64.exe"), Some(("windows".to_string(), Some("arm64".to_string()))));
    assert_eq!(with("Launcher"), Some(("linux".to_string(), Some("x86_64".to_string()))));
    assert_eq!(with("Launcher-arm64"), Some(("linux".to_string(), Some("arm64".to_string()))));
    assert_eq!(with("Launcher-macos"), Some(("macos".to_string(), None)));
    assert_eq!(with("Launcher-macos-arm64"), Some(("macos".to_string(), Some("arm64".to_string()))));
    // Stray files of a release are not launcher binaries.
    assert_eq!(with("SHA256SUMS.txt"), None);
    assert_eq!(with("Launcher.zip"), None);
  }

  #[test]
  fn an_asset_that_gitlab_already_has_is_marked_as_published() {
    let published = |sha256: Option<String>| AssetSha256 {
      name: "Launcher-macos".to_string(),
      size: Some(98_000_000),
      sha256,
    };
    // GitLab keeps no digest of older files: the file name is enough.
    assert!(describe_asset(&asset("Launcher-macos", 98_000_000), &[published(None)]).unwrap().on_gitlab);
    assert!(!describe_asset(&asset("Launcher", 98_000_000), &[published(None)]).unwrap().on_gitlab);
    // Both sides know the digest: only a matching digest counts as published.
    let mut a = asset("Launcher-macos", 98_000_000);
    a.digest = Some(format!("sha256:{}", "a".repeat(64)));
    assert!(!describe_asset(&a, &[published(Some("b".repeat(64)))]).unwrap().on_gitlab);
    assert!(describe_asset(&a, &[published(Some("A".repeat(64)))]).unwrap().on_gitlab);
  }

  #[test]
  fn digest_is_parsed_as_lowercase_sha256() {
    let mut a = asset("Launcher", 1);
    assert_eq!(a.sha256(), None);
    a.digest = Some("sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789".to_string());
    assert_eq!(a.sha256().unwrap(), "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789");
    a.digest = Some("md5:abcdef".to_string());
    assert_eq!(a.sha256(), None);
  }
}
