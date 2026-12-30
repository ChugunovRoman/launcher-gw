// Disk-backed HTTP ETag cache.
//
// On disk: `<dir>/<sha256(url)>.meta.json` + `<dir>/<sha256(url)>.body`.
// 304 responses do not count against GitHub API rate limits, so revalidation
// is effectively free. Stale cache is served when the network is down.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, OnceLock, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Manager;
use tauri::path::BaseDirectory;
use tokio::sync::{Mutex, RwLock};

use crate::consts::BASE_DIR;

/// Max total disk usage for http_cache (48 MB): the `index.json` of an addon
/// catalog may be up to 20 MB (plans/addons_api_support/11-catalog-distribution.md
/// §7.2, §7.4) and must not evict itself or the release index.
const MAX_CACHE_SIZE_BYTES: u64 = 48 * 1024 * 1024;

static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();

// Only requests for the same URL wait for one another. A slow background stats.json must not queue
// index.json (including a refresh or a second catalog) behind its network timeout.
static MAINTENANCE: RwLock<()> = RwLock::const_new(());
static NEEDS_PRUNE: AtomicBool = AtomicBool::new(false);

fn request_lock(key: &str) -> Arc<Mutex<()>> {
    type Locks = std::collections::HashMap<String, Weak<Mutex<()>>>;
    static LOCKS: LazyLock<std::sync::Mutex<Locks>> = LazyLock::new(Default::default);
    let mut locks = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(lock) = locks.get(key).and_then(Weak::upgrade) {
        return lock;
    }
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key.to_owned(), Arc::downgrade(&lock));
    lock
}

/// Shared client for ad-hoc metadata GETs/HEADs (release index, manifests,
/// bg etag). One connection pool instead of a fresh TLS context per call
/// site — `reqwest::Client::new()` was created on the fly in 6 places.
///
/// Timeouts keep a stalled request from blocking other callers for that URL and cache maintenance.
pub static SHARED_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    let builder = reqwest::Client::builder();
    // Unit tests serve fixtures on a loopback socket. System proxies must
    // never receive a test request or turn it into a spurious 502.
    #[cfg(test)]
    let builder = builder.no_proxy();
    builder
        // api.github.com answers 403 to requests without a User-Agent
        // (xray-16 release listing in engine_publish).
        .user_agent(concat!("gw-launcher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(crate::consts::HTTP_CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(crate::consts::HTTP_REQUEST_TIMEOUT_SECS))
        // Stall timeout, same as the Github / Gitlab clients: a long download
        // overrides the total `timeout` per request (engine_publish), and
        // without a read timeout a dead connection would then hang for hours.
        .read_timeout(Duration::from_secs(crate::consts::HTTP_READ_TIMEOUT_SECS))
        .build()
        .unwrap_or_else(|e| {
            log::error!("http_cache: failed to build SHARED_CLIENT with timeouts ({}), falling back to the default client", e);
            reqwest::Client::new()
        })
});

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSource {
    /// Served from cache because TTL was not expired (no request sent).
    Fresh,
    /// Server returned 304 Not Modified (body came from disk).
    Revalidated,
    /// Network error — returned stale cache entry with a warning.
    StaleFallback,
    /// Server returned 200 with a new body (cache was updated).
    Updated,
}

#[derive(Debug)]
pub struct CachedBody {
    pub bytes: Vec<u8>,
    pub source: CacheSource,
}

// ---------------------------------------------------------------------------
// Internal metadata
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct CacheMeta {
    etag: Option<String>,
    fetched_at: String, // ISO-8601 UTC
    url: String,
}

// ---------------------------------------------------------------------------
// Initialization
// ---------------------------------------------------------------------------

/// Call once during `tauri_setup`, before any async work.
pub fn init(app_handle: &tauri::AppHandle) -> Result<()> {
    let dir = app_handle
        .path()
        .resolve(BASE_DIR, BaseDirectory::AppConfig)
        .context("Failed to resolve AppConfig path for http_cache")?
        .parent()
        .unwrap()
        .join("http_cache");

    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create http_cache dir: {:?}", &dir))?;

    CACHE_DIR
        .set(dir)
        .map_err(|_| anyhow::anyhow!("http_cache already initialised"))?;

    log::info!("HTTP cache initialised at {:?}", CACHE_DIR.get().unwrap());
    Ok(())
}

fn cache_dir() -> Result<&'static PathBuf> {
    CACHE_DIR
        .get()
        .ok_or_else(|| anyhow::anyhow!("http_cache not initialised — call http_cache::init first"))
}

// ---------------------------------------------------------------------------
// Core: fetch with conditional-GET
// ---------------------------------------------------------------------------

/// Perform `GET <url>` using ETag revalidation.  Behaviour:
///
/// 1. If cache entry exists and `fetched_at + ttl > now` → return cached body
///    without making any HTTP request.
/// 2. Otherwise send GET with `If-None-Match` header when an ETag is known.
///    - 304 → touch `fetched_at`, return body from disk.  If the body file is
///      missing (e.g. evicted between meta write and now), re-fetch
///      unconditionally and treat it as a 200.
///    - 200 → update disk, return new body.
/// 3. On any network/timeout error, serve stale cache (if present) with a
///    `StaleFallback` source and a warning log.  If no stale entry exists,
///    propagate the error.
///
/// Requests for one URL share a revalidation lock. Cache maintenance is exclusive across all URLs.
///
/// The `client` is cloned from the caller (it is behind `Arc<Mutex>`).
pub async fn fetch(
    client: &reqwest::Client,
    url: &str,
    ttl: Duration,
) -> Result<CachedBody> {
    fetch_inner(client, url, Some(ttl), None).await
}

/// Like [`fetch`], but ALWAYS goes to the network (no TTL fast path).
///
/// Used by explicit "Refresh" actions: with a plain TTL the org-repos listing
/// was served from disk for a whole hour, so the button could not pick up a
/// newly published release. The ETag is still sent, so the usual answer is
/// `304 Not Modified` — the body comes from disk and almost no traffic is
/// spent. On a network error the stale cache is served exactly as in `fetch`.
pub async fn fetch_force(client: &reqwest::Client, url: &str) -> Result<CachedBody> {
    fetch_inner(client, url, None, None).await
}

/// [`fetch`] (`ttl`) or [`fetch_force`] (`None`) of a file whose size has a
/// limit (`index.json` / `stats.json` of an addon catalog, 11 §7.2): a body
/// over `max_bytes` is refused while it is read — before it is all in memory
/// (`Content-Length` is checked first) — and is not cached (a cached copy
/// younger than `MAX_STALE_AGE` is served instead, as `StaleFallback`).
pub async fn fetch_capped(
    client: &reqwest::Client,
    url: &str,
    ttl: Option<Duration>,
    max_bytes: u64,
) -> Result<CachedBody> {
    fetch_inner(client, url, ttl, Some(max_bytes)).await
}

/// An `https://` address must not end on plain HTTP through a redirect (the
/// clients follow any): the body would be open to a man in the middle.
pub fn check_no_downgrade(url: &str, resp: &reqwest::Response) -> Result<()> {
    if url.starts_with("https://") && resp.url().scheme() != "https" {
        bail!("GET {}: redirected to {}, not https", url, resp.url());
    }
    Ok(())
}

/// Reads a response body of at most `max_bytes` (`None` — no limit): the
/// `Content-Length` first, then while the chunks come.
pub async fn read_body_capped(resp: reqwest::Response, url: &str, max_bytes: Option<u64>) -> Result<Vec<u8>> {
    let Some(max) = max_bytes else {
        return Ok(resp.bytes().await.with_context(|| format!("GET {}: failed to read the body", url))?.to_vec());
    };
    collect_capped(resp.content_length(), resp.bytes_stream(), url, max).await
}

/// [`read_body_capped`] of a stream of chunks.
async fn collect_capped<S, B, E>(content_length: Option<u64>, mut stream: S, url: &str, max: u64) -> Result<Vec<u8>>
where
    S: futures_util::Stream<Item = std::result::Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    E: std::error::Error + Send + Sync + 'static,
{
    use futures_util::StreamExt;
    if let Some(len) = content_length.filter(|l| *l > max) {
        bail!("GET {}: {} bytes, the limit is {}", url, len, max);
    }
    let mut out: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.with_context(|| format!("GET {}: failed to read the body", url))?;
        let chunk = chunk.as_ref();
        if out.len() as u64 + chunk.len() as u64 > max {
            bail!("GET {}: more than {} bytes, refused", url, max);
        }
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

// Negotiate compression only for capped catalog metadata. The shared client is also used
// for byte-exact archive downloads and Range requests, which must keep their wire format.
fn metadata_request(client: &reqwest::Client, url: &str, max_bytes: Option<u64>) -> reqwest::RequestBuilder {
    let req = client.get(url);
    if max_bytes.is_some() {
        req.header(reqwest::header::ACCEPT_ENCODING, "gzip")
    } else {
        req
    }
}

fn decompress_metadata(bytes: &[u8], limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut decoded = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take(limit.saturating_add(1))
        .read_to_end(&mut decoded)
        .context("invalid gzip catalog")?;
    if decoded.len() as u64 > limit {
        bail!("decompressed catalog exceeds {} bytes", limit);
    }
    Ok(decoded)
}

/// Shared implementation. `ttl == None` means "never serve from the TTL fast
/// path — always revalidate"; `max_bytes` — [`fetch_capped`].
async fn fetch_inner(
    client: &reqwest::Client,
    url: &str,
    ttl: Option<Duration>,
    max_bytes: Option<u64>,
) -> Result<CachedBody> {
    let dir = cache_dir()?.to_path_buf();
    let key = hash_url(url);
    let meta_path = dir.join(format!("{}.meta.json", key));
    let body_path = dir.join(format!("{}.body", key));

    // Fast path: a fresh, intact cache entry can be served without the lock —
    // it is a read of two immutable-once-written files. If anything looks off
    // we fall through to the locked path and re-fetch.
    if let (Some(ttl), true) = (ttl, meta_path.exists() && body_path.exists()) {
        if let Ok(meta) = read_meta(&meta_path) {
            if let Ok(fetched_at) = chrono::DateTime::parse_from_rfc3339(&meta.fetched_at) {
                let age = Utc::now() - fetched_at.with_timezone(&Utc);
                if age.to_std().unwrap_or(Duration::ZERO) < ttl {
                    if let Ok(bytes) = fs::read(&body_path) {
                        log::debug!("http_cache: fresh hit for {}", url);
                        return Ok(CachedBody {
                            bytes,
                            source: CacheSource::Fresh,
                        });
                    }
                }
            }
        }
    }

    // Revalidate one URL at a time per key, including writes of its body and metadata.
    let _request = request_lock(&key).lock_owned().await;
    let active = MAINTENANCE.read().await;
    let result = fetch_locked(client, url, ttl, max_bytes, meta_path, body_path).await;
    if matches!(&result, Ok(body) if body.source == CacheSource::Updated) {
        NEEDS_PRUNE.store(true, Ordering::Release);
    }
    drop(active);
    // Prune after the last in-flight response. Never wait for unrelated requests just to evict old files.
    if NEEDS_PRUNE.load(Ordering::Acquire) {
        if let Ok(_exclusive) = MAINTENANCE.try_write() {
            if NEEDS_PRUNE.swap(false, Ordering::AcqRel) {
                if let Err(e) = enforce_size_limit(&dir) {
                    log::warn!("http_cache: pruning failed: {}", e);
                }
            }
        }
    }
    result
}

async fn fetch_locked(
    client: &reqwest::Client,
    url: &str,
    ttl: Option<Duration>,
    max_bytes: Option<u64>,
    meta_path: PathBuf,
    body_path: PathBuf,
) -> Result<CachedBody> {
    // Re-check freshness under the lock: another call may have just populated
    // the cache while we were waiting.
    if let (Some(ttl), true) = (ttl, meta_path.exists() && body_path.exists()) {
        if let Ok(meta) = read_meta(&meta_path) {
            if let Ok(fetched_at) = chrono::DateTime::parse_from_rfc3339(&meta.fetched_at) {
                let age = Utc::now() - fetched_at.with_timezone(&Utc);
                if age.to_std().unwrap_or(Duration::ZERO) < ttl {
                    if let Ok(bytes) = fs::read(&body_path) {
                        log::debug!("http_cache: fresh hit (locked) for {}", url);
                        return Ok(CachedBody {
                            bytes,
                            source: CacheSource::Fresh,
                        });
                    }
                }
            }
        }
    }

    // --- Network request with optional If-None-Match ---
    let etag = read_meta(&meta_path)
        .ok()
        .and_then(|m| m.etag.clone());

    let mut req = metadata_request(client, url, max_bytes);
    if let Some(ref et) = etag {
        req = req.header(reqwest::header::IF_NONE_MATCH, et.as_str());
    }

    // A redirect from https to plain http counts as a failed request (the
    // stale copy, fetched over https, may still be served)
    let resp = crate::providers::Gitlab::rate_limit::send_read(req).await.and_then(|r| check_no_downgrade(url, &r).map(|()| r));

    match resp {
        Ok(r) if r.status() == reqwest::StatusCode::NOT_MODIFIED => {
            // 304 — body on disk is still valid. If the body file is missing
            // (evicted/corrupted between meta write and now), a plain read
            // would fail; re-fetch unconditionally and handle as a 200.
            match fs::read(&body_path) {
                Ok(bytes) => {
                    log::debug!("http_cache: 304 revalidated for {}", url);
                    touch_meta_fetched_at(&meta_path, &etag, url);
                    Ok(CachedBody {
                        bytes,
                        source: CacheSource::Revalidated,
                    })
                }
                Err(e) => {
                    log::warn!(
                        "http_cache: 304 for {} but body missing ({}), re-fetching",
                        url, e
                    );
                    refetch_and_store(client, url, &meta_path, &body_path, max_bytes).await
                }
            }
        }
        Ok(r) if r.status().is_success() => match store_response(r, url, &meta_path, &body_path, max_bytes).await {
            Ok(body) => Ok(body),
            // The body broke off mid-stream (or was over `max_bytes`): the
            // cached copy is served as for any other failed request; without
            // one the caller gets the reason itself
            Err(e) => {
                log::warn!("http_cache: no usable body for {}: {:#}", url, e);
                serve_stale_or_err(&body_path, &meta_path, 0, url).map_err(|_| e)
            }
        },
        Ok(r) => {
            // Non-2xx, non-304 — try stale fallback
            let status = r.status();
            log::warn!("http_cache: unexpected status {} for {}", status, url);
            serve_stale_or_err(&body_path, &meta_path, status.as_u16(), url)
        }
        Err(e) if e.is::<crate::providers::Gitlab::rate_limit::RateLimitExceeded>() => {
            log::warn!("http_cache: {}", e);
            serve_stale_or_err(&body_path, &meta_path, 429, url).map_err(|_| e)
        }
        Err(e) => {
            // Network/timeout error — serve stale if we have it
            log::warn!("http_cache: network error for {}: {:#}", url, e);
            serve_stale_or_err(&body_path, &meta_path, 0, url)
        }
    }
}

/// Unconditional GET (no `If-None-Match`) used when a 304 arrives but the
/// cached body is missing. Persists the new body+meta and returns it as
/// `Updated`.
async fn refetch_and_store(
    client: &reqwest::Client,
    url: &str,
    meta_path: &PathBuf,
    body_path: &PathBuf,
    max_bytes: Option<u64>,
) -> Result<CachedBody> {
    let r = crate::providers::Gitlab::rate_limit::send_read(metadata_request(client, url, max_bytes)).await
        .context("http_cache: re-fetch failed after missing body")?;
    check_no_downgrade(url, &r)?;
    if !r.status().is_success() {
        let status = r.status();
        let body = r.text().await.unwrap_or_else(|_| "No body".to_string());
        bail!("http_cache: re-fetch for {} returned {}: {}", url, status, body);
    }
    store_response(r, url, meta_path, body_path, max_bytes).await
}

/// Handle a successful (2xx) response: read body, atomically write body+meta,
/// and return `Updated` for pruning by the caller.
async fn store_response(
    r: reqwest::Response,
    url: &str,
    meta_path: &PathBuf,
    body_path: &PathBuf,
    max_bytes: Option<u64>,
) -> Result<CachedBody> {
    let new_etag = r
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let gzip = r.headers().get(reqwest::header::CONTENT_ENCODING)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"gzip"));
    let bytes = read_body_capped(r, url, max_bytes)
        .await
        .context("http_cache: failed to read response body")?;

    let bytes = match max_bytes {
        Some(limit) if gzip => decompress_metadata(&bytes, limit)?,
        _ => bytes,
    };

    // Write body via temp file then rename (atomic on same FS)
    let tmp_body = body_path.with_extension("body.tmp");
    fs::write(&tmp_body, &bytes)?;
    fs::rename(&tmp_body, body_path)?;

    write_meta(meta_path, &CacheMeta {
        etag: new_etag,
        fetched_at: Utc::now().to_rfc3339(),
        url: url.to_string(),
    })?;

    log::debug!("http_cache: 200 updated cache for {}", url);

    Ok(CachedBody {
        bytes,
        source: CacheSource::Updated,
    })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn hash_url(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    hex::encode(hasher.finalize())
}

fn read_meta(path: &PathBuf) -> Result<CacheMeta> {
    let data = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&data)?)
}

fn write_meta(path: &PathBuf, meta: &CacheMeta) -> Result<()> {
    let tmp = path.with_extension("meta.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(meta)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Update only the `fetched_at` timestamp (for 304 revalidation).
fn touch_meta_fetched_at(path: &PathBuf, etag: &Option<String>, url: &str) {
    if let Ok(mut meta) = read_meta(path) {
        meta.fetched_at = Utc::now().to_rfc3339();
        // etag stays the same
        let _ = write_meta(path, &meta);
    } else {
        // No meta? write a fresh one
        let _ = write_meta(path, &CacheMeta {
            etag: etag.clone(),
            fetched_at: Utc::now().to_rfc3339(),
            url: url.to_string(),
        });
    }
}

/// Maximum age of a stale entry that may still be served when the live request
/// failed (plan decision Q3: 7 days).  A body older than this is no longer
/// trustworthy, so the caller gets an error and falls back to its own source
/// (e.g. the live API) instead of silently presenting week-old data as current.
///
/// Applies to BOTH failure kinds — a server error and no network at all.  The
/// consequence for a player who has been offline for over a week is an explicit
/// error instead of a stale release list; that is the agreed behaviour (B4 was
/// precisely "stale of unlimited age is served as valid").
const MAX_STALE_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// Serve the cached body when the live request failed (`status_code == 0`
/// means a network/timeout error, anything else is the server's status).
/// The entry must be younger than `MAX_STALE_AGE`; a missing or unreadable
/// `.meta.json` counts as "age unknown" and is refused for the same reason.
fn serve_stale_or_err(body_path: &PathBuf, meta_path: &PathBuf, status_code: u16, url: &str) -> Result<CachedBody> {
    if !body_path.exists() {
        bail!(
            "http_cache: request to {} failed (status {}) and no cached body available",
            url, status_code
        );
    }

    let age = read_meta(meta_path).ok().and_then(|meta| {
        chrono::DateTime::parse_from_rfc3339(&meta.fetched_at)
            .ok()
            .map(|fetched| Utc::now().signed_duration_since(fetched.with_timezone(&Utc)))
    });
    match age {
        // A negative age means the timestamp is in the future (clock skew, DST
        // rollback) — clamp to 0 and treat the entry as fresh instead of
        // reporting a nonsensical "too old (-0 days)".
        Some(age) if (age.num_seconds().max(0) as u64) < MAX_STALE_AGE.as_secs() => {}
        Some(age) => bail!(
            "http_cache: request to {} failed (status {}) and the cached body is too old ({} days)",
            url,
            status_code,
            age.num_days()
        ),
        None => bail!(
            "http_cache: request to {} failed (status {}) and the cached body has no usable timestamp",
            url, status_code
        ),
    }

    let bytes = fs::read(body_path)
        .context("http_cache: failed to read stale body")?;
    log::warn!(
        "http_cache: serving stale cache for {} (status {})",
        url, status_code
    );
    Ok(CachedBody {
        bytes,
        source: CacheSource::StaleFallback,
    })
}

/// Delete oldest cache entries until total body size ≤ MAX_CACHE_SIZE_BYTES.
/// Also removes orphaned `.body` files (no matching `.meta.json`) and stale
/// `.tmp` files that are older than a few minutes.
fn enforce_size_limit(dir: &PathBuf) -> Result<()> {
    let mut entries: Vec<(PathBuf, u64, String)> = Vec::new();
    let mut known_bodies: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();

        if name.ends_with(".meta.json") {
            if let Ok(meta) = read_meta(&path) {
                let body_path = path.with_extension("").with_extension("body");
                let size = fs::metadata(&body_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                known_bodies.insert(body_path.clone());
                entries.push((body_path, size, meta.fetched_at));
            }
        } else if name.ends_with(".tmp") {
            // Stale temp files from interrupted writes — remove if older than 5 min.
            if let Ok(meta) = fs::metadata(&path) {
                if let Ok(modified) = meta.modified() {
                    if modified.elapsed().unwrap_or_default().as_secs() > 300 {
                        let _ = fs::remove_file(&path);
                        log::debug!("http_cache: removed stale tmp {:?}", path);
                    }
                }
            }
        }
    }

    // Remove orphaned .body files that have no matching .meta.json
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.ends_with(".body") && !known_bodies.contains(&path) {
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let _ = fs::remove_file(&path);
            log::debug!("http_cache: removed orphaned body {:?} ({} bytes)", path, size);
        }
    }

    let total: u64 = entries.iter().map(|(_, s, _)| *s).sum();
    if total <= MAX_CACHE_SIZE_BYTES {
        return Ok(());
    }

    // Sort by fetched_at ascending (oldest first)
    entries.sort_by(|a, b| a.2.cmp(&b.2));

    let mut remaining = total;
    for (body_path, size, _) in &entries {
        if remaining <= MAX_CACHE_SIZE_BYTES {
            break;
        }
        let meta_path = body_path
            .with_extension("")
            .with_extension("meta.json");
        let _ = fs::remove_file(body_path);
        let _ = fs::remove_file(meta_path);
        remaining -= size;
        log::debug!("http_cache: evicted {:?} ({} bytes)", body_path, size);
    }

    Ok(())
}

/// A bounded disk-only read for optional data. A stale copy can be displayed during revalidation,
/// but the same seven-day limit applies as on a network failure.
pub fn read_recent_capped(url: &str, ttl: Duration, max_bytes: u64) -> Option<(Vec<u8>, bool)> {
    use std::io::Read;
    let dir = cache_dir().ok()?;
    let key = hash_url(url);
    let meta = read_meta(&dir.join(format!("{}.meta.json", key))).ok()?;
    let stamp = chrono::DateTime::parse_from_rfc3339(&meta.fetched_at).ok()?;
    let age = Utc::now().signed_duration_since(stamp).to_std().unwrap_or_default();
    if age >= MAX_STALE_AGE || meta.url != url {
        return None;
    }
    let file = fs::File::open(dir.join(format!("{}.body", key))).ok()?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max_bytes).then_some((bytes, age < ttl))
}

/// Read the cached body for a URL from disk without any network access.
pub fn read_body(url: &str) -> Option<Vec<u8>> {
    let dir = cache_dir().ok()?;
    std::fs::read(dir.join(format!("{}.body", hash_url(url)))).ok()
}

/// Overwrite the on-disk cache entry for `url` with `bytes`, as if it had
/// just been fetched over the network (`fetched_at = now`, no ETag).
///
/// Used right after writing `bytes` to the remote resource itself (e.g.
/// committing a new `index.json`) so a `fetch` call made moments later sees
/// the fresh content immediately — without waiting out the TTL and without
/// depending on the origin's own CDN having already propagated the commit
/// (raw.githubusercontent.com in particular can lag a push by a few seconds).
/// No ETag is stored, so the next real revalidation after TTL expiry falls
/// back to a plain GET instead of a conditional one — a one-time cost.
/// Write a cache entry under the exclusive maintenance lock so body and metadata
/// cannot be interleaved with a concurrent `fetch` or `clear_all` (R9 fix).
pub async fn store(url: &str, bytes: &[u8]) -> Result<()> {
    let _guard = MAINTENANCE.write().await;
    let dir = cache_dir()?;
    let key = hash_url(url);
    let meta_path = dir.join(format!("{}.meta.json", key));
    let body_path = dir.join(format!("{}.body", key));

    let tmp_body = body_path.with_extension("body.tmp");
    fs::write(&tmp_body, bytes)?;
    fs::rename(&tmp_body, &body_path)?;

    write_meta(&meta_path, &CacheMeta {
        etag: None,
        fetched_at: Utc::now().to_rfc3339(),
        url: url.to_string(),
    })?;

    enforce_size_limit(dir)?;

    Ok(())
}

/// When the cached copy of `url` was last fetched or revalidated (ISO-8601
/// UTC); `None` — not cached. Shown as "the catalog was not updated since"
/// when a stale copy is served.
pub fn fetched_at(url: &str) -> Option<String> {
    let dir = cache_dir().ok()?;
    read_meta(&dir.join(format!("{}.meta.json", hash_url(url))))
        .ok()
        .map(|m| m.fetched_at)
}

/// Read the stored ETag for a URL from disk.
pub fn read_etag(url: &str) -> Option<String> {
    let dir = cache_dir().ok()?;
    read_meta(&dir.join(format!("{}.meta.json", hash_url(url))))
        .ok()
        .and_then(|m| m.etag)
}

/// Remove all cached files from the disk cache directory.
/// Called when the API token changes so that private responses cached under
/// the anonymous context are not served after authentication (or vice versa).
/// Remove all cached files under the exclusive maintenance lock so a concurrent
/// `fetch` or `store` cannot leave orphaned body/metadata pairs (R9 fix).
pub async fn clear_all() {
    let _guard = MAINTENANCE.write().await;
    let dir = match cache_dir() {
        Ok(d) => d,
        Err(_) => return,
    };
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    log::info!("http_cache: cleared all cached entries");
}

/// Drop every cached response whose URL contains `needle`.
///
/// Needed because the TTL is what makes a listing stale, not an explicit
/// invalidation: right after creating a release the launcher rebuilds the
/// index, and a releases listing cached minutes earlier would not contain the
/// release that was just created, so the published index would silently omit
/// it. Returns how many entries were dropped.
pub async fn invalidate_urls_containing(needle: &str) -> usize {
    let _guard = MAINTENANCE.write().await;
    let dir = match cache_dir() {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let dropped = invalidate_in_dir(dir, needle);
    if dropped > 0 {
        log::info!("http_cache: dropped {} entry(ies) matching '{}'", dropped, needle);
    }
    dropped
}

/// Body of `invalidate_urls_containing`, split out so it can be tested against
/// a temp directory (the real cache dir is a process-wide `OnceLock`).
fn invalidate_in_dir(dir: &std::path::Path, needle: &str) -> usize {
    let mut dropped = 0usize;
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let Some(hash) = name.strip_suffix(".meta.json") else { continue };
        // A meta file that cannot be parsed has no URL to match on; leaving it
        // alone keeps this from turning into a blanket cache wipe.
        let Ok(meta) = read_meta(&path) else { continue };
        if !meta.url.contains(needle) {
            continue;
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(dir.join(format!("{}.body", hash)));
        dropped += 1;
    }

    dropped
}

/// A local HTTP/1.1 server for the tests of capped reads and downloads: `routes` — path → (body, send
/// `Content-Length`). Every connection gets its answer and is closed (a body without a length ends with the
/// connection). Lives as long as the test process.
#[cfg(test)]
pub(crate) mod test_server {
    use std::collections::HashMap;
    use std::io::{Read, Write};

    pub(crate) fn serve(routes: HashMap<String, (Vec<u8>, bool)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&request);
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
                let answer = match routes.get(&path) {
                    Some((body, with_length)) => {
                        let mut head = String::from("HTTP/1.1 200 OK\r\nConnection: close\r\n");
                        if *with_length {
                            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
                        }
                        head.push_str("\r\n");
                        let mut out = head.into_bytes();
                        out.extend_from_slice(body);
                        out
                    }
                    None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                };
                let _ = stream.write_all(&answer);
                let _ = stream.flush();
            }
        });
        format!("http://{}", addr)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_gzip_is_bounded_after_decoding() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&[1; 8192]).unwrap();
        let data = gz.finish().unwrap();
        assert_eq!(decompress_metadata(&data, 8192).unwrap(), vec![1; 8192]);
        assert!(decompress_metadata(&data, 8191).is_err());
        assert!(decompress_metadata(&data[..data.len() - 3], 8192).is_err());
    }

    use super::*;

    #[test]
    fn invalidate_in_dir_drops_only_matching_pairs() {
        let dir = std::env::temp_dir().join(format!("http_cache_inv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let write = |hash: &str, url: &str| {
            let meta = CacheMeta { etag: None, fetched_at: chrono::Utc::now().to_rfc3339(), url: url.to_owned() };
            fs::write(dir.join(format!("{}.meta.json", hash)), serde_json::to_vec(&meta).unwrap()).unwrap();
            fs::write(dir.join(format!("{}.body", hash)), b"x").unwrap();
        };
        write("aaa", "https://api.github.com/repos/o/r/releases?per_page=100&page=1");
        write("bbb", "https://raw.githubusercontent.com/o/index/master/index.json");
        write("ccc", "https://gitlab.com/api/v4/projects/1/releases");
        // A corrupt meta file must be left alone rather than blindly removed.
        fs::write(dir.join("ddd.meta.json"), b"not json").unwrap();
        fs::write(dir.join("ddd.body"), b"x").unwrap();

        assert_eq!(invalidate_in_dir(&dir, "/releases"), 2);

        for gone in ["aaa.meta.json", "aaa.body", "ccc.meta.json", "ccc.body"] {
            assert!(!dir.join(gone).exists(), "{} must be dropped", gone);
        }
        for kept in ["bbb.meta.json", "bbb.body", "ddd.meta.json", "ddd.body"] {
            assert!(dir.join(kept).exists(), "{} must be kept", kept);
        }

        let _ = fs::remove_dir_all(&dir);
    }
    #[tokio::test]
    async fn capped_reads_refuse_a_big_body_before_it_is_read() {
        use std::collections::HashMap;
        let mut routes = HashMap::new();
        routes.insert("/small".to_string(), (vec![b'a'; 100], true));
        routes.insert("/big".to_string(), (vec![b'b'; 5000], true));
        routes.insert("/big_no_length".to_string(), (vec![b'c'; 5000], false));
        let base = test_server::serve(routes);
        let get = |path: &str| {
            let url = format!("{}{}", base, path);
            async move {
                let resp = SHARED_CLIENT.get(&url).send().await.unwrap();
                read_body_capped(resp, &url, Some(1000)).await
            }
        };
        assert_eq!(get("/small").await.unwrap().len(), 100);
        let by_length = get("/big").await.unwrap_err().to_string();
        assert!(by_length.contains("5000 bytes, the limit is 1000"), "{}", by_length);
        let by_chunks = get("/big_no_length").await.unwrap_err().to_string();
        assert!(by_chunks.contains("more than 1000 bytes"), "{}", by_chunks);
        // No limit: the whole body
        let url = format!("{}/big", base);
        let resp = SHARED_CLIENT.get(&url).send().await.unwrap();
        assert_eq!(read_body_capped(resp, &url, None).await.unwrap().len(), 5000);
    }

    #[tokio::test]
    async fn collect_capped_counts_the_chunks() {
        let chunks = |n: usize| futures_util::stream::iter((0..n).map(|_| Ok::<_, std::io::Error>(vec![0u8; 10])));
        assert_eq!(collect_capped(None, chunks(10), "u", 100).await.unwrap().len(), 100);
        assert!(collect_capped(None, chunks(11), "u", 100).await.is_err());
        assert!(collect_capped(Some(101), chunks(0), "u", 100).await.is_err());
    }

    #[tokio::test]
    async fn cache_requests_are_independent_with_bounded_reads_and_stale_fallback() {
        use std::collections::HashMap;
        let dir = std::env::temp_dir().join(format!("gw_http_cache_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let _ = CACHE_DIR.set(dir.clone());
        let mut routes = HashMap::new();
        routes.insert("/index.json".to_string(), (vec![b'i'; 2000], false));
        routes.insert("/big.json".to_string(), (vec![b'b'; 2000], false));
        let base = test_server::serve(routes);
        let url = format!("{}/index.json", base);
        // Hold stats.json open until the index completes. This exercises the actual fetch path,
        // including the per-URL lock, with a deterministic rendezvous on localhost.
        let first = {
            use tokio::{net::TcpListener, time::timeout};
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let stats_url = format!("http://{}/stats.json", listener.local_addr().unwrap());
            let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
            let stats = fetch_capped(&client, &stats_url, None, 5000);
            tokio::pin!(stats);
            let _waiting = tokio::select! {
                conn = listener.accept() => conn.unwrap(),
                res = &mut stats => panic!("unexpected stats response: {:?}", res),
            };
            assert!(request_lock(&hash_url(&stats_url)).try_lock().is_err());
            timeout(Duration::from_secs(3), fetch_capped(&client, &url, None, 5000))
                .await.expect("index blocked by stats").unwrap()
        };
        let ttl = Duration::from_secs(600);
        assert!(read_recent_capped(&url, ttl, 1999).is_none());
        assert_eq!(read_recent_capped(&url, ttl, 2000), Some((first.bytes.clone(), true)));
        assert_eq!(read_recent_capped(&url, Duration::ZERO, 2000), Some((first.bytes.clone(), false)));
        assert_eq!((first.source, first.bytes.len()), (CacheSource::Updated, 2000));
        // The same body over a smaller cap: the cached copy, marked stale
        let second = fetch_capped(&SHARED_CLIENT, &url, None, 1000).await.unwrap();
        assert_eq!((second.source, second.bytes.len()), (CacheSource::StaleFallback, 2000));
        // No cached copy: the reason itself
        let err = fetch_capped(&SHARED_CLIENT, &format!("{}/big.json", base), None, 1000).await.unwrap_err();
        assert!(format!("{:#}", err).contains("more than 1000 bytes"), "{:#}", err);
        let path = dir.join(format!("{}.meta.json", hash_url(&url)));
        let mut meta = read_meta(&path).unwrap();
        meta.fetched_at = (Utc::now() - chrono::Duration::days(8)).to_rfc3339();
        write_meta(&path, &meta).unwrap();
        assert!(read_recent_capped(&url, ttl, 5000).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gitlab_retries_before_serving_stale_and_preserves_a_terminal_429() {
        use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://gitlab.com:{}/index.json", addr.port());
        let client = reqwest::Client::builder().no_proxy().resolve("gitlab.com", addr)
            .timeout(Duration::from_secs(3)).build().unwrap();
        let dir = std::env::temp_dir().join(format!("gitlab-cache-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let _cleanup = scopeguard::guard(&dir, |dir| { let _ = fs::remove_dir_all(dir); });
        let (body, meta) = (dir.join("index.body"), dir.join("index.meta.json"));
        let get = || fetch_locked(&client, &url, None, None, meta.clone(), body.clone());
        let server = tokio::spawn(async move {
            for (i, status) in [
                "429 Too Many Requests\r\nRetry-After: 901",
                "429 Too Many Requests\r\nRetry-After: 1",
                "304 Not Modified",
            ].into_iter().enumerate() {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                if i > 0 {
                    assert!(String::from_utf8(request).unwrap().to_lowercase().contains("if-none-match: \"old\""));
                }
                socket.write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").as_bytes()).await.unwrap();
            }
        });
        let err = tokio::time::timeout(Duration::from_secs(3), get()).await.unwrap().unwrap_err();
        assert!(err.is::<crate::providers::Gitlab::rate_limit::RateLimitExceeded>());
        assert!(!body.exists() && !meta.exists());
        fs::write(&body, b"index").unwrap();
        write_meta(&meta, &CacheMeta {
            etag: Some("\"old\"".into()), fetched_at: Utc::now().to_rfc3339(), url: url.clone(),
        }).unwrap();
        let cached = get().await.unwrap();
        assert_eq!(cached.source, CacheSource::Revalidated);
        assert_eq!(cached.bytes, b"index");
        server.await.unwrap();
    }

    #[test]
    fn https_must_not_end_on_http() {
        // A response without a request URL is `http://no.url.provided.local/`
        let resp = reqwest::Response::from(tauri::http::Response::builder().body(Vec::<u8>::new()).unwrap());
        assert_eq!(resp.url().scheme(), "http");
        assert!(check_no_downgrade("https://example.org/index.json", &resp).is_err());
        assert!(check_no_downgrade("http://127.0.0.1/index.json", &resp).is_ok());
    }
}

mod hex {
    pub fn encode(bytes: impl AsRef<[u8]>) -> String {
        bytes
            .as_ref()
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect()
    }
}
