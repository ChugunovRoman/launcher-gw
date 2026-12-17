//! Tauri commands of the author mode of the catalog (plans/addons_api_support/11-catalog-distribution.md §9 "Режим
//! автора", R18, stage K8): check the working folder of an addon, pack it into the release assets, publish them to the
//! GitHub release `v<version>` of the repo of the addon. The work is in `service::addon_author` (check),
//! `service::addon_author_pack` (packing) and `service::addon_author_publish` (the release).
//!
//! The GitHub token of the author: kept in memory for the session, or saved under DPAPI (`utils::encoding::
//! encode_token`, as the tokens of the providers) in `<launcher data>\addon-author\token` when the author asks; the
//! webview gets only its masked form. The GitHub token of the launcher (the developers' provider token) can be used
//! instead.
//!
//! Errors: `AUTHOR_ERR_*` codes, `CODE: detail` (the frontend localizes `app.addonAuthor.errors.<CODE>`). Progress:
//! the event `addon-author-progress`.
//!
//! One packing or publication runs at a time (`OPERATION`), in a task of its own; its state (the progress, then the
//! result or the error) stays in the backend until the next one starts or the author dismisses it
//! (`author_get_operation`, `author_dismiss_operation`, the event `addon-author-operation`), so the view, left and opened
//! again, shows the running operation with its stop button, or its result.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use tokio::sync::Mutex;

use crate::service::addon_author::{self as author, FolderCheck};
use crate::service::addon_author_pack::{self as pack, Compression, PackInput, PackResult};
use crate::service::addon_author_publish::{self as publish, GitHubReleaseApi, PublishInput, PublishOptions, PublishPlan, PublishReport, RepoInfo};
use crate::service::main::Service;

const EVT_PROGRESS: &str = "addon-author-progress";
/// The state of the operation (`AuthorOperation`) when it starts and when it ends.
const EVT_OPERATION: &str = "addon-author-operation";
const ERR_BUSY: &str = "AUTHOR_ERR_BUSY";
const ERR_NOT_PACKED: &str = "AUTHOR_ERR_NOT_PACKED";
const ERR_MANIFEST_CHANGED: &str = "AUTHOR_ERR_MANIFEST_CHANGED";
/// The task of the operation ended without an answer (a panic, the runtime shutting down).
const ERR_INTERRUPTED: &str = "AUTHOR_ERR_INTERRUPTED";
const DATA_DIR: &str = "addon-author";
const TOKEN_FILE: &str = "token";

/// The operation of the author mode: one packing or publication at a time, kept after it ends (its result or error)
/// until the next one starts or the author dismisses it. The view reads it when it opens (`author_get_operation`), so
/// leaving the view during a long upload loses nothing: the work goes on in its own task, and the view, opened again,
/// shows its progress, the stop button and then the result.
static OPERATION: std::sync::LazyLock<std::sync::Mutex<OperationSlot>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(OperationSlot::default()));
/// Set by `author_cancel` while an operation runs, cleared when one starts (both under the lock of `OPERATION`).
static CANCEL: AtomicBool = AtomicBool::new(false);
/// The token of this session (not saved, or saved and read once).
static SESSION_TOKEN: std::sync::LazyLock<std::sync::Mutex<Option<String>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));
/// The last packing: what `author_plan` / `author_publish` upload (the webview never names the files to upload).
static LAST_PACK: std::sync::LazyLock<std::sync::Mutex<Option<PackResult>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

fn data_dir(app: &tauri::AppHandle) -> PathBuf {
  app
    .path()
    .resolve(crate::consts::BASE_DIR, tauri::path::BaseDirectory::AppConfig)
    .ok()
    .and_then(|p| p.parent().map(Path::to_path_buf))
    .unwrap_or_else(std::env::temp_dir)
    .join(DATA_DIR)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressPayload {
  pub stage: &'static str,
  pub asset: String,
  pub done: u64,
  pub total: u64,
}

// ---------------------------------------------------------------------------------------------------------------------
// The operation

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OperationKind {
  Pack,
  Publish,
}

/// What a packing was started with (the view restores its form from it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackParams {
  pub folder: String,
  pub catalog_folder: Option<String>,
  pub repo: Option<String>,
  pub compression: Compression,
  pub output_dir: Option<String>,
}

/// The packing or publication now running, or the last one (see `OPERATION`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorOperation {
  /// Grows with every operation of the session: the view tells a restored run from a newer one.
  pub id: u64,
  pub kind: OperationKind,
  /// The id and the version of the addon (a packing knows them once `addon.ltx` is read; empty before).
  pub addon: String,
  pub version: String,
  /// The working folder of the addon.
  pub folder: String,
  /// Unix time, milliseconds.
  pub started_at: u64,
  pub finished_at: Option<u64>,
  pub running: bool,
  /// `author_cancel` was asked while it ran.
  pub cancel_requested: bool,
  /// The last progress event.
  pub progress: Option<ProgressPayload>,
  /// A packing: its parameters.
  pub pack_params: Option<PackParams>,
  /// A publication: its request and the packing it uploads.
  pub publish_request: Option<PublishRequest>,
  pub packed: Option<PackResult>,
  /// The result, once it ended: `pack_view` (a packing), `report` (a publication) or `error` (`CODE: detail`).
  pub pack_view: Option<PackView>,
  pub report: Option<PublishReport>,
  pub error: Option<String>,
}

impl AuthorOperation {
  fn new(kind: OperationKind, folder: String) -> Self {
    AuthorOperation {
      id: 0,
      kind,
      addon: String::new(),
      version: String::new(),
      folder,
      started_at: 0,
      finished_at: None,
      running: false,
      cancel_requested: false,
      progress: None,
      pack_params: None,
      publish_request: None,
      packed: None,
      pack_view: None,
      report: None,
      error: None,
    }
  }
}

/// The result of an operation that ended.
#[derive(Debug, Clone)]
pub enum Outcome {
  Pack(PackView),
  Publish(PublishReport),
}

/// The state machine behind `OPERATION` (no Tauri in it: the tests drive it directly).
#[derive(Debug, Default)]
pub struct OperationSlot {
  last_id: u64,
  current: Option<AuthorOperation>,
}

impl OperationSlot {
  pub fn is_running(&self) -> bool {
    self.current.as_ref().is_some_and(|c| c.running)
  }

  /// Starts an operation: `AUTHOR_ERR_BUSY` only while another one really runs. A finished one (its result) is replaced.
  pub fn begin(&mut self, mut op: AuthorOperation, now: u64) -> Result<u64, String> {
    if self.is_running() {
      return Err(ERR_BUSY.to_string());
    }
    self.last_id += 1;
    op.id = self.last_id;
    op.started_at = now;
    op.finished_at = None;
    op.running = true;
    op.cancel_requested = false;
    op.progress = None;
    op.pack_view = None;
    op.report = None;
    op.error = None;
    self.current = Some(op);
    Ok(self.last_id)
  }

  /// Changes the running operation `id` (an ended or replaced one is left as it is).
  pub fn update(&mut self, id: u64, f: impl FnOnce(&mut AuthorOperation)) {
    if let Some(op) = self.current.as_mut().filter(|op| op.id == id && op.running) {
      f(op);
    }
  }

  /// Marks the running operation as asked to stop; false — nothing runs.
  pub fn request_cancel(&mut self) -> bool {
    match self.current.as_mut().filter(|op| op.running) {
      Some(op) => {
        op.cancel_requested = true;
        true
      }
      None => false,
    }
  }

  /// Ends the operation `id` with its result; the state as it ended, `None` — it is not the running one.
  pub fn finish(&mut self, id: u64, now: u64, outcome: Result<Outcome, String>) -> Option<AuthorOperation> {
    let op = self.current.as_mut().filter(|op| op.id == id && op.running)?;
    op.running = false;
    op.finished_at = Some(now);
    match outcome {
      Ok(Outcome::Pack(view)) => op.pack_view = Some(view),
      Ok(Outcome::Publish(report)) => op.report = Some(report),
      Err(e) => op.error = Some(e),
    }
    Some(op.clone())
  }

  /// Forgets the ended operation `id` (`None` — the ended one, whichever it is): the author closed its result. A running
  /// one is kept.
  pub fn dismiss(&mut self, id: Option<u64>) -> bool {
    if self.current.as_ref().is_some_and(|op| id.is_none_or(|id| op.id == id) && !op.running) {
      self.current = None;
      return true;
    }
    false
  }

  pub fn snapshot(&self) -> Option<AuthorOperation> {
    self.current.clone()
  }
}

fn now_ms() -> u64 {
  std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Starts an operation (`AUTHOR_ERR_BUSY` while another runs) and clears the stop flag of the previous one.
fn begin_operation(app: &tauri::AppHandle, op: AuthorOperation) -> Result<u64, String> {
  let mut slot = crate::utils::locks::lock(&OPERATION);
  let id = slot.begin(op, now_ms())?;
  CANCEL.store(false, Ordering::Relaxed);
  let _ = app.emit(EVT_OPERATION, slot.snapshot());
  Ok(id)
}

fn update_operation(id: u64, f: impl FnOnce(&mut AuthorOperation)) {
  crate::utils::locks::lock(&OPERATION).update(id, f);
}

/// Ends the operation: once per operation, also when its task panics or is dropped (`Drop`), so the state never stays
/// "running" (and `AUTHOR_ERR_BUSY`) without a task behind it.
struct RunGuard {
  app: tauri::AppHandle,
  id: u64,
  done: bool,
}

impl RunGuard {
  fn new(app: &tauri::AppHandle, id: u64) -> Self {
    RunGuard { app: app.clone(), id, done: false }
  }

  fn finish(mut self, outcome: Result<Outcome, String>) {
    self.done = true;
    finish_operation(&self.app, self.id, outcome);
  }
}

impl Drop for RunGuard {
  fn drop(&mut self) {
    if !self.done {
      log::warn!("addon author: operation {} ended without a result", self.id);
      finish_operation(&self.app, self.id, Err(ERR_INTERRUPTED.to_string()));
    }
  }
}

/// A task of the operation that panicked (or was cancelled by the runtime): `AUTHOR_ERR_INTERRUPTED`, the panic in the log.
fn interrupted(e: impl std::fmt::Display) -> String {
  log::error!("addon author: the task of the operation failed: {}", e);
  format!("{}: {}", ERR_INTERRUPTED, e)
}

fn finish_operation(app: &tauri::AppHandle, id: u64, outcome: Result<Outcome, String>) {
  let ended = crate::utils::locks::lock(&OPERATION).finish(id, now_ms(), outcome);
  if let Some(op) = ended {
    let _ = app.emit(EVT_OPERATION, Some(op));
  }
}

/// A progress event of the operation `id`: to the view and into the state.
fn emit(app: &tauri::AppHandle, id: u64, stage: &'static str, asset: String, done: u64, total: u64) {
  let payload = ProgressPayload { stage, asset, done, total };
  update_operation(id, |op| op.progress = Some(payload.clone()));
  let _ = app.emit(EVT_PROGRESS, payload);
}

/// The operation now running, or the last one with its result (`None` — none yet, or the author dismissed it).
#[tauri::command]
pub async fn author_get_operation() -> Result<Option<AuthorOperation>, String> {
  Ok(crate::utils::locks::lock(&OPERATION).snapshot())
}

/// Forgets the result of the ended operation `id` (`None` — of the ended one); a running one is not touched.
#[tauri::command]
pub async fn author_dismiss_operation(id: Option<u64>) -> Result<(), String> {
  crate::utils::locks::lock(&OPERATION).dismiss(id);
  Ok(())
}

fn expected_id(repo: Option<&str>) -> Option<String> {
  repo.and_then(publish::parse_repo).map(|(_, name)| name)
}

fn optional_path(text: Option<String>) -> Option<PathBuf> {
  text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).map(PathBuf::from)
}

/// The check of a working folder (and of `catalog/`): the summary of the manifest and the card, the findings.
#[tauri::command]
pub async fn author_check(folder: String, catalog_folder: Option<String>, repo: Option<String>) -> Result<FolderCheck, String> {
  let root = PathBuf::from(folder.trim());
  let catalog = optional_path(catalog_folder);
  let expect = expected_id(repo.as_deref());
  tokio::task::spawn_blocking(move || author::check_folder(&root, catalog.as_deref(), expect.as_deref()))
    .await
    .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackView {
  pub check: FolderCheck,
  /// `None` — not packed (the check has errors).
  pub pack: Option<PackResult>,
}

/// Checks the folder again and packs it into `<output_dir, else the launcher data>\<id>-<ver>\`. A folder with errors is not
/// packed (the check comes back with `pack = None`).
#[tauri::command]
pub async fn author_pack(
  app: tauri::AppHandle,
  folder: String,
  catalog_folder: Option<String>,
  repo: Option<String>,
  compression: Compression,
  output_dir: Option<String>,
) -> Result<PackView, String> {
  let trimmed = |t: Option<String>| t.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
  let params = PackParams { folder: folder.trim().to_string(), catalog_folder: trimmed(catalog_folder), repo: trimmed(repo), compression, output_dir: trimmed(output_dir) };
  let mut op = AuthorOperation::new(OperationKind::Pack, params.folder.clone());
  op.pack_params = Some(params.clone());
  let id = begin_operation(&app, op)?;
  // Its own task: the work and the end of the operation do not depend on the call of the view (left, reloaded)
  tauri::async_runtime::spawn(run_pack(app, id, params)).await.map_err(interrupted)?
}

async fn run_pack(app: tauri::AppHandle, id: u64, params: PackParams) -> Result<PackView, String> {
  let guard = RunGuard::new(&app, id);
  let root = PathBuf::from(&params.folder);
  let catalog = params.catalog_folder.clone().map(PathBuf::from);
  let expect = expected_id(params.repo.as_deref());
  let base = params.output_dir.clone().map(PathBuf::from).unwrap_or_else(|| data_dir(&app));
  let compression = params.compression;
  let app_task = app.clone();
  let result = tokio::task::spawn_blocking(move || -> Result<PackView, String> {
    let check = author::check_folder(&root, catalog.as_deref(), expect.as_deref());
    if let Some(m) = &check.manifest {
      let (addon, version) = (m.id.clone(), m.version.clone());
      update_operation(id, |op| {
        op.addon = addon;
        op.version = version;
      });
    }
    let Some(manifest) = check.manifest.clone().filter(|_| check.errors == 0) else {
      return Ok(PackView { check, pack: None });
    };
    let out_dir = base.join(format!("{}-{}", manifest.id, manifest.version));
    let input = PackInput { root: &root, files: &check.files, manifest: &manifest, out_dir: &out_dir, compression, part_max: pack::default_part_max() };
    let progress = |p: pack::PackProgress| emit(&app_task, id, p.stage, p.asset, p.done, p.total);
    let packed = pack::pack(&input, &progress, &CANCEL).map_err(|e| e.to_string())?;
    Ok(PackView { check, pack: Some(packed) })
  })
  .await
  .map_err(interrupted)
  .and_then(|r| r);
  if let Ok(PackView { pack: Some(p), .. }) = &result {
    *crate::utils::locks::lock(&LAST_PACK) = Some(p.clone());
    log::info!("addon author: packed {} {} into {} asset(s) at {}", p.id, p.version, p.assets.len(), p.out_dir);
  }
  guard.finish(result.clone().map(Outcome::Pack));
  result
}

/// Stops the running packing or upload (between files / chunks); a re-run continues. Nothing runs — nothing to do.
#[tauri::command]
pub async fn author_cancel() -> Result<(), String> {
  let mut slot = crate::utils::locks::lock(&OPERATION);
  if slot.request_cancel() {
    CANCEL.store(true, Ordering::Relaxed);
  }
  Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenState {
  /// A token of the author is known (this session or saved).
  pub has_token: bool,
  pub saved: bool,
  pub masked: String,
  /// The GitHub provider of the launcher has a token (the developers' one).
  pub launcher_token: bool,
  /// A saved token is encrypted for this user (DPAPI, Windows); elsewhere it is only obfuscated.
  pub encrypted: bool,
}

fn token_file(app: &tauri::AppHandle) -> PathBuf {
  data_dir(app).join(TOKEN_FILE)
}

/// The token file: readable by its owner only where the file system has modes (the ACL of the profile folder keeps it
/// on Windows).
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
  #[cfg(unix)]
  {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)
  }
  #[cfg(not(unix))]
  {
    std::fs::write(path, bytes)
  }
}

fn saved_token(app: &tauri::AppHandle) -> Option<String> {
  let stored = std::fs::read_to_string(token_file(app)).ok()?;
  match crate::utils::encoding::decode_token(stored.trim()) {
    Ok(t) if !t.is_empty() => Some(t),
    Ok(_) => None,
    Err(e) => {
      log::warn!("addon author: cannot decode the saved token: {}", e);
      None
    }
  }
}

/// The folder of the packing or publication now running (the workshop neither deletes nor moves it meanwhile).
pub(crate) fn running_folder() -> Option<String> {
  let slot = OPERATION.lock().ok()?;
  slot.current.as_ref().filter(|c| c.running).map(|c| c.folder.clone())
}

/// The GitHub token of the author (this session, else the saved one). The workshop pushes the card with it.
pub(crate) fn author_token(app: &tauri::AppHandle) -> Option<String> {
  let session = crate::utils::locks::lock(&SESSION_TOKEN).clone();
  session.or_else(|| {
    let saved = saved_token(app);
    if let Some(t) = &saved {
      *crate::utils::locks::lock(&SESSION_TOKEN) = Some(t.clone());
    }
    saved
  })
}

async fn launcher_token(app: &tauri::AppHandle) -> Option<String> {
  let state = app.try_state::<Arc<Mutex<Service>>>()?;
  let service = state.lock().await;
  let token = service.api_client.get_provider(crate::consts::GITHUB_PID).ok()?.get_token();
  (!token.is_empty()).then_some(token)
}

#[tauri::command]
pub async fn author_token_state(app: tauri::AppHandle) -> Result<TokenState, String> {
  let saved = token_file(&app).is_file();
  let token = author_token(&app);
  Ok(TokenState {
    has_token: token.is_some(),
    saved,
    masked: token.as_deref().map(crate::utils::encoding::mask_token).unwrap_or_default(),
    launcher_token: launcher_token(&app).await.is_some(),
    encrypted: cfg!(windows),
  })
}

/// Sets the token of the author (empty — forgets it, the saved one too). `remember` saves it under DPAPI.
#[tauri::command]
pub async fn author_set_token(app: tauri::AppHandle, token: String, remember: bool) -> Result<TokenState, String> {
  let token = token.trim().to_string();
  let file = token_file(&app);
  if token.is_empty() {
    *crate::utils::locks::lock(&SESSION_TOKEN) = None;
    if file.is_file() {
      std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    }
    return author_token_state(app).await;
  }
  if reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token)).is_err() {
    return Err(crate::consts::ERR_INVALID_TOKEN.to_string());
  }
  if remember {
    let encoded = crate::utils::encoding::encode_token(&token).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(data_dir(&app)).map_err(|e| e.to_string())?;
    write_private(&file, encoded.as_bytes()).map_err(|e| e.to_string())?;
  } else if file.is_file() {
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
  }
  *crate::utils::locks::lock(&SESSION_TOKEN) = Some(token);
  author_token_state(app).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRequest {
  /// `owner/repo` or the address of the repo on GitHub.
  pub repo: String,
  /// The workshop's displayed assets. Another packing may have replaced LAST_PACK since the plan.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub pack_sha256: Option<Vec<String>>,
  /// Take the GitHub token of the launcher instead of the author's.
  #[serde(default)]
  pub use_launcher_token: bool,
  #[serde(default)]
  pub options: PublishOptions,
}

async fn api_for(app: &tauri::AppHandle, req: &PublishRequest) -> Result<GitHubReleaseApi, String> {
  let token = if req.use_launcher_token { launcher_token(app).await } else { author_token(app) };
  let token = token.ok_or_else(|| publish::ERR_NO_TOKEN.to_string())?;
  GitHubReleaseApi::new(token).map_err(|e| e.to_string())
}

fn last_pack() -> Result<PackResult, String> {
  crate::utils::locks::lock(&LAST_PACK).clone().ok_or_else(|| ERR_NOT_PACKED.to_string())
}

/// The legacy author mode has no target commit and can publish without a local git repository.
pub(crate) async fn verify_workshop_pack(request: &PublishRequest, packed: &PackResult) -> Result<(), String> {
  if let Some(expected) = &request.pack_sha256 {
    if expected.iter().ne(packed.assets.iter().map(|a| &a.sha256)) {
      return Err(ERR_NOT_PACKED.to_string());
    }
  }
  let Some(commit) = request.options.target_commitish.clone() else {
    return if request.pack_sha256.is_some() { Err(ERR_NOT_PACKED.to_string()) } else { Ok(()) };
  };
  let packed = packed.clone();
  tokio::task::spawn_blocking(move || {
    let archived = pack::current_manifest(&packed).ok_or_else(|| ERR_MANIFEST_CHANGED.to_string())?;
    let committed = crate::service::workshop_git::manifest_at(Path::new(&packed.folder), &commit)?;
    // core.autocrlf may store LF in git while the working copy and the zip have CRLF.
    if archived.replace("\r\n", "\n") != committed.replace("\r\n", "\n") {
      return Err(ERR_MANIFEST_CHANGED.to_string());
    }
    Ok(())
  })
  .await
  .map_err(interrupted)?
}

fn repo_of(text: &str) -> Result<(String, String), String> {
  publish::parse_repo(text).ok_or_else(|| format!("{}: {}", publish::ERR_BAD_REPO, text))
}

/// The owner as GitHub names the repo now (a transferred repo answers the old owner through redirects, and a redirect
/// of an upload cannot repeat its streamed body).
fn canonical_owner(info: &RepoInfo, owner: String) -> String {
  info.full_name.split_once('/').map(|(o, _)| o.to_string()).filter(|o| !o.is_empty()).unwrap_or(owner)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanView {
  pub repo: RepoInfo,
  pub plan: PublishPlan,
  pub pack: PackResult,
}

/// What publishing the last packing into the repo would do (nothing is changed).
#[tauri::command]
pub async fn author_plan(app: tauri::AppHandle, request: PublishRequest) -> Result<PlanView, String> {
  let packed = last_pack()?;
  verify_workshop_pack(&request, &packed).await?;
  let (owner, repo) = repo_of(&request.repo)?;
  let api = api_for(&app, &request).await?;
  let info = publish::check_repo(&api, &owner, &repo, &packed.id).await.map_err(|e| e.to_string())?;
  let owner = canonical_owner(&info, owner);
  let input = PublishInput { owner: &owner, repo: &repo, id: &packed.id, version: &packed.version, assets: &packed.assets, options: &request.options };
  let plan = publish::make_plan(&api, &input).await.map_err(|e| e.to_string())?;
  Ok(PlanView { repo: info, plan, pack: packed })
}

/// Checks the token and the repo before packing (review G14): GitHub knows the repo for the token, the token may create
/// releases there, and — `id` given (the id of the checked folder) — the name of the repo is the id. Nothing is
/// changed; the view also warns about a private repo (`RepoInfo::private`).
#[tauri::command]
pub async fn author_check_access(app: tauri::AppHandle, request: PublishRequest, id: Option<String>) -> Result<RepoInfo, String> {
  let (owner, repo) = repo_of(&request.repo)?;
  let api = api_for(&app, &request).await?;
  match id.map(|i| i.trim().to_string()).filter(|i| !i.is_empty()) {
    Some(id) => publish::check_repo(&api, &owner, &repo, &id).await.map_err(|e| e.to_string()),
    // No id yet (the folder is not checked): nothing to compare the name with — the repo typed in another letter case
    // than GitHub spells it is not an error of the name
    None => {
      use publish::ReleaseApi;
      let info = api.repo(&owner, &repo).await.map_err(|e| e.to_string())?;
      if !info.can_push {
        return Err(publish::perr(publish::ERR_NO_PUSH, info.full_name.clone()).to_string());
      }
      Ok(info)
    }
  }
}

/// Publishes the last packing (create or continue the release, upload, verify, publish).
#[tauri::command]
pub async fn author_publish(app: tauri::AppHandle, request: PublishRequest) -> Result<PublishReport, String> {
  let packed = crate::utils::locks::lock(&LAST_PACK).clone();
  let mut op = AuthorOperation::new(OperationKind::Publish, packed.as_ref().map(|p| p.folder.clone()).unwrap_or_default());
  if let Some(p) = &packed {
    op.addon = p.id.clone();
    op.version = p.version.clone();
  }
  op.packed = packed.clone();
  op.publish_request = Some(request.clone());
  let id = begin_operation(&app, op)?;
  // Its own task, as `author_pack`
  tauri::async_runtime::spawn(async move {
    let guard = RunGuard::new(&app, id);
    let result = match packed {
      Some(packed) => run_publish(&app, id, &request, packed).await,
      None => Err(ERR_NOT_PACKED.to_string()),
    };
    guard.finish(result.clone().map(Outcome::Publish));
    result
  })
  .await
  .map_err(interrupted)?
}

async fn run_publish(app: &tauri::AppHandle, id: u64, request: &PublishRequest, packed: PackResult) -> Result<PublishReport, String> {
  verify_workshop_pack(request, &packed).await?;
  let (owner, repo) = repo_of(&request.repo)?;
  let api = api_for(app, request).await?;
  let info = publish::check_repo(&api, &owner, &repo, &packed.id).await.map_err(|e| e.to_string())?;
  let owner = canonical_owner(&info, owner);
  let input = PublishInput { owner: &owner, repo: &repo, id: &packed.id, version: &packed.version, assets: &packed.assets, options: &request.options };
  let app_progress = app.clone();
  let progress = move |p: publish::PublishProgress| emit(&app_progress, id, p.stage, p.asset, p.done, p.total);
  let report = publish::publish(&api, &input, &progress, &CANCEL).await.map_err(|e| {
    log::warn!("addon author: publishing {} {} to {}/{} stopped: {}", packed.id, packed.version, owner, repo, e);
    e.to_string()
  })?;
  log::info!(
    "addon author: {} {} -> {}/{} {}: uploaded {:?}, skipped {:?}, replaced {:?}, deleted {:?}, published {}",
    packed.id, packed.version, owner, repo, report.tag, report.uploaded, report.skipped, report.replaced, report.deleted, report.published
  );
  Ok(report)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn pack_op(folder: &str) -> AuthorOperation {
    AuthorOperation::new(OperationKind::Pack, folder.to_string())
  }

  fn report(tag: &str) -> PublishReport {
    PublishReport { tag: tag.to_string(), ..Default::default() }
  }

  /// Busy only while an operation runs; its progress and its result stay readable after it ends, until the next one
  /// starts or the author dismisses it.
  #[test]
  fn an_operation_runs_ends_and_stays_readable() {
    let mut slot = OperationSlot::default();
    assert!(slot.snapshot().is_none());
    assert!(!slot.request_cancel(), "nothing runs: nothing to stop");

    let a = slot.begin(pack_op("D:/a"), 10).unwrap();
    assert!(slot.is_running());
    assert_eq!(slot.begin(pack_op("D:/b"), 11).unwrap_err(), ERR_BUSY);
    slot.update(a, |op| {
      op.addon = "my_pack".into();
      op.progress = Some(ProgressPayload { stage: "pack", asset: "my_pack-1.0.0.zip".into(), done: 5, total: 10 });
    });
    let running = slot.snapshot().unwrap();
    assert_eq!((running.id, running.kind, running.started_at, running.running), (a, OperationKind::Pack, 10, true));
    assert_eq!(running.addon, "my_pack");
    assert_eq!(running.progress.as_ref().map(|p| p.done), Some(5));

    assert!(slot.request_cancel());
    assert!(slot.snapshot().unwrap().cancel_requested);
    let ended = slot.finish(a, 20, Err("AUTHOR_ERR_CANCELLED".into())).unwrap();
    assert!(!ended.running);
    assert_eq!(ended.finished_at, Some(20));
    assert_eq!(ended.error.as_deref(), Some("AUTHOR_ERR_CANCELLED"));
    // Ended: not busy, the result is still there
    assert!(!slot.is_running());
    assert!(!slot.request_cancel());
    assert_eq!(slot.snapshot().unwrap().error.as_deref(), Some("AUTHOR_ERR_CANCELLED"));
    // A second end of the same operation (the guard after `finish`) changes nothing
    assert!(slot.finish(a, 30, Ok(Outcome::Publish(report("v1")))).is_none());
    assert_eq!(slot.snapshot().unwrap().finished_at, Some(20));

    // The next one replaces the result and starts clean
    let mut op = AuthorOperation::new(OperationKind::Publish, "D:/a".into());
    op.error = Some("stale".into());
    let b = slot.begin(op, 40).unwrap();
    assert!(b > a);
    let running = slot.snapshot().unwrap();
    assert!(running.error.is_none() && running.progress.is_none() && !running.cancel_requested);
    // Updates of the old operation do not reach the new one
    slot.update(a, |op| op.addon = "old".into());
    assert_eq!(slot.snapshot().unwrap().addon, "");
    assert!(slot.finish(a, 41, Err("late".into())).is_none());
    assert!(slot.is_running());

    // A running operation cannot be dismissed
    assert!(!slot.dismiss(Some(b)));
    assert!(!slot.dismiss(None));
    slot.finish(b, 50, Ok(Outcome::Publish(report("v1.0.0")))).unwrap();
    assert_eq!(slot.snapshot().unwrap().report.as_ref().map(|r| r.tag.as_str()), Some("v1.0.0"));
    // Dismissing another id keeps it, its own id forgets it
    assert!(!slot.dismiss(Some(a)));
    assert!(slot.snapshot().is_some());
    assert!(slot.dismiss(Some(b)));
    assert!(slot.snapshot().is_none());
    let c = slot.begin(pack_op("D:/a"), 60).unwrap();
    slot.finish(c, 61, Err("AUTHOR_ERR_PACK: x".into()));
    assert!(slot.dismiss(None));
    assert!(slot.snapshot().is_none());
  }

  /// The state goes to the view in camelCase, with the kind as a word.
  #[test]
  fn the_state_for_the_view() {
    let mut slot = OperationSlot::default();
    let mut op = pack_op("D:/a");
    op.pack_params = Some(PackParams { folder: "D:/a".into(), catalog_folder: None, repo: Some("o/my_pack".into()), compression: Compression::Zstd, output_dir: None });
    slot.begin(op, 1).unwrap();
    let json = serde_json::to_value(slot.snapshot()).unwrap();
    assert_eq!(json["kind"], "pack");
    assert_eq!(json["running"], true);
    assert_eq!(json["startedAt"], 1);
    assert_eq!(json["packParams"]["compression"], "zstd");
    assert_eq!(json["packParams"]["repo"], "o/my_pack");
    assert!(json["finishedAt"].is_null() && json["error"].is_null());
  }
}
