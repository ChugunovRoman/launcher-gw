use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::Mutex;

use crate::configs::AppConfig::{AppConfig, Version};
use crate::consts::*;
use crate::service::game_tracker::{snapshot_process, GameStatus, GameTracker, TrackedGame};
use crate::service::keybind_manager::KeybindManager;
use crate::utils::resources::game_exe;
use crate::utils::split_args::split_args;
use tauri::{Emitter, Manager};

#[cfg(target_os = "windows")]
pub(crate) mod subst_workaround {
  use std::path::Path;
  use std::process::Command;

  // Find a free drive letter scanning from 'Z' down to 'D' (skip A/B/C and
  // lower letters that often map to removable media). find() short-circuits,
  // so on a typical system this only touches 'Z'.
  fn find_free_drive_letter() -> Option<char> {
    ('D'..='Z').rev().find(|&letter| !Path::new(&format!("{}:\\", letter)).exists())
  }

  // Mount `target` at a free drive letter via `subst` and return that letter.
  pub fn setup_for(target: &str) -> std::io::Result<char> {
    let drive = find_free_drive_letter().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "no free drive letter available for subst"))?;
    let output = Command::new("subst").arg(format!("{}:", drive)).arg(target).output()?;
    if !output.status.success() {
      let stderr = String::from_utf8_lossy(&output.stderr);
      return Err(std::io::Error::new(
        std::io::ErrorKind::Other,
        format!("subst {} failed: {}", drive, stderr.trim()),
      ));
    }
    Ok(drive)
  }

  // Unmount a previously created subst drive. Best-effort; errors are ignored.
  pub fn remove(drive: char) {
    let _ = Command::new("subst").arg(format!("{}:", drive)).arg("/D").output();
  }
}

/// Structured launch error: serialized to `{ code, detail }` so the frontend
/// can show a localized title per `code` and the raw `detail` below it.
#[derive(Debug, Clone)]
pub enum LaunchError {
  AlreadyRunning,
  VersionNotFound(String),
  ExeNotFound(String),
  SpawnFailed(String),
  ExitedImmediately(String),
  LtxPrepareFailed(String),
  ConfigLocked(String),
  /// An engine download/update/swap of this version is running
  /// (`engine:<name>` lock, handlers::engine).
  EngineBusy(String),
  /// An operation of addons (install, update, remove, order, ...) is running:
  /// an addon folder may be half swapped and appdata/addons.ltx half written
  /// (handlers::addons, 11 §8.3).
  AddonsBusy(String),
}

impl LaunchError {
  pub fn code(&self) -> &'static str {
    match self {
      LaunchError::AlreadyRunning => "already_running",
      LaunchError::VersionNotFound(_) => "version_not_found",
      LaunchError::ExeNotFound(_) => "exe_not_found",
      LaunchError::SpawnFailed(_) => "spawn_failed",
      LaunchError::ExitedImmediately(_) => "exited_immediately",
      LaunchError::LtxPrepareFailed(_) => "ltx_prepare_failed",
      LaunchError::ConfigLocked(_) => "config_locked",
      LaunchError::EngineBusy(_) => "engine_busy",
      LaunchError::AddonsBusy(_) => "addons_busy",
    }
  }

  pub fn detail(&self) -> String {
    match self {
      LaunchError::AlreadyRunning => "Another game session is already running".to_string(),
      LaunchError::VersionNotFound(d)
      | LaunchError::ExeNotFound(d)
      | LaunchError::SpawnFailed(d)
      | LaunchError::ExitedImmediately(d)
      | LaunchError::LtxPrepareFailed(d)
      | LaunchError::ConfigLocked(d)
      | LaunchError::EngineBusy(d)
      | LaunchError::AddonsBusy(d) => d.clone(),
    }
  }
}

impl Serialize for LaunchError {
  fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
  where
    S: serde::Serializer,
  {
    use serde::ser::SerializeStruct;
    let mut state = serializer.serialize_struct("LaunchError", 2)?;
    state.serialize_field("code", self.code())?;
    state.serialize_field("detail", &self.detail())?;
    state.end()
  }
}

/// Every launch failure is logged on the Rust side before it is returned.
fn log_launch_error(e: LaunchError) -> LaunchError {
  log::error!("run_game failed [{}]: {}", e.code(), e.detail());
  e
}

// Resolve the launch target (exe, working dir). The engine is ALWAYS launched
// directly; the lookup order is `utils::engine::find_engine_exe`
// (plans/launcher/engine-distribution-fixes-plan.md §1.5):
//   1. engine_path + fsgame_path — manual engine; CWD = directory of fsgame.ltx
//   2. chosen edition engine dir — bin/<os>_<arch>_<edition>/<game_exe()>, or
//                                  the flat bin/ for Windows + release
//   3. version.exe_path          — manifest-provided engine exe. Stalker
//                                  launcher stubs are ignored (see below)
//   4. flat bin/<game_exe()>     — legacy flat layout
//   5. another edition dir of this platform (warned in the log)
// Nothing found → the flat default path, so the caller reports ExeNotFound.
//
// The Stalker-CoC.exe / CoP / CS / Stalker stubs are compiled AutoHotkey
// wrappers: they check the registry for an installed Call of Pripyat (and just
// exit with code 0 when it is missing), then ShellExecute bin\xrEngine.exe with
// RunAs — i.e. UAC elevation on every launch. An elevated engine also loses the
// launcher's subst drives (separate drive table), which is what broke installs
// in temp/rar$ paths and on machines without CoP. Launching the engine binary
// directly avoids all of it, so the stubs are never used.
pub(crate) fn resolve_launch_target(version: &Version, installed_path: &Path) -> (PathBuf, PathBuf) {
  match crate::utils::engine::find_engine_exe(installed_path, Some(version)) {
    Some(found) => {
      log::info!("launch target ({:?}): exe {:?}, cwd {:?}", found.source, found.exe, found.cwd);
      (found.exe, found.cwd)
    }
    None => {
      let exe = installed_path.join(BIN_DIR).join(game_exe());
      log::warn!("launch target: no engine found in {:?}, defaulting to {:?}", installed_path, exe);
      (exe, installed_path.to_path_buf())
    }
  }
}

/// Resolve launch target on the backend — never trust a full Version from IPC.
///
/// Reads only `AppConfig` (already held by the caller) — no `Service` state,
/// so this never waits behind the background network task's long-held
/// `Service` lock (provider ping, index fetch, ...).
async fn resolve_version_for_launch(config: &AppConfig, version_name: Option<&str>, use_main: bool) -> Result<Version, String> {
  if use_main || version_name.is_none() {
    return crate::service::get_release::get_main_version_from_config(config)
      .await
      .ok_or_else(|| "Main game version not found next to launcher".to_string());
  }

  let name = version_name.unwrap();
  if let Some(v) = config.installed_version(name) {
    return Ok(v.clone());
  }
  if let Some(v) = config.versions.iter().find(|v| v.name == name || v.path == name) {
    if !v.installed_path.is_empty() {
      return Ok(v.clone());
    }
  }

  Err(format!("Installed version not found: {}", name))
}

#[tauri::command]
pub async fn run_game(
  app: tauri::AppHandle,
  keybind_manager: tauri::State<'_, Arc<KeybindManager>>,
  versionName: Option<String>,
  useMain: Option<bool>,
) -> Result<GameStatus, LaunchError> {
  let tracker = app
    .try_state::<Arc<GameTracker>>()
    .ok_or_else(|| log_launch_error(LaunchError::ConfigLocked("Game tracker not initialized".to_string())))?;
  let state = app
    .try_state::<Arc<Mutex<AppConfig>>>()
    .ok_or_else(|| log_launch_error(LaunchError::ConfigLocked("Config not initialized".to_string())))?;

  // One game at a time: atomically claim the tracker slot to prevent
  // concurrent launches from double-click or parallel requests.
  if !tracker.try_claim().await {
    return Err(log_launch_error(LaunchError::AlreadyRunning));
  }

  // From here on the tracker holds a `launching: true` placeholder that the
  // watcher deliberately never reaps (game_tracker.rs). Every failure path MUST
  // release it: otherwise the claim outlives the failed launch attempt and every
  // later "Play" answers AlreadyRunning until the launcher is restarted.
  // Releasing it in exactly one place here is what keeps that guarantee true for
  // future early returns as well (R10).
  let result = run_game_claimed(&app, &tracker, &state, &keybind_manager, versionName, useMain).await;
  if result.is_err() {
    tracker.clear().await;
  }
  result
}

/// Body of `run_game`, executed with the tracker slot already claimed.
/// Never call directly — the caller owns claiming and releasing the slot.
async fn run_game_claimed(
  app: &tauri::AppHandle,
  tracker: &Arc<GameTracker>,
  state: &Arc<Mutex<AppConfig>>,
  keybind_manager: &Arc<KeybindManager>,
  version_name: Option<String>,
  use_main: Option<bool>,
) -> Result<GameStatus, LaunchError> {
  // Snapshot launch-critical fields and drop the config lock right away:
  // the launch path does sync fs work (user.ltx) and process spawning —
  // holding the lock through all of that froze every other config command
  // for the whole launch sequence.
  let (version, run_params_snapshot, profile_for_launch, provider_id_for_launch) = {
    let config_guard = state.lock().await;

    let version = resolve_version_for_launch(&config_guard, version_name.as_deref(), use_main.unwrap_or(false))
      .await
      .map_err(|e| log_launch_error(LaunchError::VersionNotFound(e)))?;

    // Pre-launch only: patch launcher settings into the selected game's user.ltx.
    // Do NOT rewrite user.ltx after the game exits (engine owns saves during/after session).
    let profile_for_launch = if config_guard.should_apply_key_profile() {
      config_guard.selected_profile.clone()
    } else {
      None
    };

    (
      version,
      config_guard.run_params.clone(),
      profile_for_launch,
      config_guard.selected_provider_id.clone(),
    )
  };

  // The engine dir may be mid-swap: never launch during an engine operation.
  if let Some(map) = app.try_state::<crate::handlers::upload_v2::UploadCancelMap>() {
    let map = crate::utils::locks::lock(&map);
    if [&version.name, &version.path]
      .iter()
      .any(|n| !n.is_empty() && (map.contains_key(&crate::handlers::engine::engine_lock_key(n)) || map.contains_key(&format!("patch-install:{}", n))))
    {
      return Err(log_launch_error(LaunchError::EngineBusy(format!("Engine operation of '{}' is running", version.name))));
    }
  }

  if let Some(map) = app.try_state::<crate::handlers::start_download_version::CancelMap>() {
    let map = crate::utils::locks::lock(&map);
    if [&version.name, &version.path].iter().any(|name| !name.is_empty() && map.contains_key(*name)) {
      return Err(log_launch_error(LaunchError::EngineBusy(format!("Repair of '{}' is running", version.name))));
    }
  }

  // Nor during an operation of addons. The tracker slot is claimed already, so
  // an operation that starts after this check refuses (`handlers::addons::begin`
  // takes the lock first, then checks the tracker).
  if crate::handlers::addons::operation_running() {
    return Err(log_launch_error(LaunchError::AddonsBusy("An operation of addons is running".to_string())));
  }

  let target_path = version.installed_path.clone();

  let installed_path = PathBuf::from(&target_path);
  crate::service::install::recover_patches(&installed_path)
    .map_err(|e| log_launch_error(LaunchError::ConfigLocked(e.to_string())))?;
  let (exe, cwd) = resolve_launch_target(&version, &installed_path);
  let (user_ltx_path, tmp_ltx_path) = crate::handlers::user_ltx::version_ltx_paths(&version, &cwd);
  let alife_ltx_path = crate::handlers::user_ltx::alife_ltx_path_in(&cwd);

  crate::handlers::user_ltx::prepare_ltx_for_launch(
    &user_ltx_path,
    &tmp_ltx_path,
    &alife_ltx_path,
    &run_params_snapshot,
    provider_id_for_launch.as_deref(),
    &keybind_manager,
    profile_for_launch.as_deref(),
  )
  .await
  .map_err(|e| log_launch_error(LaunchError::LtxPrepareFailed(e)))?;

  // Fail early with a clear code when the engine binary is missing (e.g. a
  // broken install) instead of a cryptic spawn failure.
  if !exe.is_file() {
    return Err(log_launch_error(LaunchError::ExeNotFound(exe.to_string_lossy().into_owned())));
  }

  // E5: plugin_sha256 of the official addons in appdata/addons.ltx follow the
  // manifests of the installed release and patches (a patch may have replaced
  // a DLL), else the engine refuses the plugin. Best effort, never blocks the
  // launch.
  {
    let (version, cmd_params) = (version.clone(), run_params_snapshot.cmd_params.clone());
    let lang = state.lock().await.lang.clone();
    crate::handlers::addons::refresh_plugin_hashes_before_launch(version, cmd_params, lang, provider_id_for_launch.clone()).await;
  }

  // Do NOT pass -fsltx: the engine resolves fsgame.ltx relative to the current
  // working directory (current_dir = game root below). That works with Cyrillic
  // and spaces in the path, unlike -fsltx whose value is parsed with
  // sscanf("%[^ ] ") (truncated at the first space) from an ANSI command line
  // and then decoded as UTF-8 — both break non-ASCII/spaced paths.
  let run_params = build_run_args(&run_params_snapshot);

  // Engine flags (-dbg, -uidbg, ...) exist ONLY on the command line — they
  // cannot be expressed via user.ltx.
  log::info!("Start game exe: {:?} with params: {:?} target_path: {:?}", &exe, &run_params, target_path);

  // Direct engine launches resolve $fs_root$ from the CWD via the ANSI Win32
  // API and decode it as UTF-8, so a non-ASCII CWD corrupts it. Hide a
  // non-ASCII CWD behind a virtual drive (subst) so the engine only sees ASCII.
  // Now applied to every launch because every launch is a direct engine launch.
  #[cfg(target_os = "windows")]
  let (effective_cwd, subst_drive): (PathBuf, Option<char>) = {
    let cwd_str = cwd.to_string_lossy();
    if !cwd_str.is_ascii() {
      match subst_workaround::setup_for(&cwd_str) {
        Ok(drive) => {
          log::info!("subst: mounted non-ASCII CWD '{}' to {}:", cwd_str, drive);
          (PathBuf::from(format!("{}:\\", drive)), Some(drive))
        }
        Err(e) => {
          log::error!(
            "subst workaround failed for '{}': {}. Launching with real path (Cyrillic may fail inside engine).",
            cwd_str,
            e
          );
          (cwd.clone(), None)
        }
      }
    } else {
      (cwd.clone(), None)
    }
  };
  #[cfg(not(target_os = "windows"))]
  let (effective_cwd, subst_drive): (PathBuf, Option<char>) = (cwd.clone(), None);

  // When a subst drive is active, launch the exe THROUGH it (e.g. Z:\bin\xrEngine.exe)
  // so the launched process sees only ASCII paths via GetModuleFileName and the
  // inherited CWD. The subst drive is unmounted by the game tracker watcher
  // after the tracked process exits.
  let launch_exe = match subst_drive {
    Some(drive) => exe
      .strip_prefix(&cwd)
      .map(|rel| PathBuf::from(format!("{}:\\", drive)).join(rel))
      .unwrap_or_else(|_| exe.clone()),
    None => exe.clone(),
  };

  log::info!(
    "run_game exe: {:?}, CWD: {:?} (subst: {})",
    &launch_exe,
    &effective_cwd,
    subst_drive.is_some()
  );

  let child = match Command::new(&launch_exe)
    .args(&run_params)
    .current_dir(&effective_cwd)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
  {
    Ok(child) => child,
    Err(e) => {
      #[cfg(target_os = "windows")]
      if let Some(drive) = subst_drive {
        subst_workaround::remove(drive);
      }
      return Err(log_launch_error(LaunchError::SpawnFailed(format!("{} ({})", e, exe.display()))));
    }
  };

  // The spawned process IS the engine (no wrapper in between). Detach it fully:
  // the game must be independent of the launcher lifecycle.
  let pid = child.id();
  drop(child);

  // Snapshot (start_time, exe) right after spawn — the identity of the tracked
  // process for all later liveness probes.
  let snapshot = match tauri::async_runtime::spawn_blocking(move || snapshot_process(pid)).await {
    Ok(s) => s,
    Err(e) => {
      #[cfg(target_os = "windows")]
      if let Some(drive) = subst_drive {
        subst_workaround::remove(drive);
      }
      return Err(log_launch_error(LaunchError::SpawnFailed(format!("snapshot task failed: {}", e))));
    }
  };

  let Some((start_time, exe_snapshot)) = snapshot else {
    // Process died between spawn and snapshot — the engine failed to start.
    #[cfg(target_os = "windows")]
    if let Some(drive) = subst_drive {
      subst_workaround::remove(drive);
    }
    return Err(log_launch_error(LaunchError::ExitedImmediately(format!("pid {}", pid))));
  };

  let tracked = TrackedGame {
    pid,
    start_time,
    exe_path: exe_snapshot.map(|p| p.to_string_lossy().into_owned()),
    version_name: version.name.clone(),
    subst_drive,
    launching: false,
  };

  tracker.set(tracked.clone()).await;

  {
    let mut config_guard = state.lock().await;
    config_guard.tracked_game = Some(tracked);
    // Stage 9 A3: last launch of this version (the main one by its name too).
    if !version.name.is_empty() {
      config_guard.stats_mut(&version.name).last_launched_at = Some(crate::configs::AppConfig::now_rfc3339());
    }
    // The game is already running — a config save failure must NOT be reported
    // as a launch failure.
    if let Err(e) = config_guard.save() {
      log::error!("run_game: failed to persist tracked_game into config: {}", e);
    }
    crate::handlers::release::emit_version_stats_changed(app, &config_guard);
  }

  let status = tracker.status().await;
  let _ = app.emit("game-status", &status);

  Ok(status)
}

/// The engine command line of the run params (flags first, then the player's own arguments). Shared by the launch
/// and the preview of the run params page (stage 9 A13).
pub(crate) fn build_run_args(p: &crate::configs::AppConfig::RunParams) -> Vec<String> {
  let mut args: Vec<String> = Vec::new();
  for (on, flag) in [
    (p.check_no_staging, "-no_staging"),
    (p.check_spawner, "-dbg"),
    (p.check_without_cache, "-noprefetch"),
    (p.checks, "-checks"),
    (p.ui_debug, "-uidbg"),
    (p.debug_spawn, "-dbgsspwn"),
  ] {
    if on {
      args.push(flag.to_string());
    }
  }
  args.extend(split_args(&p.cmd_params));
  args
}

/// What the game would be started with for these run params (the form, not yet saved): its arguments.
#[tauri::command]
pub fn preview_run_params(params: crate::configs::AppConfig::RunParams) -> Vec<String> {
  build_run_args(&params)
}

#[tauri::command]
pub fn get_passed_args() -> Vec<String> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  log::info!("Passed args: {:?}", args);
  args
}

#[tauri::command]
pub async fn get_game_status(app: tauri::AppHandle) -> Result<GameStatus, String> {
  let tracker = app
    .try_state::<Arc<GameTracker>>()
    .ok_or_else(|| "Game tracker not initialized".to_string())?;
  Ok(tracker.status().await)
}

/// Warning codes for install paths in temp directories (see `utils::paths`).
#[tauri::command]
pub fn check_install_path(path: String) -> Vec<String> {
  crate::utils::paths::is_temp_path(Path::new(&path)).into_iter().map(str::to_string).collect()
}

#[tauri::command]
pub fn open_explorer(path: String, createDir: Option<bool>) -> Result<(), String> {
  let p = Path::new(&path);
  // Guard the IPC-driven directory creation/open: absolute paths only, no
  // drive roots or system locations. For new paths the parent must exist.
  crate::utils::paths::assert_creatable_directory(p)?;
  if !p.exists() {
    if createDir.unwrap_or(false) {
      std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    } else {
      return Err(format!("Path does not exist: {}", path));
    }
  }

  log::info!("open_explorer: {}", path);

  #[cfg(target_os = "windows")]
  {
    // The folder window is made by the running Explorer process, not by a child of ours: Windows does not let it take
    // the foreground, so the window opens behind a maximized launcher and looks like nothing happened. The launcher is
    // the foreground process when the user clicks, so it can hand this permission over.
    unsafe {
      let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
    // The shell opens the folder the same way a double click in Explorer does. Starting `explorer.exe` ourselves is the
    // fallback: inside the app it can fail with `ERROR_NOT_SUPPORTED`.
    if let Err(why) = shell_open(&path) {
      log::warn!("open_explorer: the shell could not open {} ({}); starting Explorer directly", path, why);
      let exe = explorer_exe();
      log::info!("open_explorer: shell {}", exe.display());
      Command::new(&exe).arg(&path).spawn().map_err(|e| {
        log::warn!("open_explorer: cannot start {} for {} (os {:?}): {}", exe.display(), path, e.raw_os_error(), e);
        e.to_string()
      })?;
    }
  }

  #[cfg(target_os = "macos")]
  {
    Command::new("open").arg(&path).spawn().map_err(|e| {
      log::warn!("open_explorer: cannot start Finder for {}: {}", path, e);
      e.to_string()
    })?;
  }

  #[cfg(target_os = "linux")]
  {
    Command::new("xdg-open").arg(&path).spawn().map_err(|e| {
      log::warn!("open_explorer: cannot start the file manager for {}: {}", path, e);
      e.to_string()
    })?;
  }

  Ok(())
}

/// `%SystemRoot%\explorer.exe`, so the shell is found even when the `PATH` of the launcher is trimmed.
#[cfg(target_os = "windows")]
fn explorer_exe() -> std::path::PathBuf {
  std::env::var_os("SystemRoot")
    .map(|root| std::path::PathBuf::from(root).join("explorer.exe"))
    .filter(|exe| exe.exists())
    .unwrap_or_else(|| std::path::PathBuf::from("explorer"))
}

/// Opens a folder with the shell itself (`ShellExecuteW` "open"), the way a double click in Explorer does.
#[cfg(target_os = "windows")]
fn shell_open(path: &str) -> Result<(), String> {
  use windows::core::PCWSTR;
  use windows::Win32::UI::Shell::ShellExecuteW;
  use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

  let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
  let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
  let result = unsafe { ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
  // The return value is an HINSTANCE: not above 32 — an error code
  let code = result.0 as isize;
  if code <= 32 {
    log::warn!("open_explorer: ShellExecuteW failed for {} (code {})", path, code);
    return Err(format!("ShellExecuteW failed for {} (code {})", path, code));
  }
  log::info!("open_explorer: opened {} through the shell", path);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::resolve_launch_target;
  use crate::configs::AppConfig::Version;
  use crate::utils::engine::{EngineTarget, is_stalker_launcher_stub};
  use crate::utils::resources::game_exe;
  use std::path::Path;

  fn version_with_edition(edition: Option<&str>) -> Version {
    Version {
      id: 0,
      name: String::new(),
      path: String::new(),
      installed_path: String::new(),
      engine_path: None,
      fsgame_path: None,
      userltx_path: None,
      exe_path: Some(format!("bin/{}", game_exe())),
      download_path: String::new(),
      installed_updates: vec![],
      is_local: true,
      engine_edition: edition.map(|s| s.to_owned()),
      engine_pin: None,
      manifest: None,
      ..Default::default()
    }
  }

  fn fixture(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("gw-launch-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
  }

  fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
  }

  #[test]
  fn a_running_operation_of_addons_refuses_the_launch() {
    // The frontend localizes `app.launchError.<code>`
    let e = super::LaunchError::AddonsBusy("An operation of addons is running".to_string());
    assert_eq!(serde_json::to_value(&e).unwrap(), serde_json::json!({"code": "addons_busy", "detail": "An operation of addons is running"}));
    // `run_game` asks the lock of the addon operations
    assert!(!crate::handlers::addons::operation_running());
    let guard = crate::handlers::addons::OPERATION.try_lock().unwrap();
    assert!(crate::handlers::addons::operation_running());
    drop(guard);
    assert!(!crate::handlers::addons::operation_running());
  }

  #[test]
  fn chosen_edition_dir_beats_exe_path() {
    // Flat bundled engine + an edition-dir engine on disk.
    let root = fixture("beats");
    touch(&root.join(crate::consts::BIN_DIR).join(game_exe()));
    let debug = root.join(EngineTarget::current().dir_rel("debug")).join(game_exe());
    touch(&debug);
    let (target, cwd) = resolve_launch_target(&version_with_edition(Some("debug")), &root);
    assert_eq!(target, debug);
    assert_eq!(cwd, root);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn manual_engine_beats_the_edition_dir() {
    let root = fixture("manual");
    touch(&root.join(EngineTarget::current().dir_rel("debug")).join(game_exe()));
    let mut v = version_with_edition(Some("debug"));
    v.engine_path = Some(root.join("manual").join(game_exe()).to_string_lossy().into_owned());
    v.fsgame_path = Some(root.join("game").join("fsgame.ltx").to_string_lossy().into_owned());
    let (target, cwd) = resolve_launch_target(&v, &root);
    assert_eq!(target, root.join("manual").join(game_exe()));
    assert_eq!(cwd, root.join("game"));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn edition_defaults_to_release_when_unset() {
    let root = fixture("default");
    let release = root.join(EngineTarget::current().engine_dir_rel("release")).join(game_exe());
    touch(&release);
    let (target, _) = resolve_launch_target(&version_with_edition(None), &root);
    assert_eq!(target, release);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn missing_edition_falls_back_to_exe_path_then_other_editions() {
    // Flat engine only, the chosen edition dir is missing → exe_path (flat).
    let root = fixture("flat");
    touch(&root.join(crate::consts::BIN_DIR).join(game_exe()));
    let (target, _) = resolve_launch_target(&version_with_edition(Some("debug")), Path::new(&root));
    assert_eq!(target, root.join("bin").join(game_exe()));
    let _ = std::fs::remove_dir_all(&root);

    // Only another edition dir on disk → used as the last resort.
    let root = fixture("other");
    let mixed = root.join(EngineTarget::current().dir_rel("mixed")).join(game_exe());
    touch(&mixed);
    let (target, _) = resolve_launch_target(&version_with_edition(Some("debug")), &root);
    assert_eq!(target, mixed);
    let _ = std::fs::remove_dir_all(&root);

    // Nothing at all → the flat default (reported as ExeNotFound later).
    let root = fixture("none");
    let (target, _) = resolve_launch_target(&version_with_edition(Some("debug")), &root);
    assert_eq!(target, root.join("bin").join(game_exe()));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn run_args_put_engine_flags_before_the_players_args() {
    let mut p = crate::configs::AppConfig::RunParams::default();
    assert!(super::build_run_args(&p).is_empty());
    p.check_spawner = true;
    p.ui_debug = true;
    p.cmd_params = "-ltx_test \"a b\" -nointro".to_string();
    let args = super::build_run_args(&p);
    assert_eq!(args[..2], ["-dbg".to_string(), "-uidbg".to_string()]);
    assert!(args.contains(&"-nointro".to_string()));
    assert_eq!(args.len(), 2 + crate::utils::split_args::split_args(&p.cmd_params).len());
  }

  #[test]
  fn stalker_launcher_stub_filter() {
    // Known wrapper stubs must be ignored in any directory/case.
    assert!(is_stalker_launcher_stub("Stalker-CoC.exe"));
    assert!(is_stalker_launcher_stub("bin\\Stalker-CoP.exe"));
    assert!(is_stalker_launcher_stub("Stalker-CS.EXE"));
    assert!(is_stalker_launcher_stub("Stalker.exe"));
    // Real engine binaries and custom engine names pass through.
    assert!(!is_stalker_launcher_stub("bin/xrEngine.exe"));
    assert!(!is_stalker_launcher_stub("MyModEngine.exe"));
    assert!(!is_stalker_launcher_stub(""));
  }
}
