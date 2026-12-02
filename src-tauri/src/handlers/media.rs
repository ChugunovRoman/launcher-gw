//! Version media and project news of the release index repo (plans/launcher_redesigne/stage9.md §1.3).

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use tauri::Manager;
use tauri::path::BaseDirectory;
use tokio::sync::Mutex;

use crate::{
  configs::AppConfig::AppConfig,
  consts::BASE_DIR,
  service::{
    index_media::{self, MediaFile, NewsFile, NewsItem, VersionMedia},
    main::Service,
  },
};

async fn current_provider_id(service: &tauri::State<'_, Arc<Mutex<Service>>>) -> Result<String, String> {
  let guard = service.lock().await;
  let api = guard.api_client.current_provider().map_err(|e| e.to_string())?;
  Ok(api.id().to_string())
}

fn image_cache_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
  let base = app.path().resolve(BASE_DIR, BaseDirectory::AppConfig).map_err(|e| e.to_string())?;
  Ok(base.parent().map(|p| p.to_path_buf()).unwrap_or(base).join("index-media"))
}

/// Media of every release that has some, texts in `lang` (else `ru`, else any). Empty when nothing is published or
/// the provider is not reachable without a cached copy.
#[tauri::command]
pub async fn get_version_media(
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  lang: String,
  force: Option<bool>,
) -> Result<HashMap<String, VersionMedia>, String> {
  let provider = current_provider_id(&service).await?;
  let file = index_media::load_media(&provider, force.unwrap_or(false)).await;
  Ok(index_media::localize_media(&file, &lang))
}

/// Project news in `lang`: pinned first, then the newest.
#[tauri::command]
pub async fn get_news(service: tauri::State<'_, Arc<Mutex<Service>>>, lang: String, force: Option<bool>) -> Result<Vec<NewsItem>, String> {
  let provider = current_provider_id(&service).await?;
  let file = index_media::load_news(&provider, force.unwrap_or(false)).await;
  Ok(index_media::localize_news(&file, &lang))
}

/// An image of the index repo (`media/…`, `news/…`) as a `data:` URL.
#[tauri::command]
pub async fn get_index_image(app: tauri::AppHandle, service: tauri::State<'_, Arc<Mutex<Service>>>, path: String) -> Result<String, String> {
  let provider = current_provider_id(&service).await?;
  let dir = image_cache_dir(&app)?;
  index_media::load_image(&dir, &provider, &path).await.map_err(|e| format!("{:#}", e))
}

/// Both files with every language, for the editors of the dev section (always revalidated).
#[tauri::command]
pub async fn get_index_media_raw(service: tauri::State<'_, Arc<Mutex<Service>>>) -> Result<(MediaFile, NewsFile), String> {
  let provider = current_provider_id(&service).await?;
  Ok((index_media::load_media(&provider, true).await, index_media::load_news(&provider, true).await))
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
