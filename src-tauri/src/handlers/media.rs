//! Version media and project news of the release index repo (plans/launcher_redesigne/stage9.md §1.3).

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use base64::Engine as _;

use tauri::Manager;
use tauri::path::BaseDirectory;
use tokio::sync::Mutex;

use crate::{
  configs::AppConfig::AppConfig,
  consts::{BASE_DIR, GITHUB_PID, GITLAB_PID},
  service::{
    index_media::{self, MediaFile, NewImage, NewsFile, NewsItem, PublishResult, VersionMedia},
    local_media::{self, LocalMediaInput},
    main::Service,
  },
};

async fn current_provider_id(service: &tauri::State<'_, Arc<Mutex<Service>>>) -> Result<String, String> {
  let guard = service.lock().await;
  let api = guard.api_client.current_provider().map_err(|e| e.to_string())?;
  Ok(api.id().to_string())
}

/// Providers whose cached copy of the index files is read on start, best first: the current one, the saved choice,
/// then the rest. Neither the service nor the config is waited for: right on start they may be busy (provider checks,
/// the bootstrap), and the order is only a preference — every provider's copy is tried anyway.
async fn cache_provider_order(app: &tauri::AppHandle, service: &tauri::State<'_, Arc<Mutex<Service>>>) -> Vec<String> {
  let mut ids: Vec<String> = Vec::new();
  if let Ok(guard) = service.try_lock() {
    if let Ok(api) = guard.api_client.current_provider() {
      ids.push(api.id().to_string());
    }
  }
  if let Some(cfg) = app.try_state::<Arc<Mutex<AppConfig>>>() {
    if let Ok(guard) = cfg.try_lock() {
      if let Some(saved) = guard.selected_provider_id.clone() {
        ids.push(saved);
      }
    }
  }
  ids.extend([GITHUB_PID.to_string(), GITLAB_PID.to_string()]);
  let mut seen = std::collections::HashSet::new();
  ids.retain(|id| seen.insert(id.clone()));
  ids
}

/// `<launcher data>\local-media`: the media of the versions the player added himself (`local_media`).
pub(crate) fn local_media_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
  let base = app.path().resolve(BASE_DIR, BaseDirectory::AppConfig).map_err(|e| e.to_string())?;
  Ok(base.parent().map(|p| p.to_path_buf()).unwrap_or(base).join("local-media"))
}

fn image_cache_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
  let base = app.path().resolve(BASE_DIR, BaseDirectory::AppConfig).map_err(|e| e.to_string())?;
  Ok(base.parent().map(|p| p.to_path_buf()).unwrap_or(base).join("index-media"))
}

/// Media of every release that has some, texts in `lang` (else `ru`, else any). Empty when nothing is published or
/// the provider is not reachable without a cached copy. `cached` — only the copy on disk, no network and no provider
/// needed (the first paint on start; the view revalidates once the providers answer).
#[tauri::command]
pub async fn get_version_media(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  lang: String,
  force: Option<bool>,
  cached: Option<bool>,
) -> Result<HashMap<String, VersionMedia>, String> {
  if cached.unwrap_or(false) {
    let file = index_media::load_media_cached(&cache_provider_order(&app, &service).await);
    return Ok(index_media::localize_media(&file, &lang));
  }
  let provider = current_provider_id(&service).await?;
  let file = index_media::load_media(&provider, force.unwrap_or(false)).await;
  Ok(index_media::localize_media(&file, &lang))
}

/// Project news in `lang`: pinned first, then the newest.
#[tauri::command]
pub async fn get_news(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  lang: String,
  force: Option<bool>,
  cached: Option<bool>,
) -> Result<Vec<NewsItem>, String> {
  if cached.unwrap_or(false) {
    let file = index_media::load_news_cached(&cache_provider_order(&app, &service).await);
    return Ok(index_media::localize_news(&file, &lang));
  }
  let provider = current_provider_id(&service).await?;
  let file = index_media::load_news(&provider, force.unwrap_or(false)).await;
  Ok(index_media::localize_news(&file, &lang))
}

/// An image of the index repo (`media/…`, `news/…`) as a `data:` URL: a cached copy right away (no provider needed),
/// else downloaded from the current provider.
#[tauri::command]
pub async fn get_index_image(app: tauri::AppHandle, service: tauri::State<'_, Arc<Mutex<Service>>>, path: String) -> Result<String, String> {
  // An image of a version the player decorated himself (only on this PC).
  if path.starts_with(local_media::LOCAL_PREFIX) {
    let root = local_media_root(&app)?;
    return local_media::load_image(&root, &path).ok_or_else(|| format!("LOCAL_IMAGE_MISSING: {}", path));
  }
  let dir = image_cache_dir(&app)?;
  if let Some(url) = index_media::cached_image(&dir, &path) {
    return Ok(url);
  }
  let provider = current_provider_id(&service).await?;
  index_media::load_image(&dir, &provider, &path).await.map_err(|e| format!("{:#}", e))
}

/// Media of the versions the player added himself, by the version name (read from disk, no network).
#[tauri::command]
pub async fn get_local_media(app: tauri::AppHandle) -> Result<HashMap<String, VersionMedia>, String> {
  let root = local_media_root(&app)?;
  Ok(tokio::task::spawn_blocking(move || local_media::load_all(&root)).await.map_err(|e| e.to_string())?)
}

/// Saves the media of a version the player added himself; `None` — nothing left (the media was removed).
/// `images` — the new images the media names as `local/_new/<file>`.
#[tauri::command]
pub async fn save_local_media(
  app: tauri::AppHandle,
  name: String,
  media: LocalMediaInput,
  images: Vec<NewImage>,
) -> Result<Option<VersionMedia>, String> {
  let root = local_media_root(&app)?;
  tokio::task::spawn_blocking(move || local_media::save(&root, &name, media, images))
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("LOCAL_MEDIA_SAVE_FAILED: {:#}", e))
}

/// Both files with every language, for the editors of the dev section (always revalidated).
#[tauri::command]
pub async fn get_index_media_raw(service: tauri::State<'_, Arc<Mutex<Service>>>) -> Result<(MediaFile, NewsFile), String> {
  let api_client = { service.lock().await.api_client.clone() };
  let api = api_client.current_provider().map_err(|e| e.to_string())?;
  // Through the API: right after a publish the raw CDN may still serve the old file (a false conflict next time).
  let media: MediaFile = index_media::load_live(api, index_media::MEDIA_FILE).await.map_err(|e| format!("{:#}", e))?;
  let news: NewsFile = index_media::load_live(api, index_media::NEWS_FILE).await.map_err(|e| format!("{:#}", e))?;
  Ok((media, news))
}

/// How many seen news ids are kept (the oldest go first).
const NEWS_SEEN_LIMIT: usize = 300;

/// Ids of the news the player has seen (the "new" badge of the home item).
#[tauri::command]
pub async fn get_news_seen(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>) -> Result<Vec<String>, String> {
  Ok(app_config.lock().await.news_seen.clone())
}

/// Mark news as seen; returns the whole list.
#[tauri::command]
pub async fn mark_news_seen(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, ids: Vec<String>) -> Result<Vec<String>, String> {
  let mut cfg = app_config.lock().await;
  let mut changed = false;
  for id in ids.into_iter().filter(|i| !i.trim().is_empty()) {
    if !cfg.news_seen.contains(&id) {
      cfg.news_seen.push(id);
      changed = true;
    }
  }
  if changed {
    let extra = cfg.news_seen.len().saturating_sub(NEWS_SEEN_LIMIT);
    cfg.news_seen.drain(..extra);
    cfg.save().map_err(|e| e.to_string())?;
  }
  Ok(cfg.news_seen.clone())
}

/// Publish the version media and / or the news (with their new images) to every provider: the current one first
/// (checked against `base_*_updated_at` — the files the editor loaded), then the others as mirrors. Each provider gets
/// its own result, so a failed one can be retried alone (`providers`).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn publish_index_media(
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  media: Option<MediaFile>,
  news: Option<NewsFile>,
  images: Vec<NewImage>,
  baseMediaUpdatedAt: String,
  baseNewsUpdatedAt: String,
  providers: Option<Vec<String>>,
) -> Result<Vec<PublishResult>, String> {
  index_media::validate(media.as_ref(), news.as_ref(), &images).map_err(|e| format!("{:#}", e))?;
  if media.is_none() && news.is_none() && images.is_empty() {
    return Ok(vec![]);
  }
  let decoded: Vec<(String, Vec<u8>)> = images
    .iter()
    .map(|i| {
      let bytes = base64::engine::general_purpose::STANDARD.decode(&i.data).map_err(|e| format!("{}: {}: {}", index_media::ERR_MEDIA_INVALID, i.path, e))?;
      if bytes.len() as u64 > index_media::MAX_IMAGE_BYTES {
        return Err(format!("{}: {} is larger than {} bytes", index_media::ERR_MEDIA_INVALID, i.path, index_media::MAX_IMAGE_BYTES));
      }
      Ok((i.path.clone(), bytes))
    })
    .collect::<Result<_, String>>()?;

  // One time stamp for every provider: the mirrors carry the same files.
  let now = chrono::Utc::now().to_rfc3339();
  let media = media.map(|mut m| {
    m.schema = index_media::MEDIA_SCHEMA_VERSION;
    m.updated_at = now.clone();
    m
  });
  let news = news.map(|mut n| {
    n.schema = index_media::MEDIA_SCHEMA_VERSION;
    n.updated_at = now.clone();
    n
  });

  let (api_client, current) = {
    let guard = service.lock().await;
    let current = guard.api_client.current_provider().map_err(|e| e.to_string())?.id().to_string();
    (guard.api_client.clone(), current)
  };
  let mut ids = api_client.get_provider_ids();
  ids.sort_by_key(|id| *id != current); // the current provider first
  if let Some(only) = &providers {
    ids.retain(|id| only.contains(id));
  }

  let _guard = PUBLISH_MEDIA_LOCK.lock().await;

  // A retry of mirrors alone (the current provider not in the call) may only copy what the current provider already
  // holds: else a payload the current one refused (a conflict) would overwrite the mirror unchecked. The mirror then
  // gets the very `updated_at` of the current provider, so both carry the same files.
  let (mut media, mut news) = (media, news);
  if !ids.iter().any(|id| *id == current) && !ids.is_empty() {
    let api = api_client.current_provider().map_err(|e| e.to_string())?;
    let mismatch = |what: &str| format!("{}: {} differs from the one of '{}' — publish to it first", index_media::ERR_MEDIA_CONFLICT, what, current);
    if let Some(m) = media.as_mut() {
      let live: MediaFile = index_media::load_live(api, index_media::MEDIA_FILE).await.map_err(|e| format!("{:#}", e))?;
      if live.versions != m.versions {
        return Err(mismatch(index_media::MEDIA_FILE));
      }
      m.updated_at = live.updated_at;
    }
    if let Some(n) = news.as_mut() {
      let live: NewsFile = index_media::load_live(api, index_media::NEWS_FILE).await.map_err(|e| format!("{:#}", e))?;
      if live.items != n.items {
        return Err(mismatch(index_media::NEWS_FILE));
      }
      n.updated_at = live.updated_at;
    }
  }
  let stamp = media.as_ref().map(|m| m.updated_at.clone()).or_else(|| news.as_ref().map(|n| n.updated_at.clone())).unwrap_or_else(|| now.clone());

  let mut out = Vec::new();
  let mut current_failed = false;
  for id in ids {
    // The mirrors follow the current provider: when it refused (a conflict, no access), they are not written either,
    // so the providers never diverge. A retry of a mirror alone (`providers` without the current one) still runs.
    if current_failed {
      out.push(PublishResult {
        provider: id,
        ok: false,
        error: Some(index_media::ERR_MEDIA_SKIPPED.to_string()),
        uploaded: 0,
        updated_at: String::new(),
        written: vec![],
      });
      continue;
    }
    let mut written = Vec::new();
    let result = match api_client.get_provider(&id) {
      Ok(api) => {
        let base = (id == current).then_some((baseMediaUpdatedAt.as_str(), baseNewsUpdatedAt.as_str()));
        index_media::publish_to(api, media.as_ref(), news.as_ref(), &decoded, base, &mut written).await
      }
      Err(e) => Err(e),
    };
    let updated_at = if written.is_empty() { String::new() } else { stamp.clone() };
    out.push(match result {
      Ok(uploaded) => PublishResult { provider: id, ok: true, error: None, uploaded, updated_at, written },
      Err(e) => {
        log::error!("publish_index_media: {}: {:#}", id, e);
        current_failed = id == current;
        PublishResult { provider: id, ok: false, error: Some(format!("{:#}", e)), uploaded: 0, updated_at, written }
      }
    });
  }
  Ok(out)
}

/// One publish of the media / news at a time.
static PUBLISH_MEDIA_LOCK: std::sync::LazyLock<Mutex<()>> = std::sync::LazyLock::new(|| Mutex::new(()));
