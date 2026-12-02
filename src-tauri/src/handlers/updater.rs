use std::sync::Arc;
use tauri::Emitter;
use tokio::sync::Mutex;

use crate::{
  service::{
    main::Service,
    updater::{
      LAUNCHER_ASSET_NOT_FOUND, LAUNCHER_UPDATE_ERROR_EVENT, LauncherUpdateState, ServiceUpdater, download_error_stage,
      launcher_update_state, set_launcher_update_state,
    },
  },
  utils::errors::log_full_error,
};

/// Store the new state and, when it is an error, emit `launcher-update-error`.
fn publish_state(app: &tauri::AppHandle, state: LauncherUpdateState) {
  if let Some(payload) = state.error_payload() {
    let _ = app.emit(LAUNCHER_UPDATE_ERROR_EVENT, &payload);
  }
  set_launcher_update_state(state);
}

#[tauri::command]
pub async fn update(
  app: tauri::AppHandle,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  service_updater: tauri::State<'_, Arc<ServiceUpdater>>,
) -> Result<bool, String> {
  let api_client = {
    let service_guard = service.lock().await;
    service_guard.api_client.clone()
  };

  publish_state(&app, LauncherUpdateState::checking());

  let current_version = app.package_info().version.to_string();
  let checked = service_updater.check(&api_client, current_version).await.map_err(|e| {
    log_full_error(&e);
    let msg = e.to_string();
    publish_state(&app, LauncherUpdateState::failed(None, "check", &msg));
    msg
  })?;

  if let Some(latest_release) = checked {
    let version = latest_release.version.clone();
    let _ = app.emit("launcher-new-version", &latest_release.version);
    publish_state(&app, LauncherUpdateState::downloading(&version));

    let installed = service_updater
      .download_and_install(&api_client, &app, latest_release)
      .await
      .map_err(|e| {
        log_full_error(&e);
        let msg = e.to_string();
        let stage = download_error_stage(&msg);
        publish_state(&app, LauncherUpdateState::failed(Some(version.clone()), stage, &msg));
        msg
      })?;

    if installed {
      publish_state(&app, LauncherUpdateState::ready(&version));
    } else {
      publish_state(&app, LauncherUpdateState::failed(Some(version.clone()), "download", LAUNCHER_ASSET_NOT_FOUND));
    }

    return Ok(true);
  };

  publish_state(&app, LauncherUpdateState::latest());
  Ok(false)
}

/// Last known launcher update state, for subscribers that missed the events.
#[tauri::command]
pub fn get_launcher_update_state() -> LauncherUpdateState {
  launcher_update_state()
}

#[tauri::command]
pub async fn restart_app(app: tauri::AppHandle, service_updater: tauri::State<'_, Arc<ServiceUpdater>>) -> Result<(), String> {
  // ServiceUpdater::restart performs a graceful shutdown first, then spawns
  // the replacement behind the restart-lock handshake and exits.
  service_updater.restart(&app).await.map_err(|e| {
    log_full_error(&e);
    e.to_string()
  })?;

  Ok(())
}
