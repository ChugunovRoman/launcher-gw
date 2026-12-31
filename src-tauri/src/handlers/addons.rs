//! Tauri commands of the addon catalog (plans/addons_api_support/11-catalog-distribution.md §8, stages K1 and K5): the
//! whole cycle without a view yet — the state (installed + catalog), the plan of an install (the dialog of §8.3
//! step 1), install / update / rollback, remove, enable / disable, the load order, the consent to a local plugin (E5).
//! The work is in `service::addon_catalog` and `service::addon_install`; here — the version, its paths and engine,
//! "one operation at a time", "not while the game runs", the progress events.
//!
//! Errors: `ADDONS_ERR_*` codes, `CODE: detail` (the frontend localizes `app.addons.errors.<CODE>`, shows the detail
//! as is). Progress: the event `addons-progress` (`addon_install::ProgressEvent`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tauri::{Emitter, Manager};
use tokio::sync::Mutex;

use crate::configs::AppConfig::{AddonSource, AppConfig, Version};
use crate::handlers::slots::{game_running, resolve_version_layout};
use crate::service::addon_catalog as cat;
use crate::service::addon_install::{
  self as inst, AddonError, AddonWarning, AddonsContext, AddonsOverview, Catalogs, EngineApiSource, InstallPlan, InstallReport,
  LoadedCatalog, NetHttp, PlanRequest, RemoveOptions,
};
use crate::service::addon_sources::{self as sources, LoadedSources};
use crate::service::addon_conflicts::{self, ConflictsView};
use crate::service::addon_local::{self, LocalKind, LocalPlan, LocalRequest};
use crate::service::addon_media;
use crate::service::addon_slots::{self, GameLayout};
use crate::service::addon_verify::{self, VerifyReport};
use crate::service::game_tracker::GameTracker;
use crate::service::main::Service;

const ADDONS_ERR_NO_VERSION: &str = "ADDONS_ERR_NO_VERSION";
const ADDONS_ERR_GAME_RUNNING: &str = "ADDONS_ERR_GAME_RUNNING";
const ADDONS_ERR_BUSY: &str = "ADDONS_ERR_BUSY";
const EVT_ADDONS_PROGRESS: &str = "addons-progress";
/// `addons_get_state` loads at most so many histories (the rest show the choice of `latest`).
const MAX_HISTORIES_PER_STATE: usize = 64;

/// One change of addons at a time (any install): two would race on `.staging` and addons.ltx.
pub(crate) static OPERATION: std::sync::LazyLock<Mutex<()>> = std::sync::LazyLock::new(|| Mutex::new(()));

fn err(e: AddonError) -> String {
  e.to_string()
}

/// `<launcher data>\<name>` beside `http_cache`.
fn data_dir(app: &tauri::AppHandle, name: &str) -> PathBuf {
  app
    .path()
    .resolve(crate::consts::BASE_DIR, tauri::path::BaseDirectory::AppConfig)
    .ok()
    .and_then(|p| p.parent().map(Path::to_path_buf))
    .unwrap_or_else(std::env::temp_dir)
    .join(name)
}

/// The index entry of the release of a version (the cached index of the current provider; `None` offline). Without it
/// the release of the install is not known (`[addon] game`: every version with `games` gets `gameUnknown`): logged with
/// the reason — the index not readable, or no entry for this version (a local engine, a folder of a developer).
async fn release_entry(service: &tauri::State<'_, Arc<Mutex<Service>>>, version: &Version) -> Option<crate::service::index::ReleaseIndexEntry> {
  let api_client = service.lock().await.api_client.clone();
  let provider_id = match api_client.current_provider() {
    Ok(p) => p.id().to_string(),
    Err(e) => {
      log::warn!("addons: the release of '{}' is not known: no provider of the index of releases ({:#})", version.name, e);
      return None;
    }
  };
  let index = match crate::service::index::load_index(&provider_id).await {
    Ok(index) => index,
    Err(e) => {
      log::warn!("addons: the release of '{}' is not known: the index of releases of '{}' is unavailable ({:#})", version.name, provider_id, e);
      return None;
    }
  };
  let entry = find_release(index, version);
  if entry.is_none() {
    log::warn!("addons: the release of '{}' is not known: the index of releases has no entry for it (path '{}')", version.name, version.path);
  }
  entry
}

fn find_release(index: crate::service::index::ReleaseIndex, version: &Version) -> Option<crate::service::index::ReleaseIndexEntry> {
  index
    .releases
    .into_iter()
    .find(|r| (!version.path.is_empty() && r.path == version.path) || r.name == version.name || r.path == version.name)
}

/// The tags of the patches installed into a version: its markers on disk (`appdata\patches`, the source of truth),
/// else what the config remembers.
fn installed_patch_tags(version: &Version) -> Vec<String> {
  let from_disk = if version.installed_path.is_empty() {
    Vec::new()
  } else {
    crate::utils::patch_markers::read_installed_patches(Path::new(&version.installed_path))
  };
  let patches = if from_disk.is_empty() { &version.installed_updates } else { &from_disk };
  patches.iter().map(|p| p.name.clone()).filter(|n| !n.is_empty()).collect()
}

/// The official addons of an install and the hashes of their plugin libraries (11 §8.6): the manifest of the
/// installed release, the index of the game for its patches.
fn first_party_of_install(
  version: &Version,
  entry: Option<&crate::service::index::ReleaseIndexEntry>,
) -> (Vec<String>, std::collections::HashMap<String, String>) {
  let installed = installed_patch_tags(version);
  let ids = inst::first_party_ids(version.manifest.as_ref(), entry, &installed);
  let plugins = inst::installed_first_party_plugins(version.manifest.as_ref(), &installed, entry);
  (ids, plugins)
}

pub(crate) struct Resolved {
  pub(crate) ctx: AddonsContext,
  api_source: EngineApiSource,
  pub(crate) exe: PathBuf,
  lang: String,
}

pub(crate) async fn resolve(
  app: &tauri::AppHandle,
  app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: &tauri::State<'_, Arc<Mutex<Service>>>,
  version_name: Option<&str>,
) -> Result<Resolved, String> {
  let (version, layout, exe) = resolve_version_layout(app_config, version_name)
    .await
    .map_err(|_| ADDONS_ERR_NO_VERSION.to_string())?;
  let (allow_beta, limit_mb, configured_tool) = {
    let cfg = app_config.lock().await;
    (
      cfg.addons_show_beta,
      cfg.addons_cache_limit_mb.unwrap_or(inst::DEFAULT_CACHE_LIMIT_MB),
      cfg.addons_gw_merge_path.clone().filter(|p| !p.trim().is_empty()),
    )
  };
  let entry = release_entry(service, &version).await;
  let engine_state = exe.parent().and_then(crate::utils::engine::read_engine_state);
  let (api, api_source) = inst::engine_api_of(engine_state.as_ref(), version.engine_pin.as_deref(), entry.as_ref());
  let (first_party, first_party_plugins) = first_party_of_install(&version, entry.as_ref());
  // `[addon] game` (plans/addon_game_compat/plan.md §4.2): the release of the entry and the patches on disk
  let game_release = entry.as_ref().map(|e| inst::game_release_of(e, &installed_patch_tags(&version)));
  // The algo of the deltas: the report of the last start, else `gw_merge version` of the tool beside the engine (the
  // same library), else the constant of the launcher (merge_plan::engine_algo_with_tool)
  let layout_task = layout.clone();
  let reported = tokio::task::spawn_blocking(move || crate::service::merge_report::reported_engine_algo(&layout_task)).await.ok().flatten();
  let tool = addon_conflicts::find_merge_tool(configured_tool.as_deref().map(Path::new), exe.parent());
  let engine_algo = crate::service::merge_plan::engine_algo_with_tool(reported, tool.as_deref()).await;
  Ok(Resolved {
    ctx: AddonsContext {
      paths: addon_slots::addon_paths(&layout),
      layout: Some(layout.clone()),
      engine_api: api.as_deref().and_then(cat::parse_api),
      game_release,
      first_party: (!first_party.is_empty()).then_some(first_party),
      dev_first_party: inst::dev_first_party_ids(),
      first_party_plugins,
      engine_algo,
      allow_beta,
      cache_dir: data_dir(app, "addons-cache"),
      catalog_cache_dir: data_dir(app, "catalog-cache"),
      cache_limit_bytes: limit_mb.saturating_mul(1024 * 1024),
    },
    api_source,
    exe,
    lang: layout.lang,
  })
}

/// The language of the names and descriptions (11 §3.3): the locale the view passes (it changes before `set_lang`
/// saves it), else the one of the config.
fn lang_of(r: &Resolved, lang: Option<String>) -> String {
  lang
    .map(|l| l.trim().to_ascii_lowercase())
    .filter(|l| (2..=8).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase()))
    .unwrap_or_else(|| r.lang.clone())
}

/// The official catalog, refused when its index is older than one accepted before (decision 59/2).
async fn catalog(ctx: &AddonsContext, force: bool) -> Result<LoadedCatalog, AddonError> {
  let url = inst::official_index_url();
  inst::load_catalog_checked(&NetHttp, ctx, &url, true, force).await
}

/// The enabled sources (11 §7.3, K10): the official one, then the third-party ones of the player in their order, each
/// with its own protection against a rollback. Also the sources of the player as configured.
pub(crate) async fn load_all(app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>, ctx: &AddonsContext, force: bool) -> (LoadedSources, Vec<AddonSource>) {
  let configured = app_config.lock().await.addon_sources.clone();
  let refs = sources::enabled_refs(&inst::official_index_url(), &configured);
  let loaded = sources::load_sources(&NetHttp, ctx, &refs, force).await;
  (loaded, configured)
}

/// The catalog an addon is looked up in (the card, the images): the source asked for, else the one the installed addon
/// came from, else the first of the order that lists it (11 §7.3).
fn catalog_for<'a>(set: &'a inst::CatalogSet, scanned: &inst::Installation, id: &str, source: Option<&str>) -> Result<&'a LoadedCatalog, AddonError> {
  if let Some(source) = source.map(str::trim).filter(|s| !s.is_empty()) {
    return set.get(source).ok_or_else(|| AddonError::new(inst::ERR_SOURCE_UNAVAILABLE, format!("{}: {}", source, id)));
  }
  scanned
    .find(id)
    .and_then(|a| set.of_installed(a))
    .or_else(|| set.first_with(id))
    .ok_or_else(|| AddonError::new(inst::ERR_NOT_IN_CATALOG, id))
}

/// The context the commands of the sources load an index with (`handlers::addon_sources`): of the install when one is
/// chosen (its official addons leave a third-party index), else the folders of the launcher only.
pub(crate) async fn sources_context(
  app: &tauri::AppHandle,
  app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: &tauri::State<'_, Arc<Mutex<Service>>>,
  version_name: Option<&str>,
) -> AddonsContext {
  if let Ok(r) = resolve(app, app_config, service, version_name).await {
    return r.ctx;
  }
  AddonsContext {
    paths: addon_slots::AddonPaths {
      game_root: PathBuf::new(),
      addons_dir: PathBuf::new(),
      addons_ltx: PathBuf::new(),
      addons_data: PathBuf::new(),
    },
    layout: None,
    engine_api: None,
    game_release: None,
    first_party: None,
    dev_first_party: inst::dev_first_party_ids(),
    first_party_plugins: std::collections::HashMap::new(),
    engine_algo: String::new(),
    allow_beta: false,
    cache_dir: data_dir(app, "addons-cache"),
    catalog_cache_dir: data_dir(app, "catalog-cache"),
    cache_limit_bytes: 0,
  }
}

/// The source asked for by the view: `None` for an empty one.
fn source_arg(source: Option<String>) -> Option<String> {
  source.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty())
}

/// Not while the game of this install runs (§8.3 step 2) and one operation at a time. What a crash cut off before is
/// put right first (`.staging`, `.trash`).
pub(crate) async fn begin<'a>(game_tracker: &tauri::State<'_, Arc<GameTracker>>, r: &Resolved) -> Result<tokio::sync::MutexGuard<'a, ()>, String> {
  // The lock first, then the game: `process::run_game` claims the tracker first, then checks the lock — so either
  // the launch sees this operation or this operation sees the launch
  let guard = OPERATION.try_lock().map_err(|_| ADDONS_ERR_BUSY.to_string())?;
  if game_running(game_tracker, &r.exe).await {
    return Err(ADDONS_ERR_GAME_RUNNING.to_string());
  }
  let ctx = r.ctx.clone();
  let _ = tokio::task::spawn_blocking(move || inst::recover_interrupted(&ctx)).await;
  Ok(guard)
}

fn progress_emitter(app: &tauri::AppHandle) -> impl Fn(inst::ProgressEvent) + Send + Sync + use<> {
  let app = app.clone();
  let last = std::sync::Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
  move |event: inst::ProgressEvent| {
    // ~5 events a second while downloading, every other stage at once
    if event.stage == "download" && event.done < event.total {
      let mut last = crate::utils::locks::lock(&last);
      if last.elapsed() < std::time::Duration::from_millis(200) {
        return;
      }
      *last = std::time::Instant::now();
    }
    let _ = app.emit(EVT_ADDONS_PROGRESS, &event);
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Reading

/// The Addons API of an install (K1): `.gw_engine.json`, else the index of the game; `None` — unknown.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineApiInfo {
  pub api_version: Option<String>,
  pub source: EngineApiSource,
  /// `first_party_addons` of the release and its patches (E6); empty — the index does not say.
  pub first_party_addons: Vec<String>,
}

#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_get_engine_api(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
) -> Result<EngineApiInfo, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  Ok(EngineApiInfo {
    api_version: r.ctx.engine_api.map(|v| v.to_string()),
    source: r.api_source,
    first_party_addons: r.ctx.first_party_list(),
  })
}

/// The installed addons (load order) and the official catalog. `force` — revalidate the index now. Addons revoked
/// by their catalog are switched off here (§5.3, §7.4) and named in `revokedDisabled`. The catalog being
/// unreachable is no error: `catalogError` is set and the installed ones are still listed.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_get_state(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  force: Option<bool>,
  lang: Option<String>,
) -> Result<AddonsOverview, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let lang = lang_of(&r, lang);
  let (loaded, configured) = load_all(&app_config, &r.ctx, force.unwrap_or(false)).await;
  let running = game_running(&game_tracker, &r.exe).await;
  let mut revoked_disabled = Vec::new();
  if !running {
    if let Ok(_guard) = OPERATION.try_lock() {
      // As `begin`: the lock first, then the game again — a launch claimed between the check above and the lock
      // must not see addons.ltx or a folder change under it
      if !game_running(&game_tracker, &r.exe).await {
        let ctx = r.ctx.clone();
        let _ = tokio::task::spawn_blocking(move || inst::recover_interrupted(&ctx)).await;
        // The official list applies to every addon, the list of a third-party source to its own addons (§7.4); the
        // last one accepted while the official source does not load (E2)
        let official_revoked = loaded.official_revoked.clone();
        let (official_sha, official_ids) = (&official_revoked.sha256, &official_revoked.ids);
        for c in &loaded.set.catalogs {
          match inst::apply_revocations(&r.ctx, c, official_sha, official_ids) {
            Ok(ids) => {
              for id in ids {
                if !revoked_disabled.contains(&id) {
                  revoked_disabled.push(id);
                }
              }
            }
            Err(e) => log::warn!("addons: revocations of {} not applied: {}", c.source_id(), e),
          }
          // A delta written for another `algo` than the engine applies now (15 §7.3): its recomputed file
          let rewritten = addon_verify::refresh_stale_deltas(&NetHttp, &r.ctx, c).await;
          if !rewritten.is_empty() {
            log::info!("addons: deltas of {} written again for {}: {:?}", c.source_id(), r.ctx.engine_algo, rewritten);
          }
        }
      }
    }
  }
  // The histories the recommended versions depend on (a newer version of `latest` passed over may hide a fitting
  // older one); kept in the catalog cache by their hashed names, so a later call reads them from disk
  let mut histories: std::collections::HashMap<String, Vec<cat::CatalogVersion>> = std::collections::HashMap::new();
  let wanted: Vec<(&LoadedCatalog, String)> = loaded
    .set
    .catalogs
    .iter()
    .flat_map(|c| {
      c.index
        .addons
        .iter()
        .filter(|a| inst::needs_history(&c.index, a, r.ctx.engine_api, r.ctx.game_release.as_ref(), r.ctx.allow_beta))
        .map(move |a| (c, a.id.clone()))
    })
    .take(MAX_HISTORIES_PER_STATE)
    .collect();
  use futures_util::{stream, StreamExt};
  let ctx = &r.ctx;
  let mut tasks = Vec::with_capacity(wanted.len());
  for (c, id) in wanted {
    tasks.push(async move {
      let result = inst::load_history(&NetHttp, ctx, c, &id).await;
      (c, id, result)
    });
  }
  let mut pending = stream::iter(tasks).buffer_unordered(6);
  while let Some((c, id, result)) = pending.next().await {
    match result {
      Ok(list) => {
        histories.insert(inst::history_key(c.source_id(), &id), list);
      }
      Err(e) => log::info!("addons: no history of {} {} for the overview: {}", c.source_id(), id, e),
    }
  }
  let ctx = r.ctx.clone();
  drop(pending);
  let view_lang = lang.clone();
  let (loaded, mut overview) = tokio::task::spawn_blocking(move || {
    let mut loaded = loaded;
    let mut pending = Vec::new();
    for catalog in &mut loaded.set.catalogs {
      let cached = inst::cached_stats(&catalog.url);
      if force.unwrap_or(false) || !matches!(cached, Some((_, true))) {
        pending.push(catalog.source_id().to_string());
      }
      catalog.stats = cached.map(|(stats, _)| stats);
    }
    let mut overview = overview_with_report(&ctx, &loaded.set, &histories, &view_lang);
    overview.pending_stats = pending;
    (loaded, overview)
  })
    .await
    .map_err(|e| e.to_string())?;
  overview.engine_api_source = r.api_source;
  overview.catalog_error = loaded.error_of(cat::OFFICIAL_SOURCE_ID).cloned();
  overview.revoked_disabled = revoked_disabled;
  overview.game_running = running;
  let revisions = r.ctx.catalog_cache_dir.join(inst::REVISIONS_FILE);
  overview.sources = sources::source_views(&inst::official_index_url(), &configured, &loaded, &revisions, &lang);
  sources::mark_source_states(&mut overview.installed, &configured, &loaded);
  // The names of the sources as their indexes give them now (shown while a source does not load)
  let mut cfg = app_config.lock().await;
  overview.broken_sources = sources::broken_views(&cfg.addon_sources_broken);
  if sources::refresh_name_cache(&mut cfg.addon_sources, &loaded.set) {
    if let Err(e) = cfg.save() {
      log::warn!("addons: the names of the sources are not saved: {:#}", e);
    }
  }
  drop(cfg);
  remember_media(&configured, versionName, r.ctx, loaded.set).await;
  Ok(overview)
}

/// [`inst::overview`] with the state the engine gave the addons at the last start.
fn overview_with_report(
  ctx: &AddonsContext,
  catalogs: impl Catalogs,
  histories: &std::collections::HashMap<String, Vec<cat::CatalogVersion>>,
  lang: &str,
) -> AddonsOverview {
  let mut view = inst::overview(ctx, catalogs, histories, lang);
  if let Some(layout) = &ctx.layout {
    inst::attach_report(&mut view, &crate::service::merge_report::read_report_addons(layout));
  }
  view
}

/// The card of an addon of a catalog (§9): the description in the language of the launcher (§3.3), the screenshots,
/// every version with its changelog, the links — from the files of its own source (`source`; none — the source of the
/// installed addon, else the first that lists it, 11 §7.3). `version` — the version whose replaced files (`replaces`)
/// the card shows (a version picked in the history, stage 9 A11); none — the recommended one, as before.
#[tauri::command]
#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub async fn addons_get_details(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  id: String,
  lang: Option<String>,
  source: Option<String>,
  version: Option<String>,
) -> Result<inst::AddonDetails, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let lang = lang_of(&r, lang);
  let (loaded, configured) = load_all(&app_config, &r.ctx, false).await;
  let id = id.trim().to_ascii_lowercase();
  let source = source_arg(source);
  let c = catalog_for(&loaded.set, &inst::scan(&r.ctx), &id, source.as_deref()).map_err(err)?;
  let details = inst::addon_details_of(&NetHttp, &r.ctx, c, &id, &lang, version.as_deref()).await.map_err(err)?;
  remember_media(&configured, versionName, r.ctx, loaded.set).await;
  Ok(details)
}

/// The installed addons of a version in the load order, from the install alone (stage 9 A9): no catalog, no network,
/// nothing changed on disk. The page of a version shows them at once; what the catalog knows comes from
/// `addons_get_state`.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_list_installed(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: String,
) -> Result<Vec<inst::InstalledLight>, String> {
  let (version, layout, _exe) = resolve_version_layout(&app_config, Some(versionName.as_str()))
    .await
    .map_err(|_| ADDONS_ERR_NO_VERSION.to_string())?;
  // The official ids by the manifest of the installed release only (the index of the game needs the network)
  let (first_party, first_party_plugins) = first_party_of_install(&version, None);
  let ctx = AddonsContext {
    paths: addon_slots::addon_paths(&layout),
    layout: Some(layout),
    engine_api: None,
    game_release: None,
    first_party: (!first_party.is_empty()).then_some(first_party),
    dev_first_party: inst::dev_first_party_ids(),
    first_party_plugins,
    engine_algo: String::new(),
    allow_beta: false,
    cache_dir: data_dir(&app, "addons-cache"),
    catalog_cache_dir: data_dir(&app, "catalog-cache"),
    cache_limit_bytes: 0,
  };
  tokio::task::spawn_blocking(move || inst::list_installed_light(&ctx))
    .await
    .map_err(|e| e.to_string())
}

/// The warning above the launch button (§9): enabled addons that will not work, local plugins waiting for the
/// consent, revoked or blocked addons. The catalog as cached (no wait for the network when a copy is there); offline
/// without a copy — what the install alone tells. Changes nothing on disk.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_get_warning(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
) -> Result<inst::AddonsWarning, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let (loaded, _) = load_all(&app_config, &r.ctx, false).await;
  let ctx = r.ctx.clone();
  let lang = r.lang.clone();
  let (mut warning, enabled) = tokio::task::spawn_blocking(move || {
    let view = overview_with_report(&ctx, &loaded.set, &std::collections::HashMap::new(), &lang);
    (inst::launch_warning(&view), view.installed.iter().filter(|a| a.enabled).count())
  })
  .await
  .map_err(|e| e.to_string())?;
  // A conflict of files needs the layers of two addons: with fewer enabled the counts are known to be 0 — no plan is
  // asked, nothing is told unavailable (no warning for a player without addons and without gw_merge)
  if enabled < 2 {
    return Ok(warning);
  }
  // The conflicts of files, without the prediction of the merge (that runs in the view): by `gw_merge plan`; no plan —
  // the counts are 0 and `file_conflicts_unavailable` says why (the launcher has no ports of the rules)
  let lines = conflict_lines(&r.ctx);
  let configured = app_config.lock().await.addons_gw_merge_path.clone().filter(|p| !p.trim().is_empty());
  let tool = addon_conflicts::find_merge_tool(configured.as_deref().map(Path::new), r.exe.parent());
  let game_data = r.ctx.layout.as_ref().map(addon_slots::game_data_dir);
  let conflicts = addon_conflicts::conflicts_of(&r.ctx, &lines, false, tool, game_data).await;
  warning.file_conflicts = conflicts.by_order as u64;
  warning.merge_files = conflicts.mergeable as u64;
  warning.file_conflicts_unavailable = conflicts.unavailable_reason;
  Ok(warning)
}

/// What an install would do (§8.3 step 1): the steps with their dependencies, sizes, capabilities, warnings and the
/// source of each (11 §7.3). `version` — a version to roll back to (from the history), `pin` — keep it on "update all",
/// `source` — the source to install from (none — the one it is installed from, else the first that lists it),
/// `switchSource` — "Change the source" of an addon installed from another one.
#[tauri::command]
#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub async fn addons_plan_install(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  id: String,
  version: Option<String>,
  pin: Option<bool>,
  source: Option<String>,
  switchSource: Option<bool>,
) -> Result<InstallPlan, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let (loaded, _) = load_all(&app_config, &r.ctx, false).await;
  let installed = inst::scan(&r.ctx);
  let req = PlanRequest {
    id: id.trim().to_ascii_lowercase(),
    version: version.filter(|v| !v.trim().is_empty()),
    pin: pin.unwrap_or(false),
    source: source_arg(source),
    switch_source: switchSource.unwrap_or(false),
  };
  inst::plan_install(&NetHttp, &r.ctx, &loaded.set, &installed, &req).await.map_err(err)
}

#[allow(clippy::too_many_arguments)]
async fn run_install(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  version_name: Option<String>,
  req: PlanRequest,
  must_be_installed: bool,
  confirmed: Option<Vec<String>>,
) -> Result<InstallReport, String> {
  let r = resolve(&app, &app_config, &service, version_name.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let (loaded, _) = load_all(&app_config, &r.ctx, false).await;
  let installed = inst::scan(&r.ctx);
  // An update, a rollback, a reinstall: of an addon of a catalog, from its own source (the planner takes it, §7.3)
  if must_be_installed && !installed.find(&req.id).is_some_and(inst::installed_from_a_catalog) {
    return Err(err(AddonError::new(inst::ERR_NOT_INSTALLED, req.id.clone())));
  }
  let plan = inst::plan_install(&NetHttp, &r.ctx, &loaded.set, &installed, &req).await.map_err(err)?;
  // E3: exactly what the dialog showed (the index may have changed since: a new dependency, other capabilities)
  inst::check_confirmed(&plan, confirmed.as_deref()).map_err(err)?;
  let progress = progress_emitter(&app);
  let report = inst::execute_plan(&NetHttp, &r.ctx, &loaded.set, &plan, &progress).await.map_err(err)?;
  log::info!("addons: install of {} done: {} step(s), {} warning(s)", req.id, report.done.len(), report.warnings.len());
  // The old markers without the address of their source get it now (decision 61/1)
  let (ctx, set) = (r.ctx.clone(), loaded.set.clone());
  let _ = tokio::task::spawn_blocking(move || inst::remember_catalog_urls(&ctx, &set)).await;
  Ok(report)
}

/// Installs an addon of a catalog with its dependencies (the newest compatible version, or `version`): from `source`
/// (none — the first source that lists it, 11 §7.3); `switchSource` — "Change the source" of an installed one.
#[tauri::command]
#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub async fn addons_install(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  version: Option<String>,
  source: Option<String>,
  switchSource: Option<bool>,
  confirmedSteps: Option<Vec<String>>,
) -> Result<InstallReport, String> {
  let req = PlanRequest {
    id: id.trim().to_ascii_lowercase(),
    version: version.filter(|v| !v.trim().is_empty()),
    pin: false,
    source: source_arg(source),
    switch_source: switchSource.unwrap_or(false),
  };
  run_install(app, app_config, service, game_tracker, versionName, req, false, confirmedSteps).await
}

/// Updates an installed addon of the catalog to the newest compatible version (a pinned one is unpinned: the player
/// asked for it).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_update(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  confirmedSteps: Option<Vec<String>>,
) -> Result<InstallReport, String> {
  let req = PlanRequest { id: id.trim().to_ascii_lowercase(), ..Default::default() };
  run_install(app, app_config, service, game_tracker, versionName, req, true, confirmedSteps).await
}

/// Rolls an installed addon back to `version` (from `latest` or the history) and pins it (§8.3).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_rollback(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  version: String,
  confirmedSteps: Option<Vec<String>>,
) -> Result<InstallReport, String> {
  let req = PlanRequest { id: id.trim().to_ascii_lowercase(), version: Some(version.trim().to_string()), pin: true, ..Default::default() };
  run_install(app, app_config, service, game_tracker, versionName, req, true, confirmedSteps).await
}

/// The catalog revocations are applied by the caller of the blocking operations below.
pub(crate) async fn revoked_of(ctx: &AddonsContext) -> Vec<String> {
  catalog(ctx, false).await.map(|c| c.index.revoked_sha256).unwrap_or_default()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, AddonError> + Send + 'static) -> Result<T, String> {
  tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

/// Removes an addon (§8.4). `disableDependents` — switch off the enabled addons that need it (else refused with
/// `ADDONS_ERR_HAS_DEPENDENTS: <ids>`); `removeSettings` — `appdata\addons\<id>\` too.
/// With `expectedLinkPath` only disconnect that workshop folder, keeping files and settings.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_remove(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  disableDependents: Option<bool>,
  removeSettings: Option<bool>,
  expectedLinkPath: Option<String>,
) -> Result<Vec<AddonWarning>, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let id = id.trim().to_ascii_lowercase();
  if let Some(path) = expectedLinkPath {
    return blocking(move || inst::unlink_addon(&r.ctx, &id, Path::new(&path), false)).await;
  }
  let revoked = revoked_of(&r.ctx).await;
  let opts = RemoveOptions {
    disable_dependents: disableDependents.unwrap_or(false),
    remove_settings: removeSettings.unwrap_or(false),
  };
  blocking(move || inst::remove_addon(&r.ctx, &id, &opts, &revoked)).await
}

/// `enabled = true|false` (§8.4); warnings: the enabled dependents, the saves, missing dependencies, a local plugin
/// without consent.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_set_enabled(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  enabled: bool,
) -> Result<Vec<AddonWarning>, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let revoked = revoked_of(&r.ctx).await;
  let id = id.trim().to_ascii_lowercase();
  blocking(move || inst::set_enabled(&r.ctx, &id, enabled, &revoked)).await
}

/// The load order (§8.5): `order` — the ids in the new order (an addon above its dependency is refused,
/// `ADDONS_ERR_ORDER`); none — "Arrange automatically". Returns the order written.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_set_order(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  order: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let revoked = revoked_of(&r.ctx).await;
  blocking(move || inst::set_order(&r.ctx, order.as_deref(), &revoked)).await
}

/// The consent of the player to load the plugin of a local addon (E5; the dialog is K6): `agree` writes
/// `plugin_consent` and `plugin_sha256` = the SHA-256 of the library now; not `agree` removes them.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_plugin_consent(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  agree: bool,
) -> Result<Option<String>, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let revoked = revoked_of(&r.ctx).await;
  let id = id.trim().to_ascii_lowercase();
  blocking(move || inst::record_plugin_consent(&r.ctx, &id, agree, &revoked)).await
}

/// Global options of the catalog (§8.9): pre-release versions, the limit of the archive cache (MB, 0 — default), the
/// `gw_merge` of the prediction of the merge (K7; `""` — beside the engine).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_set_options(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  showBeta: Option<bool>,
  cacheLimitMb: Option<u64>,
  gwMergePath: Option<String>,
) -> Result<(), String> {
  let mut cfg = app_config.lock().await;
  if let Some(path) = gwMergePath {
    // "" — beside the engine again
    cfg.addons_gw_merge_path = Some(path.trim().to_string()).filter(|p| !p.is_empty());
  }
  if let Some(beta) = showBeta {
    cfg.addons_show_beta = beta;
  }
  if let Some(limit) = cacheLimitMb {
    cfg.addons_cache_limit_mb = (limit > 0).then_some(limit);
  }
  cfg.save().map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------------------------------
// K7: from a file or a folder, "Verify files", conflicts of files, images, the update check

fn local_kind(kind: &str) -> Result<LocalKind, String> {
  match kind {
    "zip" => Ok(LocalKind::Zip),
    "folder" => Ok(LocalKind::Folder),
    "link" => Ok(LocalKind::Link),
    _ => Err(err(AddonError::new(inst::ERR_PACKAGE, format!("kind '{}'", kind)))),
  }
}

/// The catalog for an install from a file: it only says whether the id is there too (§8.7) and what is revoked; no
/// catalog is no error.
async fn optional_catalog(ctx: &AddonsContext) -> Option<LoadedCatalog> {
  catalog(ctx, false).await.map_err(|e| log::info!("addons: no catalog for a local install: {}", e)).ok()
}

/// What an install from a `.zip` (`kind = zip`), a copy of a folder (`folder`) or a link to a folder of development
/// (`link`) would do (11 §8.7, K7). Changes nothing.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_plan_local(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  kind: String,
  path: String,
) -> Result<LocalPlan, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let kind = local_kind(&kind)?;
  let c = optional_catalog(&r.ctx).await;
  blocking(move || addon_local::plan_local(&r.ctx, c.as_ref(), kind, Path::new(path.trim()))).await
}

/// Installs from a `.zip`, a folder (copied) or links a folder of development (11 §8.7, K7). `replace` — replace the
/// launcher's install of the same id the plan named; `expectedId` — the id the dialog showed.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_install_local(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  kind: String,
  path: String,
  replace: Option<bool>,
  expectedId: Option<String>,
) -> Result<InstallReport, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let kind = local_kind(&kind)?;
  let _guard = begin(&game_tracker, &r).await?;
  let c = optional_catalog(&r.ctx).await;
  let req = LocalRequest {
    kind,
    path: PathBuf::from(path.trim()),
    replace: replace.unwrap_or(false),
    expected_id: expectedId.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()),
  };
  let progress = progress_emitter(&app);
  blocking(move || addon_local::install_local(&r.ctx, c.as_ref(), &req, &progress)).await
}

/// "Verify files" (11 §8.2, K7): `ids` — these addons, none — every addon the launcher installed. The files against
/// the package, and the delta of the merge written again from the catalog (15 §7.3).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_verify(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  ids: Option<Vec<String>>,
) -> Result<Vec<VerifyReport>, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let (loaded, _) = load_all(&app_config, &r.ctx, false).await;
  let ids: Option<Vec<String>> = ids.map(|l| l.into_iter().map(|i| i.trim().to_ascii_lowercase()).collect());
  let reports = addon_verify::verify_addons(&NetHttp, &r.ctx, &loaded.set, ids.as_deref()).await.map_err(err)?;
  // The old markers without the address of their source get it now (decision 61/1)
  let (ctx, set) = (r.ctx.clone(), loaded.set.clone());
  let _ = tokio::task::spawn_blocking(move || inst::remember_catalog_urls(&ctx, &set)).await;
  Ok(reports)
}

/// Installs the installed version of an addon of the catalog again (the repair of "Verify files"); a pinned one stays
/// pinned.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_reinstall(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
) -> Result<InstallReport, String> {
  let id = id.trim().to_ascii_lowercase();
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let installed = inst::scan(&r.ctx);
  let addon = installed.find(&id).ok_or_else(|| err(AddonError::new(inst::ERR_NOT_INSTALLED, id.clone())))?;
  let version = addon.version().map(str::to_string).ok_or_else(|| err(AddonError::new(inst::ERR_NOT_INSTALLED, id.clone())))?;
  let pin = addon.marker.as_ref().is_some_and(|m| m.pinned);
  let req = PlanRequest { id, version: Some(version), pin, ..Default::default() };
  run_install(app, app_config, service, game_tracker, versionName, req, true, None).await
}

/// The lines of `[conflicts]` of the install (none when the file cannot be read).
pub(crate) fn conflict_lines(ctx: &AddonsContext) -> Vec<(String, String)> {
  match addon_slots::read_conflict_lines(&ctx.paths.addons_ltx) {
    Ok(lines) => lines.unwrap_or_default(),
    Err(e) => {
      log::info!("addons: [conflicts] not read: {}", e);
      Vec::new()
    }
  }
}

/// The conflicts of the files of the enabled addons before the start (11 §8.5, K7), by `gw_merge plan` (the one of the
/// settings, else beside the engine); no plan — `unavailable` with the reason, nothing listed. `predict` — the merge of
/// the text files predicted (`--merge`) when the base is loose.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_get_conflicts(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  predict: Option<bool>,
) -> Result<ConflictsView, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let configured = app_config.lock().await.addons_gw_merge_path.clone().filter(|p| !p.trim().is_empty());
  let tool = addon_conflicts::find_merge_tool(configured.as_deref().map(Path::new), r.exe.parent());
  let game_data = r.ctx.layout.as_ref().map(addon_slots::game_data_dir);
  let lines = conflict_lines(&r.ctx);
  Ok(addon_conflicts::conflicts_of(&r.ctx, &lines, predict.unwrap_or(false), tool, game_data).await)
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct MediaRequest {
  pub id: String,
  #[serde(default)]
  pub rev: Option<String>,
  pub path: String,
  /// The source of the addon (K10); none — the source of the installed addon, else the first that lists it.
  #[serde(default)]
  pub source: Option<String>,
}

/// Use the exact snapshot shown by the overview or details page. Resolving the game,
/// scanning folders and cloning the full index for every visible icon is expensive.
struct MediaSnapshot {
  refs: Vec<sources::SourceRef>,
  version: Option<String>,
  ctx: AddonsContext,
  set: inst::CatalogSet,
}

static MEDIA_CATALOG: Mutex<Option<Arc<MediaSnapshot>>> = Mutex::const_new(None);

async fn remember_media(configured: &[AddonSource], version: Option<String>, ctx: AddonsContext, set: inst::CatalogSet) {
  let refs = sources::enabled_refs(&inst::official_index_url(), configured);
  *MEDIA_CATALOG.lock().await = Some(Arc::new(MediaSnapshot { refs, version, ctx, set }));
}

/// Resolve an id only against an accepted catalog. Never take a URL from the view or hold the media lock over HTTP.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_get_stats(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  versionName: Option<String>,
  source: String,
  force: bool,
) -> Result<Option<std::collections::BTreeMap<String, (u64, u64)>>, String> {
  let refs = sources::enabled_refs(&inst::official_index_url(), &app_config.lock().await.addon_sources);
  let snapshot = MEDIA_CATALOG.lock().await.clone();
  let Some(snapshot) = snapshot.filter(|s| s.refs == refs && s.version == versionName) else { return Ok(None) };
  let Some(catalog) = snapshot.set.get(&source) else { return Ok(None) };
  let Some(stats) = inst::load_stats(&NetHttp, &catalog.url, force).await else { return Ok(None) };
  Ok(Some(catalog.index.addons.iter().filter_map(|a| stats.of(&a.id).map(|pair| (a.id.clone(), pair))).collect()))
}

/// Icons, screenshots and the images of descriptions of the catalog (decision 59/4): each `{id, path}` (the `icon` /
/// `screenshots` of the views, an image of `catalog/` a description names) as a `data:` URL, `null` — not available
/// (logged) or over [`addon_media::MAX_MEDIA_BYTES_PER_CALL`] in this call. Fetched over HTTPS by the backend, kept in
/// `catalog-cache`.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_get_media(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  items: Vec<MediaRequest>,
  cacheOnly: Option<bool>,
) -> Result<Vec<Option<String>>, String> {
  let refs = sources::enabled_refs(&inst::official_index_url(), &app_config.lock().await.addon_sources);
  let mut memo = MEDIA_CATALOG.lock().await;
  if memo.as_ref().is_none_or(|m| m.refs != refs || m.version != versionName) {
    let ctx = resolve(&app, &app_config, &service, versionName.as_deref()).await?.ctx;
    let set = sources::load_sources(&NetHttp, &ctx, &refs, false).await.set;
    *memo = Some(Arc::new(MediaSnapshot { refs, version: versionName, ctx, set }));
  }
  let snapshot = Arc::clone(memo.as_ref().unwrap());
  drop(memo);
  let set = &snapshot.set;
  if set.catalogs.is_empty() {
    return Err(err(AddonError::new(inst::ERR_CATALOG_UNAVAILABLE, "no catalog loaded")));
  }
  let mut scanned = None;
  let mut out = Vec::with_capacity(items.len());
  // At most MAX_MEDIA_BYTES_PER_CALL handed back in all: the rest is `null`, the view asks again later
  let limit = addon_media::MAX_MEDIA_BYTES_PER_CALL;
  let mut budget = addon_media::CallBudget::default();
  for item in items.iter().take(256) {
    if budget.spent(limit) {
      log::info!("addons: image {} {}: over {} bytes in one call, not sent", item.id, item.path, limit);
      out.push(None);
      continue;
    }
    let id = item.id.trim();
    // The images of an addon come from its own source, by its own templates (11 §7.3)
    let found = if let Some(source) = item.source.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
      set.get(source).ok_or_else(|| AddonError::new(inst::ERR_SOURCE_UNAVAILABLE, source))
    } else {
      catalog_for(set, scanned.get_or_insert_with(|| inst::scan(&snapshot.ctx)), id, None)
    };
    let result = match found {
      Ok(c) => addon_media::load_media(&NetHttp, &snapshot.ctx, c, id, item.path.trim(), item.rev.as_deref(), cacheOnly.unwrap_or(false)).await,
      Err(e) => Err(e),
    };
    match result {
      Ok(None) => out.push(None),
      Ok(Some(url)) if budget.take(&url, limit) => out.push(Some(url)),
      Ok(_) => {
        log::info!("addons: image {} {}: over {} bytes in one call, not sent", item.id, item.path, limit);
        out.push(None);
      }
      Err(e) => {
        log::info!("addons: image {} {}: {}", item.id, item.path, e);
        out.push(None);
      }
    }
  }
  out.resize(items.len(), None);
  Ok(out)
}

/// The updates of the installed addons of the catalog (§8.8): at the start of the launcher, in the background, with
/// the cached index (revalidated after its TTL); changes nothing on disk.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesInfo {
  pub count: usize,
  pub ids: Vec<String>,
}

#[tauri::command]
#[allow(non_snake_case)]
pub async fn addons_check_updates(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
) -> Result<UpdatesInfo, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let (loaded, _) = load_all(&app_config, &r.ctx, false).await;
  if loaded.set.catalogs.is_empty() {
    return Err(err(loaded.error_of(cat::OFFICIAL_SOURCE_ID).cloned().unwrap_or_else(|| AddonError::new(inst::ERR_CATALOG_UNAVAILABLE, ""))));
  }
  let ctx = r.ctx.clone();
  let lang = r.lang.clone();
  let ids = tokio::task::spawn_blocking(move || {
    let installed = inst::installed_rows(&ctx, &loaded.set, &inst::scan(&ctx), &std::collections::HashMap::new(), &lang);
    installed.into_iter().filter(|a| a.update.is_some()).map(|a| a.id).collect::<Vec<_>>()
  })
  .await
  .map_err(|e| e.to_string())?;
  Ok(UpdatesInfo { count: ids.len(), ids })
}

/// Is an operation of addons running now (`process::run_game` refuses to start the game meanwhile: the folder of an
/// addon may be half swapped and addons.ltx half written).
pub(crate) fn operation_running() -> bool {
  OPERATION.try_lock().is_err()
}

/// Before a start of the game (`process::run_game`): the `plugin_sha256` of the official addons follow the manifests
/// of the installed release and patches — a patch of the game may have replaced a DLL, and the engine refuses a plugin
/// with another hash (E5) — and an official addon a patch brought is put into the list. `first_party_addons` and the
/// hashes of the patches come from the cached index of the game (no network wait when a copy is there), the release's
/// from its manifest. Skipped while an operation of addons runs. Best effort: a failure is logged, the launch goes on.
pub(crate) async fn refresh_plugin_hashes_before_launch(version: Version, cmd_params: String, lang: String, provider_id: Option<String>) {
  let entry = match provider_id.as_deref().filter(|p| !p.is_empty()) {
    Some(provider) => {
      // A week-old copy of the index is good enough for the official addons
      let ttl = std::time::Duration::from_secs(7 * 24 * 3600);
      match crate::service::index::load_index_with_ttl(provider, ttl).await {
        Ok(index) => find_release(index, &version),
        Err(e) => {
          log::info!("addons: no index for the official addons before the launch: {:#}", e);
          None
        }
      }
    }
    None => None,
  };
  let Ok(guard) = OPERATION.try_lock() else {
    log::warn!("addons: an operation of addons runs, appdata/addons.ltx is not refreshed before the launch");
    return;
  };
  let _ = tokio::task::spawn_blocking(move || {
    let _guard = guard;
    let (first_party, first_party_plugins) = first_party_of_install(&version, entry.as_ref());
    refresh_before_launch_blocking(&version, &cmd_params, &lang, first_party, first_party_plugins);
  })
  .await;
}

fn refresh_before_launch_blocking(
  version: &Version,
  cmd_params: &str,
  lang: &str,
  first_party: Vec<String>,
  first_party_plugins: std::collections::HashMap<String, String>,
) {
  let game_root = crate::handlers::user_ltx::resolve_game_root(version);
  let layout = GameLayout {
    fsgame: version.fsgame_path.as_ref().map(PathBuf::from).unwrap_or_else(|| game_root.join("fsgame.ltx")),
    game_root,
    user_ltx: version.userltx_path.as_ref().map(PathBuf::from),
    cmd_params: cmd_params.to_string(),
    lang: lang.to_string(),
  };
  let ctx = AddonsContext {
    paths: addon_slots::addon_paths(&layout),
    layout: Some(layout),
    engine_api: None,
    game_release: None,
    first_party: (!first_party.is_empty()).then_some(first_party),
    dev_first_party: inst::dev_first_party_ids(),
    first_party_plugins,
    engine_algo: String::new(),
    allow_beta: false,
    cache_dir: PathBuf::new(),
    catalog_cache_dir: PathBuf::new(),
    cache_limit_bytes: 0,
  };
  // An operation cut off by a crash: the addon is put back before the engine looks for it
  let restored = inst::recover_interrupted(&ctx);
  if !restored.is_empty() {
    log::warn!("addons: put back before the launch: {:?}", restored);
  }
  match inst::refresh_first_party_hashes(&ctx) {
    Ok(true) => log::info!("addons: plugin_sha256 of the official addons updated in {:?}", ctx.paths.addons_ltx),
    Ok(false) => {}
    Err(e) => log::warn!("addons: plugin_sha256 not refreshed: {}", e),
  }
}
