//! Display modes of the primary monitor for the launcher's `vid_modes` list.
//!
//! Windows/Linux: the modes are enumerated with winit. macOS: winit cannot be
//! used there — Tauri (tao) has already initialized NSApplication, and
//! `winit::event_loop::EventLoop::new()` panics with "winit requires control
//! over the principal class". The modes come from CoreGraphics there, the same
//! API tao itself uses.

use std::collections::HashSet;

/// "2560x1440 (180Hz)" — the spelling the game's `vid_mode` uses
/// (xray-16 Device_mode.cpp: `"%ux%u (%dHz)"`).
fn format_mode(width: u32, height: u32, refresh_hz: u32) -> String {
  format!("{}x{} ({}Hz)", width, height, refresh_hz)
}

/// Bigger area first, then higher refresh rate.
fn sort_modes(modes: &mut [(u32, u32, u32)]) {
  let area = |m: &(u32, u32, u32)| m.0 as u64 * m.1 as u64;
  modes.sort_by(|a, b| area(b).cmp(&area(a)).then_with(|| b.2.cmp(&a.2)));
}

/// Получает все разрешения основного монитора, отсортированные по убыванию качества
pub fn get_available_resolutions() -> Result<Vec<String>, String> {
  // Loading an existing profile needs the same startup probe for both
  // defaults and reconciliation. winit permits just one event loop per process.
  static STARTUP_MODES: std::sync::OnceLock<Result<Vec<String>, String>> = std::sync::OnceLock::new();
  STARTUP_MODES.get_or_init(probe_primary_monitor).clone()
}

/// macOS: CGDisplayCopyAllDisplayModes (what tao's `video_modes` reads too).
#[cfg(target_os = "macos")]
fn probe_primary_monitor() -> Result<Vec<String>, String> {
  use core_graphics::display::{CGDisplay, CGDisplayMode};

  let display = CGDisplay::main();
  let modes = CGDisplayMode::all_display_modes(display.id, std::ptr::null())
    .ok_or_else(|| "Не удалось получить видеорежимы основного монитора".to_string())?;

  let mut seen = HashSet::new();
  let mut collected: Vec<(u32, u32, u32)> = Vec::new();
  for mode in modes {
    // Physical pixels, like tao/winit report them.
    let width = mode.pixel_width() as u32;
    let height = mode.pixel_height() as u32;
    // CGDisplayModeGetRefreshRate answers 0 for built-in panels (ProMotion,
    // Apple Silicon); the desktop rate is the safe default there.
    let rate = mode.refresh_rate().round();
    let refresh = if rate > 0.0 { rate as u32 } else { 60 };
    if width == 0 || height == 0 || !seen.insert((width, height, refresh)) {
      continue;
    }
    collected.push((width, height, refresh));
  }

  if collected.is_empty() {
    return Err("Не удалось получить видеорежимы".to_string());
  }

  sort_modes(&mut collected);
  Ok(collected.into_iter().map(|(w, h, hz)| format_mode(w, h, hz)).collect())
}

/// Windows/Linux: winit enumerates the modes of the primary monitor.
#[cfg(not(target_os = "macos"))]
fn probe_primary_monitor() -> Result<Vec<String>, String> {
  let event_loop = winit::event_loop::EventLoop::new().map_err(|e| format!("Не удалось создать EventLoop: {}", e))?;

  let primary_monitor = event_loop.primary_monitor().ok_or("Основной монитор не найден")?;

  let mut seen = HashSet::new();
  let mut collected: Vec<(u32, u32, u32)> = Vec::new();
  for mode in primary_monitor.video_modes() {
    let size = mode.size();
    let refresh_rate = mode.refresh_rate_millihertz() / 1000;
    if !seen.insert((size.width, size.height, refresh_rate)) {
      continue;
    }
    collected.push((size.width, size.height, refresh_rate));
  }

  if collected.is_empty() {
    return Err("Не удалось получить видеорежимы".to_string());
  }

  sort_modes(&mut collected);
  Ok(collected.into_iter().map(|(w, h, hz)| format_mode(w, h, hz)).collect())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn modes_are_spelled_like_the_game_expects() {
    assert_eq!(format_mode(2560, 1440, 180), "2560x1440 (180Hz)");
  }

  #[test]
  fn modes_are_sorted_by_area_then_refresh_rate() {
    let mut modes = vec![(1920, 1080, 144), (2560, 1440, 60), (1920, 1080, 60), (1280, 720, 240)];
    sort_modes(&mut modes);
    assert_eq!(modes, vec![(2560, 1440, 60), (1920, 1080, 144), (1920, 1080, 60), (1280, 720, 240)]);
  }
}
