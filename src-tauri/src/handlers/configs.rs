use std::{collections::HashMap, sync::Arc};
use tauri::Manager;
use tokio::sync::Mutex;

use crate::{
  configs::{AppConfig::AppConfig, RunParams},
  handlers,
  providers::dto::ProviderStatus,
  service::{index::IndexPreset, main::{ProviderStats, Service}},
  utils::encoding::{decode_token, mask_token},
};

#[tauri::command]
pub async fn get_config(app: tauri::AppHandle) -> Result<AppConfig, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let config_guard = state.lock().await;
  // Never send provider tokens to the webview via get_config.
  let mut cfg = config_guard.clone();
  cfg.tokens.clear();
  Ok(cfg)
}

#[tauri::command]
pub async fn save_config(app: tauri::AppHandle) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let config_guard = state.lock().await;
  config_guard.save().map_err(|e| e.to_string())
}

/// What `update_run_params` actually managed to write. The command used to
/// answer `Ok(())` even when nothing had been patched (no active version,
/// alife.ltx missing, writing disabled), so the UI showed "saved" regardless.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunParamsApplyStatus {
  pub user_ltx: handlers::user_ltx::ApplyOutcome,
  pub alife_ltx: handlers::user_ltx::ApplyOutcome,
}

#[tauri::command]
pub async fn update_run_params(app: tauri::AppHandle, mut run_params: RunParams) -> Result<RunParamsApplyStatus, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let config_snapshot = {
    let mut config_guard = state.lock().await;
    // Every update_run_params call is an explicit save from the settings UI:
    // from now on the user's alife values are written into alife.ltx on top
    // of the preset (configs saved before this feature keep preset-only writes).
    run_params.alife_overrides_initialized = true;
    config_guard.run_params = run_params;
    config_guard.save().map_err(|e| e.to_string())?;
    config_guard.clone()
  };
  let user_ltx = handlers::user_ltx::apply_run_params_to_version_ltx(&config_snapshot).await?;

  // alife.ltx is non-critical: its failure must not break saving the settings.
  // The outcome is still reported so the UI can say the settings were saved
  // but not applied, instead of claiming plain success.
  let alife_ltx = match handlers::user_ltx::apply_alife_settings_to_version_ltx(&config_snapshot).await {
    Ok(outcome) => outcome,
    Err(e) => {
      log::warn!("update_run_params: не удалось записать alife.ltx: {}", e);
      handlers::user_ltx::ApplyOutcome::Failed
    }
  };

  Ok(RunParamsApplyStatus { user_ltx, alife_ltx })
}

#[tauri::command]
pub async fn get_presets(service: tauri::State<'_, Arc<Mutex<Service>>>) -> Result<Vec<IndexPreset>, String> {
  let provider_id = {
    let service_guard = service.lock().await;
    match service_guard.api_client.current_provider() {
      Ok(provider) => provider.id().to_string(),
      Err(e) => {
        log::warn!("get_presets: current provider is unavailable: {}", e);
        return Ok(Vec::new());
      }
    }
  };

  match crate::service::index::load_index(&provider_id).await {
    Ok(index) => Ok(index.presets),
    Err(e) => {
      log::warn!("get_presets: cannot load index for '{}': {}", provider_id, e);
      Ok(Vec::new())
    }
  }
}

#[tauri::command]
pub async fn get_lang(app: tauri::AppHandle) -> Result<String, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let config_guard = state.lock().await;
  Ok(config_guard.lang.clone())
}

#[tauri::command]
pub async fn set_lang(app: tauri::AppHandle, lang: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.lang = lang;
  config_guard.save().map_err(|e| e.to_string())
}

/// The player's own presets of the run params page (stage 9 A13).
#[tauri::command]
pub async fn get_run_presets(app: tauri::AppHandle) -> Result<Vec<crate::configs::AppConfig::RunPreset>, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  Ok(state.lock().await.run_presets.clone())
}

/// Save (or overwrite by name) a preset of the run params; returns every preset.
#[tauri::command]
pub async fn save_run_preset(app: tauri::AppHandle, name: String, params: RunParams) -> Result<Vec<crate::configs::AppConfig::RunPreset>, String> {
  let name = name.trim().to_string();
  if name.is_empty() || name.chars().count() > 60 {
    return Err("RUN_PRESET_BAD_NAME".to_string());
  }
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut cfg = state.lock().await;
  match cfg.run_presets.iter_mut().find(|p| p.name == name) {
    Some(p) => p.params = params,
    None => cfg.run_presets.push(crate::configs::AppConfig::RunPreset { name, params }),
  }
  cfg.save().map_err(|e| e.to_string())?;
  Ok(cfg.run_presets.clone())
}

/// Delete a preset of the run params by name; returns every preset.
#[tauri::command]
pub async fn delete_run_preset(app: tauri::AppHandle, name: String) -> Result<Vec<crate::configs::AppConfig::RunPreset>, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut cfg = state.lock().await;
  let before = cfg.run_presets.len();
  cfg.run_presets.retain(|p| p.name != name);
  if cfg.run_presets.len() != before {
    cfg.save().map_err(|e| e.to_string())?;
  }
  Ok(cfg.run_presets.clone())
}

/// Applies the UI scale to the main window (the webview zoom scales every element and the text alike).
pub fn apply_ui_scale(app: &tauri::AppHandle, scale: f64) {
  if let Some(win) = app.get_webview_window("main") {
    if let Err(e) = win.set_zoom(scale) {
      log::warn!("set_zoom({}) failed: {}", scale, e);
    }
  }
}

/// Sets the UI scale of the launcher: clamped to `UI_SCALE_MIN..=UI_SCALE_MAX`, applied at once and saved.
/// Returns the scale actually set.
#[tauri::command]
pub async fn set_ui_scale(app: tauri::AppHandle, scale: f64) -> Result<f64, String> {
  let scale = crate::configs::AppConfig::clamp_ui_scale(scale);
  apply_ui_scale(&app, scale);
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut cfg = state.lock().await;
  if cfg.ui_scale != scale {
    cfg.ui_scale = scale;
    cfg.save().map_err(|e| e.to_string())?;
  }
  Ok(scale)
}

/// "Don't remind until the next patch" of the startup check (stage 9 A8):
/// version -> signature of the snoozed patch set.
#[tauri::command]
pub async fn get_startup_snooze(app: tauri::AppHandle) -> Result<HashMap<String, String>, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let config_guard = state.lock().await;
  Ok(config_guard.startup_snooze.clone())
}

/// Sets (Some) or clears (None) the startup snooze of `version`.
#[tauri::command]
pub async fn set_startup_snooze(app: tauri::AppHandle, version: String, signature: Option<String>) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  let changed = match signature {
    Some(sig) => config_guard.startup_snooze.insert(version, sig.clone()).as_ref() != Some(&sig),
    None => config_guard.startup_snooze.remove(&version).is_some(),
  };
  if !changed {
    return Ok(());
  }
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_pack_paths(app: tauri::AppHandle, source: String, target: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.pack_source_dir = source;
  config_guard.pack_target_dir = target;
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_unpack_paths(app: tauri::AppHandle, source: String, target: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.unpack_source_dir = source;
  config_guard.unpack_target_dir = target;
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_patch_source_dir(app: tauri::AppHandle, source: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.patch_source_dir = source;
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_patch_upload_dir(app: tauri::AppHandle, path: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.patch_upload_dir = path;
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_patch_exclude_patterns(app: tauri::AppHandle, patterns: Vec<String>) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.patch_exclude_patterns = patterns;
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_tokens(app: tauri::AppHandle) -> Result<HashMap<String, String>, String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let config_guard = state.lock().await;

  // Tokens are write-only from the webview side: only masked values are ever
  // returned, so an XSS in the frontend cannot leak the stored PATs.
  let masked_tokens: HashMap<String, String> = config_guard
    .tokens
    .iter()
    .map(|(key, value)| {
      if value.is_empty() {
        return (key.clone(), String::new());
      }

      let masked = match decode_token(value) {
        Ok(plain) => mask_token(&plain),
        Err(e) => {
          log::warn!("get_tokens: failed to decode stored token for '{}': {}", key, e);
          "••••••••".to_string()
        }
      };
      (key.clone(), masked)
    })
    .collect();

  Ok(masked_tokens)
}

#[tauri::command]
pub async fn set_default_install_path(app: tauri::AppHandle, path: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;

  config_guard.default_installed_path = path;
  config_guard.save().map_err(|e| e.to_string())?;

  Ok(())
}
#[tauri::command]
pub async fn set_default_download_path(app: tauri::AppHandle, path: String) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;

  config_guard.default_download_path = path;
  config_guard.save().map_err(|e| e.to_string())?;

  Ok(())
}
#[tauri::command]
pub async fn set_current_game_version(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: Option<String>) -> Result<(), String> {
  {
    let mut config_guard = app_config.lock().await;

    config_guard.selected_version = versionName;
    config_guard.save().map_err(|e| e.to_string())?;
  }

  Ok(())
}

#[tauri::command]
pub async fn set_current_api_provider(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  provider: String,
) -> Result<(), String> {
  {
    let mut service_guard = service.lock().await;
    // Invalidate all cached release lists — the new provider has its own set.
    service_guard.releases_cache.clear();
    let api_client = &mut service_guard.api_client;
    api_client.set_current_provider(&provider).map_err(|e| e.to_string())?;
  }

  {
    let mut config_guard = app_config.lock().await;
    config_guard.selected_provider_id = Some(provider.clone());
    config_guard.save().map_err(|e| e.to_string())?;
  }

  Ok(())
}

#[tauri::command]
pub async fn set_hide_max_perf_preset_warning(app: tauri::AppHandle, value: bool) -> Result<(), String> {
  let state = app.try_state::<Arc<Mutex<AppConfig>>>().ok_or("Config not initialized")?;
  let mut config_guard = state.lock().await;
  config_guard.hide_max_perf_preset_warning = value;
  config_guard.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_api_providers_stats(stats: tauri::State<'_, ProviderStats>) -> Result<Vec<(&'static str, ProviderStatus)>, String> {
  let guard = stats.lock().await;
  Ok(guard.clone())
}
