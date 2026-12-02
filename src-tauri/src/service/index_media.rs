//! Version media and project news (plans/launcher_redesigne/stage9.md §1): `media.json`, `news.json` and their images,
//! stored next to `index.json` in the release index repo of every provider.
//!
//! - The JSON files go through the ETag disk cache (`http_cache`) like the index itself; a missing file is no error
//!   (an empty result), so launchers work before anything is published.
//! - Images are addressed by a hash of their content (`media/<slug>/<sha8>.webp`), so an address never changes its
//!   bytes: they are kept forever in their own LRU cache (`<launcher data>\index-media\<provider>\…`), apart from
//!   `http_cache` whose small limit is shared with the index.
//! - Texts are maps `lang -> text`: the view gets one language (the asked one, else `ru`, else any).

use std::{
  collections::{BTreeMap, HashMap},
  path::{Path, PathBuf},
  time::Duration,
};

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::consts::{GITHUB_INDEX_RAW_URL, GITHUB_PID, GITLAB_API_HOST, GITLAB_INDEX_PROJECT_ID, GITLAB_PID, INDEX_CACHE_TTL_SECS};
use crate::utils::http_cache;

/// Newest `schema` of `media.json` / `news.json` this launcher writes. Newer files are still read (unknown fields
/// are dropped), so a field added later never hides the data from an older launcher.
pub const MEDIA_SCHEMA_VERSION: u32 = 1;

pub const MEDIA_FILE: &str = "media.json";
pub const NEWS_FILE: &str = "news.json";

/// Largest image the launcher takes (the editor compresses to ~400 KB; slack for a hand-made upload).
pub const MAX_IMAGE_BYTES: u64 = 3 * 1024 * 1024;
/// LRU limit of the image cache.
pub const IMAGE_CACHE_LIMIT_BYTES: u64 = 192 * 1024 * 1024;
/// Largest `media.json` / `news.json`.
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;

/// The language the texts fall back to.
const FALLBACK_LANG: &str = "ru";

pub type Localized = BTreeMap<String, String>;

// ---------------------------------------------------------------------------------------------------------------------
// Files as stored in the repo (all languages)

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct VersionMediaEntry {
  /// Portrait 3:4 (tiles, version picker).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cover: Option<String>,
  /// Wide art (hero of the version page, home).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub banner: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub screenshots: Vec<String>,
  /// Markdown per language.
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub description: Localized,
  /// One line under the title.
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub tagline: Localized,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MediaFile {
  #[serde(default = "schema_v1")]
  pub schema: u32,
  #[serde(default)]
  pub updated_at: String,
  /// Release name (`Version.name`) -> its media.
  #[serde(default)]
  pub versions: BTreeMap<String, VersionMediaEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NewsEntry {
  pub id: String,
  /// `YYYY-MM-DD` (or a full RFC 3339 time).
  #[serde(default)]
  pub date: String,
  #[serde(default)]
  pub pinned: bool,
  #[serde(default)]
  pub title: Localized,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub summary: Localized,
  /// Markdown per language.
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub body: Localized,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub image: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub link: Option<String>,
  /// Empty — for everyone; else only while one of these versions is selected.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub versions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NewsFile {
  #[serde(default = "schema_v1")]
  pub schema: u32,
  #[serde(default)]
  pub updated_at: String,
  #[serde(default)]
  pub items: Vec<NewsEntry>,
}

fn schema_v1() -> u32 {
  MEDIA_SCHEMA_VERSION
}

impl Default for MediaFile {
  fn default() -> Self {
    Self { schema: MEDIA_SCHEMA_VERSION, updated_at: String::new(), versions: BTreeMap::new() }
  }
}

impl Default for NewsFile {
  fn default() -> Self {
    Self { schema: MEDIA_SCHEMA_VERSION, updated_at: String::new(), items: Vec::new() }
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// What the view gets (one language)

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VersionMedia {
  pub cover: Option<String>,
  pub banner: Option<String>,
  pub screenshots: Vec<String>,
  pub description: Option<String>,
  pub tagline: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NewsItem {
  pub id: String,
  pub date: String,
  pub pinned: bool,
  pub title: String,
  pub summary: Option<String>,
  pub body: Option<String>,
  pub image: Option<String>,
  pub link: Option<String>,
  pub versions: Vec<String>,
}

/// The text in `lang`, else in [`FALLBACK_LANG`], else in any language; blank texts count as missing.
pub fn pick_lang(map: &Localized, lang: &str) -> Option<String> {
  let usable = |s: &&String| !s.trim().is_empty();
  map
    .get(lang)
    .filter(usable)
    .or_else(|| map.get(FALLBACK_LANG).filter(usable))
    .or_else(|| map.values().find(usable))
    .cloned()
}

pub fn localize_media(file: &MediaFile, lang: &str) -> HashMap<String, VersionMedia> {
  file
    .versions
    .iter()
    .map(|(name, m)| {
      (
        name.clone(),
        VersionMedia {
          cover: m.cover.clone().filter(|p| is_image_path(p)),
          banner: m.banner.clone().filter(|p| is_image_path(p)),
          screenshots: m.screenshots.iter().filter(|p| is_image_path(p)).cloned().collect(),
          description: pick_lang(&m.description, lang),
          tagline: pick_lang(&m.tagline, lang),
        },
      )
    })
    .collect()
}

/// News in one language: pinned first, then the newest; items without an id or a title are dropped.
pub fn localize_news(file: &NewsFile, lang: &str) -> Vec<NewsItem> {
  let mut out: Vec<NewsItem> = file
    .items
    .iter()
    .filter(|n| !n.id.trim().is_empty())
    .filter_map(|n| {
      Some(NewsItem {
        id: n.id.clone(),
        date: n.date.clone(),
        pinned: n.pinned,
        title: pick_lang(&n.title, lang)?,
        summary: pick_lang(&n.summary, lang),
        body: pick_lang(&n.body, lang),
        image: n.image.clone().filter(|p| is_image_path(p)),
        link: n.link.clone().filter(|l| l.starts_with("https://")),
        versions: n.versions.clone(),
      })
    })
    .collect();
  out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.date.cmp(&a.date)));
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// Addresses

const IMAGE_EXTENSIONS: [&str; 4] = ["webp", "png", "jpg", "jpeg"];

/// A path of an image of the index repo the launcher may load: `media/…` or `news/…`, relative, `/`-separated,
/// `[A-Za-z0-9._-]` segments, an image extension, at most 200 characters.
pub fn is_image_path(path: &str) -> bool {
  if path.is_empty() || path.len() > 200 {
    return false;
  }
  let mut segs = path.split('/');
  if !matches!(segs.next(), Some("media") | Some("news")) {
    return false;
  }
  let rest: Vec<&str> = segs.collect();
  if rest.is_empty() {
    return false;
  }
  let seg_ok = |s: &&str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
  if !rest.iter().all(seg_ok) {
    return false;
  }
  let file = rest[rest.len() - 1];
  file
    .rsplit_once('.')
    .is_some_and(|(stem, ext)| !stem.is_empty() && IMAGE_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Raw URL of a file of the index repo of a provider (`path` — `/`-separated).
pub fn index_repo_file_url(provider_id: &str, path: &str) -> Result<String> {
  match provider_id {
    GITHUB_PID => {
      let base = GITHUB_INDEX_RAW_URL.strip_suffix("index.json").context("GITHUB_INDEX_RAW_URL does not end with index.json")?;
      Ok(format!("{}{}", base, path))
    }
    GITLAB_PID => {
      if GITLAB_INDEX_PROJECT_ID == 0 {
        bail!("GitLab release index is not configured (GITLAB_INDEX_PROJECT_ID = 0)");
      }
      Ok(format!(
        "{}/projects/{}/repository/files/{}/raw?ref=master",
        GITLAB_API_HOST,
        GITLAB_INDEX_PROJECT_ID,
        path.replace('/', "%2F")
      ))
    }
    _ => bail!("Unknown provider '{}': no release index", provider_id),
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Loading

async fn load_json<T: serde::de::DeserializeOwned + Default>(provider_id: &str, file: &str, force: bool) -> T {
  let url = match index_repo_file_url(provider_id, file) {
    Ok(u) => u,
    Err(e) => {
      log::warn!("index_media: {}: {:#}", file, e);
      return T::default();
    }
  };
  let ttl = if force { None } else { Some(Duration::from_secs(INDEX_CACHE_TTL_SECS)) };
  let body = match http_cache::fetch_capped(&http_cache::SHARED_CLIENT, &url, ttl, MAX_JSON_BYTES).await {
    Ok(b) => b,
    Err(e) => {
      // A missing file (nothing published yet) lands here too.
      log::info!("index_media: {} is not available for '{}': {:#}", file, provider_id, e);
      return T::default();
    }
  };
  match serde_json::from_slice::<T>(&body.bytes) {
    Ok(v) => v,
    Err(e) => {
      log::warn!("index_media: {} of '{}' is not valid: {}", file, provider_id, e);
      T::default()
    }
  }
}

pub async fn load_media(provider_id: &str, force: bool) -> MediaFile {
  load_json(provider_id, MEDIA_FILE, force).await
}

pub async fn load_news(provider_id: &str, force: bool) -> NewsFile {
  load_json(provider_id, NEWS_FILE, force).await
}

/// A file from the disk cache only, no network (the first paint on start, before the providers answer): the copy of
/// the first of `provider_ids` that has one; nothing cached — empty.
fn load_json_cached<T: serde::de::DeserializeOwned + Default>(provider_ids: &[String], file: &str) -> T {
  for pid in provider_ids {
    let Ok(url) = index_repo_file_url(pid, file) else { continue };
    let Some(bytes) = http_cache::read_body(&url) else { continue };
    match serde_json::from_slice::<T>(&bytes) {
      Ok(v) => return v,
      Err(e) => log::warn!("index_media: cached {} of '{}' is not valid: {}", file, pid, e),
    }
  }
  T::default()
}

pub fn load_media_cached(provider_ids: &[String]) -> MediaFile {
  load_json_cached(provider_ids, MEDIA_FILE)
}

pub fn load_news_cached(provider_ids: &[String]) -> NewsFile {
  load_json_cached(provider_ids, NEWS_FILE)
}

/// Type of an image by its first bytes (the same check as the catalog images).
pub(crate) fn image_mime(bytes: &[u8]) -> Option<&'static str> {
  crate::service::addon_media::image_mime(bytes).filter(|m| *m != "image/gif")
}

pub(crate) fn data_url(mime: &str, bytes: &[u8]) -> String {
  format!("data:{};base64,{}", mime, base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn cache_path(cache_dir: &Path, provider_id: &str, path: &str) -> PathBuf {
  cache_dir.join(provider_id).join(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

/// A cached image file as a `data:` URL; a broken one is removed.
fn read_cached_image(cached: &Path) -> Option<String> {
  let bytes = std::fs::read(cached).ok()?;
  match image_mime(&bytes).filter(|_| bytes.len() as u64 <= MAX_IMAGE_BYTES) {
    Some(mime) => {
      // The LRU goes by the time of the last use.
      if let Ok(f) = std::fs::File::options().write(true).open(cached) {
        let _ = f.set_modified(std::time::SystemTime::now());
      }
      Some(data_url(mime, &bytes))
    }
    None => {
      let _ = std::fs::remove_file(cached);
      None
    }
  }
}

/// An image of the index repo from the cache of any provider, no network and no provider needed (so it shows right
/// on start). The address is a hash of the bytes and the providers mirror each other: every copy is the same file.
pub fn cached_image(cache_dir: &Path, path: &str) -> Option<String> {
  if !is_image_path(path) {
    return None;
  }
  let entries = std::fs::read_dir(cache_dir).ok()?;
  entries
    .flatten()
    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
    .find_map(|e| e.file_name().to_str().and_then(|pid| read_cached_image(&cache_path(cache_dir, pid, path))))
}

/// An image of the index repo as a `data:` URL: from the cache, else downloaded once and kept.
pub async fn load_image(cache_dir: &Path, provider_id: &str, path: &str) -> Result<String> {
  if !is_image_path(path) {
    bail!("'{}' is not an image of the release index repo", path);
  }
  let cached = cache_path(cache_dir, provider_id, path);
  if let Some(url) = read_cached_image(&cached) {
    return Ok(url);
  }

  let url = index_repo_file_url(provider_id, path)?;
  let resp = http_cache::SHARED_CLIENT.get(&url).send().await.with_context(|| format!("GET {}", url))?;
  http_cache::check_no_downgrade(&url, &resp)?;
  if !resp.status().is_success() {
    bail!("GET {}: {}", url, resp.status());
  }
  let bytes = http_cache::read_body_capped(resp, &url, Some(MAX_IMAGE_BYTES)).await?;
  let mime = image_mime(&bytes).with_context(|| format!("{}: not a WebP, PNG or JPEG image", url))?;
  if let Some(parent) = cached.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  if std::fs::write(&cached, &bytes).is_ok() {
    prune_images(cache_dir, IMAGE_CACHE_LIMIT_BYTES);
  }
  Ok(data_url(mime, &bytes))
}

/// LRU of the image cache: the least recently used files go until the total fits `limit`.
pub fn prune_images(cache_dir: &Path, limit: u64) {
  let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = walkdir::WalkDir::new(cache_dir)
    .into_iter()
    .flatten()
    .filter(|f| f.file_type().is_file())
    .filter_map(|f| f.metadata().ok().map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), f.path().to_path_buf())))
    .collect();
  let mut total: u64 = files.iter().map(|f| f.1).sum();
  if total <= limit {
    return;
  }
  files.sort();
  for (_, size, path) in files {
    if total <= limit {
      break;
    }
    if std::fs::remove_file(&path).is_ok() {
      total = total.saturating_sub(size);
    }
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Publishing (dev section, stage9.md §1.4)

/// A new image of the editors: its repo path and bytes.
#[derive(Debug, Clone, Deserialize)]
pub struct NewImage {
  pub path: String,
  /// Base64 of the file (the WebView sends it as a string).
  pub data: String,
}

/// What one provider answered to a publish.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PublishResult {
  pub provider: String,
  pub ok: bool,
  /// Error text (or a code: `MEDIA_CONFLICT`, `MEDIA_INVALID`).
  pub error: Option<String>,
  /// Images uploaded by this call (already present ones are skipped).
  pub uploaded: u32,
  /// `updated_at` written into the published files (the base of the next publish), empty when nothing was written.
  pub updated_at: String,
  /// The JSON files written by this call (`media.json`, `news.json`) — also when a later step failed, so a retry
  /// knows which base moved.
  pub written: Vec<String>,
}

pub const ERR_MEDIA_CONFLICT: &str = "MEDIA_CONFLICT";
pub const ERR_MEDIA_INVALID: &str = "MEDIA_INVALID";
/// A mirror provider not written because the current one refused the publish.
pub const ERR_MEDIA_SKIPPED: &str = "MEDIA_SKIPPED";

/// The repo id of the release index for the Files / Contents API of a provider.
pub fn index_repo_id(provider_id: &str) -> Result<String> {
  match provider_id {
    GITHUB_PID => Ok(crate::consts::INDEX_REPO_NAME.to_string()),
    GITLAB_PID if GITLAB_INDEX_PROJECT_ID != 0 => Ok(GITLAB_INDEX_PROJECT_ID.to_string()),
    _ => bail!("Unknown provider '{}' or its index repo is not configured", provider_id),
  }
}

/// Every image path the files name, and their validity: the editors must not publish a path the launchers refuse.
pub fn validate(media: Option<&MediaFile>, news: Option<&NewsFile>, images: &[NewImage]) -> Result<()> {
  let mut paths: Vec<&str> = Vec::new();
  if let Some(m) = media {
    for (name, v) in &m.versions {
      if name.trim().is_empty() {
        bail!("{}: a version without a name", ERR_MEDIA_INVALID);
      }
      paths.extend(v.cover.iter().map(String::as_str));
      paths.extend(v.banner.iter().map(String::as_str));
      paths.extend(v.screenshots.iter().map(String::as_str));
    }
  }
  if let Some(n) = news {
    let mut ids = std::collections::HashSet::new();
    for item in &n.items {
      if item.id.trim().is_empty() || !ids.insert(item.id.as_str()) {
        bail!("{}: a news id is empty or repeated: '{}'", ERR_MEDIA_INVALID, item.id);
      }
      if item.title.get(FALLBACK_LANG).is_none_or(|t| t.trim().is_empty()) {
        bail!("{}: news '{}' has no {} title", ERR_MEDIA_INVALID, item.id, FALLBACK_LANG);
      }
      if item.link.as_deref().is_some_and(|l| !l.starts_with("https://")) {
        bail!("{}: news '{}' link is not https", ERR_MEDIA_INVALID, item.id);
      }
      paths.extend(item.image.iter().map(String::as_str));
    }
  }
  paths.extend(images.iter().map(|i| i.path.as_str()));
  if let Some(bad) = paths.iter().find(|p| !is_image_path(p)) {
    bail!("{}: '{}' is not a valid image path", ERR_MEDIA_INVALID, bad);
  }
  Ok(())
}

/// A file of the index repo read through the provider API (not the raw CDN, which may serve a copy minutes old):
/// the editors and the conflict check need what is in the repo now. A missing file is the default (nothing yet).
pub async fn load_live<T: serde::de::DeserializeOwned + Default>(
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync),
  file: &str,
) -> Result<T> {
  let repo = index_repo_id(api.id())?;
  match api.read_repo_file(&repo, file, crate::consts::DEFAULT_BRANCH).await? {
    Some(bytes) if bytes.len() as u64 > MAX_JSON_BYTES => bail!("{} of '{}' is larger than {} bytes", file, api.id(), MAX_JSON_BYTES),
    Some(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("{} of '{}' is not valid", file, api.id())),
    None => Ok(T::default()),
  }
}

/// Publish to one provider: new images (skipping those already in the repo), then the changed JSON files.
/// `base` — `updated_at` of `media.json` / `news.json` as the editor loaded them from this provider: a file changed
/// in the repo since then is refused with [`ERR_MEDIA_CONFLICT`]. `None` for a mirror provider (no check).
pub async fn publish_to(
  api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync),
  media: Option<&MediaFile>,
  news: Option<&NewsFile>,
  images: &[(String, Vec<u8>)],
  base: Option<(&str, &str)>,
  written: &mut Vec<String>,
) -> Result<u32> {
  let provider = api.id();
  let repo = index_repo_id(provider)?;
  let branch = crate::consts::DEFAULT_BRANCH;

  // Conflict check against the live files (always revalidated).
  if let (Some(_), Some((base_media_updated_at, _))) = (media, base) {
    let live: MediaFile = load_live(api, MEDIA_FILE).await?;
    if live.updated_at != base_media_updated_at {
      bail!("{}: {} was changed in the repo ({} != {})", ERR_MEDIA_CONFLICT, MEDIA_FILE, live.updated_at, base_media_updated_at);
    }
  }
  if let (Some(_), Some((_, base_news_updated_at))) = (news, base) {
    let live: NewsFile = load_live(api, NEWS_FILE).await?;
    if live.updated_at != base_news_updated_at {
      bail!("{}: {} was changed in the repo ({} != {})", ERR_MEDIA_CONFLICT, NEWS_FILE, live.updated_at, base_news_updated_at);
    }
  }

  let mut uploaded = 0;
  for (path, bytes) in images {
    if api.repo_file_exists(&repo, path, branch).await? {
      continue;
    }
    api.add_binary_file_to_repo(&repo, path, bytes, &format!("Add {}", path), branch).await?;
    uploaded += 1;
  }

  for (file, json) in [
    (MEDIA_FILE, media.map(serde_json::to_string_pretty).transpose()?),
    (NEWS_FILE, news.map(serde_json::to_string_pretty).transpose()?),
  ] {
    let Some(json) = json else { continue };
    api.add_file_to_repo(&repo, file, &json, &format!("Update {}", file), branch).await?;
    written.push(file.to_string());
    // The launcher that published sees its own change at once (like the index publisher).
    if let Ok(url) = index_repo_file_url(provider, file) {
      let _ = http_cache::store(&url, json.as_bytes()).await;
    }
  }
  Ok(uploaded)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cached_image_is_found_under_any_provider() {
    let dir = std::env::temp_dir().join(format!("gw_index_media_cache_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = "media/gw/0a1b2c3d.png";
    assert_eq!(cached_image(&dir, path), None, "no cache dir at all");
    let file = cache_path(&dir, "gitlab", path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"\x89PNG\r\n\x1a\nrest").unwrap();
    assert!(cached_image(&dir, path).unwrap().starts_with("data:image/png;base64,"));
    assert_eq!(cached_image(&dir, "../escape.png"), None, "not an index image path");
    // A broken copy is dropped, not served.
    std::fs::write(&file, b"not an image").unwrap();
    assert_eq!(cached_image(&dir, path), None);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&dir);
  }

  fn loc(pairs: &[(&str, &str)]) -> Localized {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
  }

  #[test]
  fn language_falls_back_to_ru_then_any() {
    let m = loc(&[("ru", "Привет"), ("en", "Hello")]);
    assert_eq!(pick_lang(&m, "en").as_deref(), Some("Hello"));
    assert_eq!(pick_lang(&m, "de").as_deref(), Some("Привет"));
    let only_en = loc(&[("en", "Hello"), ("ru", "  ")]);
    assert_eq!(pick_lang(&only_en, "ru").as_deref(), Some("Hello"));
    assert_eq!(pick_lang(&Localized::new(), "ru"), None);
  }

  #[test]
  fn image_paths_are_checked() {
    for ok in ["media/global-war-dev/3f2a9c1d.webp", "news/2026-11-20-testers/1b2c.png", "media/a/b/c.JPG"] {
      assert!(is_image_path(ok), "{}", ok);
    }
    for bad in [
      "", "index.json", "media.json", "media/", "media/a.svg", "media/../index.json", "media/./a.png", "media/.a.png",
      "media//a.png", "/media/a.png", "media\\a.png", "https://x/media/a.png", "media/a b.png", "other/a.png", "media/a.png?x",
      "media/.png",
    ] {
      assert!(!is_image_path(bad), "{}", bad);
    }
    assert!(!is_image_path(&format!("media/{}.png", "a".repeat(200))));
  }

  #[test]
  fn files_parse_with_defaults_and_unknown_fields() {
    let media: MediaFile = serde_json::from_str(r#"{"versions":{"GW":{"cover":"media/gw/a.webp","future":1}},"extra":true}"#).unwrap();
    assert_eq!(media.schema, MEDIA_SCHEMA_VERSION);
    assert_eq!(media.versions["GW"].cover.as_deref(), Some("media/gw/a.webp"));
    let news: NewsFile = serde_json::from_str(r#"{"schema":7,"items":[{"id":"a","title":{"ru":"A"}}]}"#).unwrap();
    assert_eq!(news.items.len(), 1);
    // Round trip keeps the data and drops empty optional fields.
    let json = serde_json::to_string(&media).unwrap();
    assert!(!json.contains("banner") && !json.contains("screenshots"), "{}", json);
    assert_eq!(serde_json::from_str::<MediaFile>(&json).unwrap(), media);
  }

  #[test]
  fn news_are_localized_and_sorted() {
    let file = NewsFile {
      items: vec![
        NewsEntry { id: "old".into(), date: "2026-01-01".into(), title: loc(&[("ru", "Старая")]), ..Default::default() },
        NewsEntry { id: "new".into(), date: "2026-05-01".into(), title: loc(&[("ru", "Новая"), ("en", "New")]), ..Default::default() },
        NewsEntry { id: "pin".into(), date: "2025-01-01".into(), pinned: true, title: loc(&[("ru", "Закреп")]), ..Default::default() },
        NewsEntry { id: "notitle".into(), date: "2026-06-01".into(), ..Default::default() },
        NewsEntry {
          id: "bad".into(),
          title: loc(&[("ru", "x")]),
          image: Some("../x.png".into()),
          link: Some("http://x".into()),
          ..Default::default()
        },
      ],
      ..Default::default()
    };
    let out = localize_news(&file, "en");
    let ids: Vec<&str> = out.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["pin", "new", "old", "bad"]);
    assert_eq!(out[1].title, "New");
    assert_eq!(out[2].title, "Старая");
    assert_eq!(out[3].image, None);
    assert_eq!(out[3].link, None);
  }

  #[test]
  fn publish_input_is_validated() {
    let img = |p: &str| NewImage { path: p.into(), data: String::new() };
    let mut media = MediaFile::default();
    media.versions.insert("GW".into(), VersionMediaEntry { cover: Some("media/gw/a1b2c3d4.webp".into()), ..Default::default() });
    let news = NewsFile {
      items: vec![NewsEntry { id: "a".into(), title: loc(&[("ru", "A")]), image: Some("news/a/0011aabb.webp".into()), ..Default::default() }],
      ..Default::default()
    };
    assert!(validate(Some(&media), Some(&news), &[img("media/gw/a1b2c3d4.webp")]).is_ok());

    let mut bad_media = media.clone();
    bad_media.versions.get_mut("GW").unwrap().banner = Some("../index.json".into());
    assert!(validate(Some(&bad_media), None, &[]).is_err());
    assert!(validate(None, None, &[img("index.json")]).is_err());

    let mut dup = news.clone();
    dup.items.push(dup.items[0].clone());
    assert!(validate(None, Some(&dup), &[]).is_err());
    let mut no_ru = news.clone();
    no_ru.items[0].title = loc(&[("en", "A")]);
    assert!(validate(None, Some(&no_ru), &[]).is_err(), "ru title is required");
    let mut http = news.clone();
    http.items[0].link = Some("http://x".into());
    assert!(validate(None, Some(&http), &[]).is_err());
  }

  #[test]
  fn index_repo_ids() {
    assert_eq!(index_repo_id(GITHUB_PID).unwrap(), crate::consts::INDEX_REPO_NAME);
    assert_eq!(index_repo_id(GITLAB_PID).unwrap(), GITLAB_INDEX_PROJECT_ID.to_string());
    assert!(index_repo_id("x").is_err());
  }

  #[test]
  fn repo_urls() {
    assert_eq!(
      index_repo_file_url(GITHUB_PID, "news.json").unwrap(),
      "https://raw.githubusercontent.com/Global-War-Releases/index/master/news.json"
    );
    let gl = index_repo_file_url(GITLAB_PID, "media/gw/a.webp").unwrap();
    assert!(gl.ends_with("/repository/files/media%2Fgw%2Fa.webp/raw?ref=master"), "{}", gl);
    assert!(index_repo_file_url("other", "news.json").is_err());
  }
}
