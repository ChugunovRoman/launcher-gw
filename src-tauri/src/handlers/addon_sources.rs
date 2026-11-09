//! Tauri commands of the sources of addons (plans/addons_api_support/11-catalog-distribution.md §7, §9 "Sources", stage
//! K10): add a third-party catalog in two steps (check: a GitHub organization or an `https://` address of
//! `index.json`, its index read and shown; add: the checked one, decision 61/3), remove, switch on and off, order,
//! read one again, reset its protection against a rollback, remove an entry of the config that does not read
//! (decision 61/2). The official source is built in: it cannot be removed, switched off or moved. The state of every
//! source comes with `addons_get_state` (`sources`, `brokenSources`); the work is in `service::addon_sources`.
//!
//! Errors: `ADDONS_ERR_*` codes, `CODE: detail`, as `handlers::addons`.

use std::sync::Arc;

use tauri::State;
use tokio::sync::Mutex;

use crate::configs::AppConfig::AppConfig;
use crate::handlers::addons::sources_context;
use crate::service::addon_catalog as cat;
use crate::service::addon_install::{self as inst, AddonError, NetHttp};
use crate::service::addon_sources::{self as sources, SourceCheck, SourceRef, SourceView};
use crate::service::main::Service;

fn err(e: AddonError) -> String {
  e.to_string()
}

fn not_found(id: &str) -> String {
  err(AddonError::new(sources::ERR_SOURCE_NOT_FOUND, id))
}

fn official(id: &str) -> Result<(), String> {
  if id == cat::OFFICIAL_SOURCE_ID {
    return Err(err(AddonError::new(sources::ERR_SOURCE_OFFICIAL, id)));
  }
  Ok(())
}

/// The state of one source: `refresh` — its index read again now (not the cached copy).
async fn view_of(
  app: &tauri::AppHandle,
  app_config: &State<'_, Arc<Mutex<AppConfig>>>,
  service: &State<'_, Arc<Mutex<Service>>>,
  version_name: Option<&str>,
  id: &str,
  refresh: bool,
) -> Result<SourceView, String> {
  let configured = app_config.lock().await.addon_sources.clone();
  let official_url = inst::official_index_url();
  let r = if id == cat::OFFICIAL_SOURCE_ID {
    SourceRef { id: id.to_string(), url: official_url.clone(), official: true }
  } else {
    let s = configured.iter().find(|s| s.id == id).ok_or_else(|| not_found(id))?;
    SourceRef { id: s.id.clone(), url: s.url.clone(), official: false }
  };
  let ctx = sources_context(app, app_config, service, version_name).await;
  let loaded = sources::load_sources(&NetHttp, &ctx, std::slice::from_ref(&r), refresh).await;
  let lang = app_config.lock().await.lang.clone();
  let revisions = ctx.catalog_cache_dir.join(inst::REVISIONS_FILE);
  sources::source_views(&official_url, &configured, &loaded, &revisions, &lang)
    .into_iter()
    .find(|v| v.id == id)
    .ok_or_else(|| not_found(id))
}

/// The first step of adding a third-party source (§7.1, decision 61/3): `input` — a GitHub organization (`Some-Org`:
/// its repo `index`, `index.json` on the default branch, then `main`, `master`) or the `https://` address of an
/// `index.json`. The index is read now and checked (the schema, the size, HTTPS, sha256, `source.id` — not the
/// official one's, not taken); nothing is saved. The view shows the result (the name in the language of the launcher,
/// the id, the address that answered, the number of addons, the time of the index, the remarks) with the warning
/// about third-party catalogs (§7.4) before "Add".
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_check_source(
  app: tauri::AppHandle,
  app_config: State<'_, Arc<Mutex<AppConfig>>>,
  service: State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  input: String,
) -> Result<SourceCheck, String> {
  let (existing, lang) = {
    let cfg = app_config.lock().await;
    (cfg.addon_sources.clone(), cfg.lang.clone())
  };
  let ctx = sources_context(&app, &app_config, &service, versionName.as_deref()).await;
  let first_party = ctx.first_party_list();
  let probe = sources::probe_source(&NetHttp, &input, &existing, &inst::official_index_url(), &first_party, true).await.map_err(err)?;
  let check = sources::check_of(&probe, &lang, chrono::Utc::now());
  log::info!("addons: source checked: '{}' {} ({} addons, index {}), remarks {:?}", check.id, check.url, check.addons, check.generated_at, check.warnings);
  Ok(check)
}

/// The second step (decision 61/3): adds the source the player saw checked (`url`, `id`, `generatedAt`, `checkedAt`
/// of [`addons_check_source`]). Its index is read again (the copy the check has just fetched) and checked as at the
/// first step; another address or id, an older index or a check older than 30 minutes — `ADDONS_ERR_SOURCE_CHANGED`
/// (the view checks again).
#[tauri::command]
#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub async fn addons_add_source(
  app: tauri::AppHandle,
  app_config: State<'_, Arc<Mutex<AppConfig>>>,
  service: State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  url: String,
  id: String,
  generatedAt: String,
  checkedAt: String,
) -> Result<SourceView, String> {
  let existing = app_config.lock().await.addon_sources.clone();
  let ctx = sources_context(&app, &app_config, &service, versionName.as_deref()).await;
  let first_party = ctx.first_party_list();
  let probe = sources::probe_source(&NetHttp, &url, &existing, &inst::official_index_url(), &first_party, false).await.map_err(err)?;
  let checked = sources::CheckedSource { id, url, generated_at: generatedAt, checked_at: checkedAt };
  sources::confirm_checked(&checked, &probe, chrono::Utc::now()).map_err(err)?;
  let id = probe.index.source.id.clone();
  {
    let mut cfg = app_config.lock().await;
    // Added meanwhile (two clicks): the same checks on the list as it is now
    if let Some(s) = sources::taken_by(&cfg.addon_sources, &id, &probe.url) {
      return Err(err(AddonError::new(sources::ERR_SOURCE_EXISTS, format!("{} ({})", s.id, s.url))));
    }
    let source = sources::new_source(&cfg.addon_sources, &probe);
    log::warn!("addons: third-party source '{}' added: {}", source.id, source.url);
    cfg.addon_sources.push(source);
    cfg.save().map_err(|e| e.to_string())?;
  }
  view_of(&app, &app_config, &service, versionName.as_deref(), &id, false).await
}

/// Removes an entry of the config's `addon_sources` that does not read (decision 61/2): `index` — its place in
/// `brokenSources` of `addons_get_state`. Its content goes to the log.
#[tauri::command]
pub async fn addons_remove_broken_source(app_config: State<'_, Arc<Mutex<AppConfig>>>, index: usize) -> Result<(), String> {
  let mut cfg = app_config.lock().await;
  if index >= cfg.addon_sources_broken.len() {
    return Err(not_found(&format!("#{}", index)));
  }
  let entry = cfg.addon_sources_broken.remove(index);
  log::warn!("addons: broken source entry removed from the config: {}", entry);
  cfg.save().map_err(|e| e.to_string())
}

/// The id of a stored source as the commands compare it: the view sends the id lowercased and trimmed, while an entry
/// edited by hand may keep another case or spaces (it is not loaded, `is_usable`, but must still be removable).
fn same_id(stored: &str, id: &str) -> bool {
  stored.trim().eq_ignore_ascii_case(id)
}

/// Removes a third-party source (§7.3): its installed addons stay, marked "source removed", and get no updates. Its
/// protection against a rollback is kept (the same address added again is still protected). An entry of the config
/// that calls itself by the official id (edited by hand, never loaded) is removed too: the official source itself is
/// never stored.
#[tauri::command]
pub async fn addons_remove_source(app_config: State<'_, Arc<Mutex<AppConfig>>>, id: String) -> Result<(), String> {
  let id = id.trim().to_ascii_lowercase();
  let mut cfg = app_config.lock().await;
  let before = cfg.addon_sources.len();
  cfg.addon_sources.retain(|s| !same_id(&s.id, &id));
  if cfg.addon_sources.len() == before {
    official(&id)?;
    return Err(not_found(&id));
  }
  log::info!("addons: source '{}' removed", id);
  cfg.save().map_err(|e| e.to_string())
}

/// Switches a third-party source on or off (§7.3: off — as removed, reversible).
#[tauri::command]
pub async fn addons_set_source_enabled(app_config: State<'_, Arc<Mutex<AppConfig>>>, id: String, enabled: bool) -> Result<(), String> {
  let id = id.trim().to_ascii_lowercase();
  official(&id)?;
  let mut cfg = app_config.lock().await;
  let mut found = false;
  for s in cfg.addon_sources.iter_mut().filter(|s| same_id(&s.id, &id)) {
    s.enabled = enabled;
    found = true;
  }
  if !found {
    return Err(not_found(&id));
  }
  cfg.save().map_err(|e| e.to_string())
}

/// The order of the third-party sources (§7.3: the official one is always first): `ids` in the new order.
#[tauri::command]
pub async fn addons_set_source_order(app_config: State<'_, Arc<Mutex<AppConfig>>>, ids: Vec<String>) -> Result<(), String> {
  let ids: Vec<String> = ids.into_iter().map(|i| i.trim().to_ascii_lowercase()).collect();
  let mut cfg = app_config.lock().await;
  sources::reorder(&mut cfg.addon_sources, &ids);
  cfg.save().map_err(|e| e.to_string())
}

/// Reads the index of a source again now (not the cached copy) and returns its state.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_refresh_source(
  app: tauri::AppHandle,
  app_config: State<'_, Arc<Mutex<AppConfig>>>,
  service: State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  id: String,
) -> Result<SourceView, String> {
  let id = id.trim().to_ascii_lowercase();
  view_of(&app, &app_config, &service, versionName.as_deref(), &id, true).await
}

/// "Reset the protection" of a source (decision 59/2, stage K10): the `generated_at` remembered for its index is
/// forgotten, so an index older than the one accepted before (`ADDONS_ERR_CATALOG_ROLLBACK`) is taken again — for a
/// source that rebuilt its index. `true` — something was remembered.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_reset_source_protection(
  app: tauri::AppHandle,
  app_config: State<'_, Arc<Mutex<AppConfig>>>,
  service: State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  id: String,
) -> Result<bool, String> {
  let id = id.trim().to_ascii_lowercase();
  let url = if id == cat::OFFICIAL_SOURCE_ID {
    inst::official_index_url()
  } else {
    let cfg = app_config.lock().await;
    cfg.addon_sources.iter().find(|s| s.id == id).map(|s| s.url.clone()).ok_or_else(|| not_found(&id))?
  };
  let ctx = sources_context(&app, &app_config, &service, versionName.as_deref()).await;
  inst::forget_revision(&ctx.catalog_cache_dir.join(inst::REVISIONS_FILE), &url).map_err(err)
}
