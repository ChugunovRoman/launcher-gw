//! The icons and screenshots of the catalog through the backend (plans/addons_api_support/11-catalog-distribution.md
//! §8.1 `catalog-cache`, §9; decision 59/4): the view never loads an image of a third party by itself. A file of
//! `catalog/` of the repo of an addon is fetched once by its immutable address (`rev`), only when the index names it
//! as the `icon` or a screenshot of that addon or it is an image (by its extension) of that `catalog/` — the images of
//! a description, its relative paths resolved by the view ([`media_cap`]) — only over HTTPS (the loopback of a local test catalog too,
//! `GW_CATALOG_INDEX_URL`), at most [`MAX_ICON_BYTES`] / [`MAX_SCREENSHOT_BYTES`], only JPEG, WebP or GIF by its
//! first bytes; it is kept in `<launcher data>\catalog-cache\<source>\catalog\<id>\<rev>\<path>` (an LRU of
//! [`MEDIA_CACHE_LIMIT_BYTES`]) and handed to the view as a `data:` URL (allowed by the CSP of the window already).

use std::path::{Path, PathBuf};

use base64::Engine;

use super::addon_catalog as cat;
use super::addon_install::{self as inst, AResult, AddonError, AddonsContext, CatalogHttp, LoadedCatalog, ERR_CATALOG_UNAVAILABLE, ERR_NOT_IN_CATALOG};

/// The validator allows 256 KB (`limits.py` `ICON_MAX_BYTES`); some slack for a catalog of another validator.
pub const MAX_ICON_BYTES: u64 = 512 * 1024;
/// The validator allows 1 MB (`SCREENSHOT_MAX_BYTES`).
pub const MAX_SCREENSHOT_BYTES: u64 = 2 * 1024 * 1024;
/// The LRU limit of the files of `catalog/` in the catalog cache (images, descriptions).
pub const MEDIA_CACHE_LIMIT_BYTES: u64 = 256 * 1024 * 1024;

/// The type of an image by its first bytes; `None` — not one the view shows.
pub fn image_mime(bytes: &[u8]) -> Option<&'static str> {
  if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
    Some("image/png")
  } else if bytes.starts_with(b"\xff\xd8\xff") {
    Some("image/jpeg")
  } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
    Some("image/webp")
  } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
    Some("image/gif")
  } else {
    None
  }
}

/// The extensions of an image a description may show (`![..](shots/a.webp)`); the type is still checked by the bytes.
const IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "webp", "gif"];

/// A path of `catalog/` that names an image by its extension (a markdown image of a description, 59/4 follow-up).
pub fn is_image_path(path: &str) -> bool {
  cat::is_catalog_path(path)
    && path
      .rsplit_once('.')
      .is_some_and(|(stem, ext)| !stem.is_empty() && !stem.ends_with('/') && IMAGE_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// The cap of an image of the card of `addon`: its `icon` — [`MAX_ICON_BYTES`]; a screenshot or any other image of its
/// `catalog/` (the images a description shows, by their path relative to `catalog/`) — [`MAX_SCREENSHOT_BYTES`];
/// `None` — not an image of `catalog/`.
pub fn media_cap(addon: &cat::CatalogAddon, path: &str) -> Option<u64> {
  if path.to_ascii_lowercase().ends_with(".png") {
    return None;
  }
  if path == addon.icon {
    Some(MAX_ICON_BYTES)
  } else if addon.screenshots.iter().any(|s| s == path) || is_image_path(path) {
    Some(MAX_SCREENSHOT_BYTES)
  } else {
    None
  }
}

/// What one `addons_get_media` call may hand back in all (`data:` URLs, base64 counted): the rest of the items get
/// `null` and are asked for again by a later call.
pub const MAX_MEDIA_BYTES_PER_CALL: u64 = 24 * 1024 * 1024;

/// Counts the `data:` URLs of one call against [`MAX_MEDIA_BYTES_PER_CALL`].
#[derive(Debug, Default)]
pub struct CallBudget {
  used: u64,
}

impl CallBudget {
  /// `true` — `url` fits and is counted; `false` — over the budget of the call.
  pub fn take(&mut self, url: &str, limit: u64) -> bool {
    let size = url.len() as u64;
    if self.used.saturating_add(size) > limit {
      return false;
    }
    self.used += size;
    true
  }

  /// The budget is spent: no item fits any more (the cheapest is a small icon).
  pub fn spent(&self, limit: u64) -> bool {
    self.used >= limit
  }
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
  format!("data:{};base64,{}", mime, base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Share verified icons across revisions within a source.
pub fn media_cache_path(ctx: &AddonsContext, source: &str, addon: &cat::CatalogAddon, path: &str) -> PathBuf {
  if path == addon.icon && cat::is_sha256(&addon.icon_sha256) {
    return ctx.catalog_cache_dir.join(source).join("catalog").join(".icons").join(format!("{}.webp", addon.icon_sha256));
  }
  ctx
    .catalog_cache_dir
    .join(source)
    .join("catalog")
    .join(&addon.id)
    .join(&addon.rev)
    .join(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

// All windows share the same network limit. Disk hits do not acquire a permit.
static MEDIA_DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);

fn schedule_prune(dir: &Path) {
  use std::sync::atomic::{AtomicU8, Ordering};
  // 0 = idle, 1 = running, 2 = scheduled or another write arrived during a scan.
  static WORK: AtomicU8 = AtomicU8::new(0);
  if WORK.swap(2, Ordering::AcqRel) != 0 {
    return;
  }
  let dir = dir.to_owned();
  tokio::spawn(async move {
    loop {
      tokio::time::sleep(std::time::Duration::from_secs(3)).await;
      WORK.store(1, Ordering::Release);
      let root = dir.clone();
      let _ = tokio::task::spawn_blocking(move || prune_media(&root, MEDIA_CACHE_LIMIT_BYTES)).await;
      if WORK.compare_exchange(1, 0, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        break;
      }
    }
  });
}

/// An image of the card of `id` (`path` — its `icon` or one of its `screenshots` in the index) as a `data:` URL.
#[cfg(test)]
pub async fn addon_media(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, id: &str, path: &str) -> AResult<String> {
  load_media(http, ctx, catalog, id, path, None, false).await?.ok_or_else(|| AddonError::new(ERR_CATALOG_UNAVAILABLE, id))
}

/// Cache probes never wait on HTTP. A client may only request the revision of the supplied snapshot.
pub async fn load_media(
  http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, id: &str, path: &str, rev: Option<&str>, cache_only: bool,
) -> AResult<Option<String>> {
  let addon = catalog.index.find(id).ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, id))?;
  let cap = media_cap(addon, path)
    .ok_or_else(|| AddonError::new(ERR_NOT_IN_CATALOG, format!("{}: '{}' is not an image of its card or description", id, path)))?;
  let source = catalog.source_id();
  if rev.is_some_and(|r| r != addon.rev) || !cat::is_catalog_path(path) || !cat::is_valid_rev(&addon.rev) || !cat::is_valid_source_id(source) {
    return Err(AddonError::new(ERR_NOT_IN_CATALOG, format!("{}: '{}' at '{}' is not a file of catalog/", id, path, addon.rev)));
  }
  let hashed = path == addon.icon && !addon.icon_sha256.is_empty();
  let checked_mime = |bytes: &[u8]| {
    let mime = image_mime(bytes).filter(|m| *m != "image/png")?;
    if bytes.len() as u64 > cap {
      return None;
    }
    if hashed {
      let digest = crate::utils::hash::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(bytes));
      if mime != "image/webp" || !digest.eq_ignore_ascii_case(&addon.icon_sha256) {
        return None;
      }
    }
    Some(mime)
  };
  let cached = media_cache_path(ctx, source, addon, path);
  if let Ok(bytes) = std::fs::read(&cached) {
    if let Some(mime) = checked_mime(&bytes) {
      // The LRU of the cache goes by the time of the last use
      if let Ok(f) = std::fs::File::options().write(true).open(&cached) {
        let _ = f.set_modified(std::time::SystemTime::now());
      }
      return Ok(Some(data_url(mime, &bytes)));
    }
    let _ = std::fs::remove_file(&cached);
  }
  if cache_only {
    return Ok(None);
  }
  let url = cat::catalog_file_url(&catalog.index, addon, path);
  if !cat::is_allowed_url(&url, inst::local_dev_catalog(&catalog.url)) {
    return Err(AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{}: not https://", url)));
  }
  let _permit = MEDIA_DOWNLOADS.acquire().await.expect("static media semaphore is never closed");
  let bytes = http
    .get(&url, cap)
    .await
    .map_err(|e| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{:#}", e)))?
    .ok_or_else(|| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{}: 404", url)))?;
  let mime = checked_mime(&bytes).ok_or_else(|| AddonError::new(ERR_CATALOG_UNAVAILABLE, format!("{}: invalid image, size or digest", url)))?;
  if let Some(parent) = cached.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  let tmp = cached.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
  if std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &cached)).is_ok() {
    schedule_prune(&ctx.catalog_cache_dir);
  } else {
    let _ = std::fs::remove_file(tmp);
  }
  Ok(Some(data_url(mime, &bytes)))
}

/// LRU of the files of `<catalog-cache>\<source>\catalog\`: the least recently used go until the total fits `limit`.
pub fn prune_media(catalog_cache_dir: &Path, limit: u64) {
  let Ok(sources) = std::fs::read_dir(catalog_cache_dir) else { return };
  let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
  for source in sources.flatten().filter(|e| e.path().is_dir()) {
    for f in walkdir::WalkDir::new(source.path().join("catalog")).into_iter().flatten().filter(|f| f.file_type().is_file()) {
      if let Ok(m) = f.metadata() {
        files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), f.path().to_path_buf()));
      }
    }
  }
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
      if let Some(parent) = path.parent() {
        inst::remove_dir_if_empty(parent);
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn images_by_their_bytes() {
    assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nxxxx"), Some("image/png"));
    assert_eq!(image_mime(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
    assert_eq!(image_mime(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
    assert_eq!(image_mime(b"GIF89a"), Some("image/gif"));
    assert_eq!(image_mime(b"<svg onload=alert(1)>"), None);
    assert_eq!(image_mime(b"<html>"), None);
    assert!(data_url("image/png", b"ab").starts_with("data:image/png;base64,YWI="));
  }

  fn addon() -> cat::CatalogAddon {
    let mut a: cat::CatalogAddon = serde_json::from_value(serde_json::json!({"id": "my_addon", "repo": "o/my_addon", "type": "content", "status": "listed"})).unwrap();
    a.icon = "icon.webp".into();
    a.screenshots = vec!["shots/1.jpg".into()];
    a
  }

  #[test]
  fn images_of_catalog_by_their_path() {
    let a = addon();
    assert_eq!(media_cap(&a, "icon.webp"), Some(MAX_ICON_BYTES));
    assert_eq!(media_cap(&a, "shots/1.jpg"), Some(MAX_SCREENSHOT_BYTES));
    // An image of a description: any image of catalog/
    for ok in ["b.jpeg", "x/y/z.webp", "anim.gif", "c.JPG"] {
      assert_eq!(media_cap(&a, ok), Some(MAX_SCREENSHOT_BYTES), "{}", ok);
    }
    for bad in [
      "img/a.PNG", "old.png", "description.md", "img/a.svg", "a.webp.exe", ".webp", "img/.webp", "../a.webp", "a/../b.webp", "./a.webp", "/a.webp",
      "https://x.org/a.webp", "a b.webp", r"a\b.webp", "a.webp?x=1", "a.webp#f", "img//a.webp", "img./a.webp", "", "png",
    ] {
      assert_eq!(media_cap(&a, bad), None, "{}", bad);
    }
    let long = format!("{}.webp", "a".repeat(200));
    assert_eq!(media_cap(&a, &long), None);
  }

  #[test]
  fn one_call_has_a_budget() {
    let mut budget = CallBudget::default();
    assert!(budget.take(&"x".repeat(60), 100));
    assert!(!budget.take(&"x".repeat(50), 100), "over the limit");
    assert!(!budget.spent(100));
    assert!(budget.take(&"x".repeat(40), 100), "a smaller one still fits");
    assert!(budget.spent(100));
  }

  #[test]
  fn the_least_recently_used_go() {
    let root = std::env::temp_dir().join(format!("gw_media_prune_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("src").join("catalog").join("a").join("0123456");
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("old.webp");
    let new = dir.join("new.webp");
    std::fs::write(&old, vec![0u8; 100]).unwrap();
    std::fs::write(&new, vec![0u8; 100]).unwrap();
    let f = std::fs::File::options().write(true).open(&old).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000)).unwrap();
    drop(f);
    // Not the catalog/ of a source: never pruned
    std::fs::write(root.join("index_revisions.json"), vec![0u8; 500]).unwrap();
    prune_media(&root, 150);
    assert!(!old.exists() && new.exists());
    assert!(root.join("index_revisions.json").exists());
    let _ = std::fs::remove_dir_all(&root);
  }
}
