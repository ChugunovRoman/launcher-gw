//! Addons of the catalog on the disk of an install (plans/addons_api_support/11-catalog-distribution.md §8, stage K5):
//! the cycle install / update / rollback / remove / enable / disable, the marker `.gw_addon.json`, `addons\.staging`
//! and `addons\.trash`, the downloaded archives in the shared cache, the delta of the merge
//! (15-merge-implementation.md §7.3, `merge_delta::install_delta`), and the list `appdata\addons.ltx`: order (§8.5),
//! `trust` (§8.6), `catalog`, `plugin_sha256` / `plugin_consent` (E5, the format of the engine's `CheckPluginLibrary`
//! in `xray-16/src/xrGame/addon_host.cpp`).
//!
//! The network is behind [`CatalogHttp`] ([`NetHttp`] — the real one; the tests give a fake one). One operation at a
//! time and "not while the game runs" are the job of the caller (`handlers::addons`).
//!
//! Errors: [`AddonError`] with an `ADDONS_ERR_*` code (the frontend localizes it, the detail is shown as is).
//! Warnings: [`AddonWarning`] with the id of a localized string (`app.addons.warnings.<code>`, or the
//! `app.merge.deltaWarnings.<code>` of `merge_delta`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::addon_catalog::{self as cat, ApiVersion, CatalogAsset, CatalogIndex, CatalogStats, CatalogVersion, Compat, Dependency, PackageFile};
use super::addon_slots::{self, AddonPaths, GameLayout, ManifestInfo};
use super::addons_ltx::{self, AddonList};
use super::merge_delta;

pub const MARKER_FILE: &str = ".gw_addon.json";
pub const MARKER_SCHEMA: u32 = 1;
pub const STAGING_DIR: &str = ".staging";
pub const TRASH_DIR: &str = ".trash";
pub(crate) const MANIFEST: &str = "addon.ltx";

/// `trust` of addons.ltx (§8.6).
pub const TRUST_FIRST_PARTY: &str = "first_party";
pub const TRUST_INDEX: &str = "index";
pub const TRUST_LOCAL: &str = "local";
/// `[addon.<id>]` keys the launcher writes (wiki/doc/plugins/loading.md; `catalog` — 11 §7.4, unknown to the engine).
pub const KEY_ENABLED: &str = "enabled";
pub const KEY_TRUST: &str = "trust";
pub const KEY_CATALOG: &str = "catalog";
/// The folder of a section whose folder is not `<game addons>\<id>`.
pub const KEY_PATH: &str = "path";
/// E5: SHA-256 of `bin/<os>/<arch>/<[plugin] name>.<ext>`; checked by the engine for any trust when given.
pub const KEY_PLUGIN_SHA256: &str = "plugin_sha256";
/// E5: SHA-256 of the same library when the player agreed to load it; needed by every listed `trust = local` addon
/// with a plugin, ignored for `first_party` and `index`.
pub const KEY_PLUGIN_CONSENT: &str = "plugin_consent";
/// Marker `source` (§8.2).
pub const SOURCE_INDEX: &str = "index";
pub const SOURCE_GAME: &str = "game";

/// Default LRU limit of the cache of the downloaded archives (§8.1).
pub const DEFAULT_CACHE_LIMIT_MB: u64 = 5 * 1024;

// ---------------------------------------------------------------------------------------------------------------------
// Errors and warnings

pub const ERR_NOT_IN_CATALOG: &str = "ADDONS_ERR_NOT_IN_CATALOG";
pub const ERR_VERSION_NOT_FOUND: &str = "ADDONS_ERR_VERSION_NOT_FOUND";
pub const ERR_YANKED: &str = "ADDONS_ERR_YANKED";
pub const ERR_BLOCKED: &str = "ADDONS_ERR_BLOCKED";
pub const ERR_REVOKED: &str = "ADDONS_ERR_REVOKED";
pub const ERR_INCOMPATIBLE: &str = "ADDONS_ERR_INCOMPATIBLE";
pub const ERR_NO_COMPATIBLE_VERSION: &str = "ADDONS_ERR_NO_COMPATIBLE_VERSION";
pub const ERR_MISSING_DEPENDENCY: &str = "ADDONS_ERR_MISSING_DEPENDENCY";
pub const ERR_DEPENDENCY_CYCLE: &str = "ADDONS_ERR_DEPENDENCY_CYCLE";
pub const ERR_CONFLICT: &str = "ADDONS_ERR_CONFLICT";
pub const ERR_LOCAL_EXISTS: &str = "ADDONS_ERR_LOCAL_EXISTS";
/// A folder of development is linked under an id another folder has already (linked from elsewhere, or a folder of
/// the player in `addons\` without the launcher's marker): not the launcher's install, never replaced (G7).
pub const ERR_ID_TAKEN: &str = "ADDONS_ERR_ID_TAKEN";
pub const ERR_LINK_CHANGED: &str = "ADDONS_ERR_LINK_CHANGED";
/// The id is reserved (`core` and the service repos of a catalog, [`cat::SERVICE_IDS`]): never installed (E5).
pub const ERR_RESERVED_ID: &str = "ADDONS_ERR_RESERVED_ID";
pub const ERR_FIRST_PARTY: &str = "ADDONS_ERR_FIRST_PARTY";
pub const ERR_REQUIRED: &str = "ADDONS_ERR_REQUIRED";
pub const ERR_HAS_DEPENDENTS: &str = "ADDONS_ERR_HAS_DEPENDENTS";
pub const ERR_NOT_INSTALLED: &str = "ADDONS_ERR_NOT_INSTALLED";
pub const ERR_NO_PLUGIN: &str = "ADDONS_ERR_NO_PLUGIN";
pub const ERR_DOWNLOAD: &str = "ADDONS_ERR_DOWNLOAD";
pub const ERR_CHECKSUM: &str = "ADDONS_ERR_CHECKSUM";
pub const ERR_PACKAGE: &str = "ADDONS_ERR_PACKAGE";
pub const ERR_DISK_SPACE: &str = "ADDONS_ERR_DISK_SPACE";
pub const ERR_LIST_BROKEN: &str = "ADDONS_ERR_LIST_BROKEN";
pub const ERR_ORDER: &str = "ADDONS_ERR_ORDER";
pub const ERR_CATALOG_UNAVAILABLE: &str = "ADDONS_ERR_CATALOG_UNAVAILABLE";
/// The source served an index older than one the launcher accepted before (a rollback of the catalog, decision 59/2).
pub const ERR_CATALOG_ROLLBACK: &str = "ADDONS_ERR_CATALOG_ROLLBACK";
pub const ERR_IO: &str = "ADDONS_ERR_IO";
/// The release of the game does not tell its official addons ([`first_party_gap`]): the list is not written.
pub const ERR_GAME_TOO_OLD: &str = "ADDONS_ERR_GAME_TOO_OLD";
/// The plan the install builds has a step the dialog did not show (the source rebuilt its index meanwhile: a new
/// dependency, other capabilities, another archive): nothing is done, the dialog plans again (E3).
pub const ERR_PLAN_CHANGED: &str = "ADDONS_ERR_PLAN_CHANGED";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddonError {
  pub code: &'static str,
  pub detail: String,
}

impl AddonError {
  pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
    Self { code, detail: detail.into() }
  }

  pub(crate) fn io(e: anyhow::Error) -> Self {
    Self::new(ERR_IO, format!("{:#}", e))
  }
}

impl std::fmt::Display for AddonError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}: {}", self.code, self.detail)
  }
}

impl std::error::Error for AddonError {}

impl From<cat::CatalogError> for AddonError {
  fn from(e: cat::CatalogError) -> Self {
    Self::new(e.code, e.detail)
  }
}

pub type AResult<T> = std::result::Result<T, AddonError>;

const WARNING_PREFIX: &str = "app.addons.warnings.";

/// A warning shown with the result; the operation goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonWarning {
  /// The localized string.
  pub id: String,
  /// The addon it is about.
  pub addon: String,
  /// The technical detail, as is.
  pub detail: String,
}

impl AddonWarning {
  pub(crate) fn new(code: &str, addon: &str, detail: impl Into<String>) -> Self {
    Self {
      id: format!("{}{}", WARNING_PREFIX, code),
      addon: addon.to_string(),
      detail: detail.into(),
    }
  }

  /// The code of the id (`compatUnknown`, ...).
  #[allow(dead_code)]
  pub fn code(&self) -> &str {
    self.id.rsplit('.').next().unwrap_or_default()
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The network

/// A cached GET of a file that changes (`index.json`, `stats.json`).
#[derive(Debug, Clone)]
pub struct Fetched {
  pub bytes: Vec<u8>,
  /// The source did not answer: a copy up to 7 days old was served (§7.2).
  pub stale: bool,
  /// When the copy was fetched or revalidated last.
  pub fetched_at: Option<String>,
}

/// The cap of `stats.json` (§4.4: two numbers an addon — some hundred kilobytes for thousands of addons).
pub const MAX_STATS_BYTES: u64 = 4 * 1024 * 1024;
/// The cap of a file of the catalog without a size in the index (`history/`, `files/`, a recomputed delta).
pub const MAX_CATALOG_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// How much a download may be over the size the index gives it before it is cut off.
pub const DOWNLOAD_SLACK_BYTES: u64 = 64 * 1024;

#[async_trait]
pub trait CatalogHttp: Send + Sync {
  /// `index.json`, `stats.json`: ETag revalidation after the TTL (`force` — now), a stale copy when offline. A body
  /// over `max_bytes` is refused while it is read.
  async fn get_cached(&self, url: &str, force: bool, max_bytes: u64) -> Result<Fetched>;
  /// An immutable file (`history/`, `files/`) of at most `max_bytes`; `Ok(None)` — 404.
  async fn get(&self, url: &str, max_bytes: u64) -> Result<Option<Vec<u8>>>;
  /// Downloads `url` into `dest` (resuming `<dest>.part`), `progress(done, total)`. More than `max_bytes` (the size
  /// of the asset in the index + [`DOWNLOAD_SLACK_BYTES`]) — the download stops and `.part` is deleted (no retry).
  /// The caller checks size and sha256.
  async fn download(&self, url: &str, dest: &Path, max_bytes: u64, progress: &(dyn Fn(u64, u64) + Send + Sync)) -> Result<()>;
  /// Drops the cached copy of `url` of [`CatalogHttp::get_cached`] (an index refused as a rollback must not come back
  /// as the stale copy when offline).
  async fn forget_cached(&self, _url: &str) {}
}

/// A download over its limit: not retried, `.part` deleted.
#[derive(Debug)]
struct TooBig(String);

impl std::fmt::Display for TooBig {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for TooBig {}

/// The real network: `http_cache` for the index and stats, `SHARED_CLIENT` for the rest.
pub struct NetHttp;

#[async_trait]
impl CatalogHttp for NetHttp {
  async fn get_cached(&self, url: &str, force: bool, max_bytes: u64) -> Result<Fetched> {
    use crate::utils::http_cache;
    let ttl = (!force).then(|| Duration::from_secs(crate::consts::INDEX_CACHE_TTL_SECS));
    let body = http_cache::fetch_capped(&http_cache::SHARED_CLIENT, url, ttl, max_bytes).await?;
    Ok(Fetched {
      stale: body.source == http_cache::CacheSource::StaleFallback,
      fetched_at: http_cache::fetched_at(url),
      bytes: body.bytes,
    })
  }

  async fn get(&self, url: &str, max_bytes: u64) -> Result<Option<Vec<u8>>> {
    let resp = crate::utils::http_cache::SHARED_CLIENT.get(url).send().await.with_context(|| format!("GET {}", url))?;
    check_no_downgrade(url, &resp)?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
      return Ok(None);
    }
    if !resp.status().is_success() {
      anyhow::bail!("GET {}: HTTP {}", url, resp.status());
    }
    Ok(Some(crate::utils::http_cache::read_body_capped(resp, url, Some(max_bytes)).await?))
  }

  async fn download(&self, url: &str, dest: &Path, max_bytes: u64, progress: &(dyn Fn(u64, u64) + Send + Sync)) -> Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let part = part_path(dest);
    let mut attempt = 0u32;
    let mut stalled = 0u32;
    let mut best = 0u64;
    let mut request_full = false;
    loop {
      attempt += 1;
      let offset = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
      best = best.max(offset);
      let requested = if request_full { 0 } else { offset };
      let result: Result<()> = async {
        // A big pack takes long: the total timeout of the shared client is for metadata, the read timeout stays
        let mut req = crate::utils::http_cache::SHARED_CLIENT.get(url)
          .header(reqwest::header::ACCEPT_ENCODING, "identity")
          .header(reqwest::header::CACHE_CONTROL, "no-cache, no-transform")
          .timeout(Duration::from_secs(12 * 3600));
        if requested > 0 {
          req = req.header(reqwest::header::RANGE, format!("bytes={}-", requested));
        }
        let resp = req.send().await.map_err(reqwest::Error::without_url)?;
        check_no_downgrade(url, &resp)?;
        let status = resp.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
          let _ = tokio::fs::remove_file(&part).await;
          anyhow::bail!("HTTP 416, the partial file is dropped");
        }
        if !status.is_success() {
          anyhow::bail!("HTTP {}", status);
        }
        // A 206 is usable only at the requested offset. Keep the existing
        // prefix intact on a broken response and ask for a full object next.
        request_full = true;
        let mut done = crate::utils::parse_strings::stream_offset(&resp)?;
        let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        if partial && done != requested {
          anyhow::bail!("unexpected addon range: requested {}, received {}", requested, done);
        }
        request_full = false;
        let append = done > 0;
        let range_size = if partial {
          resp.headers().get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()).and_then(|v| v.split_once('/')).and_then(|(_, n)| n.parse::<u64>().ok())
        } else { None };
        let body_end = resp.content_length().map(|l| l.saturating_add(done)).unwrap_or(0);
        let total = range_size.unwrap_or(body_end).max(body_end);
        if total > max_bytes {
          return Err(TooBig(format!("{} bytes, the asset of the index is at most {}", total, max_bytes)).into());
        }
        let mut file = tokio::fs::OpenOptions::new()
          .create(true)
          .write(true)
          .append(append)
          .truncate(!append)
          .open(&part)
          .await?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
          let chunk = chunk.map_err(reqwest::Error::without_url)?;
          if done.saturating_add(chunk.len() as u64) > max_bytes {
            return Err(TooBig(format!("more than {} bytes, the size of the asset of the index", max_bytes)).into());
          }
          file.write_all(&chunk).await?;
          done += chunk.len() as u64;
          progress(done, total);
        }
        file.flush().await?;
        if total > 0 && done < total {
          anyhow::bail!("incomplete addon download: received {} of {} bytes", done, total);
        }
        Ok(())
      }
      .await;
      match result {
        Ok(()) => {
          tokio::fs::rename(&part, dest).await.with_context(|| format!("rename {:?}", part))?;
          return Ok(());
        }
        Err(e) if e.downcast_ref::<TooBig>().is_some() => {
          // The file of the open block is closed by now: the partial file goes, a retry would fetch the same
          let _ = tokio::fs::remove_file(&part).await;
          log::warn!("addons: download of {} stopped: {:#}", url, e);
          return Err(e.context(format!("GET {}", url)));
        }
        Err(e) if e.is::<std::io::Error>() => return Err(e.context(format!("writing {:?}", part))),
        Err(e) => {
          let saved = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
          stalled = if saved > best { 0 } else { stalled + 1 };
          if stalled > crate::consts::MAX_DOWNLOAD_RETRIES || attempt >= crate::consts::MAX_DOWNLOAD_ATTEMPTS_PER_FILE {
            return Err(e.context(format!("GET {}", url)));
          }
          log::warn!("addons: download of {} failed (attempt {}, saved {} bytes): {:#}", url, attempt, saved, e);
          tokio::time::sleep(Duration::from_secs(u64::from(stalled.clamp(1, 5)) * 2)).await;
        }
      }
    }
  }

  async fn forget_cached(&self, url: &str) {
    let n = crate::utils::http_cache::invalidate_urls_containing(url).await;
    log::info!("addons: {} cached copy(ies) of {} dropped", n, url);
  }
}

/// An `https://` address must not end on plain HTTP through a redirect (the shared client follows any): the files of
/// the catalog without a sha256 in the index (`files/`, the history) would be open to a man in the middle.
fn check_no_downgrade(url: &str, resp: &reqwest::Response) -> Result<()> {
  crate::utils::http_cache::check_no_downgrade(url, resp)
}

fn part_path(dest: &Path) -> PathBuf {
  let mut name = dest.file_name().map(|n| n.to_os_string()).unwrap_or_default();
  name.push(".part");
  dest.with_file_name(name)
}

// ---------------------------------------------------------------------------------------------------------------------
// The catalog as loaded

#[derive(Debug, Clone)]
pub struct LoadedCatalog {
  pub index: CatalogIndex,
  pub url: String,
  pub official: bool,
  pub stats: Option<CatalogStats>,
  pub stale: bool,
  pub fetched_at: Option<String>,
}

impl LoadedCatalog {
  pub fn source_id(&self) -> &str {
    &self.index.source.id
  }
}

/// The enabled sources as loaded, in their order (11 §7.3, stage K10): the official one first, then the third-party
/// ones as the player ordered them. A source that failed is not here (`service::addon_sources` keeps its error).
#[derive(Debug, Clone, Default)]
pub struct CatalogSet {
  pub catalogs: Vec<LoadedCatalog>,
}

/// One catalog or several (11 §7.3): what the planner, the overview and "Verify files" look addons up in. An addon is
/// `(source id, addon id)`; an installed one belongs to the source of its marker (`catalog`, §8.2).
pub trait Catalogs: Sync {
  /// In the order of §7.3: the official one first.
  fn all(&self) -> &[LoadedCatalog];

  fn get(&self, source: &str) -> Option<&LoadedCatalog> {
    self.all().iter().find(|c| c.source_id() == source)
  }

  fn official(&self) -> Option<&LoadedCatalog> {
    self.all().iter().find(|c| c.official)
  }

  /// The first source of the order that lists `id` (§7.3: the official one wins, then the order of the player).
  fn first_with(&self, id: &str) -> Option<&LoadedCatalog> {
    self.all().iter().find(|c| c.index.find(id).is_some())
  }

  /// The catalog an installed addon came from (the marker `source = index`, its `catalog` and `catalog_url`), when it
  /// is loaded: a source of that id at another address (decision 61/1) is not it ([`InstalledAddon::bound_to`]).
  fn of_installed(&self, addon: &InstalledAddon) -> Option<&LoadedCatalog> {
    self.all().iter().find(|c| addon.bound_to(c))
  }

  /// `revoked_sha256` the `trust` of the list goes by (§8.6): the official one's — a third-party source cannot demote
  /// an addon of the official catalog, also while the official one did not load and it is the only catalog there.
  fn trust_revoked(&self) -> Vec<String> {
    self.official().map(|c| c.index.revoked_sha256.clone()).unwrap_or_default()
  }
}

impl Catalogs for LoadedCatalog {
  fn all(&self) -> &[LoadedCatalog] {
    std::slice::from_ref(self)
  }
}

impl Catalogs for CatalogSet {
  fn all(&self) -> &[LoadedCatalog] {
    &self.catalogs
  }
}

impl Catalogs for [LoadedCatalog] {
  fn all(&self) -> &[LoadedCatalog] {
    self
  }
}

impl Catalogs for Option<&LoadedCatalog> {
  fn all(&self) -> &[LoadedCatalog] {
    match self {
      Some(c) => std::slice::from_ref(*c),
      None => &[],
    }
  }
}

impl<T: Catalogs + ?Sized> Catalogs for &T {
  fn all(&self) -> &[LoadedCatalog] {
    (**self).all()
  }
}

/// The key of a loaded `history` (the same id may be in several sources, §7.3).
pub fn history_key(source: &str, id: &str) -> String {
  format!("{}/{}", source, id)
}

/// The addon is installed from another source than the one asked for: "Change the source" (a reinstall from there)
/// needs the explicit consent of the player (11 §7.3).
pub const ERR_OTHER_SOURCE: &str = "ADDONS_ERR_OTHER_SOURCE";
/// The source asked for (or the one an installed addon came from) is off, removed or did not load.
pub const ERR_SOURCE_UNAVAILABLE: &str = "ADDONS_ERR_SOURCE_UNAVAILABLE";
/// The source of the installed addon has that id still, but another address than the addon was installed from
/// (decision 61/1): its update, rollback, repair — only by "Change the source" (`switch_source`), never on its own.
pub const ERR_SOURCE_MOVED: &str = "ADDONS_ERR_SOURCE_MOVED";

/// The URL of the official `index.json` (`GW_CATALOG_INDEX_URL` for a local test catalog).
pub fn official_index_url() -> String {
  local_catalog_url().unwrap_or_else(|| cat::OFFICIAL_INDEX_URL.to_string())
}

/// `GW_CATALOG_INDEX_URL` when set (a local test catalog of a developer, never a setting of players): `https://` or
/// `http://` of the loopback only ([`cat::is_allowed_url`]) — any other address is ignored (the official catalog stays),
/// a plain-HTTP host on the network would hand the rights of the official catalog to anyone in the middle (E4). The
/// first call logs what is taken.
pub fn local_catalog_url() -> Option<String> {
  let url = std::env::var(cat::INDEX_URL_ENV).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
  let allowed = cat::is_allowed_url(&url, true);
  static LOGGED: std::sync::Once = std::sync::Once::new();
  LOGGED.call_once(|| {
    if allowed {
      log::warn!("addons: {} replaces the official catalog: {}", cat::INDEX_URL_ENV, url);
    } else {
      log::error!("addons: {} = {} ignored (only https:// or http:// of 127.0.0.1, localhost, [::1])", cat::INDEX_URL_ENV, url);
    }
  });
  allowed.then_some(url)
}

/// `url` is the local test catalog of `GW_CATALOG_INDEX_URL`: its templates (assets, `files/`, `history/`, the files of
/// `catalog/`) may be `http://` of the loopback ([`cat::is_allowed_url`]) for a whole local cycle. Any other index —
/// the official one, a third-party source — stays HTTPS only.
pub fn local_dev_catalog(url: &str) -> bool {
  local_catalog_url().is_some_and(|local| local == url)
}

/// Load the index without requesting statistics. The overview reads cached counters and the view refreshes them
/// separately. A third-party source loses the ids of the official addons
/// (§7.4). `ERR_CATALOG_UNAVAILABLE` — no network and no copy younger than 7 days.
pub async fn load_catalog(http: &dyn CatalogHttp, url: &str, official: bool, force: bool, first_party: &[String]) -> AResult<LoadedCatalog> {
  let fetch = |force: bool| async move {
    http
      .get_cached(url, force, cat::MAX_INDEX_BYTES as u64)
      .await
      .map_err(|e| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{}: {:#}", url, e)))
  };
  let mut fetched = fetch(force).await?;
  let mut index = match cat::parse_index_with(&fetched.bytes, local_dev_catalog(url)) {
    Ok(index) => index,
    Err(e) => {
      // A cached body that does not parse (cut by a power loss, edited) would come back on every 304 and keep the
      // source broken until its ETag changes (E10): it goes, the index is fetched again without the cache
      log::warn!("addons: the index {} does not parse ({}), its cached copy is dropped and fetched again", url, e);
      http.forget_cached(url).await;
      fetched = fetch(true).await?;
      cat::parse_index_with(&fetched.bytes, local_dev_catalog(url)).map_err(|e| {
        log::error!("addons: the index {} does not parse: {}", url, e);
        e
      })?
    }
  };
  if official && index.source.id != cat::OFFICIAL_SOURCE_ID {
    log::warn!("addons: the official catalog {} calls itself '{}'", url, index.source.id);
  }
  if !official {
    let dropped = index.drop_spoofed(first_party);
    if !dropped.is_empty() {
      log::warn!("addons: catalog '{}' lists official addon ids, not shown: {:?}", index.source.id, dropped);
    }
  }
  Ok(LoadedCatalog {
    index,
    url: url.to_string(),
    official,
    stats: None,
    stale: fetched.stale,
    fetched_at: fetched.fetched_at,
  })
}

/// The last usable counters give a stable initial sort, including when a refresh is due.
pub fn cached_stats(url: &str) -> Option<(CatalogStats, bool)> {
  let ttl = Duration::from_secs(crate::consts::INDEX_CACHE_TTL_SECS);
  let (bytes, fresh) = crate::utils::http_cache::read_recent_capped(&cat::stats_url(url), ttl, MAX_STATS_BYTES)?;
  Some((cat::parse_stats(&bytes)?, fresh))
}

/// An unavailable or malformed statistics file never invalidates the index.
pub async fn load_stats(http: &dyn CatalogHttp, url: &str, force: bool) -> Option<CatalogStats> {
  match http.get_cached(&cat::stats_url(url), force, MAX_STATS_BYTES).await {
    Ok(f) if f.bytes.len() as u64 <= MAX_STATS_BYTES => cat::parse_stats(&f.bytes),
    Ok(_) => None,
    Err(e) => {
      log::info!("addons: no stats.json for {}: {:#}", url, e);
      None
    }
  }
}

/// The file of the catalog cache with the newest `generated_at` accepted of every source (by the URL of its index).
pub const REVISIONS_FILE: &str = "index_revisions.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceptedRevision {
  /// `generated_at` of the newest index accepted (`YYYY-MM-DDTHH:MM:SSZ`).
  pub generated_at: String,
  /// `source.id` it had (for the log).
  #[serde(default)]
  pub source: String,
}

/// `generated_at` of the schema (`^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$`): such texts compare as
/// times when compared as strings.
fn is_index_time(text: &str) -> bool {
  let b = text.as_bytes();
  b.len() == 20
    && b.iter().enumerate().all(|(i, c)| match i {
      4 | 7 => *c == b'-',
      10 => *c == b'T',
      13 | 16 => *c == b':',
      19 => *c == b'Z',
      _ => c.is_ascii_digit(),
    })
}

/// How far ahead of the clock of this computer a `generated_at` may be and still be remembered: a time further in the
/// future (a publisher's clock gone wrong, a mistake in the index) would make every later, honest index look older
/// and lock the catalog out until that time comes. Such an index is accepted, its time is not kept.
const MAX_REVISION_AHEAD_SECS: i64 = 24 * 3600;

/// The latest `generated_at` [`check_revision`] keeps (the clock of this computer + [`MAX_REVISION_AHEAD_SECS`]).
fn revision_horizon() -> String {
  (chrono::Utc::now() + chrono::Duration::seconds(MAX_REVISION_AHEAD_SECS)).format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn read_revisions(path: &Path) -> HashMap<String, AcceptedRevision> {
  std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The protection against a rollback of an index (decision 59/2; a signature of the index is v2, 11 §4.6): a source
/// that serves an index older than the newest one accepted from it before (`generated_at`, kept in [`REVISIONS_FILE`]
/// of the catalog cache) is refused with [`ERR_CATALOG_ROLLBACK`] — an attacker in the middle or a compromised mirror
/// would otherwise bring back a version the catalog has yanked or revoked. An index without a valid `generated_at` is
/// refused once one was accepted. The stale copy the cache serves offline (`stale`) is taken as it is and never lowers
/// the remembered time. A time more than [`MAX_REVISION_AHEAD_SECS`] ahead of the clock of this computer is never
/// remembered (nor trusted when found kept): a mistaken future time must not lock the source out for good.
/// `Ok(true)` — the remembered time went up.
pub fn check_revision(revisions_file: &Path, url: &str, index: &CatalogIndex, stale: bool) -> AResult<bool> {
  let mut all = read_revisions(revisions_file);
  let horizon = revision_horizon();
  // A time kept beyond the horizon (kept before the clock of this computer went back) is not trusted: it could lock
  // the source out for good
  let known = all
    .get(url)
    .filter(|r| is_index_time(&r.generated_at) && r.generated_at.as_str() <= horizon.as_str())
    .cloned();
  let now = index.generated_at.as_str();
  if stale {
    if known.as_ref().is_some_and(|k| !is_index_time(now) || now < k.generated_at.as_str()) {
      log::warn!("addons: the stale copy of {} is older than the index accepted before ({:?}), shown offline", url, known);
    }
    return Ok(false);
  }
  match &known {
    Some(k) if !is_index_time(now) => {
      return Err(AddonError::new(ERR_CATALOG_ROLLBACK, format!("{}: generated_at '{}' is not a time, {} was accepted before", url, now, k.generated_at)));
    }
    Some(k) if now < k.generated_at.as_str() => {
      return Err(AddonError::new(ERR_CATALOG_ROLLBACK, format!("{}: generated_at {} is older than {} accepted before", url, now, k.generated_at)));
    }
    Some(k) if now == k.generated_at.as_str() => return Ok(false),
    _ => {}
  }
  if !is_index_time(now) {
    return Ok(false);
  }
  if now > horizon.as_str() {
    log::warn!("addons: {}: generated_at {} is ahead of the clock of this computer ({}): accepted, not remembered", url, now, horizon);
    return Ok(false);
  }
  all.insert(url.to_string(), AcceptedRevision { generated_at: now.to_string(), source: index.source.id.clone() });
  if let Some(parent) = revisions_file.parent() {
    std::fs::create_dir_all(parent).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", parent.display(), e)))?;
  }
  let json = serde_json::to_vec_pretty(&all).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  crate::configs::atomic_write_bytes(revisions_file, &json).map_err(AddonError::io)?;
  Ok(true)
}

/// The `generated_at` remembered for the index at `url` ([`check_revision`]); `None` — nothing yet.
pub fn accepted_revision(revisions_file: &Path, url: &str) -> Option<String> {
  read_revisions(revisions_file).get(url).map(|r| r.generated_at.clone()).filter(|t| is_index_time(t))
}

/// "Reset the protection" of a source (the tab "Sources", stage K10): the time remembered for the index at `url` is
/// forgotten, the next index of the source is taken whatever its `generated_at` (a source that rebuilt its index from
/// scratch). `Ok(true)` — there was one.
pub fn forget_revision(revisions_file: &Path, url: &str) -> AResult<bool> {
  let mut all = read_revisions(revisions_file);
  if all.remove(url).is_none() {
    return Ok(false);
  }
  let json = serde_json::to_vec_pretty(&all).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  crate::configs::atomic_write_bytes(revisions_file, &json).map_err(AddonError::io)?;
  log::warn!("addons: the protection against a rollback of {} is reset", url);
  Ok(true)
}

/// [`load_catalog`] with the protection against a rollback ([`check_revision`]): what the commands use. A refused
/// index is dropped from the cache of the network too (it must not come back as the stale copy).
pub async fn load_catalog_checked(http: &dyn CatalogHttp, ctx: &AddonsContext, url: &str, official: bool, force: bool) -> AResult<LoadedCatalog> {
  let catalog = load_catalog(http, url, official, force, &ctx.first_party_list()).await?;
  let file = ctx.catalog_cache_dir.join(REVISIONS_FILE);
  if let Err(e) = check_revision(&file, url, &catalog.index, catalog.stale) {
    log::error!("addons: {}", e);
    http.forget_cached(url).await;
    return Err(e);
  }
  Ok(catalog)
}

/// `history/<id>.<hash8>.json` of an addon: from the catalog cache when there (the name is the hash — never stale),
/// else fetched and kept.
pub async fn load_history(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, id: &str) -> AResult<Vec<CatalogVersion>> {
  let addon = catalog
    .index
    .find(id)
    .ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, id))?;
  // Both name a path of the catalog cache (parse_index checks them too)
  if !cat::is_history_path(id, &addon.history) || !cat::is_valid_source_id(catalog.source_id()) {
    return Ok(Vec::new());
  }
  let cached = ctx.catalog_cache_dir.join(catalog.source_id()).join(addon.history.replace('/', std::path::MAIN_SEPARATOR_STR));
  if let Ok(bytes) = std::fs::read(&cached) {
    if let Ok(list) = cat::parse_history(&addon.history, &bytes) {
      return Ok(list);
    }
  }
  let url = cat::index_file_url(&catalog.index, &addon.history);
  let bytes = http
    .get(&url, MAX_CATALOG_FILE_BYTES)
    .await
    .map_err(|e| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{:#}", e)))?
    .ok_or_else(|| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{}: 404", url)))?;
  let list = cat::parse_history(&addon.history, &bytes)?;
  if let Some(parent) = cached.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  let _ = std::fs::write(&cached, &bytes);
  Ok(list)
}

// ---------------------------------------------------------------------------------------------------------------------
// The install on disk

/// Everything an operation needs of the install and the launcher.
#[derive(Debug, Clone)]
pub struct AddonsContext {
  pub paths: AddonPaths,
  /// For `path = $alias$...` of addons.ltx; `None` — relative paths from `paths.game_root`.
  pub layout: Option<GameLayout>,
  /// The Addons API of the install (K1); `None` — unknown, no filter (§6).
  pub engine_api: Option<ApiVersion>,
  /// The release of the game of the install and its patches (`[addon] game`, plans/addon_game_compat/plan.md §4.2):
  /// [`game_release_of`] its entry of the index of releases; `None` — no entry (a local engine, a folder of a
  /// developer): a version with `games` is installed with a grey mark.
  pub game_release: Option<cat::GameRelease>,
  /// `first_party_addons` of the installed release and its patches (E6); `None` or empty — not known: no addon is
  /// `first_party` (the prefix `gw_` is no proof).
  pub first_party: Option<Vec<String>>,
  /// `GW_FIRST_PARTY_ADDONS` ([`dev_first_party_ids`]): in the game folder of a developer (no marker `source = game`,
  /// often no release manifest) these ids count as official without the marker and without `first_party_addons`.
  /// Empty for players. Their `plugin_sha256` still comes only from the manifests ([`Self::first_party_plugin_hash`]).
  pub dev_first_party: Vec<String>,
  /// `plugin_sha256` of the official plugin libraries as the game ships them ([`first_party_plugin_hashes`]): the
  /// library relative to the addons folder (`<folder>/bin/<os>/<arch>/<file>`, lower case, '/') → 64 lower-case
  /// hex. A library not here gets no `plugin_sha256` (the engine loads it unchecked) — never the hash of the file.
  pub first_party_plugins: HashMap<String, String>,
  /// The `algo` of the deltas the engine applies (`merge_report::engine_algo`).
  pub engine_algo: String,
  pub allow_beta: bool,
  /// `<launcher data>\addons-cache` (§8.1), shared by the installs.
  pub cache_dir: PathBuf,
  /// `<launcher data>\catalog-cache`.
  pub catalog_cache_dir: PathBuf,
  pub cache_limit_bytes: u64,
}

impl AddonsContext {
  /// `id` is in `first_party_addons` of the install (unknown — no id is).
  pub fn is_first_party_id(&self, id: &str) -> bool {
    self.first_party.as_ref().is_some_and(|list| list.iter().any(|f| f == id)) || self.dev_first_party.iter().any(|f| f == id)
  }

  fn first_party_known(&self) -> bool {
    self.first_party.as_ref().is_some_and(|l| !l.is_empty()) || !self.dev_first_party.is_empty()
  }

  /// A folder of `id` with `marker` is official by `GW_FIRST_PARTY_ADDONS`: the id is named there and the folder has
  /// no marker (or the marker of the game) — a folder a catalog, a zip or a copy put there stays the launcher's.
  fn dev_first_party_folder(&self, id: &str, marker: Option<&Marker>) -> bool {
    self.dev_first_party.iter().any(|f| f == id) && marker.is_none_or(|m| m.source == SOURCE_GAME && m.id == id)
  }

  /// The `plugin_sha256` the game ships for the plugin library of an official addon; `None` — no library here, or
  /// its hash is not known.
  pub fn first_party_plugin_hash(&self, addon: &InstalledAddon) -> Option<String> {
    let library = plugin_library(&addon.dir, addon.manifest.as_ref()?)?;
    let folder = addon.dir.file_name()?.to_string_lossy().into_owned();
    let inner = library.strip_prefix(&addon.dir).ok()?.to_string_lossy().replace('\\', "/");
    let key = format!("{}/{}", folder, inner).to_ascii_lowercase();
    let hash = self.first_party_plugins.get(&key).cloned();
    if hash.is_none() {
      log::info!("addons: no SHA-256 of {:?} in the manifest of the game, plugin_sha256 is not written", library);
    }
    hash
  }

  pub(crate) fn first_party_list(&self) -> Vec<String> {
    let mut out = self.first_party.clone().unwrap_or_default();
    for id in &self.dev_first_party {
      if !out.contains(id) {
        out.push(id.clone());
      }
    }
    out
  }
}

/// The variable of a developer (like `GW_CATALOG_INDEX_URL`, never a setting of players): `<id>,<id>,...` of the
/// addons that count as official in his game folder ([`AddonsContext::dev_first_party`]).
pub const FIRST_PARTY_ENV: &str = "GW_FIRST_PARTY_ADDONS";

/// The ids of [`FIRST_PARTY_ENV`]: separated by `,`, `;` or blanks; an invalid id is left out (logged); repeats once.
pub fn parse_first_party_env(text: &str) -> Vec<String> {
  let mut out: Vec<String> = Vec::new();
  for id in text.split([',', ';', ' ', '\t']).map(str::trim).filter(|s| !s.is_empty()) {
    if !cat::is_valid_id(id) {
      log::warn!("addons: {}: '{}' is not an addon id, ignored", FIRST_PARTY_ENV, id);
    } else if !out.iter().any(|o| o == id) {
      out.push(id.to_string());
    }
  }
  out
}

/// [`FIRST_PARTY_ENV`] of the process (read once; logged once when it is in effect). Empty — not set.
pub fn dev_first_party_ids() -> Vec<String> {
  static IDS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
  IDS
    .get_or_init(|| {
      let ids = std::env::var(FIRST_PARTY_ENV).map(|v| parse_first_party_env(&v)).unwrap_or_default();
      if !ids.is_empty() {
        log::warn!(
          "addons: {} is set: {:?} count as official in the game folder without the marker source = game and without \
           first_party_addons (a setting of developers); plugin_sha256 only from the manifests of the game",
          FIRST_PARTY_ENV,
          ids
        );
      }
      ids
    })
    .clone()
}

/// Why the official addons of this install cannot be told apart (11 §8.2, §8.6): the release is older than
/// `first_party_addons` (neither its manifest nor the index of the game names them), or older than the marker
/// `source = game` (none of its official folders has it). A list written then makes `gw_*` `local`: their plugins
/// would wait for the consent of the player and the required `gw_release` would fail — so the launcher neither
/// creates nor changes `appdata\addons.ltx` ([`ERR_GAME_TOO_OLD`]). One official folder without the marker among
/// marked ones is a folder of the player, not an old release: it stays `local` ([`trust_of`]). `None` — known.
pub fn first_party_gap(ctx: &AddonsContext) -> Option<String> {
  if !ctx.first_party_known() {
    return Some("the release of the game does not name its official addons (first_party_addons)".to_string());
  }
  let official: Vec<(String, bool)> = addon_folders(&ctx.paths.addons_dir)
    .iter()
    .filter_map(|dir| {
      let id = addon_slots::read_manifest_info(dir).ok()?.id;
      let marker = read_marker(dir);
      let marked = marker.as_ref().is_some_and(|m| m.source == SOURCE_GAME && m.id == id) || ctx.dev_first_party_folder(&id, marker.as_ref());
      ctx.is_first_party_id(&id).then_some((id, marked))
    })
    .collect();
  if !official.is_empty() && official.iter().all(|(_, marked)| !marked) {
    let ids: Vec<&str> = official.iter().map(|(id, _)| id.as_str()).collect();
    return Some(format!("no official addon has the marker source = game: {}", ids.join(", ")));
  }
  None
}

/// [`first_party_gap`] as the error of an operation that would write the list.
pub fn ensure_first_party_known(ctx: &AddonsContext) -> AResult<()> {
  match first_party_gap(ctx) {
    Some(detail) => Err(AddonError::new(ERR_GAME_TOO_OLD, detail)),
    None => Ok(()),
  }
}

/// `.gw_addon.json` (§8.2): what the launcher installed; the engine does not read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
  pub schema: u32,
  pub id: String,
  /// `index` | `zip` | `game`.
  pub source: String,
  #[serde(default)]
  pub catalog: String,
  #[serde(default)]
  pub catalog_url: String,
  #[serde(default)]
  pub repo: String,
  pub version: String,
  #[serde(default)]
  pub installed_at: String,
  #[serde(default)]
  pub pinned: bool,
  #[serde(default)]
  pub assets: Vec<MarkerAsset>,
  #[serde(default)]
  pub files: Vec<PackageFile>,
  /// The folder the launcher put this marker into (absolute: `<game>\addons\<id>`), written at install time. A copy
  /// of the folder carries the marker but not its place (a folder of development `addons\foo_dev`, the addons of
  /// another game folder): [`launcher_owns_folder`] deletes only the folder the marker names. Empty — a marker written
  /// before it was added (the rule "the folder is `addons\<id>`" alone) or the marker of the release (`source = game`).
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub location: String,
}

/// [`Marker::location`] of an install into `addons\<id>` of `ctx`.
pub(crate) fn marker_location(ctx: &AddonsContext, id: &str) -> String {
  ctx.paths.addons_dir.join(id).to_string_lossy().into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerAsset {
  pub name: String,
  pub sha256: String,
}

pub fn read_marker(dir: &Path) -> Option<Marker> {
  let bytes = std::fs::read(dir.join(MARKER_FILE)).ok()?;
  match serde_json::from_slice::<Marker>(&bytes) {
    Ok(m) => Some(m),
    Err(e) => {
      log::warn!("addons: unreadable marker {:?}: {}", dir.join(MARKER_FILE), e);
      None
    }
  }
}

/// An addon of the install: a section of the list, a folder in `addons\`, or both.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAddon {
  pub id: String,
  pub dir: PathBuf,
  pub manifest: Option<ManifestInfo>,
  pub manifest_error: Option<String>,
  pub marker: Option<Marker>,
  /// Has an `[addon.<id>]`.
  pub listed: bool,
  /// As the engine takes it: by the list, or every folder when there is no list.
  pub enabled: bool,
  /// `path` of the section (a folder of development, §8.7).
  pub explicit_path: Option<String>,
  /// `trust` / `catalog` written in the list now.
  pub list_trust: Option<String>,
  pub list_catalog: Option<String>,
  /// The folder is `addons\<name>` of the game (not a folder of development).
  pub in_addons_dir: bool,
}

impl InstalledAddon {
  fn read(id: &str, dir: PathBuf, addons_dir: &Path) -> Self {
    let (manifest, manifest_error) = match addon_slots::read_manifest_info(&dir) {
      Ok(m) => (Some(m), None),
      Err(e) => (None, Some(e)),
    };
    Self {
      id: id.to_string(),
      in_addons_dir: dir.parent().is_some_and(|p| same_path(p, addons_dir)),
      marker: read_marker(&dir),
      dir,
      manifest,
      manifest_error,
      listed: false,
      enabled: true,
      explicit_path: None,
      list_trust: None,
      list_catalog: None,
    }
  }

  pub fn version(&self) -> Option<&str> {
    self.manifest.as_ref().map(|m| m.version.as_str())
  }

  pub fn type_name(&self) -> &str {
    self.manifest.as_ref().map(|m| m.type_name.as_str()).unwrap_or_default()
  }

  /// Installed from the catalog `source` (the marker says so and the folder is the game's), by the id of the source
  /// only; [`InstalledAddon::bound_to`] — the address too.
  pub fn from_catalog(&self, source: &str) -> bool {
    self.in_addons_dir && self.marker.as_ref().is_some_and(|m| m.source == SOURCE_INDEX && m.catalog == source)
  }

  /// Installed from the loaded catalog `c` (decision 61/1): its source id, and the address of the marker
  /// (`catalog_url`) is the address of `c` ([`super::addon_sources::same_source_url`]: the same after normalization, the
  /// same GitHub organization on `HEAD`/`main`/`master`, or none in an old marker). A source removed and added again
  /// with the same id at another address does not take over the addons of the old one. The official catalog is
  /// always itself: its id cannot be taken by another source, and its address may be a local test catalog
  /// (`GW_CATALOG_INDEX_URL`).
  pub fn bound_to(&self, c: &LoadedCatalog) -> bool {
    self.from_catalog(c.source_id())
      && (c.official || self.marker.as_ref().is_some_and(|m| super::addon_sources::same_source_url(&m.catalog_url, &c.url)))
  }

  /// Installed from the source of `c` by its id, but `c` is at another address now ("the source changed its address").
  pub fn source_moved(&self, c: &LoadedCatalog) -> bool {
    self.from_catalog(c.source_id()) && !self.bound_to(c)
  }

  pub(crate) fn depends(&self) -> Vec<Dependency> {
    self
      .manifest
      .as_ref()
      .and_then(|m| cat::parse_depends(&m.depends).ok())
      .unwrap_or_default()
  }

  /// `depends` + `load_after` + `patches` ids: what must load before it. A compatibility patch (`[addon] patches`,
  /// 15 §6.1) loads after all its targets, as the engine puts it (`CheckPatchTargets`, `ResolveDependencies` of
  /// addon_host.cpp): the automatic order places it so, a manual order above a target is refused.
  fn before(&self) -> Vec<String> {
    let mut ids: Vec<String> = self.depends().into_iter().map(|d| d.id).collect();
    if let Some(m) = &self.manifest {
      for id in cat::parse_id_list(&m.load_after).into_iter().chain(cat::parse_id_list(&m.patches)) {
        if !ids.contains(&id) {
          ids.push(id);
        }
      }
    }
    ids
  }
}

/// Installed from some catalog (any source): the marker `source = index` of its id, a folder of the game's `addons\`.
pub(crate) fn installed_from_a_catalog(a: &InstalledAddon) -> bool {
  a.in_addons_dir && a.marker.as_ref().is_some_and(|m| m.source == SOURCE_INDEX && m.id == a.id)
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
  match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
    (Ok(a), Ok(b)) => a == b,
    _ => a == b,
  }
}

/// The list and the addons of an install, in the load order (the list first, then the folders it does not name).
#[derive(Debug, Clone, Default)]
pub struct Installation {
  pub list_exists: bool,
  /// The file is there without a single section (0 bytes, only comments: a write cut short by a power loss). The
  /// engine loads no plugin with it; the launcher warns and its next change writes the list anew (A2).
  pub list_damaged: bool,
  /// The engine ignores the file (its syntax): the launcher does not edit it.
  pub list_error: Option<String>,
  pub list: AddonList,
  pub addons: Vec<InstalledAddon>,
}

impl Installation {
  pub fn find(&self, id: &str) -> Option<&InstalledAddon> {
    self.addons.iter().find(|a| a.id == id)
  }

  /// Enabled addons whose `depends` name `id`.
  pub fn enabled_dependents(&self, id: &str) -> Vec<String> {
    self
      .addons
      .iter()
      .filter(|a| a.enabled && a.id != id && a.depends().iter().any(|d| d.id == id))
      .map(|a| a.id.clone())
      .collect()
  }
}

/// The folders of `addons\` with an `addon.ltx` (not the ones starting with '.', as the engine, E3).
pub(crate) fn addon_folders(addons_dir: &Path) -> Vec<PathBuf> {
  let Ok(read_dir) = std::fs::read_dir(addons_dir) else { return Vec::new() };
  let mut dirs: Vec<PathBuf> = read_dir
    .flatten()
    .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
    .map(|e| e.path())
    .filter(|p| p.is_dir() && p.join(MANIFEST).is_file())
    .collect();
  dirs.sort();
  dirs
}

fn entry_dir(ctx: &AddonsContext, id: &str, path: Option<&str>) -> PathBuf {
  match path {
    None => ctx.paths.addons_dir.join(id),
    Some(text) => {
      let resolved = match &ctx.layout {
        Some(layout) => addon_slots::resolve_list_path(layout, text),
        None => Some(ctx.paths.game_root.join(text.replace('\\', std::path::MAIN_SEPARATOR_STR))),
      };
      resolved.unwrap_or_else(|| ctx.paths.addons_dir.join(id))
    }
  }
}

/// Reads the list and the folders.
pub fn scan(ctx: &AddonsContext) -> Installation {
  let mut inst = Installation::default();
  match std::fs::read(&ctx.paths.addons_ltx) {
    Ok(bytes) => {
      inst.list_exists = true;
      match addon_slots::check_addons_ltx(&bytes) {
        Ok(()) => inst.list = addons_ltx::read_list(&bytes),
        Err(e) => inst.list_error = Some(e),
      }
      if inst.list_error.is_none() && addons_ltx::has_no_section(&bytes) {
        log::warn!(
          "addons: {:?} has no section (damaged, e.g. by a power loss): the choice of the player is lost, the next change writes the list anew",
          ctx.paths.addons_ltx
        );
        inst.list_damaged = true;
      }
    }
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
    Err(e) => inst.list_error = Some(format!("cannot read the file: {}", e)),
  }
  scan_entries(ctx, inst)
}

/// The addons of the list of `inst`, then the folders it does not name.
fn scan_entries(ctx: &AddonsContext, mut inst: Installation) -> Installation {
  for entry in &inst.list.entries {
    let dir = entry_dir(ctx, &entry.id, entry.get("path"));
    let mut addon = InstalledAddon::read(&entry.id, dir, &ctx.paths.addons_dir);
    if entry.path_not_utf8 {
      // A5: the engine fails it (its folder would be another one in the ANSI code page)
      addon.manifest_error = Some(addons_ltx::PATH_NOT_UTF8.to_string());
    } else if !addon.dir.join(MANIFEST).is_file() {
      addon.manifest_error = Some("listed in appdata/addons.ltx, but the folder has no addon.ltx".to_string());
    }
    addon.listed = true;
    addon.enabled = entry.enabled();
    addon.explicit_path = entry.get("path").map(str::to_string);
    addon.list_trust = entry.get(KEY_TRUST).map(str::to_string);
    addon.list_catalog = entry.get(KEY_CATALOG).map(str::to_string);
    inst.addons.push(addon);
  }
  for dir in addon_folders(&ctx.paths.addons_dir) {
    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = addon_slots::read_manifest_info(&dir).map(|m| m.id).unwrap_or(folder);
    if inst.addons.iter().any(|a| a.id == id || same_path(&a.dir, &dir)) {
      continue;
    }
    let mut addon = InstalledAddon::read(&id, dir, &ctx.paths.addons_dir);
    addon.enabled = !inst.list.is_list; // a folder the list does not name is off (§8.7)
    inst.addons.push(addon);
  }
  inst
}

/// `trust` by §8.6: `first_party` — a folder of the game's `addons\` with the marker `source = game` of its id (the
/// release packed it, §8.2) and the id in `first_party_addons` of the install; `index` — installed from the official
/// catalog, its archives not revoked; `local` — the rest (a folder without a marker too). In the game folder of a
/// developer an id of `GW_FIRST_PARTY_ADDONS` is `first_party` without the marker ([`AddonsContext::dev_first_party`]).
pub fn trust_of(ctx: &AddonsContext, addon: &InstalledAddon, revoked: &[String]) -> &'static str {
  let shipped = addon.marker.as_ref().is_some_and(|m| m.source == SOURCE_GAME && m.id == addon.id)
    || ctx.dev_first_party_folder(&addon.id, addon.marker.as_ref());
  if addon.in_addons_dir && shipped && ctx.is_first_party_id(&addon.id) {
    return TRUST_FIRST_PARTY;
  }
  if let Some(m) = &addon.marker {
    let not_revoked = m.assets.iter().all(|a| !revoked.iter().any(|r| r.eq_ignore_ascii_case(&a.sha256)));
    if addon.in_addons_dir && m.source == SOURCE_INDEX && m.catalog == cat::OFFICIAL_SOURCE_ID && not_revoked {
      return TRUST_INDEX;
    }
  }
  TRUST_LOCAL
}

// ---------------------------------------------------------------------------------------------------------------------
// Plugins: plugin_sha256 / plugin_consent (E5)

/// `(os, arch, ext)` of the engine's `kPluginOs`, `kPluginArch`, `kLibraryExt`.
pub fn plugin_platform() -> (&'static str, &'static str, &'static str) {
  let (os, ext) = if cfg!(target_os = "windows") {
    ("windows", ".dll")
  } else if cfg!(target_os = "macos") {
    ("macos", ".dylib")
  } else if cfg!(target_os = "linux") {
    ("linux", ".so")
  } else {
    ("unknown", ".so")
  };
  let arch = if cfg!(target_arch = "aarch64") {
    "arm64"
  } else if cfg!(target_arch = "x86_64") {
    "x64"
  } else {
    "x86"
  };
  (os, arch, ext)
}

/// `<addon>\bin\<os>\<arch>\<[plugin] name>.<ext>` when the addon has a plugin and a build for this platform.
pub fn plugin_library(dir: &Path, manifest: &ManifestInfo) -> Option<PathBuf> {
  if !manifest.has_plugin || manifest.plugin_name.trim().is_empty() {
    return None;
  }
  let (os, arch, ext) = plugin_platform();
  let path = dir.join("bin").join(os).join(arch).join(format!("{}{}", manifest.plugin_name.trim(), ext));
  path.is_file().then_some(path)
}

/// SHA-256 (64 lower-case hex) of the plugin library of an addon, `None` — no plugin or no build here.
pub fn plugin_hash(addon: &InstalledAddon) -> Option<String> {
  let library = plugin_library(&addon.dir, addon.manifest.as_ref()?)?;
  match crate::utils::hash::sha256_file(&library, None, None) {
    Ok(hash) => Some(hash.to_ascii_lowercase()),
    Err(e) => {
      log::warn!("addons: cannot hash {:?}: {:#}", library, e);
      None
    }
  }
}

/// The plugin keys the launcher writes for an addon of `trust` (E5):
/// - `first_party`: `plugin_sha256` = the hash of the library in the manifest of the game
///   ([`AddonsContext::first_party_plugin_hash`]; no library, or the hash is not known — the line goes, the engine
///   loads it unchecked); `plugin_consent` is not used;
/// - `index` (v1): its plugin never loads — both lines go;
/// - `local`: nothing here — `plugin_sha256` and `plugin_consent` are written together, only by the consent of the
///   player ([`record_plugin_consent`]).
fn plugin_values(trust: &str, hash: Option<&str>) -> Vec<(&'static str, String)> {
  match trust {
    TRUST_FIRST_PARTY => vec![(KEY_PLUGIN_SHA256, hash.unwrap_or_default().to_string())],
    TRUST_INDEX => vec![(KEY_PLUGIN_SHA256, String::new()), (KEY_PLUGIN_CONSENT, String::new())],
    _ => Vec::new(),
  }
}

/// The state of the plugin of an addon for the frontend: does it need the consent of the player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginState {
  /// The library of this platform (`None` — no build here).
  pub library: Option<String>,
  pub sha256: Option<String>,
  /// `trust = local`, listed: the engine loads the plugin only with `plugin_consent` equal to the library.
  pub needs_consent: bool,
  /// `plugin_consent` of the list matches the library now.
  pub consent_ok: bool,
}

pub fn plugin_state(addon: &InstalledAddon, trust: &str, inst: &Installation) -> Option<PluginState> {
  let manifest = addon.manifest.as_ref()?;
  if !manifest.has_plugin {
    return None;
  }
  let library = plugin_library(&addon.dir, manifest);
  let sha256 = library.as_ref().and_then(|_| plugin_hash(addon));
  let consent = inst.list.find(&addon.id).and_then(|e| e.get(KEY_PLUGIN_CONSENT)).map(str::to_ascii_lowercase);
  Some(PluginState {
    library: library.map(|p| p.to_string_lossy().into_owned()),
    needs_consent: trust == TRUST_LOCAL && addon.listed,
    consent_ok: sha256.is_some() && consent == sha256,
    sha256,
  })
}

// ---------------------------------------------------------------------------------------------------------------------
// The load order (§8.5)

#[derive(Debug, Clone)]
pub struct OrderItem {
  pub id: String,
  pub type_name: String,
  /// `depends` + `load_after`.
  pub before: Vec<String>,
  pub first_party: bool,
}

fn order_items(ctx: &AddonsContext, addons: &[&InstalledAddon]) -> Vec<OrderItem> {
  addons
    .iter()
    .map(|a| OrderItem {
      id: a.id.clone(),
      type_name: a.type_name().to_string(),
      before: a.before(),
      first_party: trust_of(ctx, a, &[]) == TRUST_FIRST_PARTY,
    })
    .collect()
}

/// Where a new addon goes: official ones on top; not above its `depends`/`load_after`, not below an addon that needs
/// it; inside that — by the rank of the type, the end of its group on a tie.
pub fn insert_position(items: &[OrderItem], new: &OrderItem) -> usize {
  let fp_end = items.iter().rposition(|i| i.first_party).map(|p| p + 1).unwrap_or(0);
  let mut lower = if new.first_party { 0 } else { fp_end };
  for dep in &new.before {
    if let Some(p) = items.iter().position(|i| i.id == *dep) {
      lower = lower.max(p + 1);
    }
  }
  let upper = items
    .iter()
    .position(|i| i.before.iter().any(|b| *b == new.id))
    .unwrap_or(items.len())
    .max(lower);
  if new.first_party {
    return fp_end.clamp(lower, upper);
  }
  let rank = cat::type_rank(&new.type_name);
  (lower..upper)
    .find(|&p| !items[p].first_party && cat::type_rank(&items[p].type_name) > rank)
    .unwrap_or(upper)
}

/// "Arrange automatically": official ones first, every addon after its `depends`/`load_after` (a cycle keeps the
/// order of the list), by the rank of the type, then the current order.
pub fn auto_order(items: &[OrderItem]) -> Vec<String> {
  let ids: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
  let mut left: Vec<usize> = (0..items.len()).collect();
  let mut placed: HashSet<&str> = HashSet::new();
  let mut out = Vec::with_capacity(items.len());
  while !left.is_empty() {
    let ready = |i: &usize| items[*i].before.iter().all(|b| !ids.contains(b.as_str()) || placed.contains(b.as_str()) || *b == items[*i].id);
    let key = |i: &usize| (!items[*i].first_party, cat::type_rank(&items[*i].type_name), *i);
    let pick = left.iter().copied().filter(|i| ready(i)).min_by_key(key).unwrap_or(left[0]);
    left.retain(|i| *i != pick);
    placed.insert(items[pick].id.as_str());
    out.push(items[pick].id.clone());
  }
  out
}

/// A manual order is allowed when nothing is above its dependency and the official addons stay on top.
pub fn check_order(items: &[OrderItem], order: &[String]) -> std::result::Result<(), String> {
  let pos = |id: &str| order.iter().position(|o| o == id);
  for item in items {
    let Some(p) = pos(&item.id) else { continue };
    for dep in &item.before {
      if pos(dep).is_some_and(|d| d > p) {
        return Err(format!("{} must load after {}", item.id, dep));
      }
    }
    if !item.first_party && items.iter().any(|o| o.first_party && pos(&o.id).is_some_and(|q| q > p)) {
      return Err(format!("{} cannot go above the official addons", item.id));
    }
  }
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// Writing the list

pub(crate) fn read_list_text(ctx: &AddonsContext) -> AResult<Option<Vec<u8>>> {
  match std::fs::read(&ctx.paths.addons_ltx) {
    Ok(bytes) => {
      addon_slots::check_addons_ltx(&bytes).map_err(|e| AddonError::new(ERR_LIST_BROKEN, e))?;
      Ok(Some(bytes))
    }
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(e) => Err(AddonError::new(ERR_LIST_BROKEN, format!("cannot read the file: {}", e))),
  }
}

pub(crate) fn write_list_text(ctx: &AddonsContext, old: Option<&[u8]>, new: &[u8]) -> AResult<bool> {
  if old == Some(new) {
    return Ok(false);
  }
  // The last net: every write of the list goes here (the operations refuse before they change anything)
  ensure_first_party_known(ctx)?;
  if let Some(parent) = ctx.paths.addons_ltx.parent() {
    std::fs::create_dir_all(parent).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  }
  crate::configs::atomic_write_bytes(&ctx.paths.addons_ltx, new).map_err(AddonError::io)?;
  Ok(true)
}

/// The keys of `[addon.<id>]` the launcher owns for an addon: `trust`, `catalog`, plugin keys (`enabled` is set by
/// the callers).
fn owned_values(ctx: &AddonsContext, addon: &InstalledAddon, revoked: &[String]) -> Vec<(&'static str, String)> {
  let trust = trust_of(ctx, addon, revoked);
  let mut values = vec![(KEY_TRUST, trust.to_string())];
  let catalog = addon
    .marker
    .as_ref()
    .filter(|m| m.source == SOURCE_INDEX && addon.in_addons_dir)
    .map(|m| m.catalog.clone())
    .unwrap_or_default();
  values.push((KEY_CATALOG, catalog));
  if let Some(path) = folder_path_value(ctx, addon) {
    values.push((KEY_PATH, path));
  }
  let hash = if trust == TRUST_FIRST_PARTY { ctx.first_party_plugin_hash(addon) } else { None };
  values.extend(plugin_values(trust, hash.as_deref()));
  values
}

/// `path` of a folder of `addons\` whose name is not its id (`addons\MyMod-main` with `id = my_mod`): without it the
/// engine looks for `<game addons>\<id>` (`LauncherEntryFolder`) and the addon fails. Relative to the game root as the
/// engine resolves it, absolute when the folder is elsewhere. `None` — the name is the id, or a `path` is written.
fn folder_path_value(ctx: &AddonsContext, addon: &InstalledAddon) -> Option<String> {
  if addon.explicit_path.is_some() || !addon.in_addons_dir {
    return None;
  }
  let name = addon.dir.file_name()?.to_string_lossy().into_owned();
  let same = if cfg!(windows) { name.eq_ignore_ascii_case(&addon.id) } else { name == addon.id };
  if same {
    return None;
  }
  let text = match addon.dir.strip_prefix(&ctx.paths.game_root) {
    Ok(rel) => rel.to_string_lossy().into_owned(),
    Err(_) => addon.dir.to_string_lossy().into_owned(),
  };
  // `;` and `//` start a comment of the engine's ltx: such a path cannot be written
  (!text.contains(';') && !text.contains("//")).then_some(text)
}

pub(crate) fn upsert(text: Option<&[u8]>, id: &str, values: &[(&'static str, String)]) -> Vec<u8> {
  let pairs: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
  addons_ltx::upsert_entry(text, id, &pairs)
}

/// The official addons of the list as the game has them now (with `first_party_addons` of the install known):
/// - every `first_party` one ([`trust_of`]: the marker `source = game`) listed gets `trust = first_party` and the
///   `plugin_sha256` of the manifest of the game (a patch of the game changes the DLL, and an old hash would make the
///   engine refuse it; a hash not known — the line goes);
/// - an official folder the list does not name yet (a patch brought it after the list was made) is added, enabled,
///   on top — else the engine leaves it off, and a required one (gw_release) breaks the game (R13);
/// - a section that says `trust = first_party` of an addon that is not (no marker `source = game`, not an official
///   id) gets the launcher's own `trust`, and its `plugin_sha256` goes unless the player agreed to the plugin.
///
/// Without `first_party_addons` (an older release) nothing is official and nothing is touched here.
pub(crate) fn refresh_first_party(ctx: &AddonsContext, text: Vec<u8>) -> Vec<u8> {
  if !ctx.first_party_known() {
    return text;
  }
  let inst = scan_text(ctx, &text);
  let mut out = text;
  let mut added: Vec<String> = Vec::new();
  for addon in &inst.addons {
    if addon.manifest.is_none() {
      continue;
    }
    let entry = inst.list.find(&addon.id);
    let says_first_party = entry.and_then(|e| e.get(KEY_TRUST)).is_some_and(|t| t.eq_ignore_ascii_case(TRUST_FIRST_PARTY));
    let trust = trust_of(ctx, addon, &[]);
    if trust != TRUST_FIRST_PARTY {
      if addon.listed && says_first_party {
        let mut values = owned_values(ctx, addon, &[]);
        if entry.and_then(|e| e.get(KEY_PLUGIN_CONSENT)).is_none() {
          values.push((KEY_PLUGIN_SHA256, String::new()));
        }
        out = upsert(Some(&out), &addon.id, &values);
        log::warn!("addons: {} said trust = first_party without the marker of the game, now {}", addon.id, trust);
      }
      continue;
    }
    if addon.listed {
      let mut values = Vec::new();
      if !says_first_party {
        values.push((KEY_TRUST, TRUST_FIRST_PARTY.to_string()));
      }
      values.extend(plugin_values(TRUST_FIRST_PARTY, ctx.first_party_plugin_hash(addon).as_deref()));
      out = upsert(Some(&out), &addon.id, &values);
    } else if addon.in_addons_dir {
      let mut values = vec![(KEY_ENABLED, "true".to_string())];
      values.extend(owned_values(ctx, addon, &[]));
      out = upsert(Some(&out), &addon.id, &values);
      added.push(addon.id.clone());
    }
  }
  if added.is_empty() {
    return out;
  }
  // The added ones go where §8.5 puts them (official ones on top), one by one
  let listed = scan_text(ctx, &out);
  let mut order: Vec<String> = listed.addons.iter().filter(|a| a.listed && !added.contains(&a.id)).map(|a| a.id.clone()).collect();
  for id in &added {
    let Some(me) = listed.find(id) else { continue };
    let placed: Vec<&InstalledAddon> = order.iter().filter_map(|o| listed.find(o)).collect();
    let at = insert_position(&order_items(ctx, &placed), &order_items(ctx, &[me])[0]);
    order.insert(at.min(order.len()), id.clone());
    log::info!("addons: the official addon {} was not in the list, added", id);
  }
  addons_ltx::reorder_entries(&out, &order).unwrap_or(out)
}

/// [`scan`] of a text not written yet (a section of a folder of development it adds is seen too).
fn scan_text(ctx: &AddonsContext, text: &[u8]) -> Installation {
  let list = addons_ltx::read_list(text);
  let mut inst = scan_entries(ctx, Installation { list_exists: true, list_damaged: false, list_error: None, list, addons: Vec::new() });
  for addon in inst.addons.iter_mut().filter(|a| !a.listed) {
    addon.enabled = false; // the text is a list: a folder it does not name is off
  }
  inst
}

/// A file that is no list yet (no file, or `[slots]`/`[conflicts]` only): the engine loads every folder now, so the
/// first list names all of them, enabled, in the automatic order — creating it must not switch anything off.
fn materialize(ctx: &AddonsContext, text: Option<Vec<u8>>, inst: &Installation, revoked: &[String]) -> Vec<u8> {
  let found: Vec<&InstalledAddon> = inst.addons.iter().filter(|a| a.manifest.is_some()).collect();
  let order = auto_order(&order_items(ctx, &found));
  let mut out = text;
  for id in &order {
    let addon = found.iter().find(|a| a.id == *id).expect("an ordered id");
    let mut values = vec![(KEY_ENABLED, "true".to_string())];
    values.extend(owned_values(ctx, addon, revoked));
    out = Some(upsert(out.as_deref(), id, &values));
  }
  match out {
    Some(text) => text,
    None => addons_ltx::edit_line(None, addons_ltx::LIST_SECTION, "format", addons_ltx::LIST_FORMAT).unwrap_or_default(),
  }
}

/// The current text as a list: materialized when it is not one.
pub(crate) fn list_text(ctx: &AddonsContext, revoked: &[String]) -> AResult<(Option<Vec<u8>>, Vec<u8>)> {
  let old = read_list_text(ctx)?;
  let is_list = old.as_deref().is_some_and(|t| addons_ltx::read_list(t).is_list);
  if is_list {
    let text = old.clone().expect("a list");
    return Ok((old, text));
  }
  let inst = scan(ctx);
  let text = materialize(ctx, old.clone(), &inst, revoked);
  Ok((old, text))
}

/// Puts `id` (its folder already in place) into the list: the owned keys, `enabled` for a new section, the position
/// of §8.5 (a section that is there keeps its place unless it is above a dependency).
pub(crate) fn put_into_list(ctx: &AddonsContext, id: &str, enable_new: bool, revoked: &[String]) -> AResult<()> {
  put_into_list_with(ctx, id, enable_new, revoked, &[])
}

/// [`put_into_list`] with `preset` written into the section first: `path` of a folder of development (§8.7) — the
/// folder is found only through it.
pub(crate) fn put_into_list_with(ctx: &AddonsContext, id: &str, enable_new: bool, revoked: &[String], preset: &[(&'static str, String)]) -> AResult<()> {
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  let (old, mut text) = list_text(ctx, revoked)?;
  let was_listed = addons_ltx::read_list(&text).find(id).is_some();
  if !preset.is_empty() {
    text = upsert(Some(&text), id, preset);
  }
  let inst = scan_text(ctx, &text);
  let addon = inst
    .find(id)
    .cloned()
    .ok_or_else(|| AddonError::new(ERR_NOT_INSTALLED, id))?;
  let mut values = owned_values(ctx, &addon, revoked);
  let is_new = !was_listed;
  if is_new {
    values.insert(0, (KEY_ENABLED, if enable_new { "true" } else { "false" }.to_string()));
  }
  let mut text = upsert(Some(&text), id, &values);

  let listed = scan_text(ctx, &text);
  let others: Vec<&InstalledAddon> = listed.addons.iter().filter(|a| a.listed && a.id != id).collect();
  let items = order_items(ctx, &others);
  let me = &order_items(ctx, &[listed.find(id).expect("just listed")])[0];
  let current: Vec<String> = listed.addons.iter().filter(|a| a.listed).map(|a| a.id.clone()).collect();
  let mut order: Vec<String> = others.iter().map(|a| a.id.clone()).collect();
  let at = if is_new {
    insert_position(&items, me)
  } else {
    let now = current.iter().position(|c| c == id).unwrap_or(0);
    // The others keep their order; it stays unless that puts it above a dependency
    let mut test = order.clone();
    test.insert(now.min(test.len()), id.to_string());
    let all = order_items(ctx, &listed.addons.iter().filter(|a| a.listed).collect::<Vec<_>>());
    if check_order(&all, &test).is_ok() { now.min(order.len()) } else { insert_position(&items, me) }
  };
  order.insert(at.min(order.len()), id.to_string());
  if let Some(next) = addons_ltx::reorder_entries(&text, &order) {
    text = next;
  }
  let text = refresh_first_party(ctx, text);
  write_list_text(ctx, old.as_deref(), &text)?;
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The plan (§8.3 step 1)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepAction {
  Install,
  Update,
  Downgrade,
  Reinstall,
  /// A dependency that is installed but switched off.
  Enable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
  pub id: String,
  pub version: String,
  pub from_version: Option<String>,
  pub action: StepAction,
  /// Installed because another addon of the plan needs it.
  pub dependency: bool,
  pub pinned: bool,
  pub compat: Option<Compat>,
  pub caps: Vec<String>,
  pub breaks_saves: bool,
  pub pre: bool,
  /// Bytes to download (the archives not in the cache yet).
  pub download_size: u64,
  pub unpacked_size: u64,
  pub source: String,
  /// [`step_fingerprint`]: what the player confirms of this step. The install takes the fingerprints of the plans it
  /// showed and refuses a step that is not one of them ([`check_confirmed`], `ADDONS_ERR_PLAN_CHANGED`, E3).
  pub fingerprint: String,
  #[serde(skip)]
  entry: Option<CatalogVersion>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
  pub steps: Vec<PlanStep>,
  pub warnings: Vec<AddonWarning>,
  pub download_size: u64,
  pub unpacked_size: u64,
}

#[derive(Debug, Clone, Default)]
pub struct PlanRequest {
  pub id: String,
  /// A version from `latest` or `history` (rollback); `None` — the newest compatible one.
  pub version: Option<String>,
  /// Pin the version (rollback): "update all" leaves it.
  pub pin: bool,
  /// The source to install from (11 §7.3, K10). `None` — the one the installed addon came from, else the first source
  /// of the order that lists it (the official one wins).
  pub source: Option<String>,
  /// "Change the source": an addon installed from another source is installed again from `source` (§7.3). Without
  /// it such a request is refused with [`ERR_OTHER_SOURCE`].
  pub switch_source: bool,
}

enum PlanFail {
  /// `(source, id)`.
  NeedHistory(String, String),
  Error(AddonError),
}

impl From<AddonError> for PlanFail {
  fn from(e: AddonError) -> Self {
    PlanFail::Error(e)
  }
}

struct Planner<'a> {
  ctx: &'a AddonsContext,
  catalogs: &'a dyn Catalogs,
  inst: &'a Installation,
  /// By [`history_key`].
  histories: &'a HashMap<String, Vec<CatalogVersion>>,
  steps: Vec<PlanStep>,
  visiting: Vec<String>,
  warnings: Vec<AddonWarning>,
  /// [`PlanRequest::source`], [`PlanRequest::switch_source`] (the root only).
  root_source: Option<String>,
  switch_source: bool,
}

impl<'a> Planner<'a> {
  fn versions_of(&self, source: &str, id: &str) -> Option<&Vec<CatalogVersion>> {
    self.histories.get(&history_key(source, id))
  }

  /// The source `id` is taken from (11 §7.3): the root — the one asked for, else the one it is installed from, else
  /// the first of the order that lists it; a dependency — the one it is installed from, else the source of the addon
  /// that needs it (`from`), then the official one, then the others in their order. An addon installed from a source
  /// that is off, removed or did not load is updated from nowhere else ([`ERR_SOURCE_UNAVAILABLE`]).
  fn source_for(&self, id: &str, root: bool, from: Option<&str>) -> std::result::Result<Option<&'a LoadedCatalog>, AddonError> {
    let catalogs: &'a dyn Catalogs = self.catalogs;
    let installed_from = self
      .inst
      .find(id)
      .filter(|a| a.in_addons_dir)
      .and_then(|a| a.marker.as_ref())
      .filter(|m| m.source == SOURCE_INDEX && m.id == id && !m.catalog.is_empty())
      .map(|m| m.catalog.clone());
    if root {
      if let Some(source) = &self.root_source {
        return match catalogs.get(source) {
          Some(c) => Ok(Some(c)),
          None => Err(AddonError::new(ERR_SOURCE_UNAVAILABLE, format!("{}: {}", source, id))),
        };
      }
    }
    if let Some(source) = installed_from {
      return match catalogs.get(&source) {
        // The root: refused below unless it is "Change the source"; a dependency is never taken from a moved source
        Some(c) if !root && self.inst.find(id).is_some_and(|a| a.source_moved(c)) => {
          Err(AddonError::new(ERR_SOURCE_MOVED, format!("{}: {} is installed from another address than {}", source, id, c.url)))
        }
        Some(c) => Ok(Some(c)),
        None => Err(AddonError::new(ERR_SOURCE_UNAVAILABLE, format!("{}: {} is installed from it", source, id))),
      };
    }
    if root {
      return Ok(catalogs.first_with(id));
    }
    let lists = |c: &&LoadedCatalog| c.index.find(id).is_some();
    Ok(from
      .and_then(|f| catalogs.get(f))
      .filter(lists)
      .or_else(|| catalogs.official().filter(lists))
      .or_else(|| catalogs.first_with(id)))
  }

  fn resolve(
    &mut self,
    id: &str,
    wanted: Option<&Dependency>,
    explicit: Option<&str>,
    root: bool,
    pin: bool,
    from: Option<&str>,
  ) -> std::result::Result<(), PlanFail> {
    if let Some(step) = self.steps.iter().find(|s| s.id == id) {
      if wanted.is_some_and(|d| !d.accepts(&step.version)) {
        let text = wanted.map(|d| d.text.clone()).unwrap_or_default();
        return Err(AddonError::new(ERR_MISSING_DEPENDENCY, format!("{} (the plan has {} {})", text, id, step.version)).into());
      }
      return Ok(());
    }
    if self.visiting.iter().any(|v| v == id) {
      return Err(AddonError::new(ERR_DEPENDENCY_CYCLE, format!("{} -> {}", self.visiting.join(" -> "), id)).into());
    }
    let installed = self.inst.find(id).filter(|a| a.manifest.is_some());
    if !root {
      if let Some(a) = installed {
        let have = a.version().unwrap_or_default();
        if wanted.is_none_or(|d| d.accepts(have)) {
          if !a.enabled {
            self.steps.push(PlanStep {
              id: id.to_string(),
              version: have.to_string(),
              from_version: Some(have.to_string()),
              action: StepAction::Enable,
              dependency: true,
              pinned: false,
              compat: None,
              caps: Vec::new(),
              breaks_saves: false,
              pre: false,
              download_size: 0,
              unpacked_size: 0,
              source: String::new(),
              fingerprint: String::new(),
              entry: None,
            });
          }
          return Ok(());
        }
        if !installed_from_a_catalog(a) {
          let text = wanted.map(|d| d.text.clone()).unwrap_or_default();
          return Err(AddonError::new(ERR_MISSING_DEPENDENCY, format!("{} (installed locally: {} {})", text, id, have)).into());
        }
      }
    }
    let catalog = match self.source_for(id, root, from) {
      Ok(c) => c,
      Err(e) if !root => {
        let text = wanted.map(|d| d.text.clone()).unwrap_or_else(|| id.to_string());
        return Err(AddonError::new(ERR_MISSING_DEPENDENCY, format!("{} ({}: {})", text, e.code, e.detail)).into());
      }
      Err(e) => return Err(e.into()),
    };
    let Some((catalog, addon)) = catalog.and_then(|c| c.index.find(id).map(|a| (c, a))) else {
      return Err(match wanted {
        Some(d) if !root => AddonError::new(ERR_MISSING_DEPENDENCY, d.text.clone()),
        _ => AddonError::new(ERR_NOT_IN_CATALOG, id),
      }
      .into());
    };
    let source = catalog.source_id().to_string();
    match addon.status.as_str() {
      "revoked" => return Err(AddonError::new(ERR_REVOKED, id).into()),
      "blocked" => return Err(AddonError::new(ERR_BLOCKED, id).into()),
      _ => {}
    }
    if root {
      if let Some(a) = installed.or_else(|| self.inst.find(id)).filter(|a| a.dir.exists()) {
        if !a.bound_to(catalog) {
          if installed_from_a_catalog(a) {
            // §7.3: one install of an id, bound to its source; "Change the source" is a reinstall the player asks for.
            // The same id at another address (decision 61/1) is another source too
            if !self.switch_source {
              let (theirs, their_url) = a.marker.as_ref().map(|m| (m.catalog.clone(), m.catalog_url.clone())).unwrap_or_default();
              if a.from_catalog(&source) {
                return Err(AddonError::new(ERR_SOURCE_MOVED, format!("{}: installed from {} ({}), the source is at {} now", id, source, their_url, catalog.url)).into());
              }
              return Err(AddonError::new(ERR_OTHER_SOURCE, format!("{}: installed from {}, asked from {}", id, theirs, source)).into());
            }
          } else {
            let code = if trust_of(self.ctx, a, &[]) == TRUST_FIRST_PARTY { ERR_FIRST_PARTY } else { ERR_LOCAL_EXISTS };
            return Err(AddonError::new(code, format!("{}: {}", id, a.dir.display())).into());
          }
        }
      }
    }

    let engine = self.ctx.engine_api;
    let game = self.ctx.game_release.as_ref();
    let entry: CatalogVersion = match explicit {
      Some(v) => {
        let found = addon.latest.iter().find(|e| e.v == v).or_else(|| self.versions_of(&source, id).and_then(|h| h.iter().find(|e| e.v == v)));
        let Some(found) = found else {
          if self.versions_of(&source, id).is_none() {
            return Err(PlanFail::NeedHistory(source.clone(), id.to_string()));
          }
          return Err(AddonError::new(ERR_VERSION_NOT_FOUND, format!("{} {}", id, v)).into());
        };
        if found.yanked {
          return Err(AddonError::new(ERR_YANKED, format!("{} {}", id, v)).into());
        }
        let compat = cat::version_compat(found, engine, game);
        if !compat.installable() {
          return Err(AddonError::new(ERR_INCOMPATIBLE, format!("{} {}: {:?}", id, v, compat)).into());
        }
        found.clone()
      }
      None => {
        let beta = self.ctx.allow_beta;
        let index = &catalog.index;
        let from_latest = pick_version(index, &addon.latest, engine, game, beta, wanted);
        // A newer version of `latest` passed over may hide a fitting older one of its major in the history
        let hidden = latest_hides(index, addon, from_latest, engine, game, beta, wanted);
        match from_latest.filter(|_| !hidden) {
          Some(v) => v.clone(),
          None => match self.versions_of(&source, id) {
            None => return Err(PlanFail::NeedHistory(source.clone(), id.to_string())),
            Some(history) => match pick_version(index, history.iter().chain(addon.latest.iter()), engine, game, beta, wanted) {
              Some(v) => v.clone(),
              None => {
                let why = wanted.map(|d| d.text.clone()).unwrap_or_else(|| id.to_string());
                let api = engine.map(|e| e.to_string()).unwrap_or_else(|| "?".into());
                let release = game.map(|g| g.tag.as_str()).unwrap_or("?");
                return Err(AddonError::new(ERR_NO_COMPATIBLE_VERSION, format!("{} (Addons API {}, game {})", why, api, release)).into());
              }
            },
          },
        }
      }
    };
    if catalog.index.is_revoked_id(id) {
      return Err(AddonError::new(ERR_REVOKED, format!("{}: revoked_ids of {}", id, catalog.source_id())).into());
    }
    if let Some(a) = entry.assets.iter().find(|a| catalog.index.is_revoked_sha(&a.sha256)) {
      return Err(AddonError::new(ERR_REVOKED, format!("{} {}: {}", id, entry.v, a.name)).into());
    }

    let have = installed.and_then(|a| a.version()).map(str::to_string);
    // "Change the source" installs the same version again from the other source
    let switching = root && installed.is_some_and(|a| !a.bound_to(catalog));
    if root && explicit.is_none() && !switching && have.as_deref() == Some(entry.v.as_str()) {
      // Already the newest: nothing to install, the dependencies are still checked (and switched on)
      self.visiting.push(id.to_string());
      for dep in cat::parse_depends(&entry.depends).unwrap_or_default() {
        self.resolve(&dep.id, Some(&dep), None, false, false, Some(&source))?;
      }
      self.visiting.pop();
      return Ok(());
    }

    // conflicts: its own, and those of the enabled addons that name it
    let new_version = entry.v.clone();
    for c in cat::parse_depends(&entry.conflicts).unwrap_or_default() {
      let clash = self
        .inst
        .addons
        .iter()
        .find(|a| a.enabled && a.id == c.id && c.accepts(a.version().unwrap_or_default()))
        .map(|a| a.id.clone())
        .or_else(|| self.steps.iter().find(|s| s.id == c.id && c.accepts(&s.version)).map(|s| s.id.clone()));
      if let Some(other) = clash {
        return Err(AddonError::new(ERR_CONFLICT, format!("{} {} conflicts with {} ({})", id, new_version, other, c.text)).into());
      }
    }
    for a in self.inst.addons.iter().filter(|a| a.enabled && a.id != id) {
      let theirs = a.manifest.as_ref().and_then(|m| cat::parse_depends(&m.conflicts).ok()).unwrap_or_default();
      if let Some(c) = theirs.iter().find(|c| c.id == id && c.accepts(&new_version)) {
        return Err(AddonError::new(ERR_CONFLICT, format!("{} conflicts with {} {} ({})", a.id, id, new_version, c.text)).into());
      }
    }

    self.visiting.push(id.to_string());
    let deps = cat::parse_depends(&entry.depends).map_err(|e| AddonError::new(ERR_PACKAGE, format!("{} {}: depends: {}", id, entry.v, e)))?;
    for dep in deps {
      self.resolve(&dep.id, Some(&dep), None, false, false, Some(&source))?;
    }
    self.visiting.pop();

    let action = match have.as_deref() {
      None => StepAction::Install,
      Some(h) => match cat::cmp_versions(&entry.v, h) {
        std::cmp::Ordering::Greater => StepAction::Update,
        std::cmp::Ordering::Less => StepAction::Downgrade,
        std::cmp::Ordering::Equal => StepAction::Reinstall,
      },
    };
    let compat = cat::version_compat(&entry, engine, game);
    // The grey marks of the API and of the release apart: one result may hide the other
    match cat::version_api_compat(&entry, engine) {
      Compat::Unknown => self.warnings.push(AddonWarning::new("compatUnknown", id, entry.v.clone())),
      Compat::EngineUnknown => self.warnings.push(AddonWarning::new("engineApiUnknown", id, entry.v.clone())),
      _ => {}
    }
    if cat::games_compat(&entry.games, game) == Some(Compat::GameUnknown) {
      self.warnings.push(AddonWarning::new("gameUnknown", id, entry.games.clone()));
    }
    if entry.breaks_saves {
      self.warnings.push(AddonWarning::new("breaksSaves", id, entry.v.clone()));
    }
    if entry.pre {
      self.warnings.push(AddonWarning::new("prerelease", id, entry.v.clone()));
    }
    if !entry.caps.is_empty() {
      self.warnings.push(AddonWarning::new("capabilities", id, entry.caps.join(", ")));
    }
    if !catalog.official {
      self.warnings.push(AddonWarning::new("thirdPartySource", id, source.clone()));
    }
    let download_size = entry
      .assets
      .iter()
      .filter(|a| !cached_ok_quick(&archive_path(self.ctx, id, &entry.v, &a.name), a))
      .map(|a| a.size)
      .sum();
    self.steps.push(PlanStep {
      id: id.to_string(),
      version: entry.v.clone(),
      from_version: have,
      action,
      dependency: !root,
      pinned: root && pin,
      compat: Some(compat),
      caps: entry.caps.clone(),
      breaks_saves: entry.breaks_saves,
      pre: entry.pre,
      download_size,
      unpacked_size: entry.size,
      source,
      fingerprint: String::new(),
      entry: Some(entry),
    });
    Ok(())
  }
}

/// A version is offered when [`cat::select_version`] takes it and none of its archives is revoked (`revoked_sha256`).
fn pick_version<'a>(
  index: &CatalogIndex,
  versions: impl IntoIterator<Item = &'a CatalogVersion>,
  engine: Option<ApiVersion>,
  game: Option<&cat::GameRelease>,
  allow_beta: bool,
  wanted: Option<&Dependency>,
) -> Option<&'a CatalogVersion> {
  let not_revoked = versions.into_iter().filter(|v| !v.assets.iter().any(|a| index.is_revoked_sha(&a.sha256)));
  cat::select_version(not_revoked, engine, game, allow_beta, wanted)
}

/// [`cat::latest_may_hide`], and a newer version of `latest` whose archive is revoked: an older one of the history
/// may fit then.
fn latest_hides(
  index: &CatalogIndex,
  addon: &cat::CatalogAddon,
  chosen: Option<&CatalogVersion>,
  engine: Option<ApiVersion>,
  game: Option<&cat::GameRelease>,
  allow_beta: bool,
  wanted: Option<&Dependency>,
) -> bool {
  let revoked_newer = addon.latest.iter().any(|v| {
    !v.yanked
      && (allow_beta || !v.pre)
      && chosen.is_none_or(|c| cat::cmp_versions(&v.v, &c.v) == std::cmp::Ordering::Greater)
      && v.assets.iter().any(|a| index.is_revoked_sha(&a.sha256))
  });
  revoked_newer || cat::latest_may_hide(&addon.latest, chosen, engine, game, allow_beta, wanted)
}

/// The version an install of `addon` would take now (the planner's choice without dependents' conditions): nothing
/// for a `blocked` / `revoked` addon; `latest`, unless it may hide a fitting older version — then `latest` and the
/// `history` (when it is not loaded, `latest` alone: [`needs_history`] says which to load).
pub fn recommended_version<'a>(
  index: &CatalogIndex,
  addon: &'a cat::CatalogAddon,
  history: Option<&'a [CatalogVersion]>,
  engine: Option<ApiVersion>,
  game: Option<&cat::GameRelease>,
  allow_beta: bool,
) -> Option<&'a CatalogVersion> {
  if addon.status != "listed" {
    return None;
  }
  let from_latest = pick_version(index, &addon.latest, engine, game, allow_beta, None);
  if !latest_hides(index, addon, from_latest, engine, game, allow_beta, None) {
    return from_latest;
  }
  match history {
    Some(history) => pick_version(index, history.iter().chain(addon.latest.iter()), engine, game, allow_beta, None),
    None => from_latest,
  }
}

/// [`recommended_version`] of `addon` depends on its `history`.
pub fn needs_history(index: &CatalogIndex, addon: &cat::CatalogAddon, engine: Option<ApiVersion>, game: Option<&cat::GameRelease>, allow_beta: bool) -> bool {
  addon.status == "listed"
    && latest_hides(index, addon, pick_version(index, &addon.latest, engine, game, allow_beta, None), engine, game, allow_beta, None)
}

/// The steps in order (dependencies first). Fetches the `history` of an addon only when `latest` does not have the
/// wanted version.
/// `catalogs` — one catalog or the enabled sources in their order (11 §7.3): every step names its source
/// ([`PlanStep::source`]).
/// What the player confirms of a step: the addon, its version, its source, the archives (sha256), the capabilities and
/// `breaks_saves` — a SHA-256 of them (hex). The action is not in it: after an earlier entry of "update all" a dependency
/// the dialog showed may be installed already and the step changes or goes, which is no new thing to confirm.
pub fn step_fingerprint(step: &PlanStep) -> String {
  use sha2::{Digest, Sha256};
  let mut caps = step.caps.clone();
  caps.sort();
  let assets: Vec<String> = step
    .entry
    .as_ref()
    .map(|e| e.assets.iter().map(|a| a.sha256.to_ascii_lowercase()).collect())
    .unwrap_or_default();
  let text = format!(
    "{}\n{}\n{}\n{}\n{}\n{}",
    step.id,
    step.version,
    step.source,
    assets.join(","),
    caps.join(","),
    step.breaks_saves
  );
  Sha256::digest(text.as_bytes()).iter().map(|b| format!("{:02x}", b)).collect()
}

/// E3: every step of `plan` (built again at the click) is one the dialog showed (`confirmed`: the fingerprints of the
/// plans it showed). `None` — the caller showed no plan (no check).
pub fn check_confirmed(plan: &InstallPlan, confirmed: Option<&[String]>) -> AResult<()> {
  let Some(confirmed) = confirmed else { return Ok(()) };
  if let Some(step) = plan.steps.iter().find(|s| !confirmed.iter().any(|c| c.eq_ignore_ascii_case(&s.fingerprint))) {
    log::warn!("addons: the plan of {} changed since the dialog: {} {} from {} was not shown", plan.steps.last().map(|s| s.id.as_str()).unwrap_or(""), step.id, step.version, step.source);
    return Err(AddonError::new(ERR_PLAN_CHANGED, format!("{} {} ({})", step.id, step.version, step.source)));
  }
  Ok(())
}

pub async fn plan_install(http: &dyn CatalogHttp, ctx: &AddonsContext, catalogs: impl Catalogs, inst: &Installation, req: &PlanRequest) -> AResult<InstallPlan> {
  let catalogs: &dyn Catalogs = &catalogs;
  if !cat::is_valid_id(&req.id) {
    return Err(AddonError::new(ERR_NOT_IN_CATALOG, req.id.clone()));
  }
  // An install writes the list: refused before the player looks at a plan that cannot run
  ensure_first_party_known(ctx)?;
  let mut histories: HashMap<String, Vec<CatalogVersion>> = HashMap::new();
  for _ in 0..64 {
    let mut planner = Planner {
      ctx,
      catalogs,
      inst,
      histories: &histories,
      steps: Vec::new(),
      visiting: Vec::new(),
      warnings: Vec::new(),
      root_source: req.source.clone().filter(|s| !s.is_empty()),
      switch_source: req.switch_source,
    };
    match planner.resolve(&req.id, None, req.version.as_deref(), true, req.pin, None) {
      Ok(()) => {
        for step in planner.steps.iter_mut() {
          step.fingerprint = step_fingerprint(step);
        }
        let download_size = planner.steps.iter().map(|s| s.download_size).sum();
        let unpacked_size = planner.steps.iter().map(|s| s.unpacked_size).sum();
        return Ok(InstallPlan {
          steps: planner.steps,
          warnings: planner.warnings,
          download_size,
          unpacked_size,
        });
      }
      Err(PlanFail::Error(e)) => return Err(e),
      Err(PlanFail::NeedHistory(source, id)) => {
        let catalog = catalogs.get(&source).ok_or_else(|| AddonError::new(ERR_SOURCE_UNAVAILABLE, source.clone()))?;
        let list = load_history(http, ctx, catalog, &id).await?;
        histories.insert(history_key(&source, &id), list);
      }
    }
  }
  Err(AddonError::new(ERR_DEPENDENCY_CYCLE, req.id.clone()))
}

// ---------------------------------------------------------------------------------------------------------------------
// The install (§8.3 steps 3-7)

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
  pub id: String,
  pub version: String,
  /// `download` | `verify` | `extract` | `install`.
  pub stage: &'static str,
  pub file: String,
  pub done: u64,
  pub total: u64,
}

pub type ProgressFn<'a> = &'a (dyn Fn(ProgressEvent) + Send + Sync);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
  pub id: String,
  pub version: String,
  pub action: StepAction,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
  pub done: Vec<StepResult>,
  pub warnings: Vec<AddonWarning>,
}

fn is_plain_name(name: &str) -> bool {
  !name.is_empty() && name != "." && name != ".." && !name.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
}

pub(crate) fn archive_path(ctx: &AddonsContext, id: &str, version: &str, name: &str) -> PathBuf {
  ctx.cache_dir.join(id).join(version).join(name)
}

/// The archive is in the cache with its size (the sha256 is checked before use).
fn cached_ok_quick(path: &Path, asset: &CatalogAsset) -> bool {
  std::fs::metadata(path).is_ok_and(|m| m.len() == asset.size)
}

async fn verify(path: &Path, asset: &CatalogAsset) -> std::result::Result<(), String> {
  use crate::service::download_worker::{verify_downloaded_file, VerifyResult};
  match verify_downloaded_file(path, asset.size, Some(&asset.sha256)).await {
    Ok(VerifyResult::Ok) => Ok(()),
    Ok(VerifyResult::Skipped) => Err("no sha256".into()),
    Ok(VerifyResult::SizeMismatch { expected, actual }) => Err(format!("size {} instead of {}", actual, expected)),
    Ok(VerifyResult::HashMismatch { expected, actual }) => Err(format!("sha256 {} instead of {}", actual, expected)),
    Err(e) => Err(format!("{:#}", e)),
  }
}

/// Every archive of the version in the cache, checked by size and sha256 (a cached one that fails is downloaded
/// again; the main address first, then the mirrors).
async fn fetch_archives(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, step: &PlanStep, entry: &CatalogVersion, progress: ProgressFn<'_>) -> AResult<Vec<PathBuf>> {
  let addon = catalog.index.find(&step.id).ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, step.id.clone()))?;
  let mut out = Vec::new();
  for asset in &entry.assets {
    if !is_plain_name(&asset.name) {
      return Err(AddonError::new(ERR_PACKAGE, format!("asset name '{}'", asset.name)));
    }
    if catalog.index.is_revoked_sha(&asset.sha256) {
      return Err(AddonError::new(ERR_REVOKED, format!("{} {}: {}", step.id, step.version, asset.name)));
    }
    let path = archive_path(ctx, &step.id, &step.version, &asset.name);
    if path.is_file() {
      progress(ProgressEvent { id: step.id.clone(), version: step.version.clone(), stage: "verify", file: asset.name.clone(), done: 0, total: asset.size });
      if verify(&path, asset).await.is_ok() {
        out.push(path);
        continue;
      }
      let _ = std::fs::remove_file(&path);
    }
    if let Some(parent) = path.parent() {
      std::fs::create_dir_all(parent).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", parent.display(), e)))?;
    }
    // A shutdown may leave a complete .part just before the rename.
    // Check it before asking a server for an empty range (HTTP 416).
    let part = part_path(&path);
    if tokio::fs::metadata(&part).await.is_ok_and(|m| m.len() >= asset.size) {
      if verify(&part, asset).await.is_ok() {
        tokio::fs::rename(&part, &path).await.map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
        out.push(path);
        continue;
      }
      tokio::fs::remove_file(&part).await.map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
    }
    let mut last = String::new();
    let mut code = ERR_DOWNLOAD;
    let mut ok = false;
    let urls = cat::asset_urls(&catalog.index, addon, entry, asset);
    // A transfer can resume inside download(), even on a fresh install.
    // Prefer the next mirror. With a single source, allow one clean retry.
    let mut clean_retry = urls.len() == 1;
    'sources: for url in urls {
      let report = |done: u64, total: u64| {
        progress(ProgressEvent { id: step.id.clone(), version: step.version.clone(), stage: "download", file: asset.name.clone(), done, total: total.max(asset.size) })
      };
      loop {
        match http.download(&url, &path, asset.size.saturating_add(DOWNLOAD_SLACK_BYTES), &report).await {
          Err(e) => {
            last = format!("{}: {:#}", url, e);
            code = ERR_DOWNLOAD;
          }
          Ok(()) => match verify(&path, asset).await {
            Ok(()) => {
              ok = true;
              break 'sources;
            }
            Err(why) => {
              tokio::fs::remove_file(&path).await.map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
              last = format!("{}: {}", asset.name, why);
              code = ERR_CHECKSUM;
              if clean_retry {
                clean_retry = false;
                log::warn!("addons: {}, retrying once from byte zero", last);
                continue;
              }
            }
          },
        }
        break;
      }
      log::warn!("addons: {}", last);
    }
    if !ok {
      return Err(AddonError::new(code, last));
    }
    out.push(path);
  }
  Ok(out)
}

/// Files of the package for the marker: from `files/<id>/<ver>.json`, else the unpacked folder.
pub(crate) fn walk_files(dir: &Path) -> Vec<PackageFile> {
  let mut out = Vec::new();
  for entry in walkdir::WalkDir::new(dir).into_iter().flatten() {
    if !entry.file_type().is_file() {
      continue;
    }
    let Ok(rel) = entry.path().strip_prefix(dir) else { continue };
    let rel = rel.to_string_lossy().replace('\\', "/");
    if rel == MARKER_FILE || rel.starts_with(".gw_merge/") {
      continue;
    }
    out.push(PackageFile { path: rel, size: entry.metadata().map(|m| m.len()).unwrap_or(0) });
  }
  out.sort_by(|a, b| a.path.cmp(&b.path));
  out
}

/// `<ver>.json`, `<ver>.merge.json` and the recomputed delta when the `algo` differs (15 §7.3) -> `delta.json` of the
/// staging folder. A broken delta is a warning, the addon is installed without it.
async fn install_delta_of(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, step: &PlanStep, entry: &CatalogVersion, staging: &Path) -> AResult<(Option<Vec<PackageFile>>, Vec<AddonWarning>)> {
  let index = &catalog.index;
  let version_url = cat::index_file_url(index, &format!("files/{}/{}.json", step.id, step.version));
  let version_json = match http.get(&version_url, MAX_CATALOG_FILE_BYTES).await {
    Ok(Some(bytes)) => Some(bytes),
    Ok(None) => None,
    Err(e) => {
      log::warn!("addons: {}: {:#}", version_url, e);
      None
    }
  };
  let files = version_json.as_deref().and_then(cat::parse_version_files).map(|v| v.files);
  let (merge, recomputed) = match version_json.as_deref().map(merge_delta::merge_reference) {
    Some(Ok(Some(reference))) => {
      // The delta has its size in the reference; a recomputed one is about as big
      let merge_cap = if reference.size > 0 { reference.size.saturating_add(DOWNLOAD_SLACK_BYTES) } else { MAX_CATALOG_FILE_BYTES };
      let merge = http.get(&cat::index_file_url(index, &merge_delta::merge_catalog_path(&step.id, &reference.file)), merge_cap).await.ok().flatten();
      let recomputed = if reference.algo != ctx.engine_algo {
        let url = cat::index_file_url(index, &merge_delta::recomputed_catalog_path(&step.id, &step.version, &ctx.engine_algo));
        http.get(&url, merge_cap.max(MAX_CATALOG_FILE_BYTES)).await.ok().flatten()
      } else {
        None
      };
      (merge, recomputed)
    }
    _ => (None, None),
  };
  // No <ver>.json: a version without a delta passes "{}" (no warning), one with a delta the empty text (badVersionJson)
  let version_bytes: Vec<u8> = match version_json {
    Some(bytes) => bytes,
    None if entry.merge_files > 0 => Vec::new(),
    None => b"{}".to_vec(),
  };
  let outcome = merge_delta::install_delta(staging, &version_bytes, merge.as_deref(), recomputed.as_deref(), &ctx.engine_algo).map_err(AddonError::io)?;
  let warnings = outcome
    .warnings
    .iter()
    .map(|w| AddonWarning { id: w.id.clone(), addon: step.id.clone(), detail: w.detail.clone() })
    .collect();
  Ok((files, warnings))
}

pub(crate) fn remove_dir_if_empty(dir: &Path) {
  let _ = std::fs::remove_dir(dir);
}

pub(crate) fn check_space(ctx: &AddonsContext, need: u64) -> AResult<()> {
  let mut probe = ctx.paths.addons_dir.clone();
  while !probe.exists() {
    if !probe.pop() {
      return Ok(());
    }
  }
  match fs4::available_space(&probe) {
    Ok(free) if free < need => Err(AddonError::new(ERR_DISK_SPACE, format!("{} bytes needed, {} free on {}", need, free, probe.display()))),
    _ => Ok(()),
  }
}

/// Downloads, unpacks into `.staging`, writes the delta and the marker, swaps the folder through `.trash` and puts
/// the addon into the list. A failure before the swap leaves the installed version as it was.
async fn install_step(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, revoked: &[String], step: &PlanStep, progress: ProgressFn<'_>) -> AResult<Vec<AddonWarning>> {
  let entry = step.entry.as_ref().ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, step.id.clone()))?;
  let addon = catalog.index.find(&step.id).ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, step.id.clone()))?;
  read_list_text(ctx)?; // a list the engine ignores is refused before anything changes
  ensure_replaceable(ctx, &step.id)?;
  check_space(ctx, step.download_size + entry.size)?;
  let archives = fetch_archives(http, ctx, catalog, step, entry, progress).await?;
  let declared = check_package(&archives, entry.size).map_err(|e| AddonError::new(ERR_PACKAGE, format!("{}: {}", step.id, e)))?;

  let staging_root = ctx.paths.addons_dir.join(STAGING_DIR);
  let staging = staging_root.join(format!("{}-{}", step.id, step.version));
  let _ = std::fs::remove_dir_all(&staging);
  std::fs::create_dir_all(&staging).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", staging.display(), e)))?;
  let result = stage_and_swap(http, ctx, catalog, step, entry, addon, &archives, &declared, &staging, progress, revoked).await;
  if staging.exists() {
    let _ = std::fs::remove_dir_all(&staging);
  }
  remove_dir_if_empty(&staging_root);
  result
}

#[allow(clippy::too_many_arguments)]
async fn stage_and_swap(
  http: &dyn CatalogHttp,
  ctx: &AddonsContext,
  catalog: &LoadedCatalog,
  step: &PlanStep,
  entry: &CatalogVersion,
  addon: &cat::CatalogAddon,
  archives: &[PathBuf],
  declared: &[u64],
  staging: &Path,
  progress: ProgressFn<'_>,
  revoked: &[String],
) -> AResult<Vec<AddonWarning>> {
  for (i, archive) in archives.iter().enumerate() {
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    progress(ProgressEvent { id: step.id.clone(), version: step.version.clone(), stage: "extract", file: name.clone(), done: i as u64, total: archives.len() as u64 });
    let (archive, to, id) = (archive.clone(), staging.to_path_buf(), step.id.clone());
    // E1: the sizes in the headers are no limit for deflate (a zip bomb lies about them); the bytes actually written
    // stop at what this archive declares (`check_package` checked that sum against the index)
    let cap = declared.get(i).copied().unwrap_or(0);
    tokio::task::spawn_blocking(move || {
      let unpacker = super::unpack::ServiceUnpacker::new(|_: &str, _: &str, _: usize, _: usize| {});
      unpacker.extract_zip_capped(&id, &name, &archive, &to, cap).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| AddonError::new(ERR_IO, e.to_string()))?
    .map_err(|e| AddonError::new(ERR_PACKAGE, format!("{}: {}", step.id, e)))?;
  }
  let manifest = addon_slots::read_manifest_info(staging).map_err(|e| AddonError::new(ERR_PACKAGE, format!("{}: {}", step.id, e)))?;
  // The catalog requires `[addon] type` (a local addon without it is content, as the engine takes it)
  if !manifest.type_declared {
    return Err(AddonError::new(ERR_PACKAGE, format!("{}: {}", step.id, addon_slots::NO_TYPE_REASON)));
  }
  if manifest.id != step.id || manifest.version != step.version {
    return Err(AddonError::new(
      ERR_PACKAGE,
      format!("the package is {} {}, the catalog says {} {}", manifest.id, manifest.version, step.id, step.version),
    ));
  }
  let (files, warnings) = install_delta_of(http, ctx, catalog, step, entry, staging).await?;
  let marker = Marker {
    schema: MARKER_SCHEMA,
    id: step.id.clone(),
    source: SOURCE_INDEX.to_string(),
    catalog: catalog.source_id().to_string(),
    catalog_url: catalog.url.clone(),
    repo: addon.repo.clone(),
    version: step.version.clone(),
    installed_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    pinned: step.pinned,
    assets: entry.assets.iter().map(|a| MarkerAsset { name: a.name.clone(), sha256: a.sha256.to_ascii_lowercase() }).collect(),
    files: files.unwrap_or_else(|| walk_files(staging)),
    location: marker_location(ctx, &step.id),
  };
  let json = serde_json::to_vec_pretty(&marker).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  std::fs::write(staging.join(MARKER_FILE), json).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;

  progress(ProgressEvent { id: step.id.clone(), version: step.version.clone(), stage: "install", file: String::new(), done: 0, total: 1 });
  swap_into_place_by(ctx, &step.id, staging, &[SOURCE_INDEX], revoked).map(|mut w| {
    w.splice(0..0, warnings);
    w
  })
}

/// `addons\<id>` may be replaced by an install of the catalog: it is not there, or it is the launcher's own install of
/// that id (the marker). A folder of the player that only has the name (another id in its `addon.ltx`, no manifest,
/// no marker) is never moved or deleted.
fn ensure_replaceable(ctx: &AddonsContext, id: &str) -> AResult<()> {
  ensure_replaceable_by(ctx, id, &[SOURCE_INDEX])
}

/// [`ensure_replaceable`] for the marker sources `sources` (an install from a file replaces the launcher's own
/// installs of the id: `index`, `zip`, `local`; never `game`, never a folder without a marker).
pub(crate) fn ensure_replaceable_by(ctx: &AddonsContext, id: &str, sources: &[&str]) -> AResult<()> {
  let target = ctx.paths.addons_dir.join(id);
  if std::fs::symlink_metadata(&target).is_err() {
    return Ok(());
  }
  match read_marker(&target) {
    Some(m) if m.id == id && sources.contains(&m.source.as_str()) && m.source != SOURCE_GAME && target.is_dir() => Ok(()),
    _ => Err(AddonError::new(ERR_LOCAL_EXISTS, format!("{}: {}", id, target.display()))),
  }
}

/// `.trash\<id>-old`: the installed version during a swap; `.trash\<id>-removed`: an addon being removed. The names
/// carry only the id (a version of `addon.ltx` is the player's text) and are read back by [`recover_interrupted`].
const TRASH_OLD_SUFFIX: &str = "-old";
const TRASH_REMOVED_SUFFIX: &str = "-removed";
/// `.trash\<id>-old.done`: the swap of `<id>` is done, its `-old` could not be deleted (a file held by an antivirus) —
/// [`recover_interrupted`] deletes it, never puts it back (E9).
const TRASH_DONE_SUFFIX: &str = ".done";

/// The archives of a version before they are unpacked (their sha256 is checked already): every entry has a safe path
/// (`enclosed_name`) with names Windows can create ([`super::unpack::is_portable_path`]: no reserved device name, no
/// `:` of a stream, no trailing dot or blank, no control character — such an entry would be skipped by the unpack and
/// the install would "succeed" without it, E6), no two files differ only by case (one would overwrite the other on
/// Windows, also across the parts), and the unpacked sizes they declare fit the size of the version in the index (a
/// zip bomb). The unpacked size each archive declares, in their order: the cap of the bytes the unpack may write
/// (`extract_zip_capped`, E1).
pub(crate) fn check_package(archives: &[PathBuf], unpacked_size: u64) -> std::result::Result<Vec<u64>, String> {
  let mut seen: HashSet<String> = HashSet::new();
  let mut total: u64 = 0;
  let mut declared = Vec::with_capacity(archives.len());
  for path in archives {
    let mut own: u64 = 0;
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {}", path.display(), e))?;
    for i in 0..zip.len() {
      let entry = zip.by_index_raw(i).map_err(|e| format!("{}: {}", path.display(), e))?;
      let Some(name) = entry.enclosed_name() else {
        return Err(format!("unsafe path '{}' in {}", entry.name(), path.display()));
      };
      if entry.is_symlink() {
        return Err(format!("symbolic link '{}' in {}", entry.name(), path.display()));
      }
      if !super::unpack::is_portable_path(&name) {
        return Err(format!(
          "bad name '{}' in {} (a reserved name of Windows, ':', a trailing dot or blank, a control character)",
          entry.name(),
          path.display()
        ));
      }
      if entry.is_dir() {
        continue;
      }
      own = own.saturating_add(entry.size());
      total = total.saturating_add(entry.size());
      let key = name.to_string_lossy().replace('\\', "/").to_lowercase();
      if !seen.insert(key) {
        return Err(format!("'{}' is in the package twice (letter case ignored)", entry.name()));
      }
    }
    declared.push(own);
  }
  // The index gives the unpacked size of the version (0 — not known); some slack for how it was counted
  if unpacked_size > 0 && total > unpacked_size.saturating_add(unpacked_size / 10).saturating_add(1024 * 1024) {
    return Err(format!("the archives unpack to {} bytes, the catalog says {}", total, unpacked_size));
  }
  Ok(declared)
}

/// After a crash or a power loss in the middle of an operation: `.staging` goes; a folder of `.trash` comes back to
/// `addons\<id>` when nothing is there and the list still names it (an interrupted swap or removal), else it goes.
/// `<id>-old` of a swap that was done (its `.done` mark: the delete failed after the new folder was in place) never
/// comes back — the player may have deleted the new folder by hand since (E9). Returns the ids put back. The caller
/// holds the lock of the operations.
pub fn recover_interrupted(ctx: &AddonsContext) -> Vec<String> {
  let addons = &ctx.paths.addons_dir;
  let staging_root = addons.join(STAGING_DIR);
  if staging_root.is_dir() {
    if let Err(e) = std::fs::remove_dir_all(&staging_root) {
      log::warn!("addons: cannot remove {:?}: {}", staging_root, e);
    }
  }
  let trash_root = addons.join(TRASH_DIR);
  let Ok(read_dir) = std::fs::read_dir(&trash_root) else { return Vec::new() };
  let listed: Option<Vec<String>> = std::fs::read(&ctx.paths.addons_ltx)
    .ok()
    .map(|t| addons_ltx::read_list(&t))
    .filter(|l| l.is_list)
    .map(|l| l.entries.into_iter().map(|e| e.id).collect());
  let items: Vec<std::fs::DirEntry> = read_dir.flatten().collect();
  let done: HashSet<String> = items
    .iter()
    .filter_map(|i| i.file_name().to_string_lossy().strip_suffix(TRASH_DONE_SUFFIX).map(str::to_string))
    .collect();
  let mut restored = Vec::new();
  for item in items {
    let place = item.path();
    if !place.is_dir() {
      // A `.done` mark stays while its folder does (below: a folder that cannot be deleted keeps it)
      if !item.file_name().to_string_lossy().ends_with(TRASH_DONE_SUFFIX) {
        let _ = std::fs::remove_file(&place);
      }
      continue;
    }
    let name = item.file_name().to_string_lossy().into_owned();
    let id = match (name.strip_suffix(TRASH_OLD_SUFFIX), name.strip_suffix(TRASH_REMOVED_SUFFIX)) {
      (Some(id), _) | (_, Some(id)) => id.to_string(),
      _ => read_marker(&place).map(|m| m.id).unwrap_or_default(),
    };
    let target = addons.join(&id);
    // A removal whose list was written already is done; without a list the folder was the engine's to load. The same
    // for the old folder of a swap: an addon the list no longer names was removed since
    let wanted = !done.contains(&name) && listed.as_ref().is_none_or(|l| l.contains(&id));
    if cat::is_valid_id(&id) && wanted && std::fs::symlink_metadata(&target).is_err() {
      match std::fs::rename(&place, &target) {
        Ok(()) => {
          log::warn!("addons: {} put back from {:?} (an interrupted operation)", id, place);
          restored.push(id);
          continue;
        }
        Err(e) => {
          log::error!("addons: cannot put {:?} back to {:?}: {}", place, target, e);
          continue;
        }
      }
    }
    if let Err(e) = std::fs::remove_dir_all(&place) {
      log::warn!("addons: cannot remove {:?}: {}", place, e);
    }
  }
  for name in &done {
    if !trash_root.join(name).exists() {
      let _ = std::fs::remove_file(trash_root.join(format!("{}{}", name, TRASH_DONE_SUFFIX)));
    }
  }
  remove_dir_if_empty(&trash_root);
  restored
}

/// `addons\<id>` -> `.trash\<id>-old`, `.staging\...` -> `addons\<id>`, then `.trash` goes; the old folder comes
/// back when the second rename fails.
pub(crate) fn swap_into_place_by(ctx: &AddonsContext, id: &str, staging: &Path, sources: &[&str], revoked: &[String]) -> AResult<Vec<AddonWarning>> {
  ensure_replaceable_by(ctx, id, sources)?;
  let target = ctx.paths.addons_dir.join(id);
  let trash_root = ctx.paths.addons_dir.join(TRASH_DIR);
  let mut trash: Option<PathBuf> = None;
  if target.exists() {
    let place = trash_root.join(format!("{}{}", id, TRASH_OLD_SUFFIX));
    let _ = std::fs::remove_dir_all(&place);
    let _ = std::fs::remove_file(done_mark(&place));
    std::fs::create_dir_all(&trash_root).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
    std::fs::rename(&target, &place).map_err(|e| AddonError::new(ERR_IO, format!("{} -> {}: {}", target.display(), place.display(), e)))?;
    trash = Some(place);
  }
  if let Err(e) = std::fs::rename(staging, &target) {
    if let Some(place) = &trash {
      if let Err(back) = std::fs::rename(place, &target) {
        log::error!("addons: cannot put {:?} back: {}", place, back);
      }
    }
    remove_dir_if_empty(&trash_root);
    return Err(AddonError::new(ERR_IO, format!("{} -> {}: {}", staging.display(), target.display(), e)));
  }
  // Only release the old directory once addons.ltx refers to the new files.
  if let Err(e) = put_into_list(ctx, id, true, revoked) {
    match std::fs::rename(&target, staging) {
      Ok(()) => {
        if let Some(place) = &trash {
          if let Err(back) = std::fs::rename(place, &target) {
            log::error!("addons: could not restore {:?}: {}", place, back);
          }
        }
      }
      Err(back) => log::error!("addons: could not roll back {:?}: {}", target, back),
    }
    return Err(e);
  }
  let mut warnings = Vec::new();
  if let Some(place) = trash {
    if let Err(e) = std::fs::remove_dir_all(&place) {
      // The swap is done: what stays of the old folder must never come back as the addon (E9)
      if let Err(mark) = std::fs::write(done_mark(&place), b"") {
        log::warn!("addons: cannot mark {:?} as done: {}", place, mark);
      }
      warnings.push(AddonWarning::new("trashNotRemoved", id, format!("{}: {}", place.display(), e)));
    }
  }
  remove_dir_if_empty(&trash_root);
  Ok(warnings)
}

/// G7: `addons\<id>` (an install of the launcher of the marker sources `sources`) leaves for a folder of development
/// linked under that id. It goes to `.trash\<id>-old` with its `.done` mark written first: a crash after the move
/// never brings it back over the link ([`recover_interrupted`]). The place it went to.
pub(crate) fn retire_install(ctx: &AddonsContext, id: &str, sources: &[&str]) -> AResult<PathBuf> {
  ensure_replaceable_by(ctx, id, sources)?;
  let target = ctx.paths.addons_dir.join(id);
  let trash_root = ctx.paths.addons_dir.join(TRASH_DIR);
  let place = trash_root.join(format!("{}{}", id, TRASH_OLD_SUFFIX));
  let _ = std::fs::remove_dir_all(&place);
  std::fs::create_dir_all(&trash_root).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  std::fs::write(done_mark(&place), b"").map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", trash_root.display(), e)))?;
  if let Err(e) = std::fs::rename(&target, &place) {
    let _ = std::fs::remove_file(done_mark(&place));
    remove_dir_if_empty(&trash_root);
    return Err(AddonError::new(ERR_IO, format!("{} -> {}: {}", target.display(), place.display(), e)));
  }
  Ok(place)
}

/// [`retire_install`] undone: the list was not written.
pub(crate) fn put_back_retired(ctx: &AddonsContext, id: &str, place: &Path) {
  let target = ctx.paths.addons_dir.join(id);
  match std::fs::rename(place, &target) {
    Ok(()) => {
      let _ = std::fs::remove_file(done_mark(place));
    }
    Err(e) => log::error!("addons: cannot put {:?} back to {:?}: {}", place, target, e),
  }
  remove_dir_if_empty(&ctx.paths.addons_dir.join(TRASH_DIR));
}

/// [`retire_install`] done: the old folder goes (its mark stays while it cannot).
pub(crate) fn drop_retired(ctx: &AddonsContext, id: &str, place: &Path) -> Vec<AddonWarning> {
  let mut warnings = Vec::new();
  match std::fs::remove_dir_all(place) {
    Ok(()) => {
      let _ = std::fs::remove_file(done_mark(place));
    }
    Err(e) => warnings.push(AddonWarning::new("trashNotRemoved", id, format!("{}: {}", place.display(), e))),
  }
  remove_dir_if_empty(&ctx.paths.addons_dir.join(TRASH_DIR));
  warnings
}

/// `.trash\<id>-old.done` of `.trash\<id>-old` ([`TRASH_DONE_SUFFIX`]).
fn done_mark(place: &Path) -> PathBuf {
  let mut name = place.file_name().map(|n| n.to_os_string()).unwrap_or_default();
  name.push(TRASH_DONE_SUFFIX);
  place.with_file_name(name)
}

/// Runs the steps of a plan in order (dependencies first). Stops at the first error: the steps before it stay done.
/// Every step comes from the catalog of its source ([`PlanStep::source`]) — its templates, its files.
pub async fn execute_plan(http: &dyn CatalogHttp, ctx: &AddonsContext, catalogs: impl Catalogs, plan: &InstallPlan, progress: ProgressFn<'_>) -> AResult<InstallReport> {
  // Before anything is downloaded or swapped: a folder installed without its section is worse than no install
  ensure_first_party_known(ctx)?;
  let revoked = catalogs.trust_revoked();
  let mut report = InstallReport { done: Vec::new(), warnings: plan.warnings.clone() };
  let mut used: Vec<PathBuf> = Vec::new();
  for step in &plan.steps {
    match step.action {
      StepAction::Enable => {
        let r = set_enabled(ctx, &step.id, true, &revoked)?;
        report.warnings.extend(r);
      }
      _ => {
        let catalog = catalogs.get(&step.source).ok_or_else(|| AddonError::new(ERR_SOURCE_UNAVAILABLE, format!("{}: {}", step.source, step.id)))?;
        let w = install_step(http, ctx, catalog, &revoked, step, progress).await?;
        report.warnings.extend(w);
        used.push(ctx.cache_dir.join(&step.id).join(&step.version));
      }
    }
    log::info!("addons: {:?} {} {}", step.action, step.id, step.version);
    report.done.push(StepResult { id: step.id.clone(), version: step.version.clone(), action: step.action });
  }
  prune_cache(&ctx.cache_dir, ctx.cache_limit_bytes, &used);
  Ok(report)
}

/// LRU of `addons-cache\<id>\<version>\`: the oldest version folders go until the total fits `limit`; `keep` stays.
pub fn prune_cache(cache_dir: &Path, limit: u64, keep: &[PathBuf]) {
  let mut versions: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
  let Ok(ids) = std::fs::read_dir(cache_dir) else { return };
  for id in ids.flatten().filter(|e| e.path().is_dir()) {
    let Ok(vers) = std::fs::read_dir(id.path()) else { continue };
    for v in vers.flatten().filter(|e| e.path().is_dir()) {
      let mut size = 0;
      let mut newest = std::time::UNIX_EPOCH;
      for f in walkdir::WalkDir::new(v.path()).into_iter().flatten().filter(|f| f.file_type().is_file()) {
        if let Ok(m) = f.metadata() {
          size += m.len();
          newest = newest.max(m.modified().unwrap_or(std::time::UNIX_EPOCH));
        }
      }
      versions.push((newest, size, v.path()));
    }
  }
  let mut total: u64 = versions.iter().map(|v| v.1).sum();
  versions.sort();
  for (_, size, path) in versions {
    if total <= limit {
      break;
    }
    if keep.iter().any(|k| *k == path) {
      continue;
    }
    if std::fs::remove_dir_all(&path).is_ok() {
      total = total.saturating_sub(size);
      if let Some(parent) = path.parent() {
        remove_dir_if_empty(parent);
      }
    }
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Enable, disable, remove, order, consent (§8.4, §8.5, E5)

pub(crate) fn saves_warning(addon: &InstalledAddon) -> Option<AddonWarning> {
  matches!(addon.type_name(), "content" | "location" | "script").then(|| AddonWarning::new("savesMayBreak", &addon.id, addon.type_name()))
}

/// `enabled = true|false` of an addon (a folder not in the list is added at the place of §8.5). Disabling an official
/// addon whose plugin is required is refused (R13).
pub fn set_enabled(ctx: &AddonsContext, id: &str, enabled: bool, revoked: &[String]) -> AResult<Vec<AddonWarning>> {
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  ensure_first_party_known(ctx)?;
  let inst = scan(ctx);
  let addon = inst.find(id).cloned().ok_or_else(|| AddonError::new(ERR_NOT_INSTALLED, id))?;
  let mut warnings = Vec::new();
  if !enabled {
    if trust_of(ctx, &addon, revoked) == TRUST_FIRST_PARTY && addon.manifest.as_ref().is_some_and(|m| m.plugin_required) {
      return Err(AddonError::new(ERR_REQUIRED, id));
    }
    let dependents = inst.enabled_dependents(id);
    if !dependents.is_empty() {
      warnings.push(AddonWarning::new("dependentsEnabled", id, dependents.join(", ")));
    }
    warnings.extend(saves_warning(&addon));
  } else {
    let missing: Vec<String> = addon
      .depends()
      .into_iter()
      .filter(|d| !inst.find(&d.id).is_some_and(|a| a.enabled && d.accepts(a.version().unwrap_or_default())))
      .map(|d| d.text)
      .collect();
    if !missing.is_empty() {
      warnings.push(AddonWarning::new("missingDependencies", id, missing.join(", ")));
    }
  }
  if !addon.listed {
    put_into_list(ctx, id, enabled, revoked)?;
  }
  let (old, text) = list_text(ctx, revoked)?;
  let text = upsert(Some(&text), id, &[(KEY_ENABLED, enabled.to_string())]);
  let text = refresh_first_party(ctx, text);
  write_list_text(ctx, old.as_deref(), &text)?;
  if enabled {
    let now = scan(ctx);
    if let Some(a) = now.find(id) {
      if let Some(p) = plugin_state(a, trust_of(ctx, a, revoked), &now) {
        if p.needs_consent && !p.consent_ok && p.sha256.is_some() {
          warnings.push(AddonWarning::new("pluginNeedsConsent", id, p.sha256.unwrap_or_default()));
        }
      }
    }
  }
  Ok(warnings)
}

/// The marker sources of the folders the launcher itself installs (from a catalog, a zip, a folder; a patch of the
/// conflict editor): `game` is the release's, never deleted.
const REMOVABLE_SOURCES: [&str; 3] = [SOURCE_INDEX, super::addon_local::SOURCE_ZIP, super::addon_local::SOURCE_LOCAL];

/// The folder of `addon` is the launcher's own install, which "Remove" may delete: it is exactly `addons\<id>` (the
/// folder every install goes into — a `path` of the list that names another folder is a folder of development, its
/// files are never deleted), not a link (a symlink, a junction), and its marker is of this id, of a source the launcher
/// installs, and names this very folder ([`Marker::location`]; an older marker without it — the rule of the folder
/// alone). A copy of an installed folder (the marker went with it) is the author's: an author copying `addons\foo`
/// into `addons\foo_dev` and linking it by `path`, or into the addons of another game folder, keeps the files.
pub(crate) fn launcher_owns_folder(ctx: &AddonsContext, addon: &InstalledAddon) -> bool {
  let Some(m) = addon.marker.as_ref() else { return false };
  if m.id != addon.id || !REMOVABLE_SOURCES.contains(&m.source.as_str()) {
    return false;
  }
  let home = ctx.paths.addons_dir.join(&addon.id);
  let linked = std::fs::symlink_metadata(&addon.dir).map(|md| md.file_type().is_symlink()).unwrap_or(true);
  if linked || !same_path(&addon.dir, &home) {
    return false;
  }
  m.location.trim().is_empty() || same_path(Path::new(&m.location), &addon.dir)
}

#[derive(Debug, Clone, Default)]
pub struct RemoveOptions {
  /// Switch off the enabled addons that depend on it (else the removal is refused with their ids).
  pub disable_dependents: bool,
  /// Remove `appdata\addons\<id>\` too.
  pub remove_settings: bool,
}

/// Read the exact list we will edit under the caller's list lock. The workshop may have a stale tile:
/// neither the same id in another folder nor the same folder listed under another id is its link.
pub(crate) fn checked_link(ctx: &AddonsContext, id: &str, dir: &Path) -> AResult<(Vec<u8>, Installation)> {
  ensure_first_party_known(ctx)?;
  let changed = || AddonError::new(ERR_LINK_CHANGED, id);
  let text = read_list_text(ctx)?.ok_or_else(changed)?;
  let installed = scan_text(ctx, &text);
  let addon = installed.find(id).ok_or_else(changed)?;
  if addon.explicit_path.is_none() || addon.in_addons_dir || !same_path(&addon.dir, dir)
    || installed.list.find(id).is_some_and(|e| e.path_not_utf8)
    || addon.manifest.as_ref().is_some_and(|m| m.id != id)
  {
    return Err(changed());
  }
  Ok((text, installed))
}

/// Workshop disconnect can only edit the list. Never enter the removal path for files or settings.
pub fn unlink_addon(ctx: &AddonsContext, id: &str, dir: &Path, disable_dependents: bool) -> AResult<Vec<AddonWarning>> {
  let _list = addons_ltx::lock_list();
  let (text, installed) = checked_link(ctx, id, dir)?;
  let addon = installed.find(id).expect("checked link");
  if addon.manifest.is_none() {
    return Err(AddonError::new(ERR_LINK_CHANGED, id));
  }
  let dependents = installed.enabled_dependents(id);
  if !dependents.is_empty() && !disable_dependents {
    return Err(AddonError::new(ERR_HAS_DEPENDENTS, dependents.join(", ")));
  }
  let mut warnings: Vec<AddonWarning> = saves_warning(addon).into_iter().collect();
  let out = without_addon(&text, id, &dependents, &mut warnings);
  write_list_text(ctx, Some(&text), &out)?;
  Ok(warnings)
}

fn without_addon(text: &[u8], id: &str, dependents: &[String], warnings: &mut Vec<AddonWarning>) -> Vec<u8> {
  let mut out = text.to_vec();
  for d in dependents {
    out = upsert(Some(&out), d, &[(KEY_ENABLED, "false".to_string())]);
    warnings.push(AddonWarning::new("dependentDisabled", d, id));
  }
  addons_ltx::remove_entry(&out, id).unwrap_or(out)
}

/// Removes an addon (§8.4): the folder through `.trash` (a folder of development outside `addons\` stays, only its
/// section goes), the section of the list, optionally its settings. Official addons are not removed (R13).
pub fn remove_addon(ctx: &AddonsContext, id: &str, opts: &RemoveOptions, revoked: &[String]) -> AResult<Vec<AddonWarning>> {
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  ensure_first_party_known(ctx)?;
  let inst = scan(ctx);
  let addon = inst.find(id).cloned().ok_or_else(|| AddonError::new(ERR_NOT_INSTALLED, id))?;
  if trust_of(ctx, &addon, revoked) == TRUST_FIRST_PARTY {
    return Err(AddonError::new(ERR_FIRST_PARTY, id));
  }
  let dependents = inst.enabled_dependents(id);
  if !dependents.is_empty() && !opts.disable_dependents {
    return Err(AddonError::new(ERR_HAS_DEPENDENTS, dependents.join(", ")));
  }
  let old = read_list_text(ctx)?;
  let mut warnings: Vec<AddonWarning> = saves_warning(&addon).into_iter().collect();

  // Only a folder the launcher installed is deleted ([`launcher_owns_folder`]); a folder of the player in addons\ stays
  // on the disk, switched off (out of the list), a folder of development (`path`) keeps its files, only its section goes
  let in_place = addon.in_addons_dir && addon.dir.is_dir();
  let own_folder = in_place && launcher_owns_folder(ctx, &addon);
  let kept_folder = in_place && !own_folder;
  if kept_folder {
    warnings.push(AddonWarning::new("folderKept", id, addon.dir.display().to_string()));
  }

  // The folder first: when it cannot move, nothing has changed
  let mut trash: Option<PathBuf> = None;
  if own_folder {
    let trash_root = ctx.paths.addons_dir.join(TRASH_DIR);
    let place = trash_root.join(format!("{}{}", id, TRASH_REMOVED_SUFFIX));
    let _ = std::fs::remove_dir_all(&place);
    std::fs::create_dir_all(&trash_root).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
    std::fs::rename(&addon.dir, &place).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", addon.dir.display(), e)))?;
    trash = Some(place);
  }

  if let Some(text) = old.as_deref().filter(|t| addons_ltx::read_list(t).is_list) {
    let out = without_addon(text, id, &dependents, &mut warnings);
    if let Err(e) = write_list_text(ctx, old.as_deref(), &out) {
      if let Some(place) = &trash {
        let _ = std::fs::rename(place, &addon.dir);
      }
      return Err(e);
    }
  } else if kept_folder || (opts.disable_dependents && !dependents.is_empty()) {
    // No list: the engine would load the kept folder, and the dependents without their dependency — make the list,
    // with them off
    let (old, mut text) = list_text(ctx, revoked)?;
    for d in &dependents {
      text = upsert(Some(&text), d, &[(KEY_ENABLED, "false".to_string())]);
      warnings.push(AddonWarning::new("dependentDisabled", d, id));
    }
    if kept_folder {
      text = upsert(Some(&text), id, &[(KEY_ENABLED, "false".to_string())]);
    }
    if let Err(e) = write_list_text(ctx, old.as_deref(), &text) {
      if let Some(place) = &trash {
        let _ = std::fs::rename(place, &addon.dir);
      }
      return Err(e);
    }
  }
  if let Some(place) = trash {
    if let Err(e) = std::fs::remove_dir_all(&place) {
      warnings.push(AddonWarning::new("trashNotRemoved", id, format!("{}: {}", place.display(), e)));
    }
    remove_dir_if_empty(&ctx.paths.addons_dir.join(TRASH_DIR));
  }
  if opts.remove_settings {
    let data = ctx.paths.addons_data.join(id);
    if data.exists() {
      std::fs::remove_dir_all(&data).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", data.display(), e)))?;
    }
  }
  log::info!("addons: removed {}", id);
  Ok(warnings)
}

/// Writes a new load order (`order` — ids of the list; the rest keep their places after them). `auto` — the order of
/// [`auto_order`]. A manual order with an addon above its dependency is refused.
pub fn set_order(ctx: &AddonsContext, order: Option<&[String]>, revoked: &[String]) -> AResult<Vec<String>> {
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  ensure_first_party_known(ctx)?;
  let (old, text) = list_text(ctx, revoked)?;
  let inst = scan_text(ctx, &text);
  let listed: Vec<&InstalledAddon> = inst.addons.iter().filter(|a| a.listed).collect();
  let items = order_items(ctx, &listed);
  let wanted = match order {
    None => auto_order(&items),
    Some(order) => {
      let mut full: Vec<String> = order.iter().filter(|id| listed.iter().any(|a| a.id == **id)).cloned().collect();
      for a in &listed {
        if !full.contains(&a.id) {
          full.push(a.id.clone());
        }
      }
      check_order(&items, &full).map_err(|e| AddonError::new(ERR_ORDER, e))?;
      full
    }
  };
  let text = addons_ltx::reorder_entries(&text, &wanted).unwrap_or(text);
  let text = refresh_first_party(ctx, text);
  write_list_text(ctx, old.as_deref(), &text)?;
  Ok(wanted)
}

/// The consent of the player to load the plugin of a local addon (E5): `agree` — `plugin_consent` and
/// `plugin_sha256` = the SHA-256 of the library now; not `agree` — both lines go (the engine then does not load the
/// plugin of a listed local addon). The hash is the one returned (`None` when withdrawn).
pub fn record_plugin_consent(ctx: &AddonsContext, id: &str, agree: bool, revoked: &[String]) -> AResult<Option<String>> {
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  ensure_first_party_known(ctx)?;
  let inst = scan(ctx);
  let addon = inst.find(id).cloned().ok_or_else(|| AddonError::new(ERR_NOT_INSTALLED, id))?;
  let trust = trust_of(ctx, &addon, revoked);
  let hash = plugin_hash(&addon);
  if agree && hash.is_none() {
    return Err(AddonError::new(ERR_NO_PLUGIN, id));
  }
  if !addon.listed {
    put_into_list(ctx, id, addon.enabled, revoked)?;
  }
  let (old, text) = list_text(ctx, revoked)?;
  let value = if agree { hash.clone().unwrap_or_default() } else { String::new() };
  let values = if trust == TRUST_LOCAL {
    vec![(KEY_PLUGIN_CONSENT, value.clone()), (KEY_PLUGIN_SHA256, value)]
  } else {
    // first_party / index: plugin_consent is not used; plugin_sha256 is the launcher's own (refresh below)
    vec![(KEY_PLUGIN_CONSENT, String::new())]
  };
  let text = upsert(Some(&text), id, &values);
  let text = refresh_first_party(ctx, text);
  write_list_text(ctx, old.as_deref(), &text)?;
  Ok(if agree { hash } else { None })
}

/// Before a start of the game: the `plugin_sha256` of the official addons in the list follow the manifests of the
/// installed release and patches (a patch of the game may have replaced a DLL), [`refresh_first_party`]. Nothing
/// happens without a list. `Ok(true)` — the file changed.
pub fn refresh_first_party_hashes(ctx: &AddonsContext) -> AResult<bool> {
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  if let Some(why) = first_party_gap(ctx) {
    log::info!("addons: appdata/addons.ltx is left as is before the launch: {}", why);
    return Ok(false);
  }
  let Some(old) = read_list_text(ctx)? else { return Ok(false) };
  if !addons_ltx::read_list(&old).is_list {
    return Ok(false);
  }
  let text = refresh_first_party(ctx, old.clone());
  write_list_text(ctx, Some(&old), &text)
}

/// `catalog_url` written into the markers that have none (installed before it was written, decision 61/1): an old
/// marker counts as bound to the source of its id at any address until then, so the address of the source that is
/// loaded now under that id is taken — after a successful operation of the catalog (install, update, rollback,
/// repair, "Verify files"). A marker that does not read as JSON is left alone. The ids written.
pub fn remember_catalog_urls(ctx: &AddonsContext, catalogs: impl Catalogs) -> Vec<String> {
  let mut written = Vec::new();
  for a in scan(ctx).addons.iter().filter(|a| installed_from_a_catalog(a)) {
    let Some(m) = &a.marker else { continue };
    if !m.catalog_url.trim().is_empty() || m.catalog.is_empty() {
      continue;
    }
    let Some(c) = catalogs.get(&m.catalog) else { continue };
    let path = a.dir.join(MARKER_FILE);
    // As raw JSON: the keys this build does not know stay
    let Some(mut value) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
    let Some(map) = value.as_object_mut() else { continue };
    map.insert("catalog_url".to_string(), serde_json::Value::String(c.url.clone()));
    let result = serde_json::to_vec_pretty(&value)
      .map_err(anyhow::Error::from)
      .and_then(|bytes| crate::configs::atomic_write_bytes(&path, &bytes));
    match result {
      Ok(()) => {
        log::info!("addons: {} bound to the address of its source {}: {}", a.id, m.catalog, c.url);
        written.push(a.id.clone());
      }
      Err(e) => log::warn!("addons: catalog_url of {} not written: {:#}", a.id, e),
    }
  }
  written
}

/// Addons installed from `catalog` that it revoked (status `revoked`, an archive in `revoked_sha256`, the id in
/// `revoked_ids`, §5.3, §7.4): switched off. The ids. `revoked_official` / `revoked_official_ids` (the lists of the
/// official source) apply to every addon (the ids: to every install of a catalog); the lists of a third-party source
/// only to its own addons (K10: a third-party catalog cannot switch off what others installed).
pub fn apply_revocations(ctx: &AddonsContext, catalog: &LoadedCatalog, revoked_official: &[String], revoked_official_ids: &[String]) -> AResult<Vec<String>> {
  let inst = scan(ctx);
  let mut hit = Vec::new();
  for a in inst.addons.iter().filter(|a| a.enabled) {
    let Some(m) = &a.marker else { continue };
    // A source that moved to another address is not the one the addon came from (decision 61/1)
    let own = a.bound_to(catalog);
    let by_status = own && catalog.index.find(&a.id).is_some_and(|c| c.status == "revoked");
    let by_list = catalog.official || own;
    let by_sha = m
      .assets
      .iter()
      .any(|x| (by_list && catalog.index.is_revoked_sha(&x.sha256)) || revoked_official.iter().any(|r| r.eq_ignore_ascii_case(&x.sha256)));
    let by_id = installed_from_a_catalog(a)
      && ((by_list && catalog.index.is_revoked_id(&a.id)) || revoked_official_ids.iter().any(|r| *r == a.id));
    if by_status || by_sha || by_id {
      hit.push(a.id.clone());
    }
  }
  if hit.is_empty() {
    return Ok(hit);
  }
  if let Some(why) = first_party_gap(ctx) {
    // No install of the catalog passes on such a game ([`execute_plan`]); one copied by hand is not switched off
    log::warn!("addons: revoked {:?} not switched off, appdata/addons.ltx is not written: {}", hit, why);
    return Ok(Vec::new());
  }
  let trust_revoked = if catalog.official { &catalog.index.revoked_sha256[..] } else { revoked_official };
  let _list = addons_ltx::lock_list(); // E7: one writer of appdata\addons.ltx at a time (rules, slots too)
  let (old, mut text) = list_text(ctx, trust_revoked)?;
  for id in &hit {
    text = upsert(Some(&text), id, &[(KEY_ENABLED, "false".to_string())]);
    log::warn!("addons: {} is revoked by its catalog, switched off", id);
  }
  write_list_text(ctx, old.as_deref(), &text)?;
  Ok(hit)
}

// ---------------------------------------------------------------------------------------------------------------------
// The engine of an install (K1)

/// Where the Addons API version of an install came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineApiSource {
  /// `<engine_dir>\.gw_engine.json` `api_version`.
  EngineState,
  /// `api_version` of the engine build in the index of the game.
  Index,
  Unknown,
}

/// The Addons API of an install: `.gw_engine.json` first, else the build of the engine (its state, else the pin of
/// the version) in the index of the game — the release or any of its patches.
pub fn engine_api_of(
  state: Option<&crate::utils::engine::EngineDirState>,
  engine_pin: Option<&str>,
  entry: Option<&crate::service::index::ReleaseIndexEntry>,
) -> (Option<String>, EngineApiSource) {
  if let Some(api) = state.and_then(|s| s.api_version.clone()).filter(|a| cat::parse_api(a).is_some()) {
    return (Some(api), EngineApiSource::EngineState);
  }
  let build = state.map(|s| s.version.clone()).filter(|v| !v.is_empty()).or_else(|| engine_pin.map(str::to_string));
  if let (Some(build), Some(entry)) = (build, entry) {
    let engines = entry.engine.iter().chain(entry.patches.iter().filter_map(|p| p.engine.as_ref()));
    if let Some(api) = engines
      .filter(|e| e.version == build)
      .find_map(|e| e.api_version.clone())
      .filter(|a| cat::parse_api(a).is_some())
    {
      return (Some(api), EngineApiSource::Index);
    }
  }
  (None, EngineApiSource::Unknown)
}

/// The original Dev base shipped no addons. This specific migration patch
/// introduced the complete set. Other patches may list only a subset.
pub(crate) fn dev_addon_migration<'a>(tag: &str, patches: &'a [crate::service::index::IndexPatch]) -> Option<&'a crate::service::index::IndexPatch> {
  const IDS: [&str; 4] = ["gw_eoc", "gw_npc", "gw_release", "gwd_intro_disabled"];
  if tag != "Global-War-Dev" {
    return None;
  }
  patches.iter().find(|p| {
    p.tag == "2026.12.31-Dev.111241519"
      && p.base_patch.as_deref() == Some("0.5.5-patch5")
      && p.first_party_addons.len() == IDS.len()
      && IDS.iter().all(|id| p.first_party_addons.iter().any(|a| a == id))
  })
}

/// Trust the base and installed patches only. An arbitrary partial patch
/// cannot establish the official list for an older base.
pub fn first_party_ids(
  manifest: Option<&crate::handlers::dto::ReleaseManifest>,
  entry: Option<&crate::service::index::ReleaseIndexEntry>,
  installed: &[String],
) -> Vec<String> {
  let mut out = manifest.map(|m| m.first_party_addons.clone()).unwrap_or_default();
  let Some(entry) = entry else { return out };
  if out.is_empty() && entry.first_party_addons.is_empty() {
    let migration = dev_addon_migration(&entry.tag, &entry.patches);
    if entry.rolling_tag().is_some() || !migration.is_some_and(|p| installed.contains(&p.tag)) {
      return out;
    }
  }
  let patches = entry.patches.iter().filter(|p| installed.contains(&p.tag));
  for id in entry.first_party_addons.iter().chain(patches.flat_map(|p| &p.first_party_addons)) {
    if !out.contains(id) {
      out.push(id.clone());
    }
  }
  out
}

/// The key of a library in [`AddonsContext::first_party_plugins`]: `addons/<folder>/bin/...` of a manifest →
/// `<folder>/bin/...`, lower case; `None` — not under `addons/`.
fn plugin_key(path: &str) -> Option<String> {
  let path = path.replace('\\', "/");
  let (head, rest) = path.split_once('/')?;
  let clean = !rest.split('/').any(|p| p.is_empty() || p == "." || p == "..");
  (head.eq_ignore_ascii_case("addons") && clean).then(|| rest.to_ascii_lowercase())
}

/// `plugin_sha256` of the official plugin libraries as the game ships them (11 §8.6): the manifest of the installed
/// release, then each installed patch in the order of its chain — a later one replaces the libraries it ships. A
/// source `None` is not known (an older manifest or index, a patch the index does not have): everything before it is
/// forgotten — that patch may have replaced any library. A value that is not 64 hex drops its library too.
pub fn first_party_plugin_hashes<'a>(
  sources: impl IntoIterator<Item = Option<&'a [crate::handlers::dto::FirstPartyPlugin]>>,
) -> HashMap<String, String> {
  let mut out: HashMap<String, String> = HashMap::new();
  for source in sources {
    let Some(list) = source else {
      out.clear();
      continue;
    };
    for p in list {
      let Some(key) = plugin_key(&p.path) else { continue };
      if p.sha256.len() == 64 && p.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        out.insert(key, p.sha256.to_ascii_lowercase());
      } else {
        log::warn!("addons: the SHA-256 of {} in the manifest is not 64 hex digits, not used", p.path);
        out.remove(&key);
      }
    }
  }
  out
}

/// [`first_party_plugin_hashes`] of an install: the manifest of its release, then the patches it has installed
/// (`installed` — their tags) in the order of the chain in the index; an installed patch the index does not have
/// (or no index) makes everything not known.
pub fn installed_first_party_plugins(
  manifest: Option<&crate::handlers::dto::ReleaseManifest>,
  installed: &[String],
  entry: Option<&crate::service::index::ReleaseIndexEntry>,
) -> HashMap<String, String> {
  use crate::handlers::dto::FirstPartyPlugin;
  let mut sources: Vec<Option<&[FirstPartyPlugin]>> = vec![manifest.and_then(|m| m.first_party_plugins.as_deref())];
  let chain: Vec<&crate::service::index::IndexPatch> =
    entry.map(|e| e.patches.iter().filter(|p| installed.contains(&p.tag)).collect()).unwrap_or_default();
  sources.extend(chain.iter().map(|p| p.first_party_plugins.as_deref()));
  if installed.iter().any(|tag| !chain.iter().any(|p| p.tag == *tag)) {
    sources.push(None);
  }
  first_party_plugin_hashes(sources)
}

/// Resolve `[addon] game` patch requirements once per installation (plans/addon_game_compat/plan.md §3).
/// Only following `base_patch` backwards preserves separate roots and sibling branches.
pub fn game_release_of(entry: &crate::service::index::ReleaseIndexEntry, installed: &[String]) -> cat::GameRelease {
  let mut bases = HashMap::new();
  for patch in &entry.patches {
    // A self-reference (as published for 0.5.5-patch3) is a root.
    let tag = patch.tag.to_ascii_lowercase();
    let base = patch
      .base_patch
      .as_deref()
      .map(str::trim)
      .filter(|b| !b.is_empty() && !b.eq_ignore_ascii_case(&tag));
    bases.insert(tag, base.map(str::to_ascii_lowercase));
  }

  let mut covered_patches = HashSet::new();
  let mut cyclic = HashSet::new();
  for marker in installed {
    let tag = marker.to_ascii_lowercase();
    if !bases.contains_key(&tag) {
      continue;
    }
    let mut path = HashSet::new();
    let mut current = &tag;
    while let Some(base) = bases.get(current) {
      // A cycle gives no reliable ordering. Keep only the actual markers on such paths.
      if cyclic.contains(current) || !path.insert(current.clone()) {
        cyclic.extend(path.drain());
        break;
      }
      if covered_patches.contains(current) {
        break;
      }
      let Some(next) = base else { break };
      current = next;
    }
    covered_patches.extend(path);
    covered_patches.insert(tag);
  }
  cat::GameRelease {
    tag: entry.tag.clone(),
    covered_patches,
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The overview for the frontend

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionView {
  pub v: String,
  pub date: String,
  pub pre: bool,
  pub api: String,
  pub plugin_api: String,
  pub compat: Compat,
  /// `[addon] game` of the version (the releases of the game it is made for), `""` — not set.
  pub games: String,
  pub breaks_saves: bool,
  pub size: u64,
  pub download_size: u64,
  pub caps: Vec<String>,
  pub depends: String,
  pub conflicts: String,
  /// The changelog: the history has it, `latest` of the index does not (§4.3).
  pub notes: String,
  pub yanked: bool,
  /// An archive of the version is in `revoked_sha256`: never installed.
  pub revoked: bool,
}

impl VersionView {
  fn of(index: &CatalogIndex, v: &CatalogVersion, engine: Option<ApiVersion>, game: Option<&cat::GameRelease>) -> Self {
    Self {
      v: v.v.clone(),
      date: v.date.clone(),
      pre: v.pre,
      api: v.api.clone(),
      plugin_api: v.plugin_api.clone(),
      compat: cat::version_compat(v, engine, game),
      games: v.games.clone(),
      breaks_saves: v.breaks_saves,
      size: v.size,
      download_size: v.assets.iter().map(|a| a.size).sum(),
      caps: v.caps.clone(),
      depends: v.depends.clone(),
      conflicts: v.conflicts.clone(),
      notes: v.notes.clone(),
      yanked: v.yanked,
      revoked: v.assets.iter().any(|a| index.is_revoked_sha(&a.sha256)),
    }
  }
}

/// The address of a file of `catalog/` of an addon at its `rev` (icon, screenshot); `None` — no such file, or a path
/// that may not leave `catalog/`.
#[allow(dead_code)]
pub fn catalog_file(index: &CatalogIndex, addon: &cat::CatalogAddon, path: &str) -> Option<String> {
  (cat::is_catalog_path(path) && cat::is_valid_rev(&addon.rev)).then(|| cat::catalog_file_url(index, addon, path))
}

/// An image of the card (icon, screenshot) as the view asks the backend for it (`addons_get_media`, decision 59/4):
/// its path in `catalog/` of the addon; `None` — no such file, or a path that may not leave `catalog/`.
pub fn media_path(addon: &cat::CatalogAddon, path: &str) -> Option<String> {
  (super::addon_media::is_image_path(path) && cat::is_valid_rev(&addon.rev)).then(|| path.to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableView {
  pub id: String,
  /// `source.id` of its catalog (11 §7.3: the same id may be in several sources, each shown with its source).
  pub source: String,
  /// The name of that source in the language of the launcher.
  pub source_name: String,
  /// The source is the official one.
  pub official: bool,
  pub name: String,
  pub summary: String,
  pub type_name: String,
  pub status: String,
  pub tags: Vec<String>,
  pub authors: Vec<String>,
  pub maintainers: Vec<String>,
  pub license: String,
  pub repo: String,
  /// The icon: its path in `catalog/` (the view gets it through `addons_get_media`).
  pub icon: Option<String>,
  /// `rev` of its `catalog/` (the commit the images are of): the key of the images the view keeps.
  pub rev: Option<String>,
  pub downloads: Option<u64>,
  pub stars: Option<u64>,
  pub versions: Vec<VersionView>,
  /// The version an install would take now (`None` — nothing compatible).
  pub recommended: Option<String>,
  pub installed_version: Option<String>,
  /// The installed addon of this id came from this source (its updates come from here).
  pub installed_here: bool,
  /// The cover of the tile: the first screenshot of the card (a path in `catalog/`, `addons_get_media`).
  pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledView {
  pub id: String,
  pub name: String,
  pub version: Option<String>,
  pub type_name: String,
  pub enabled: bool,
  pub listed: bool,
  pub trust: String,
  /// Marker `source`: `index` | `zip` | `game` | none (a folder of the player).
  pub source: Option<String>,
  pub catalog: Option<String>,
  pub pinned: bool,
  pub compat: Compat,
  /// `[addon] game` of its addon.ltx (the releases of the game it is made for), `""` — not set.
  pub games: String,
  /// A newer compatible version of its catalog, the history counted (not offered for a pinned one, nor when the catalog
  /// blocked or revoked the addon, nor a version whose archive is revoked).
  pub update: Option<String>,
  /// `blocked` / `revoked` in its catalog.
  pub catalog_status: Option<String>,
  pub dir: String,
  /// A folder outside the game's `addons\` named by `path` (a folder of development, §8.7): never deleted.
  pub linked: bool,
  pub error: Option<String>,
  pub plugin: Option<PluginState>,
  /// `depends` + `load_after`: the ids that must load before it (§8.5).
  pub before: Vec<String>,
  /// An official addon whose plugin is required (R13): it cannot be switched off.
  pub required: bool,
  /// The icon of its catalog: its path in `catalog/` (`addons_get_media`).
  pub icon: Option<String>,
  /// `rev` of its `catalog/` in its catalog (the key of the images the view keeps).
  pub rev: Option<String>,
  /// The state the engine gave it at the last start (`addons_report.json`: `active` | `failed` | ...), the same
  /// version only; filled by the caller.
  pub report_state: Option<String>,
  pub report_reason: Option<String>,
  /// Installed from a source that is not loaded now (11 §7.3: no updates from anywhere): `disabled` | `removed` |
  /// `unavailable` (on, but it did not load) — filled by the caller, who knows the sources of the player; `moved` — the
  /// source of its id is loaded, but at another address than the addon came from (decision 61/1: updates only by
  /// "Change the source") — filled by [`overview`].
  pub source_state: Option<String>,
  /// The cover of the tile: the first screenshot of its catalog card (`addons_get_media`), when the card is known.
  pub cover: Option<String>,
}

/// The cover of an addon tile (stage 9 A10): the first screenshot of the card, as a path in `catalog/`.
pub fn cover_of(addon: &cat::CatalogAddon) -> Option<String> {
  addon.screenshots.iter().find_map(|s| media_path(addon, s))
}

/// An installed addon as the light list shows it (`addons_list_installed`, stage 9 A9): the install alone — no
/// catalog, no network.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledLight {
  pub id: String,
  /// `[addon] name` of its addon.ltx, else the id.
  pub name: String,
  pub version: Option<String>,
  pub type_name: String,
  pub enabled: bool,
  pub listed: bool,
  /// `first_party` | `index` | `local` (the revocations of the catalog not counted: they need the catalog).
  pub trust: String,
  /// Marker `source`: `index` | `zip` | `game` | none.
  pub source: Option<String>,
  pub catalog: Option<String>,
  /// A folder outside the game's `addons\` (a folder of development).
  pub linked: bool,
  pub error: Option<String>,
  /// Not known without the catalog: always `None` now (the view takes the icon from the full state lazily).
  pub icon: Option<String>,
}

/// The installed addons in the load order, from the install alone ([`scan`]).
pub fn list_installed_light(ctx: &AddonsContext) -> Vec<InstalledLight> {
  let inst = scan(ctx);
  inst
    .addons
    .iter()
    .map(|a| {
      let name = a.manifest.as_ref().map(|m| m.name.trim()).filter(|n| !n.is_empty()).unwrap_or(a.id.as_str());
      InstalledLight {
        id: a.id.clone(),
        name: name.to_string(),
        version: a.version().map(str::to_string),
        type_name: a.type_name().to_string(),
        enabled: a.enabled,
        listed: a.listed,
        trust: trust_of(ctx, a, &[]).to_string(),
        source: a.marker.as_ref().map(|m| m.source.clone()),
        catalog: a.marker.as_ref().filter(|m| !m.catalog.is_empty()).map(|m| m.catalog.clone()),
        linked: !a.in_addons_dir,
        error: a.manifest_error.clone(),
        icon: None,
      }
    })
    .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogInfo {
  pub source_id: String,
  pub official: bool,
  pub name: String,
  pub url: String,
  pub generated_at: String,
  pub stale: bool,
  pub fetched_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonsOverview {
  pub engine_api: Option<String>,
  pub engine_api_source: EngineApiSource,
  pub first_party: Vec<String>,
  /// The official catalog (the first loaded one when it did not load).
  pub catalog: Option<CatalogInfo>,
  /// The official catalog did not load (the errors of the third-party ones are in `sources`).
  pub catalog_error: Option<AddonError>,
  /// Every loaded source in its order (11 §7.3).
  pub catalogs: Vec<CatalogInfo>,
  /// Source ids whose optional counters the view should refresh after displaying this snapshot.
  pub pending_stats: Vec<String>,
  /// The sources of the player with their state (the tab "Sources", K10); filled by the caller.
  pub sources: Vec<super::addon_sources::SourceView>,
  /// The entries of the config's `addon_sources` that do not read (decision 61/2); filled by the caller.
  pub broken_sources: Vec<super::addon_sources::BrokenSourceView>,
  pub list_exists: bool,
  /// The file has `[addons]` (a list): without it the engine loads every folder, and the first write makes the list
  /// of all of them — the local plugins then need the consent of the player (§8.6, decision 58/6).
  pub list_is_list: bool,
  /// [`Installation::list_damaged`]: the file is there, but has no section — the old choice of the player is lost,
  /// the next change writes a new list (every folder on, the consent of the plugins asked again).
  pub list_damaged: bool,
  pub list_error: Option<String>,
  /// `GW_CATALOG_INDEX_URL` replaces the official catalog (a test catalog of a developer, E4): its address.
  pub catalog_override: Option<String>,
  /// [`first_party_gap`]: the launcher does not write the list of this install (`ADDONS_ERR_GAME_TOO_OLD`).
  pub game_too_old: Option<String>,
  /// Pre-release versions are offered (`addons_set_options`, §3.4).
  pub show_beta: bool,
  /// In the load order.
  pub installed: Vec<InstalledView>,
  pub available: Vec<AvailableView>,
  /// Switched off now because their catalog revoked them.
  pub revoked_disabled: Vec<String>,
  pub game_running: bool,
}

/// An installed addon against the install. The engine loads it whatever its `[addon] game` (it does not read the
/// key): an API it cannot load is the answer first ("broken"), then the releases of the game (only a mark). An
/// official addon (`first_party`: shipped with the release) is of this release, a compatibility patch the launcher
/// made here ([`merge_patch::is_own_patch`](super::merge_patch::is_own_patch)) of this install: their `[addon] game`
/// is not checked.
pub(crate) fn installed_compat(a: &InstalledAddon, engine: Option<ApiVersion>, game: Option<&cat::GameRelease>, first_party: bool) -> Compat {
  let Some(m) = &a.manifest else { return Compat::Unknown };
  let api = manifest_api_compat(m, engine);
  if first_party || !api.installable() || super::merge_patch::is_own_patch(a) {
    return api;
  }
  manifest_compat(m, engine, game)
}

/// A manifest as a version of the catalog (for [`cat::version_compat`]).
fn manifest_version(m: &ManifestInfo) -> CatalogVersion {
  CatalogVersion {
    v: m.version.clone(),
    tag: String::new(),
    date: String::new(),
    pre: false,
    api: m.api_min.clone(),
    plugin_api: m.plugin_api_min.clone(),
    depends: String::new(),
    conflicts: String::new(),
    load_after: String::new(),
    patches: String::new(),
    caps: Vec::new(),
    save_compat: 0,
    breaks_saves: false,
    size: 0,
    assets: Vec::new(),
    game: String::new(),
    games: m.games.clone(),
    merge_files: 0,
    notes: String::new(),
    yanked: false,
  }
}

/// §6 of a manifest: `[addon] api_min` and `[plugin] api_min` against the Addons API of the install.
pub(crate) fn manifest_api_compat(m: &ManifestInfo, engine: Option<ApiVersion>) -> Compat {
  cat::version_api_compat(&manifest_version(m), engine)
}

/// [`manifest_api_compat`] with the releases of the game first (`[addon] game`, [`cat::version_compat`]).
pub(crate) fn manifest_compat(m: &ManifestInfo, engine: Option<ApiVersion>, game: Option<&cat::GameRelease>) -> Compat {
  cat::version_compat(&manifest_version(m), engine, game)
}

/// Startup checks only need the installed rows. Avoid building a view of every available version.
pub fn installed_rows(ctx: &AddonsContext, catalogs: &impl Catalogs, inst: &Installation, histories: &HashMap<String, Vec<CatalogVersion>>, lang: &str) -> Vec<InstalledView> {
  let revoked = catalogs.trust_revoked();
  let engine = ctx.engine_api;
  let game = ctx.game_release.as_ref();
  let history_of = |c: &LoadedCatalog, id: &str| histories.get(&history_key(c.source_id(), id)).map(Vec::as_slice);
  inst
    .addons
    .iter()
    .map(|a| {
      let trust = trust_of(ctx, a, &revoked);
      let from = catalogs.of_installed(a);
      // Its source at another address now (decision 61/1): named and pictured from there, no update, no status
      let moved = catalogs.all().iter().find(|c| a.source_moved(c));
      let entry = from.and_then(|c| c.index.find(&a.id));
      let shown = entry.or_else(|| moved.and_then(|c| c.index.find(&a.id)));
      let pinned = a.marker.as_ref().is_some_and(|m| m.pinned);
      let update = from
        .zip(entry)
        .filter(|_| !pinned)
        .and_then(|(c, e)| recommended_version(&c.index, e, history_of(c, &e.id), engine, game, ctx.allow_beta))
        .filter(|v| a.version().is_some_and(|have| cat::cmp_versions(&v.v, have) == std::cmp::Ordering::Greater))
        .map(|v| v.v.clone());
      InstalledView {
        id: a.id.clone(),
        name: shown.and_then(|e| cat::pick_lang(&e.name, lang, "ru")).unwrap_or(a.id.as_str()).to_string(),
        version: a.version().map(str::to_string),
        type_name: a.type_name().to_string(),
        enabled: a.enabled,
        listed: a.listed,
        trust: trust.to_string(),
        source: a.marker.as_ref().map(|m| m.source.clone()),
        catalog: a.marker.as_ref().filter(|m| !m.catalog.is_empty()).map(|m| m.catalog.clone()),
        pinned,
        compat: installed_compat(a, engine, game, trust == TRUST_FIRST_PARTY),
        games: a.manifest.as_ref().map(|m| m.games.clone()).unwrap_or_default(),
        update,
        catalog_status: entry.map(|e| e.status.clone()).filter(|s| s != "listed"),
        dir: a.dir.to_string_lossy().into_owned(),
        linked: !a.in_addons_dir,
        error: a.manifest_error.clone(),
        plugin: plugin_state(a, trust, inst),
        before: a.before(),
        required: trust == TRUST_FIRST_PARTY && a.manifest.as_ref().is_some_and(|m| m.plugin_required),
        icon: shown.and_then(|e| media_path(e, &e.icon)),
        rev: shown.map(|e| e.rev.clone()).filter(|r| cat::is_valid_rev(r)),
        cover: shown.and_then(cover_of),
        report_state: None,
        report_reason: None,
        source_state: moved.map(|_| "moved".to_string()),
      }
    })
    .collect()
}

/// The installed addons and the catalogs, as the view "Addons" needs them (K6, K10): `catalogs` — one catalog or the
/// enabled sources in their order (the same id of several sources is listed once per source, §7.3).
/// `histories` — the loaded `history` of the addons whose recommended version depends on it ([`needs_history`]), by
/// [`history_key`].
pub fn overview(ctx: &AddonsContext, catalogs: impl Catalogs, histories: &HashMap<String, Vec<CatalogVersion>>, lang: &str) -> AddonsOverview {
  let inst = scan(ctx);
  let installed = installed_rows(ctx, &catalogs, &inst, histories, lang);
  let engine = ctx.engine_api;
  let game = ctx.game_release.as_ref();
  let history_of = |c: &LoadedCatalog, id: &str| histories.get(&history_key(c.source_id(), id)).map(Vec::as_slice);
  let catalog_info = |c: &LoadedCatalog| CatalogInfo {
    source_id: c.source_id().to_string(),
    official: c.official,
    name: cat::pick_lang(&c.index.source.name, lang, "ru").unwrap_or(c.source_id()).to_string(),
    url: c.url.clone(),
    generated_at: c.index.generated_at.clone(),
    stale: c.stale,
    fetched_at: c.fetched_at.clone(),
  };
  // Avoid a scan of every installed addon for every row of the catalog.
  // Keep the first match as Installation::find does.
  let by_id: HashMap<_, _> = inst.addons.iter().rev().map(|a| (a.id.as_str(), a)).collect();
  let mut available = Vec::with_capacity(catalogs.all().iter().map(|c| c.index.addons.len()).sum());
  for c in catalogs.all() {
    let source_name = cat::pick_lang(&c.index.source.name, lang, "ru").unwrap_or(c.source_id()).to_string();
    for e in &c.index.addons {
      let (downloads, stars) = c.stats.as_ref().and_then(|s| s.of(&e.id)).map(|(d, s)| (Some(d), Some(s))).unwrap_or((None, None));
      let mine = by_id.get(e.id.as_str()).copied();
      available.push(AvailableView {
        id: e.id.clone(),
        source: c.source_id().to_string(),
        source_name: source_name.clone(),
        official: c.official,
        name: cat::pick_lang(&e.name, lang, "ru").unwrap_or(e.id.as_str()).to_string(),
        summary: cat::pick_lang(&e.summary, lang, "ru").unwrap_or_default().to_string(),
        type_name: e.type_name.clone(),
        status: e.status.clone(),
        tags: e.tags.clone(),
        authors: e.authors.clone(),
        maintainers: e.maintainers.clone(),
        license: e.license.clone(),
        repo: e.repo.clone(),
        icon: media_path(e, &e.icon),
        rev: Some(e.rev.clone()).filter(|r| cat::is_valid_rev(r)),
        downloads,
        stars,
        versions: e.latest.iter().map(|v| VersionView::of(&c.index, v, engine, game)).collect(),
        recommended: recommended_version(&c.index, e, history_of(c, &e.id), engine, game, ctx.allow_beta).map(|v| v.v.clone()),
        installed_version: mine.and_then(|a| a.version()).map(str::to_string),
        installed_here: mine.is_some_and(|a| a.bound_to(c)),
        cover: cover_of(e),
      });
    }
  }
  AddonsOverview {
    engine_api: engine.map(|e| e.to_string()),
    engine_api_source: EngineApiSource::Unknown,
    first_party: ctx.first_party_list(),
    catalog: catalogs.official().or_else(|| catalogs.all().first()).map(catalog_info),
    catalog_error: None,
    catalogs: catalogs.all().iter().map(catalog_info).collect(),
    pending_stats: Vec::new(),
    sources: Vec::new(),
    broken_sources: Vec::new(),
    list_exists: inst.list_exists,
    list_is_list: inst.list.is_list,
    list_damaged: inst.list_damaged,
    list_error: inst.list_error.clone(),
    catalog_override: local_catalog_url(),
    game_too_old: first_party_gap(ctx),
    show_beta: ctx.allow_beta,
    installed,
    available,
    revoked_disabled: Vec::new(),
    game_running: false,
  }
}

/// The state the engine gave the installed addons at the last start (`addons_report.json`); an addon of another
/// version there (updated since) gets none.
pub fn attach_report(view: &mut AddonsOverview, report: &[crate::service::merge_report::ReportAddon]) {
  for a in view.installed.iter_mut() {
    if let Some(r) = report.iter().find(|r| r.id == a.id && a.version.as_deref() == Some(r.version.as_str())) {
      a.report_state = Some(r.state.clone()).filter(|s| !s.is_empty());
      a.report_reason = Some(r.reason.clone()).filter(|s| !s.is_empty());
    }
  }
}

/// What the launch button warns of (11 §9, the warning area of the merge conflicts): enabled addons that will not
/// work, local plugins waiting for the consent of the player, addons their catalog revoked or blocked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonsWarning {
  /// Enabled: failed at the last start (the same version), a broken folder or manifest, or another API major.
  pub failed: Vec<String>,
  /// Enabled, listed, `local`, with a plugin library whose hash the player has not agreed to.
  pub needs_consent: Vec<String>,
  /// `revoked` or `blocked` by their catalog.
  pub revoked: Vec<String>,
  /// Files of several enabled addons decided by the order of the addons only (not merged, no rule of the player,
  /// `addon_conflicts`); filled by the caller.
  pub file_conflicts: u64,
  /// Text files of several addons the engine merges at the start; filled by the caller.
  pub merge_files: u64,
  /// No `gw_merge plan` (`merge_plan::REASON_*`: `noTool` | `tooOld` | `noBase` | `failed`): `file_conflicts` and
  /// `merge_files` are not known (0); "" — known (with fewer than two enabled addons always: no plan is asked). Filled
  /// by the caller; the launch button tells `noTool` / `tooOld` / `failed`.
  pub file_conflicts_unavailable: String,
}

pub fn launch_warning(view: &AddonsOverview) -> AddonsWarning {
  let mut out = AddonsWarning::default();
  for a in &view.installed {
    if a.catalog_status.is_some() {
      out.revoked.push(a.id.clone());
    }
    if !a.enabled {
      continue;
    }
    let incompatible = matches!(a.compat, Compat::NeedsNewerGame | Compat::NeedsAddonUpdate);
    if a.report_state.as_deref() == Some("failed") || a.error.is_some() || incompatible {
      out.failed.push(a.id.clone());
    }
    if a.plugin.as_ref().is_some_and(|p| p.needs_consent && !p.consent_ok && p.sha256.is_some()) {
      out.needs_consent.push(a.id.clone());
    }
  }
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// The card of an addon (§9)

/// The cap of a `description*.md` of `catalog/`.
pub const MAX_DESCRIPTION_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonDetails {
  pub id: String,
  pub source_id: String,
  pub name: String,
  pub summary: String,
  pub type_name: String,
  pub status: String,
  pub tags: Vec<String>,
  pub authors: Vec<String>,
  pub maintainers: Vec<String>,
  pub license: String,
  pub permission: Option<String>,
  pub links: cat::Links,
  /// The page of the repo (`templates.repo`): "Rate" — the player stars it there.
  pub repo_url: String,
  /// Its Issues: "Report a problem".
  pub issues_url: String,
  /// The paths in `catalog/` of the icon and the screenshots (the view gets them through `addons_get_media`).
  pub icon: Option<String>,
  pub screenshots: Vec<String>,
  /// `rev` of its `catalog/` (the key of the images the view keeps).
  pub rev: Option<String>,
  /// The markdown of `description*.md` in the language of the launcher (§3.3); `None` — the addon has none.
  pub description: Option<String>,
  /// The path in `catalog/` of that description: its relative images (`![..](img/a.webp)`) are resolved against its
  /// folder and shown through `addons_get_media`.
  pub description_file: Option<String>,
  pub description_error: Option<AddonError>,
  /// The history and `latest` together, the newest first.
  pub versions: Vec<VersionView>,
  pub history_error: Option<AddonError>,
  pub recommended: Option<String>,
  /// The files of the base the version of the card replaces (`replaces` of its `files/<id>/<ver>.json`, A6); `None` —
  /// not known.
  pub replaces: Option<cat::Replaces>,
  /// The version `replaces` is of (the recommended one, else the newest).
  pub replaces_version: Option<String>,
}

/// `description*.md` of the language of the launcher (§3.3), from the catalog cache when there (the address is pinned
/// to `rev`: never stale), else fetched and kept. `Ok(None)` — the addon has no description.
async fn load_description(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, addon: &cat::CatalogAddon, lang: &str) -> AResult<Option<String>> {
  let Some(file) = cat::pick_lang(&addon.description, lang, "ru") else { return Ok(None) };
  if !cat::is_catalog_path(file) || !cat::is_valid_rev(&addon.rev) || !cat::is_valid_source_id(catalog.source_id()) {
    log::warn!("addons: {}: description '{}' at '{}' is not a file of catalog/, not shown", addon.id, file, addon.rev);
    return Ok(None);
  }
  let text = |bytes: &[u8]| String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).into_owned();
  let cached = ctx
    .catalog_cache_dir
    .join(catalog.source_id())
    .join("catalog")
    .join(&addon.id)
    .join(&addon.rev)
    .join(file.replace('/', std::path::MAIN_SEPARATOR_STR));
  if let Ok(bytes) = std::fs::read(&cached) {
    return Ok(Some(text(&bytes)));
  }
  let url = cat::catalog_file_url(&catalog.index, addon, file);
  let bytes = http
    .get(&url, MAX_DESCRIPTION_BYTES)
    .await
    .map_err(|e| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{:#}", e)))?
    .ok_or_else(|| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{}: 404", url)))?;
  if let Some(parent) = cached.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  let _ = std::fs::write(&cached, &bytes);
  Ok(Some(text(&bytes)))
}

/// `files/<id>/<ver>.json` from the catalog cache when there (immutable), else fetched and kept. `None` — not there or
/// not reachable (logged).
async fn load_version_files(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, id: &str, version: &str) -> Option<cat::VersionFiles> {
  if !cat::is_valid_id(id) || cat::SemVer::parse(version).is_none() || !cat::is_valid_source_id(catalog.source_id()) {
    return None;
  }
  let cached = ctx.catalog_cache_dir.join(catalog.source_id()).join("files").join(id).join(format!("{}.json", version));
  if let Some(files) = std::fs::read(&cached).ok().and_then(|b| cat::parse_version_files(&b)) {
    return Some(files);
  }
  let url = cat::index_file_url(&catalog.index, &format!("files/{}/{}.json", id, version));
  let bytes = match http.get(&url, MAX_CATALOG_FILE_BYTES).await {
    Ok(Some(bytes)) => bytes,
    Ok(None) => return None,
    Err(e) => {
      log::info!("addons: {}: {:#}", url, e);
      return None;
    }
  };
  let files = cat::parse_version_files(&bytes)?;
  if let Some(parent) = cached.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  let _ = std::fs::write(&cached, &bytes);
  Some(files)
}

/// The version the replaced files of the card are of (A6 / stage 9 A11): the one the view asks for (a version picked
/// in the history), else the recommended one, else the newest. A requested text that is no version is ignored.
pub fn replaces_version_of(requested: Option<&str>, recommended: Option<&str>, newest: Option<&str>) -> Option<String> {
  requested
    .map(str::trim)
    .filter(|v| !v.is_empty() && cat::SemVer::parse(v).is_some())
    .or(recommended)
    .or(newest)
    .map(str::to_string)
}

/// The card of an addon of the catalog: what the list has, the description in the language of the launcher, the
/// screenshots, every version with its changelog. The history or the description failing is no error: the card shows
/// what it has (`history_error`, `description_error`).
// Kept for the callers of the old signature (the tests); the command uses `addon_details_of`.
#[allow(dead_code)]
pub async fn addon_details(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, id: &str, lang: &str) -> AResult<AddonDetails> {
  addon_details_of(http, ctx, catalog, id, lang, None).await
}

/// [`addon_details`] with `replaces` of the version `version` (picked by the player in the history); `None` — of the
/// recommended one, as before.
pub async fn addon_details_of(
  http: &dyn CatalogHttp,
  ctx: &AddonsContext,
  catalog: &LoadedCatalog,
  id: &str,
  lang: &str,
  version: Option<&str>,
) -> AResult<AddonDetails> {
  let addon = catalog.index.find(id).ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, id))?;
  let index = &catalog.index;
  let (history, history_error) = match load_history(http, ctx, catalog, id).await {
    Ok(list) => (list, None),
    Err(e) => (Vec::new(), Some(e)),
  };
  let (description, description_error) = match load_description(http, ctx, catalog, addon, lang).await {
    Ok(text) => (text, None),
    Err(e) => (None, Some(e)),
  };
  // The history first: its entries have the changelog
  let game = ctx.game_release.as_ref();
  let mut versions: Vec<VersionView> = history.iter().map(|v| VersionView::of(index, v, ctx.engine_api, game)).collect();
  for v in &addon.latest {
    if !versions.iter().any(|x| x.v == v.v) {
      versions.push(VersionView::of(index, v, ctx.engine_api, game));
    }
  }
  versions.sort_by(|a, b| cat::cmp_versions(&b.v, &a.v));
  let history_ref = (!history.is_empty()).then_some(history.as_slice());
  let recommended = recommended_version(index, addon, history_ref, ctx.engine_api, game, ctx.allow_beta).map(|v| v.v.clone());
  // What the base loses to it (A6): of the version asked for, else of the version an install takes, else the newest
  let replaces_version = replaces_version_of(version, recommended.as_deref(), versions.first().map(|v| v.v.as_str()));
  let replaces = match &replaces_version {
    Some(v) => load_version_files(http, ctx, catalog, id, v).await.and_then(|f| f.replaces),
    None => None,
  };
  let repo_url = cat::repo_url(index, addon);
  Ok(AddonDetails {
    id: addon.id.clone(),
    source_id: catalog.source_id().to_string(),
    name: cat::pick_lang(&addon.name, lang, "ru").unwrap_or(addon.id.as_str()).to_string(),
    summary: cat::pick_lang(&addon.summary, lang, "ru").unwrap_or_default().to_string(),
    type_name: addon.type_name.clone(),
    status: addon.status.clone(),
    tags: addon.tags.clone(),
    authors: addon.authors.clone(),
    maintainers: addon.maintainers.clone(),
    license: addon.license.clone(),
    permission: addon.permission.clone().filter(|p| !p.is_empty()),
    links: addon.links.clone(),
    issues_url: format!("{}/issues", repo_url.trim_end_matches('/')),
    repo_url,
    icon: media_path(addon, &addon.icon),
    screenshots: addon.screenshots.iter().filter_map(|s| media_path(addon, s)).collect(),
    rev: Some(addon.rev.clone()).filter(|r| cat::is_valid_rev(r)),
    description_file: cat::pick_lang(&addon.description, lang, "ru").filter(|f| description.is_some() && cat::is_catalog_path(f)).map(str::to_string),
    description,
    description_error,
    versions,
    history_error,
    recommended,
    replaces_version: replaces.as_ref().and(replaces_version),
    replaces,
  })
}

#[cfg(test)]
#[path = "addon_install_tests.rs"]
mod tests;
