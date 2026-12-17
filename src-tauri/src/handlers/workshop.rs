//! Tauri commands of the workshop of the author, "Мастерская" (plans/addon_workshop/impl.md §3): the environment, the
//! list of the own addons, creating one from the built-in template, the card and the manifest, git of the card, the
//! repo (the request in the official catalog, "own GitHub", linking), the state of the releases.
//!
//! The work is in `service::workshop*`. A command that changes a folder takes only a folder of the list (`workshop_import`
//! adds one), never a folder of a game install. Testing in the game goes through `addons_install_local(kind = link)` /
//! `addons_remove`; `workshop_list` tells which installs a folder is linked to.
//!
//! Errors: `WORKSHOP_ERR_*` codes, `CODE: detail` (the frontend localizes `ui.workshop.errors.<CODE>`). Progress of
//! `workshop_create`: the event `workshop-create-progress` (`{ step, state, detail }`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{Emitter, Manager};
use tokio::sync::Mutex;

use crate::configs::AppConfig::{AppConfig, Version, WorkshopEntry, WorkshopMode};
use crate::service::addon_install::{self as inst, AddonsContext};
use crate::service::addon_local;
use crate::service::addon_slots::{self, GameLayout};
use crate::service::game_tracker::GameTracker;
use crate::service::main::Service;
use crate::service::workshop::{
  self as ws, ApplicationState, Card, CreateProgress, CreateRequest, EnvCheck, EnvRow, IdCheck, ImagesArg, Manifest, ReleaseStatus,
  WorkshopAddon, werr,
};
use crate::service::workshop_git::{self as git, Commit, GitState};
use crate::service::workshop_github as gh;
use crate::service::workshop_template::{self as tpl, TemplateDiff};

const EVT_CREATE_PROGRESS: &str = "workshop-create-progress";
const ERR_NO_TOKEN: &str = "WORKSHOP_ERR_NO_TOKEN";
const ERR_NO_INVITATION: &str = "WORKSHOP_ERR_NO_INVITATION";
const ERR_INTERRUPTED: &str = "WORKSHOP_ERR_INTERRUPTED";
/// The repo is made and the card pushed, but its variable `CATALOG_INDEX_REPO` is not set (the author sets it by hand).
const ERR_VARIABLE: &str = "WORKSHOP_ERR_VARIABLE";
const DATA_DIR: &str = "workshop";
/// The repo variable the workflows of the template read (`template/.github/workflows/*.yml`, F7).
const INDEX_VARIABLE: &str = "CATALOG_INDEX_REPO";

type Config<'a> = tauri::State<'a, Arc<Mutex<AppConfig>>>;
type ServiceState<'a> = tauri::State<'a, Arc<Mutex<Service>>>;

/// `<launcher data>\workshop`: the temporary clones of `workshop_link_repo`.
fn data_dir(app: &tauri::AppHandle) -> PathBuf {
  app
    .path()
    .resolve(crate::consts::BASE_DIR, tauri::path::BaseDirectory::AppConfig)
    .ok()
    .and_then(|p| p.parent().map(Path::to_path_buf))
    .unwrap_or_else(std::env::temp_dir)
    .join(DATA_DIR)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
  tokio::task::spawn_blocking(f).await.map_err(|e| werr(ERR_INTERRUPTED, e))?
}

/// One changing command per addon folder at a time (a template update and a push at once would meet on `index.lock`;
/// a deletion must not run under a push). The key is the folder as the list stores it.
async fn lock_folder(path: &str) -> tokio::sync::OwnedMutexGuard<()> {
  static LOCKS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>> = std::sync::LazyLock::new(Default::default);
  let key = path.trim().replace('\\', "/").to_lowercase();
  let lock = LOCKS.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
  lock.lock_owned().await
}

/// The packing or publication of the author mode works on this folder now.
fn author_busy(dir: &Path) -> Result<(), String> {
  match crate::handlers::addon_author::running_folder() {
    Some(f) if ws::same_folder(Path::new(&f), dir) => Err(werr(ws::ERR_BUSY, f)),
    _ => Ok(()),
  }
}

/// The folders a deletion never takes (with the folders above them): the home folder, the data and the install of the
/// launcher.
fn protected_dirs(app: &tauri::AppHandle) -> Vec<PathBuf> {
  let p = app.path();
  let mut out: Vec<PathBuf> = [p.home_dir(), p.app_config_dir(), p.app_data_dir(), p.app_local_data_dir()].into_iter().flatten().collect();
  out.extend(data_dir(app).parent().map(Path::to_path_buf));
  out.extend(std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)));
  out
}

fn token_of(app: &tauri::AppHandle) -> Option<String> {
  crate::handlers::addon_author::author_token(app)
}

fn require_token(app: &tauri::AppHandle) -> Result<String, String> {
  token_of(app).ok_or_else(|| ERR_NO_TOKEN.to_string())
}

// ---------------------------------------------------------------------------------------------------------------------
// The installs of the game

/// The name of an install as `addons_*` commands take it (`versionName`).
fn version_name(key: &str, v: &Version) -> String {
  if v.name.is_empty() { key.to_string() } else { v.name.clone() }
}

/// The installs with their paths (as `addons::refresh_before_launch_blocking` builds them: no network).
fn install_layouts(cfg: &AppConfig) -> Vec<(String, GameLayout, PathBuf)> {
  let mut out = Vec::new();
  for (key, v) in &cfg.installed_versions {
    if v.installed_path.is_empty() {
      continue;
    }
    let game_root = crate::handlers::user_ltx::resolve_game_root(v);
    let layout = GameLayout {
      fsgame: v.fsgame_path.as_ref().map(PathBuf::from).unwrap_or_else(|| game_root.join("fsgame.ltx")),
      game_root,
      user_ltx: v.userltx_path.as_ref().map(PathBuf::from),
      cmd_params: cfg.run_params.cmd_params.clone(),
      lang: cfg.lang.clone(),
    };
    out.push((version_name(key, v), layout, PathBuf::from(&v.installed_path)));
  }
  out.sort_by(|a, b| a.0.cmp(&b.0));
  out
}

/// The folders of the game installs the workshop never writes into nor deletes: their roots, install folders and
/// `addons\`.
fn game_dirs(layouts: &[(String, GameLayout, PathBuf)]) -> Vec<PathBuf> {
  let mut dirs = Vec::new();
  for (_, layout, installed) in layouts {
    dirs.push(installed.clone());
    dirs.push(layout.game_root.clone());
    dirs.push(addon_slots::addon_paths(layout).addons_dir);
  }
  dirs.retain(|d| !d.as_os_str().is_empty());
  dirs
}

fn light_ctx(layout: &GameLayout) -> AddonsContext {
  AddonsContext {
    paths: addon_slots::addon_paths(layout),
    layout: Some(layout.clone()),
    engine_api: None,
    game_release: None,
    first_party: None,
    dev_first_party: inst::dev_first_party_ids(),
    first_party_plugins: HashMap::new(),
    engine_algo: String::new(),
    allow_beta: false,
    cache_dir: PathBuf::new(),
    catalog_cache_dir: PathBuf::new(),
    cache_limit_bytes: 0,
  }
}

/// The folders linked into each install: (install, the addons of its `addons.ltx` with a `path`: (id, folder)).
fn linked_folders(layouts: &[(String, GameLayout, PathBuf)]) -> Vec<(String, Vec<(String, PathBuf)>)> {
  layouts
    .iter()
    .map(|(name, layout, _)| {
      let scanned = inst::scan(&light_ctx(layout));
      let linked = scanned.addons.into_iter().filter(|a| a.explicit_path.is_some()).map(|a| (a.id, a.dir)).collect();
      (name.clone(), linked)
    })
    .collect()
}

/// A workshop link requires both the section id and the folder.
fn linked_to(linked: &[(String, Vec<(String, PathBuf)>)], entry: &WorkshopEntry) -> Vec<String> {
  linked
    .iter()
    .filter(|(_, list)| list.iter().any(|(id, d)| *id == entry.id && ws::same_folder(d, Path::new(&entry.path))))
    .map(|(n, _)| n.clone())
    .collect()
}

/// The Addons API of an install (its engine, no network); `None` — unknown.
async fn engine_api(app_config: &Config<'_>, version: Option<&str>) -> Option<String> {
  let (v, _layout, exe) = crate::handlers::slots::resolve_version_layout(app_config, version).await.ok()?;
  let state = exe.parent().and_then(crate::utils::engine::read_engine_state);
  inst::engine_api_of(state.as_ref(), v.engine_pin.as_deref(), None).0
}

// ---------------------------------------------------------------------------------------------------------------------
// The list in the config

fn entry_index(cfg: &AppConfig, path: &str) -> Option<usize> {
  let path = Path::new(path.trim());
  cfg.workshop.addons.iter().position(|e| ws::same_folder(Path::new(&e.path), path))
}

async fn entry_of(app_config: &Config<'_>, path: &str) -> Result<WorkshopEntry, String> {
  let cfg = app_config.lock().await;
  entry_index(&cfg, path).map(|i| cfg.workshop.addons[i].clone()).ok_or_else(|| werr(ws::ERR_NOT_IN_LIST, path))
}

/// Changes the entry of `path` and saves the config.
async fn update_entry(app_config: &Config<'_>, path: &str, f: impl FnOnce(&mut WorkshopEntry)) -> Result<WorkshopEntry, String> {
  let mut cfg = app_config.lock().await;
  let i = entry_index(&cfg, path).ok_or_else(|| werr(ws::ERR_NOT_IN_LIST, path))?;
  f(&mut cfg.workshop.addons[i]);
  let entry = cfg.workshop.addons[i].clone();
  cfg.save().map_err(|e| werr(ws::ERR_IO, format!("config: {:#}", e)))?;
  Ok(entry)
}

/// The tile of one entry (the links of the installs read from their `addons.ltx`).
async fn view_of(app_config: &Config<'_>, entry: WorkshopEntry) -> Result<WorkshopAddon, String> {
  let layouts = install_layouts(&*app_config.lock().await);
  blocking(move || {
    let linked = linked_folders(&layouts);
    let available = git::version().is_some();
    Ok(ws::addon_view(&entry, linked_to(&linked, &entry), available))
  })
  .await
}

fn workflows_belong(entry: &WorkshopEntry) -> bool {
  !(entry.mode == WorkshopMode::Own && entry.own_index_repo.is_none())
}

// ---------------------------------------------------------------------------------------------------------------------
// The environment (plan §3)

fn row(id: &'static str, status: &'static str, detail: Option<String>, needed_for: &'static str) -> EnvRow {
  EnvRow { id, status, detail, needed_for }
}

/// The folder of the addons as it is now, without creating it.
fn root_row(root: Option<&str>, game: &[PathBuf]) -> EnvRow {
  let Some(root) = root.map(str::trim).filter(|r| !r.is_empty()) else {
    return row("root", "missing", None, "create");
  };
  let path = Path::new(root);
  if !path.is_absolute() {
    return row("root", "missing", Some(werr(ws::ERR_ROOT, root)), "create");
  }
  if let Some(g) = ws::game_conflict(path, game) {
    return row("root", "missing", Some(werr(ws::ERR_UNSAFE_PATH, g.display())), "create");
  }
  if path.is_dir() {
    let probe = path.join(format!(".gw-workshop-probe-{}", uuid::Uuid::new_v4().simple()));
    if let Err(e) = std::fs::write(&probe, b"probe") {
      return row("root", "missing", Some(werr(ws::ERR_ROOT, e)), "create");
    }
    let _ = std::fs::remove_file(&probe);
  }
  if root.chars().count() > ws::LONG_ROOT_CHARS {
    return row("root", "warn", Some("long_path".to_string()), "create");
  }
  row("root", "ok", if path.is_dir() { None } else { Some("will_create".to_string()) }, "create")
}

async fn env_check(app: &tauri::AppHandle, app_config: &Config<'_>) -> Result<EnvCheck, String> {
  let (root, layouts, installed) = {
    let cfg = app_config.lock().await;
    (cfg.workshop.root.clone(), install_layouts(&cfg), !cfg.installed_versions.is_empty())
  };
  let game = game_dirs(&layouts);
  let (git_version, identity) = blocking(|| {
    let v = git::version();
    let id = if v.is_some() { git::identity() } else { (None, None) };
    Ok((v, id))
  })
  .await?;
  let token = token_of(app);
  let user = async {
    match &token {
      Some(t) => Some(gh::user(t).await),
      None => None,
    }
  };
  let (reach, user) = tokio::join!(gh::reachable(token.as_deref()), user);
  let api_version = engine_api(app_config, None).await.unwrap_or_else(|| ws::ADDONS_API_VERSION.to_string());

  let mut rows = Vec::new();
  let git_ok = match &git_version {
    None => {
      rows.push(row("git", "missing", None, "publish"));
      false
    }
    Some((text, v)) if !git::version_ok(*v) => {
      rows.push(row("git", "warn", Some(werr(git::ERR_GIT_OLD, text)), "publish"));
      false
    }
    Some((text, _)) => {
      rows.push(row("git", "ok", Some(text.clone()), "publish"));
      true
    }
  };
  let identity_ok = identity.0.is_some() && identity.1.is_some();
  rows.push(match (&git_version, identity_ok) {
    (None, _) => row("git_identity", "unknown", None, "publish"),
    (Some(_), true) => row("git_identity", "ok", None, "publish"),
    (Some(_), false) => row("git_identity", "missing", None, "publish"),
  });
  let (mut login, mut scopes, mut token_kind) = (None, None, None);
  let token_ok = match (&token, &user) {
    (None, _) => {
      rows.push(row("token", "missing", None, "publish"));
      false
    }
    (Some(t), Some(Ok(u))) => {
      login = Some(u.login.clone());
      scopes = u.scopes.clone();
      token_kind = gh::token_kind(t, u.scopes.as_ref());
      rows.push(row("token", "ok", Some(u.login.clone()), "publish"));
      true
    }
    (Some(t), Some(Err(e))) => {
      token_kind = gh::token_kind(t, None);
      // A refused token is a problem; no network is not (the row of GitHub says it)
      let status = if e.starts_with(gh::ERR_NETWORK) { "unknown" } else { "warn" };
      rows.push(row("token", status, Some(e.clone()), "publish"));
      status == "unknown"
    }
    (Some(_), None) => unreachable!("a token always asks GitHub"),
  };
  rows.push(match (token_kind, &scopes) {
    (Some("classic"), Some(s)) if gh::scopes_allow_public_repos(s) => row("token_rights", "ok", Some(s.join(", ")), "publish"),
    // warn: the detail is what is missing
    (Some("classic"), Some(s)) => row("token_rights", "warn", Some(gh::missing_scopes(s).join(", ")), "publish"),
    (Some("fine_grained"), _) => row("token_rights", "unknown", Some("fine_grained".to_string()), "publish"),
    _ => row("token_rights", "unknown", None, "publish"),
  });
  rows.push(row("two_factor", "unknown", None, "publish"));
  let github_ok = reach.is_ok();
  rows.push(match reach {
    Ok(()) => row("github", "ok", None, "publish"),
    Err(e) => row("github", "missing", Some(e), "publish"),
  });
  let root_row = root_row(root.as_deref(), &game);
  let can_create = matches!(root_row.status, "ok" | "warn");
  rows.push(root_row);
  rows.push(row("game", if installed { "ok" } else { "missing" }, None, "test"));
  rows.push(row("api", "ok", Some(api_version.clone()), "info"));
  Ok(EnvCheck {
    rows,
    can_create,
    can_publish: git_ok && identity_ok && token_ok && github_ok,
    git_version: git_version.map(|(t, _)| t),
    git_name: identity.0,
    git_email: identity.1,
    login,
    token_kind,
    scopes,
    root,
    api_version,
  })
}

#[tauri::command]
pub async fn workshop_env_check(app: tauri::AppHandle, app_config: Config<'_>) -> Result<EnvCheck, String> {
  env_check(&app, &app_config).await
}

/// Suggestions only. The wizard also works offline and accepts masks and unreleased tags.
#[tauri::command]
pub async fn workshop_game_releases(service: ServiceState<'_>) -> Result<Vec<String>, String> {
  let api = service.lock().await.api_client.clone();
  let Ok(provider) = api.current_provider() else { return Ok(Vec::new()) };
  let Ok(index) = crate::service::index::load_index(provider.id()).await else { return Ok(Vec::new()) };
  Ok(index.releases.into_iter().map(|r| r.tag).filter(|tag| crate::service::addon_catalog::parse_game_item(tag).is_ok()).collect())
}

#[tauri::command]
pub async fn workshop_set_git_identity(app: tauri::AppHandle, app_config: Config<'_>, name: String, email: String) -> Result<EnvCheck, String> {
  let (name, email) = (name.trim().to_string(), email.trim().to_string());
  let bad = |s: &str| s.is_empty() || s.len() > 200 || s.contains(['\n', '\r', '\0']);
  if bad(&name) || bad(&email) || !email.contains('@') {
    return Err(werr(ws::ERR_BAD_FIELD, "git identity"));
  }
  blocking(move || git::set_identity(&name, &email)).await?;
  env_check(&app, &app_config).await
}

#[tauri::command]
pub async fn workshop_set_root(app: tauri::AppHandle, app_config: Config<'_>, path: String) -> Result<EnvCheck, String> {
  let root = PathBuf::from(path.trim());
  let game = game_dirs(&install_layouts(&*app_config.lock().await));
  let checked = root.clone();
  blocking(move || ws::check_root(&checked, &game)).await?;
  {
    let mut cfg = app_config.lock().await;
    cfg.workshop.root = Some(root.to_string_lossy().into_owned());
    cfg.save().map_err(|e| werr(ws::ERR_IO, format!("config: {:#}", e)))?;
  }
  env_check(&app, &app_config).await
}

// ---------------------------------------------------------------------------------------------------------------------
// The list

#[tauri::command]
pub async fn workshop_list(app_config: Config<'_>) -> Result<Vec<WorkshopAddon>, String> {
  let (entries, layouts) = {
    let cfg = app_config.lock().await;
    (cfg.workshop.addons.clone(), install_layouts(&cfg))
  };
  blocking(move || {
    let linked = linked_folders(&layouts);
    let available = git::version().is_some();
    Ok(entries.iter().map(|e| ws::addon_view(e, linked_to(&linked, e), available)).collect())
  })
  .await
}

/// The checks of an id (plan §4): the format, the reserved ids, the folder of the addons, the list, the official
/// catalog (`index.json`, the repo of the organization, `state/<id>.json`; no network — `catalog_taken: null`).
#[tauri::command]
pub async fn workshop_check_id(app: tauri::AppHandle, app_config: Config<'_>, id: String, root: Option<String>) -> Result<IdCheck, String> {
  let id = id.trim().to_string();
  let (root, entries) = {
    let cfg = app_config.lock().await;
    let root = root.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).or_else(|| cfg.workshop.root.clone());
    (root, cfg.workshop.addons.clone())
  };
  let id_local = id.clone();
  let mut check = blocking(move || Ok(ws::check_id_local(&id_local, root.as_deref().map(Path::new), &entries))).await?;
  if check.format_ok {
    let token = token_of(&app);
    let (index, repo, state) = tokio::join!(
      gh::official_index_has(&id),
      gh::repo(gh::OFFICIAL_ORG, &id, token.as_deref()),
      gh::index_state(gh::OFFICIAL_INDEX_REPO, &id)
    );
    check.catalog_taken = match (index, repo, state) {
      (Ok(a), Ok(b), Ok(c)) => Some(a || b.is_some() || c.is_some()),
      (a, b, c) => {
        log::info!("workshop: the catalog is not asked about '{}': {:?} {:?} {:?}", id, a.err(), b.err(), c.err().map(|_| "state"));
        None
      }
    };
  }
  Ok(check)
}

/// Creates an addon from the built-in template in `<root>\<id>` (plan §5): the folder, the files, the placeholders,
/// `gamedata/`, git (when there is git), the entry of the list. Any error removes the folder it made.
#[tauri::command]
pub async fn workshop_create(app: tauri::AppHandle, app_config: Config<'_>, request: CreateRequest) -> Result<WorkshopAddon, String> {
  let mut req = request;
  req.id = req.id.trim().to_string();
  req.type_name = req.type_name.trim().to_ascii_lowercase();
  ws::validate_create(&req)?;
  let emit = {
    let app = app.clone();
    move |step: &'static str, state: &'static str, detail: Option<String>| {
      let _ = app.emit(EVT_CREATE_PROGRESS, CreateProgress { step, state, detail });
    }
  };
  let root = PathBuf::from(req.root.trim());
  let (game, taken) = {
    let cfg = app_config.lock().await;
    let game = game_dirs(&install_layouts(&cfg));
    let taken = cfg.workshop.addons.iter().find(|e| e.id == req.id).map(|e| e.path.clone());
    (game, taken)
  };
  if let Some(path) = taken {
    return Err(werr(ws::ERR_ID_TAKEN, path));
  }
  let api_min = match req.game_version.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
    Some(version) => engine_api(&app_config, Some(version)).await,
    None => None,
  }
  .filter(|a| crate::service::addon_author::parse_api_version(a).is_some())
  .unwrap_or_else(|| ws::ADDONS_API_VERSION.to_string());

  emit("folder", "running", None);
  let target = root.join(&req.id);
  let (root_b, target_b) = (root.clone(), target.clone());
  let made = blocking(move || {
    ws::check_root(&root_b, &game)?;
    if std::fs::symlink_metadata(&target_b).is_ok() {
      return Err(werr(ws::ERR_FOLDER_TAKEN, target_b.display()));
    }
    std::fs::create_dir(&target_b).map_err(|e| werr(ws::ERR_IO, format!("{}: {}", target_b.display(), e)))
  })
  .await;
  if let Err(e) = made {
    emit("folder", "error", Some(e.clone()));
    return Err(e);
  }
  emit("folder", "done", None);

  let (target_b, req_b, emit_b) = (target.clone(), req.clone(), emit.clone());
  let result = blocking(move || ws::create_files(&target_b, &req_b, &api_min, &emit_b)).await;
  let result = match result {
    Ok(()) => {
      emit("list", "running", None);
      let entry = WorkshopEntry {
        path: target.to_string_lossy().into_owned(),
        id: req.id.clone(),
        mode: WorkshopMode::None,
        repo: None,
        issue: None,
        template_version: Some(tpl::template_version()),
        own_index_repo: None,
      };
      let mut cfg = app_config.lock().await;
      // Two creations of one id at once: the check above ran before this lock
      if let Some(other) = cfg.workshop.addons.iter().find(|e| e.id == req.id) {
        Err(werr(ws::ERR_ID_TAKEN, &other.path))
      } else {
        cfg.workshop.addons.push(entry.clone());
        cfg.workshop.root = Some(root.to_string_lossy().into_owned());
        match cfg.save() {
          Ok(()) => Ok(entry),
          Err(e) => {
            cfg.workshop.addons.retain(|x| x.path != entry.path);
            Err(werr(ws::ERR_IO, format!("config: {:#}", e)))
          }
        }
      }
    }
    Err(e) => Err(e),
  };
  match result {
    Ok(entry) => {
      emit("list", "done", None);
      log::info!("workshop: created {} at {:?}", entry.id, entry.path);
      view_of(&app_config, entry).await
    }
    Err(e) => {
      emit("list", "error", Some(e.clone()));
      let target_b = target.clone();
      if let Err(rm) = blocking(move || ws::remove_dir_force(&target_b)).await {
        log::warn!("workshop: the folder of a failed creation is left: {}", rm);
      }
      Err(e)
    }
  }
}

/// "Add existing": a folder with `addon.ltx` (not inside a game install). The same folder again — its entry; another
/// folder of an id of the list — `WORKSHOP_ERR_ID_TAKEN: <its folder>`.
#[tauri::command]
pub async fn workshop_import(app_config: Config<'_>, path: String) -> Result<WorkshopAddon, String> {
  let dir = PathBuf::from(path.trim());
  let game = game_dirs(&install_layouts(&*app_config.lock().await));
  if let Some(g) = ws::game_conflict(&dir, &game) {
    return Err(werr(ws::ERR_UNSAFE_PATH, g.display()));
  }
  let dir_b = dir.clone();
  let entry = blocking(move || ws::import_entry(&dir_b)).await?;
  let entry = {
    let mut cfg = app_config.lock().await;
    if let Some(i) = entry_index(&cfg, &entry.path) {
      cfg.workshop.addons[i].clone()
    } else {
      if let Some(other) = cfg.workshop.addons.iter().find(|e| e.id == entry.id) {
        return Err(werr(ws::ERR_ID_TAKEN, &other.path));
      }
      cfg.workshop.addons.push(entry.clone());
      cfg.save().map_err(|e| werr(ws::ERR_IO, format!("config: {:#}", e)))?;
      entry
    }
  };
  view_of(&app_config, entry).await
}

/// Removes the addon from the list (the folder stays).
#[tauri::command]
pub async fn workshop_forget(app_config: Config<'_>, path: String) -> Result<(), String> {
  let mut cfg = app_config.lock().await;
  let i = entry_index(&cfg, &path).ok_or_else(|| werr(ws::ERR_NOT_IN_LIST, &path))?;
  cfg.workshop.addons.remove(i);
  cfg.save().map_err(|e| werr(ws::ERR_IO, format!("config: {:#}", e)))
}

fn check_folder_id(dir: &Path, id: &str) -> Result<(), String> {
  match ws::read_manifest_id(dir) {
    None => Err(werr(ws::ERR_NOT_ADDON, dir.display())),
    Some(found) if found != id => Err(werr(ws::ERR_ID_MISMATCH, found)),
    Some(_) => Ok(()),
  }
}

/// Retarget the exact workshop link in place, or disconnect it before deleting the folder.
async fn edit_link(
  app: &tauri::AppHandle,
  app_config: &Config<'_>,
  service: &ServiceState<'_>,
  game_tracker: &tauri::State<'_, Arc<GameTracker>>,
  version: &str,
  entry: &WorkshopEntry,
  new_dir: Option<&Path>,
) -> Result<(), String> {
  let r = crate::handlers::addons::resolve(app, app_config, service, Some(version)).await?;
  let _guard = crate::handlers::addons::begin(game_tracker, &r).await?;
  let (id, old_dir, new_dir) = (entry.id.clone(), PathBuf::from(&entry.path), new_dir.map(Path::to_path_buf));
  blocking(move || {
    match new_dir {
      Some(dir) => addon_local::relocate_link(&r.ctx, &id, &old_dir, &dir),
      None => inst::unlink_addon(&r.ctx, &id, &old_dir, true).map(|_| ()),
    }
    .map_err(|e| e.to_string())
  })
  .await
}

/// "Find" a moved folder (plan §7.1): the entry gets the new folder (the same id), the installs it was linked to are
/// linked to the new one.
#[tauri::command]
pub async fn workshop_relocate(
  app: tauri::AppHandle,
  app_config: Config<'_>,
  service: ServiceState<'_>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  old_path: String,
  new_path: String,
) -> Result<WorkshopAddon, String> {
  let entry = entry_of(&app_config, &old_path).await?;
  let _lock = lock_folder(&entry.path).await;
  author_busy(Path::new(&entry.path))?;
  let new_dir = PathBuf::from(new_path.trim());
  let (layouts, other) = {
    let cfg = app_config.lock().await;
    let other = cfg.workshop.addons.iter().any(|e| e.path != entry.path && ws::same_folder(Path::new(&e.path), &new_dir));
    (install_layouts(&cfg), other)
  };
  if other {
    return Err(werr(ws::ERR_ID_TAKEN, new_dir.display()));
  }
  if let Some(g) = ws::game_conflict(&new_dir, &game_dirs(&layouts)) {
    return Err(werr(ws::ERR_UNSAFE_PATH, g.display()));
  }
  let (dir_b, id) = (new_dir.clone(), entry.id.clone());
  let entry_b = entry.clone();
  let relink = blocking(move || {
    check_folder_id(&dir_b, &id)?;
    Ok(linked_to(&linked_folders(&layouts), &entry_b))
  })
  .await?;
  let new_text = new_dir.to_string_lossy().into_owned();
  let updated = update_entry(&app_config, &entry.path, |e| e.path = new_text.clone()).await?;
  for version in relink {
    let result = edit_link(&app, &app_config, &service, &game_tracker, &version, &entry, Some(&new_dir)).await;
    // The view of the result has the installs it is linked to: the frontend tells the author which ones are lost
    if let Err(e) = result {
      log::warn!("workshop: {} is not linked to {} again: {}", entry.id, version, e);
    }
  }
  view_of(&app_config, updated).await
}

/// Deletes the folder of an addon (plan §7.1): first unlinked from every install; refused inside (or around) a game
/// install and the folder of the addons itself; `WORKSHOP_ERR_UNPUSHED: <n>` while commits are not on GitHub (unless
/// `force`).
#[tauri::command]
pub async fn workshop_delete(
  app: tauri::AppHandle,
  app_config: Config<'_>,
  service: ServiceState<'_>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  path: String,
  force: Option<bool>,
) -> Result<(), String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  let (layouts, root, others) = {
    let cfg = app_config.lock().await;
    let others: Vec<PathBuf> = cfg.workshop.addons.iter().map(|e| PathBuf::from(&e.path)).collect();
    (install_layouts(&cfg), cfg.workshop.root.clone(), others)
  };
  let dir = PathBuf::from(&entry.path);
  author_busy(&dir)?;
  let game = game_dirs(&layouts);
  let protected = protected_dirs(&app);
  let (dir_b, root_b) = (dir.clone(), root.clone());
  let id = entry.id.clone();
  let unpushed = blocking(move || {
    ws::check_deletable(&dir_b, &game, root_b.as_deref().map(Path::new))?;
    ws::check_not_protected(&dir_b, &protected, &others)?;
    check_folder_id(&dir_b, &id)?;
    Ok(if git::has_git_dir(&dir_b) && git::version().is_some() { git::unpushed(&dir_b).unwrap_or(0) } else { 0 })
  })
  .await?;
  if unpushed > 0 && !force.unwrap_or(false) {
    return Err(werr(ws::ERR_UNPUSHED, unpushed));
  }
  let entry_b = entry.clone();
  let linked = blocking(move || {
    let links = linked_folders(&layouts);
    if links.iter().flat_map(|(_, list)| list).any(|(id, d)| *id != entry_b.id && ws::same_folder(d, Path::new(&entry_b.path))) {
      return Err(werr(inst::ERR_LINK_CHANGED, &entry_b.id));
    }
    Ok(linked_to(&links, &entry_b))
  })
  .await?;
  for version in &linked {
    edit_link(&app, &app_config, &service, &game_tracker, version, &entry, None).await?;
  }
  let id = entry.id.clone();
  blocking(move || {
    check_folder_id(&dir, &id)?;
    ws::remove_dir_force(&dir)
  })
  .await?;
  log::info!("workshop: deleted the folder of {} ({:?}), unlinked from {:?}", entry.id, entry.path, linked);
  let mut cfg = app_config.lock().await;
  if let Some(i) = entry_index(&cfg, &entry.path) {
    cfg.workshop.addons.remove(i);
    cfg.save().map_err(|e| werr(ws::ERR_IO, format!("config: {:#}", e)))?;
  }
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The card and the manifest

#[tauri::command]
pub async fn workshop_read_card(app_config: Config<'_>, path: String) -> Result<Card, String> {
  let entry = entry_of(&app_config, &path).await?;
  blocking(move || ws::read_card(Path::new(&entry.path))).await
}

#[tauri::command]
pub async fn workshop_save_card(app_config: Config<'_>, path: String, card: Card, images: Option<ImagesArg>) -> Result<Card, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  blocking(move || ws::save_card(Path::new(&entry.path), &card, images.as_ref())).await
}

#[tauri::command]
pub async fn workshop_read_manifest(app_config: Config<'_>, path: String) -> Result<Manifest, String> {
  let entry = entry_of(&app_config, &path).await?;
  blocking(move || ws::read_manifest(Path::new(&entry.path))).await
}

#[tauri::command]
pub async fn workshop_save_manifest(app_config: Config<'_>, path: String, manifest: Manifest) -> Result<Manifest, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  blocking(move || ws::save_manifest(Path::new(&entry.path), &manifest)).await
}

#[tauri::command]
pub async fn workshop_bump_version(app_config: Config<'_>, path: String, part: String) -> Result<Manifest, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  blocking(move || ws::bump_version(Path::new(&entry.path), part.trim())).await
}

/// Opens a file or folder of an addon of the list with the default application of the system ("open in editor").
/// `rel` — a path inside the addon folder (`""` — the folder itself); only folders and the text files of the card
/// (`ws::open_target`), never a program.
#[tauri::command]
pub async fn workshop_open_path(app_config: Config<'_>, path: String, rel: Option<String>) -> Result<(), String> {
  let entry = entry_of(&app_config, &path).await?;
  let root = PathBuf::from(&entry.path);
  let rel = rel.unwrap_or_default();
  let target = blocking(move || ws::open_target(&root, &rel)).await?;
  #[cfg(target_os = "windows")]
  let mut cmd = std::process::Command::new("explorer");
  #[cfg(target_os = "macos")]
  let mut cmd = std::process::Command::new("open");
  #[cfg(target_os = "linux")]
  let mut cmd = std::process::Command::new("xdg-open");
  // `explorer <file>` opens the file with the application associated with its type.
  cmd.arg(&target).spawn().map_err(|e| e.to_string())?;
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The template files (plan §13)

#[tauri::command]
pub async fn workshop_template_diff(app_config: Config<'_>, path: String) -> Result<TemplateDiff, String> {
  let entry = entry_of(&app_config, &path).await?;
  blocking(move || Ok(tpl::diff(Path::new(&entry.path), entry.template_version, workflows_belong(&entry)))).await
}

/// Writes the chosen service files, then commits them ("Update template files to vN", explicit paths) when the folder
/// is a git repo.
#[tauri::command]
pub async fn workshop_template_apply(app_config: Config<'_>, path: String, files: Vec<String>) -> Result<WorkshopAddon, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  let version = tpl::template_version();
  let entry_b = entry.clone();
  let (written, complete) = blocking(move || {
    let dir = Path::new(&entry_b.path);
    let workflows = workflows_belong(&entry_b);
    let written = ws::apply_template(dir, &files, workflows)?;
    // The addon is on the new version only when no file of an older template is left (the files the author changed
    // are his choice)
    let left = tpl::diff(dir, None, workflows).files.iter().any(|f| matches!(f.state, tpl::FileState::New | tpl::FileState::Changed));
    Ok((written, !left))
  })
  .await?;
  let updated = if complete {
    update_entry(&app_config, &entry.path, |e| e.template_version = Some(version)).await?
  } else {
    entry.clone()
  };
  if !written.is_empty() {
    let dir = PathBuf::from(&entry.path);
    blocking(move || {
      if git::has_git_dir(&dir) && git::version().is_some() {
        git::commit_paths(&dir, &written, &format!("Update template files to v{}", version))?;
      }
      Ok(())
    })
    .await?;
  }
  view_of(&app_config, updated).await
}

// ---------------------------------------------------------------------------------------------------------------------
// git of the card

#[tauri::command]
pub async fn workshop_git_status(app: tauri::AppHandle, app_config: Config<'_>, path: String) -> Result<GitState, String> {
  let entry = entry_of(&app_config, &path).await?;
  let token = token_of(&app);
  blocking(move || {
    let dir = PathBuf::from(&entry.path);
    if git::has_git_dir(&dir) && git::version().is_none() {
      return Ok(GitState { has_git: true, ..Default::default() });
    }
    git::status(&dir, true, token.as_deref())
  })
  .await
}

/// Commits the changed files of the card (explicit paths only) and pushes them with the token of the author.
#[tauri::command]
pub async fn workshop_git_commit_push(app: tauri::AppHandle, app_config: Config<'_>, path: String, message: String) -> Result<GitState, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  let token = require_token(&app)?;
  blocking(move || {
    let dir = PathBuf::from(&entry.path);
    git::require_network_git()?;
    if git::remote_url(&dir).is_none() {
      return Err(git::ERR_NO_REMOTE.to_string());
    }
    let paths = git::card_paths_to_commit(&dir)?;
    if !paths.is_empty() {
      git::commit_paths(&dir, &paths, &message)?;
    }
    git::push(&dir, Some(&token))?;
    git::status(&dir, false, None)
  })
  .await
}

/// `pull --rebase` on a clean card (F5).
#[tauri::command]
pub async fn workshop_git_pull(app: tauri::AppHandle, app_config: Config<'_>, path: String) -> Result<GitState, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  let token = token_of(&app);
  blocking(move || {
    let dir = PathBuf::from(&entry.path);
    git::pull(&dir, token.as_deref())?;
    git::status(&dir, false, None)
  })
  .await
}

#[tauri::command]
pub async fn workshop_git_log(app_config: Config<'_>, path: String, limit: Option<u32>) -> Result<Vec<Commit>, String> {
  let entry = entry_of(&app_config, &path).await?;
  blocking(move || {
    let dir = PathBuf::from(&entry.path);
    if git::version().is_none() {
      return Ok(Vec::new());
    }
    git::log(&dir, limit.unwrap_or(10))
  })
  .await
}

// ---------------------------------------------------------------------------------------------------------------------
// The repo (plan §8.5, F1, F2, F7)

fn first_lang(map: &std::collections::BTreeMap<String, String>) -> String {
  ["", "ru", "en"].iter().find_map(|l| map.get(*l)).or_else(|| map.values().next()).cloned().unwrap_or_default()
}

/// The address of the request "New addon" with the fields of the card filled in (F1).
#[tauri::command]
pub async fn workshop_application_url(app_config: Config<'_>, path: String, maintainer: Option<String>) -> Result<String, String> {
  let entry = entry_of(&app_config, &path).await?;
  blocking(move || {
    let dir = PathBuf::from(&entry.path);
    let manifest = ws::read_manifest(&dir)?;
    let card = ws::read_card(&dir)?;
    let maintainer = maintainer
      .map(|m| m.trim().to_string())
      .filter(|m| !m.is_empty())
      .or_else(|| card.maintainers.split(',').map(str::trim).find(|m| !m.is_empty()).map(str::to_string))
      .unwrap_or_default();
    Ok(gh::application_url(&gh::ApplicationFields {
      id: entry.id.clone(),
      type_name: manifest.type_name,
      name: first_lang(&card.name),
      summary: first_lang(&card.summary),
      source: card.source,
      license: card.license,
      authors: card.authors,
      permission: card.permission,
      maintainer,
    }))
  })
  .await
}

async fn application_state(app: &tauri::AppHandle, app_config: &Config<'_>, entry: &WorkshopEntry) -> Result<ApplicationState, String> {
  let token = token_of(app);
  let id = entry.id.as_str();
  // The known request first (one request of the API), else the search (F1)
  let mut issue = match entry.issue {
    Some(n) => gh::application(n, token.as_deref()).await?,
    None => None,
  };
  if issue.is_none() {
    issue = gh::find_application(id, token.as_deref()).await?;
  }
  if let Some(found) = &issue {
    if entry.issue != Some(found.number) {
      let number = found.number;
      update_entry(app_config, &entry.path, |e| e.issue = Some(number)).await?;
    }
  }
  let repo = gh::repo(gh::OFFICIAL_ORG, id, token.as_deref()).await?;
  let full = format!("{}/{}", gh::OFFICIAL_ORG, id);
  let invited = match (&token, repo.is_some()) {
    (Some(t), true) => match gh::invitations(t).await {
      Ok(list) => list.iter().any(|i| i.repo.eq_ignore_ascii_case(&full)),
      Err(e) => {
        log::info!("workshop: the invitations are not read: {}", e);
        false
      }
    },
    _ => false,
  };
  let approved = issue.as_ref().is_some_and(|i| i.approved());
  Ok(ApplicationState {
    issue: issue.as_ref().map(|i| i.number),
    issue_state: issue.as_ref().map(|i| if i.open { "open" } else { "closed" }),
    approved,
    rejected: issue.as_ref().is_some_and(|i| !i.open && !i.approved()),
    repo_exists: repo.is_some(),
    invited,
    member: token.is_some() && repo == Some(true),
  })
}

/// The request of the addon in the official catalog, its repo and the invitation (F1, F2).
#[tauri::command]
pub async fn workshop_application_status(app: tauri::AppHandle, app_config: Config<'_>, path: String) -> Result<ApplicationState, String> {
  let entry = entry_of(&app_config, &path).await?;
  application_state(&app, &app_config, &entry).await
}

/// Accepts the invitation of the bot to `Global-War-Addons/<id>` with the token of the author.
#[tauri::command]
pub async fn workshop_accept_invitation(app: tauri::AppHandle, app_config: Config<'_>, path: String) -> Result<ApplicationState, String> {
  let entry = entry_of(&app_config, &path).await?;
  let token = require_token(&app)?;
  let full = format!("{}/{}", gh::OFFICIAL_ORG, entry.id);
  let invitation = gh::invitations(&token).await?.into_iter().find(|i| i.repo.eq_ignore_ascii_case(&full));
  let Some(invitation) = invitation else {
    return Err(werr(ERR_NO_INVITATION, gh::invitation_page(&full)));
  };
  gh::accept_invitation(&token, invitation.id).await?;
  log::info!("workshop: the invitation to {} is accepted", full);
  application_state(&app, &app_config, &entry).await
}

/// "Own GitHub" (D1, F7): a public repo `<login>/<id>` of the token, the card pushed to it. Without `own_index_repo`
/// the workflows of the template are removed (they need an index); with it the repo variable `CATALOG_INDEX_REPO` is
/// set. The entry names the repo only after the push: a failed attempt is repeated by the same command (the repo of
/// the earlier attempt and the remote are used again).
#[tauri::command]
pub async fn workshop_create_own_repo(app: tauri::AppHandle, app_config: Config<'_>, path: String, own_index_repo: Option<String>) -> Result<WorkshopAddon, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  let index = match own_index_repo.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()) {
    Some(text) => {
      let (o, r) = crate::service::addon_author_publish::parse_repo(&text).ok_or_else(|| werr(ws::ERR_BAD_REPO, &text))?;
      Some(format!("{}/{}", o, r))
    }
    None => None,
  };
  let token = require_token(&app)?;
  let login = gh::user(&token).await?.login;
  let full = format!("{}/{}", login, entry.id);
  // An entry of an older build may name the repo of an attempt whose push failed: that one is finished
  if let Some(repo) = &entry.repo {
    if !(entry.mode == WorkshopMode::Own && repo.eq_ignore_ascii_case(&full)) {
      return Err(werr(ws::ERR_REPO_LINKED, repo));
    }
  }
  let dir = PathBuf::from(&entry.path);
  let (dir_b, full_b) = (dir.clone(), full.clone());
  let description = blocking(move || {
    git::require_network_git()?;
    if let Some(remote) = git::remote_url(&dir_b) {
      if !ws::repo_of_remote(&remote).is_some_and(|r| r.eq_ignore_ascii_case(&full_b)) {
        return Err(werr(ws::ERR_OTHER_REMOTE, remote));
      }
    } else if git::has_git_dir(&dir_b) {
      // Avoid creating a public repo or changing local workflows when the history is already unsuitable.
      if let Some(tip) = git::head(&dir_b) {
        git::check_card_history(&dir_b, &tip, None)?;
      }
    }
    let card = ws::read_card(&dir_b)?;
    Ok(first_lang(&card.summary))
  })
  .await?;
  let full = match gh::create_repo(&token, &entry.id, &description).await {
    Ok(made) => {
      log::info!("workshop: the repo {} is created", made);
      made
    }
    // The repo of an earlier attempt: used when the token may push to it (a push into a repo with another history
    // fails without force, nothing is lost)
    Err(e) if e.starts_with(gh::ERR_REPO_EXISTS) => {
      if gh::repo(&login, &entry.id, Some(&token)).await? != Some(true) {
        return Err(e);
      }
      log::info!("workshop: the repo {} exists, the attempt goes on", full);
      full
    }
    Err(e) => return Err(e),
  };
  let (dir_b, full_b, token_b, no_index) = (dir.clone(), full.clone(), token.clone(), index.is_none());
  blocking(move || {
    if !git::has_git_dir(&dir_b) {
      git::init(&dir_b)?;
    }
    let mut paths = git::card_files(&dir_b);
    if no_index {
      paths.extend(ws::remove_template_workflows(&dir_b)?);
    }
    paths.extend(git::card_paths_to_commit(&dir_b)?);
    paths.sort();
    paths.dedup();
    git::commit_paths(&dir_b, &paths, "Prepare the card for the repo")?;
    git::set_remote(&dir_b, &format!("https://github.com/{}.git", full_b))?;
    git::push(&dir_b, Some(&token_b))
  })
  .await?;
  let updated = update_entry(&app_config, &entry.path, |e| {
    e.mode = WorkshopMode::Own;
    e.repo = Some(full.clone());
    e.own_index_repo = index.clone();
  })
  .await?;
  if let Some(index) = &index {
    let (owner, name) = full.split_once('/').unwrap_or(("", ""));
    if let Err(e) = gh::set_repo_variable(&token, owner, name, INDEX_VARIABLE, index).await {
      log::warn!("workshop: the variable {} of {} is not set: {}", INDEX_VARIABLE, full, e);
      return Err(werr(ERR_VARIABLE, format!("{} = {}", INDEX_VARIABLE, index)));
    }
  }
  view_of(&app_config, updated).await
}

/// Links the repo `repo` (`owner/name`, the name = the id): the one the bot made, or an existing one. A folder that is a
/// clone of it already is only bound; a folder with another remote is refused; else the repo is cloned into the
/// launcher data, the local card goes over it ("Move card from the local folder") and its `.git` moves into the folder.
#[tauri::command]
pub async fn workshop_link_repo(app: tauri::AppHandle, app_config: Config<'_>, path: String, repo: String) -> Result<WorkshopAddon, String> {
  let entry = entry_of(&app_config, &path).await?;
  let _lock = lock_folder(&entry.path).await;
  let (owner, name) = crate::service::addon_author_publish::parse_repo(&repo).ok_or_else(|| werr(ws::ERR_BAD_REPO, &repo))?;
  if name != entry.id {
    return Err(werr(ws::ERR_REPO_NAME, format!("{}/{} != {}", owner, name, entry.id)));
  }
  let full = format!("{}/{}", owner, name);
  let dir = PathBuf::from(&entry.path);
  let token = token_of(&app);
  let tmp = data_dir(&app).join("tmp").join(format!("{}-{}", entry.id, uuid::Uuid::new_v4().simple()));
  let (dir_b, full_b) = (dir.clone(), full.clone());
  blocking(move || {
    git::require_network_git()?;
    if git::has_git_dir(&dir_b) {
      if let Some(remote) = git::remote_url(&dir_b) {
        return match ws::repo_of_remote(&remote) {
          Some(r) if r.eq_ignore_ascii_case(&full_b) => Ok(()),
          _ => Err(werr(ws::ERR_OTHER_REMOTE, remote)),
        };
      }
    }
    if let Some(parent) = tmp.parent() {
      std::fs::create_dir_all(parent).map_err(|e| werr(ws::ERR_IO, e))?;
    }
    let url = format!("https://github.com/{}.git", full_b);
    let result = git::clone(&url, &tmp, token.as_deref()).and_then(|_| ws::adopt_clone(&dir_b, &tmp));
    if tmp.exists() {
      let _ = ws::remove_dir_force(&tmp);
    }
    result
  })
  .await?;
  let official = owner.eq_ignore_ascii_case(gh::OFFICIAL_ORG);
  let updated = update_entry(&app_config, &entry.path, |e| {
    e.repo = Some(full.clone());
    e.mode = if official {
      WorkshopMode::Official
    } else if e.mode == WorkshopMode::Own {
      WorkshopMode::Own
    } else {
      WorkshopMode::Existing
    };
  })
  .await?;
  log::info!("workshop: {} is linked to {}", entry.id, full);
  view_of(&app_config, updated).await
}

/// The state of the releases (F6): `state/<id>.json` of the index of the official catalog; for "own GitHub" — the
/// releases of the repo (`github`); for another repo — its releases with the state unknown.
#[tauri::command]
pub async fn workshop_release_status(app: tauri::AppHandle, app_config: Config<'_>, path: String) -> Result<Vec<ReleaseStatus>, String> {
  let entry = entry_of(&app_config, &path).await?;
  let Some(repo) = entry.repo.clone() else { return Ok(Vec::new()) };
  let (owner, name) = repo.split_once('/').map(|(o, n)| (o.to_string(), n.to_string())).ok_or_else(|| werr(ws::ERR_BAD_REPO, &repo))?;
  if owner.eq_ignore_ascii_case(gh::OFFICIAL_ORG) {
    return Ok(match gh::index_state(gh::OFFICIAL_INDEX_REPO, &entry.id).await? {
      Some(state) => ws::release_statuses(&state),
      None => Vec::new(),
    });
  }
  let token = token_of(&app);
  let status = if entry.mode == WorkshopMode::Own { "github" } else { "unknown" };
  let releases = gh::releases(&owner, &name, token.as_deref()).await?;
  Ok(
    releases
      .into_iter()
      .filter(|r| !r.draft)
      .map(|r| ReleaseStatus {
        version: r.tag.trim_start_matches('v').to_string(),
        status,
        reason: None,
        url: Some(r.url).filter(|u| !u.is_empty()),
        date: r.date,
      })
      .collect(),
  )
}

/// The way the addon is published; changed only while no repo is linked (F2).
#[tauri::command]
pub async fn workshop_set_mode(app_config: Config<'_>, path: String, mode: WorkshopMode) -> Result<WorkshopAddon, String> {
  let entry = entry_of(&app_config, &path).await?;
  if entry.repo.is_some() && entry.mode != mode {
    return Err(werr(ws::ERR_REPO_LINKED, entry.repo.clone().unwrap_or_default()));
  }
  let updated = update_entry(&app_config, &entry.path, |e| e.mode = mode).await?;
  view_of(&app_config, updated).await
}
