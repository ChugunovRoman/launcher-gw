//! Tauri commands of the "Appearance" screen: the slots with a choice of provider and the choice in
//! `appdata\addons.ltx [slots]` (plans/addons_api_support/13-extension-model.md §4.4, stage S6).
//! The file work is in `service::addon_slots`; here — the version, the game paths and the "game running" flag.
//!
//! Errors: `SLOTS_ERR_*` codes, `CODE: detail` (the frontend localizes the code, shows the detail as is).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::configs::AppConfig::AppConfig;
use crate::service::addon_slots::{self, GameLayout, SlotsState, CORE_PROVIDER, WORLD_SLOT};
use crate::service::game_tracker::GameTracker;

const SLOTS_ERR_NO_VERSION: &str = "SLOTS_ERR_NO_VERSION";
const SLOTS_ERR_UNKNOWN_SLOT: &str = "SLOTS_ERR_UNKNOWN_SLOT";
const SLOTS_ERR_UNKNOWN_PROVIDER: &str = "SLOTS_ERR_UNKNOWN_PROVIDER";
const SLOTS_ERR_WORLD_IN_GAME: &str = "SLOTS_ERR_WORLD_IN_GAME";
const SLOTS_ERR_WRITE: &str = "SLOTS_ERR_WRITE";

/// The game paths of the version (`versionName` empty — the version Launch would start) and its exe.
pub(crate) async fn resolve_layout(app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>, version_name: Option<&str>) -> Result<(GameLayout, PathBuf), String> {
  resolve_version_layout(app_config, version_name).await.map(|(_, layout, exe)| (layout, exe))
}

/// [`resolve_layout`] with the version entry itself (the addons need its engine pin and release name).
pub(crate) async fn resolve_version_layout(
  app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>,
  version_name: Option<&str>,
) -> Result<(crate::configs::AppConfig::Version, GameLayout, PathBuf), String> {
  let cfg = app_config.lock().await;
  let version = match version_name.map(str::trim).filter(|n| !n.is_empty()) {
    Some(name) => crate::handlers::user_ltx::find_version_by_name(&cfg.installed_versions, &cfg.versions, name)
      .filter(|v| !v.installed_path.is_empty())
      .cloned(),
    None => crate::handlers::user_ltx::resolve_active_version(&cfg),
  }
  .ok_or_else(|| SLOTS_ERR_NO_VERSION.to_string())?;
  let lang = cfg.lang.clone();
  let cmd_params = cfg.run_params.cmd_params.clone();
  drop(cfg);

  let game_root = crate::handlers::user_ltx::resolve_game_root(&version);
  let fsgame = version
    .fsgame_path
    .as_ref()
    .map(PathBuf::from)
    .unwrap_or_else(|| game_root.join("fsgame.ltx"));
  let (exe_path, _cwd) = crate::handlers::process::resolve_launch_target(&version, Path::new(&version.installed_path));
  let layout = GameLayout {
    game_root,
    fsgame,
    user_ltx: version.userltx_path.as_ref().map(PathBuf::from),
    cmd_params,
    lang,
  };
  Ok((version, layout, exe_path))
}

/// Tracked by this launcher or started directly (a process with the exe of the version).
pub(crate) async fn game_running(game_tracker: &tauri::State<'_, Arc<GameTracker>>, exe_path: &Path) -> bool {
  if game_tracker.status().await.running {
    return true;
  }
  let exe = exe_path.to_path_buf();
  tokio::task::spawn_blocking(move || crate::service::faction_settings::exe_process_running(&exe))
    .await
    .unwrap_or(false)
}

async fn read_state(layout: GameLayout) -> Result<SlotsState, String> {
  tokio::task::spawn_blocking(move || addon_slots::read_state(&layout))
    .await
    .map_err(|e| e.to_string())
}

/// The slots, their providers and the choice of the next start.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn slots_get_state(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
) -> Result<SlotsState, String> {
  let (layout, exe) = resolve_layout(&app_config, versionName.as_deref()).await?;
  let mut state = read_state(layout).await?;
  state.game_running = game_running(&game_tracker, &exe).await;
  Ok(state)
}

/// Writes `<slot> = <provider>` into `appdata\addons.ltx [slots]` (`core` removes the line) and returns the new
/// state. Allowed while the game runs: the game reads `[slots]` at its start and rewrites only its own line when
/// the player picks a provider in it, so the two writers never lose each other's lines.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn slots_set_choice(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  slot: String,
  provider: String,
) -> Result<SlotsState, String> {
  let slot = slot.trim().to_ascii_lowercase();
  let provider = provider.trim().to_ascii_lowercase();
  if slot == WORLD_SLOT {
    return Err(SLOTS_ERR_WORLD_IN_GAME.to_string());
  }
  let (layout, exe) = resolve_layout(&app_config, versionName.as_deref()).await?;

  // Only what the game would accept: a known slot and one of its providers (core included)
  let state = read_state(layout.clone()).await?;
  let known = state.slots.iter().find(|s| s.id == slot);
  let Some(known) = known else {
    return Err(format!("{}: {}", SLOTS_ERR_UNKNOWN_SLOT, slot));
  };
  if provider != CORE_PROVIDER && !known.providers.iter().any(|p| p.id == provider) {
    return Err(format!("{}: {}", SLOTS_ERR_UNKNOWN_PROVIDER, provider));
  }

  let file = PathBuf::from(&state.addons_ltx_path);
  let (s, p) = (slot.clone(), provider.clone());
  let written = tokio::task::spawn_blocking(move || addon_slots::write_slot_choice(&file, &s, &p))
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{}: {:#}", SLOTS_ERR_WRITE, e))?;
  log::info!(
    "slots: [slots] {} = {} ({})",
    slot,
    provider,
    if written { "written" } else { "unchanged" }
  );

  let mut state = read_state(layout).await?;
  state.game_running = game_running(&game_tracker, &exe).await;
  Ok(state)
}
