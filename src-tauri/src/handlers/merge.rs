//! Tauri commands of the "Addon conflicts" screen: the report of the merge of the last start
//! (`<$logs$>\addons_report.json`) and the choices of the player in `appdata\addons.ltx [conflicts]`
//! (`atom:`, `file:`, `pair:`; plans/addons_api_support/15-merge-implementation.md §4.4, §5.3–5.4, stage M11).
//! The file work is in `service::merge_report` and `service::addons_ltx`; the game paths come from `handlers::slots`.
//!
//! Errors: `MERGE_ERR_*` codes, `CODE: detail` (the frontend localizes the code, shows the detail as is).

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::configs::AppConfig::AppConfig;
use crate::handlers::slots::{game_running, resolve_layout};
use crate::service::addon_slots::{self, GameLayout};
use crate::service::addons_ltx::{self, LineEdit};
use crate::service::game_tracker::GameTracker;
use crate::service::merge_report::{self, MergeReportState, MergeWarning};

const MERGE_ERR_NO_VERSION: &str = "MERGE_ERR_NO_VERSION";
const MERGE_ERR_ADDONS_LTX: &str = "MERGE_ERR_ADDONS_LTX";
const MERGE_ERR_RULE: &str = "MERGE_ERR_RULE";
const MERGE_ERR_WRITE: &str = "MERGE_ERR_WRITE";

async fn layout_of(app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>, version_name: Option<&str>) -> Result<(GameLayout, PathBuf), String> {
  resolve_layout(app_config, version_name)
    .await
    .map_err(|_| MERGE_ERR_NO_VERSION.to_string())
}

async fn state_of(game_tracker: &tauri::State<'_, Arc<GameTracker>>, layout: GameLayout, exe: PathBuf) -> Result<MergeReportState, String> {
  let mut state = tokio::task::spawn_blocking(move || merge_report::read_state(&layout))
    .await
    .map_err(|e| e.to_string())?;
  state.game_running = game_running(game_tracker, &exe).await;
  Ok(state)
}

/// The report of the last start and the rules of addons.ltx now.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_get_report(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
) -> Result<MergeReportState, String> {
  let (layout, exe) = layout_of(&app_config, versionName.as_deref()).await?;
  state_of(&game_tracker, layout, exe).await
}

/// The warning before the start (the launch button): the unresolved conflicts of the last report.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_get_warning(app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>, versionName: Option<String>) -> Result<MergeWarning, String> {
  let (layout, _) = layout_of(&app_config, versionName.as_deref()).await?;
  tokio::task::spawn_blocking(move || merge_report::read_warning(&layout))
    .await
    .map_err(|e| e.to_string())
}

/// Writes the edits into addons.ltx (refused when the engine ignores the file: the rules would not work) and returns
/// the new state. Allowed while the game runs: the game reads `[conflicts]` at its start and its console rewrites
/// only its own line, as the launcher does.
async fn write_rules(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  version_name: Option<String>,
  make_edits: impl FnOnce(&[(String, String)]) -> Result<Vec<LineEdit>, addons_ltx::RuleError> + Send + 'static,
) -> Result<MergeReportState, String> {
  let (layout, exe) = layout_of(&app_config, version_name.as_deref()).await?;
  let (file, _) = merge_report::paths(&layout);
  let written = tokio::task::spawn_blocking(move || -> Result<(bool, Vec<LineEdit>), String> {
    // E7: the rules read and the line written under the one lock of addons.ltx (the operations of addons take it too)
    let _list = addons_ltx::lock_list();
    let lines = addon_slots::read_conflict_lines(&file)
      .map_err(|e| format!("{}: {}", MERGE_ERR_ADDONS_LTX, e))?
      .unwrap_or_default();
    let edits = make_edits(&lines).map_err(|e| format!("{}: {}", MERGE_ERR_RULE, e))?;
    let written = addons_ltx::write_lines(&file, &edits).map_err(|e| format!("{}: {:#}", MERGE_ERR_WRITE, e))?;
    Ok((written, edits))
  })
  .await
  .map_err(|e| e.to_string())??;
  for edit in &written.1 {
    log::info!(
      "merge: [{}] {} = {} ({})",
      edit.section,
      edit.key,
      if edit.value.is_empty() { "- (the line removed)" } else { &edit.value },
      if written.0 { "written" } else { "unchanged" }
    );
  }
  state_of(&game_tracker, layout, exe).await
}

/// `atom:<file>|<atom> = <winner>`: the atom is taken from `winner` (an addon id or `core`); empty — the line goes
/// (the order of the stack decides again). Also for a conflict of the rebase by a delta (`rebase_conflicts`): `core` —
/// the atom of the base, the addon — its edit; `@gap X` is written as `X` (the same atom for the engine), the other
/// spelling goes (`addons_ltx::atom_rule_edits`).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_set_atom_winner(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  file: String,
  atom: String,
  winner: String,
) -> Result<MergeReportState, String> {
  write_rules(app_config, game_tracker, versionName, move |_| {
    addons_ltx::atom_rule_edits(&file, &atom, &winner)
  })
  .await
}

/// `file:<file> = <winner>`: the file is served by `winner` whole (no merge of it); empty — the line goes.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_set_file_winner(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  file: String,
  winner: String,
) -> Result<MergeReportState, String> {
  write_rules(app_config, game_tracker, versionName, move |_| {
    Ok(vec![addons_ltx::file_rule_edit(&file, &winner)?])
  })
  .await
}

/// `pair:<winner> = <loser>`: `winner` wins over `loser` in every conflict of the two (the reverse rule goes); `loser`
/// empty — every pair of `winner` goes.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_set_pair(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  winner: String,
  loser: String,
) -> Result<MergeReportState, String> {
  write_rules(app_config, game_tracker, versionName, move |lines| {
    addons_ltx::pair_rule_edits(&addons_ltx::pair_rules(lines), &winner, &loser)
  })
  .await
}

/// Removes one loser of `pair:<winner>` (the other losers stay).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_remove_pair(
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  winner: String,
  loser: String,
) -> Result<MergeReportState, String> {
  write_rules(app_config, game_tracker, versionName, move |lines| {
    Ok(vec![addons_ltx::pair_remove_edit(&addons_ltx::pair_rules(lines), &winner, &loser)?])
  })
  .await
}
