//! Tauri commands of the editor of the local compatibility patches on the screen "Addon conflicts"
//! (plans/addons_api_support/15-merge-implementation.md §6.1 "local patch of the player", 13 §4.7; stage M11): the
//! patches of the install with the state of their fragments, the editor of one fragment (the variants of an atom by
//! `gw_merge`), a variant placed into the fragment, the preview, the save. The work is in `service::merge_patch`; the
//! version, its context, "one operation at a time" and "not while the game runs" — as the commands of the addons
//! (`handlers::addons`).
//!
//! Errors: `MERGE_PATCH_ERR_*` and `ADDONS_ERR_*` codes, `CODE: detail` (the frontend localizes the code).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::Mutex;

use crate::configs::AppConfig::AppConfig;
use crate::handlers::addons::{begin, conflict_lines, resolve, revoked_of, Resolved};
use crate::service::addon_conflicts;
use crate::service::addon_install::{self as inst, AddonError, AddonWarning, Installation};
use crate::service::addon_slots;
use crate::service::addons_ltx;
use crate::service::game_tracker::GameTracker;
use crate::service::main::Service;
use crate::service::merge_patch::{self as mp, AtomVariants, FragmentState, PatchPreview, PatchSave, PatchView};
use crate::service::merge_plan::{self, Plan, Unavailable};
use crate::service::merge_report;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchListView {
  pub patches: Vec<PatchView>,
  /// The `gw_merge` of the variants and the preview; none — not found.
  pub merge_tool: Option<String>,
  /// The launcher does not write the list of this install (`ADDONS_ERR_GAME_TOO_OLD`): no patch can be saved.
  pub game_too_old: Option<String>,
  /// No `gw_merge plan` (00-roadmap.md §5а decision 63 п.4): the states of the fragments are `unknown`, nothing can be
  /// saved; why — `merge_plan::REASON_*` (`noTool` | `tooOld` | `noBase` | `failed`) and the detail of it.
  pub unavailable: bool,
  pub unavailable_reason: String,
  pub unavailable_detail: String,
}

/// What the editor opens with.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchEditorState {
  pub id: String,
  pub targets: Vec<String>,
  /// The index name of the file (`scripts\ranks.script`).
  pub file: String,
  /// `ltx` | `xml` | `script`.
  pub kind: String,
  pub atom: Option<String>,
  /// The name of the patch (the comment of addon.ltx); "" — new or none.
  pub name: String,
  /// The folder of the patch is there (the launcher's patch of these addons).
  pub exists: bool,
  /// The fragment of the file: the saved one, else the variant of the current winner of the atom, else "".
  pub fragment: String,
  pub fragment_exists: bool,
  pub fragment_state: Option<FragmentState>,
  pub variants: Option<AtomVariants>,
  /// Why there are no variants: `noTool` | `noPlan` | `noBase` | `notReplaced` | `atomNotFound` | `markers` | an error of
  /// `gw_merge`; none — there are, or no atom.
  pub variants_error: Option<String>,
  /// The enabled addons that replace the file now, bottom to top.
  pub sides: Vec<String>,
  pub merge_tool: Option<String>,
  /// The file of the base lies loose in `$game_data$` (the preview can merge).
  pub base_available: bool,
  /// The `atom:` rule of the player for the atom: it is stronger than the patch.
  pub rule_winner: Option<String>,
  pub game_too_old: Option<String>,
  /// No `gw_merge plan`: no sides, no variants (`noPlan`), the state `unknown`, the save refused
  /// (`MERGE_PATCH_ERR_NO_PLAN`); why — as [`PatchListView::unavailable_reason`].
  pub unavailable: bool,
  pub unavailable_reason: String,
  pub unavailable_detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchSaveResult {
  pub dir: String,
  pub warnings: Vec<AddonWarning>,
  pub fragment_state: FragmentState,
  pub list: PatchListView,
}

fn err(e: AddonError) -> String {
  e.to_string()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, AddonError> + Send + 'static) -> Result<T, String> {
  tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

async fn tool_of(app_config: &tauri::State<'_, Arc<Mutex<AppConfig>>>, r: &Resolved) -> Option<PathBuf> {
  let configured = app_config.lock().await.addons_gw_merge_path.clone().filter(|p| !p.trim().is_empty());
  addon_conflicts::find_merge_tool(configured.as_deref().map(Path::new), r.exe.parent())
}

/// The file of the base, loose in `$game_data$` (a file packed into `database\` cannot be read: decision 48).
fn base_of(r: &Resolved, file: &str) -> Option<PathBuf> {
  let game_data = r.ctx.layout.as_ref().map(addon_slots::game_data_dir)?;
  let (_, parts, _) = mp::checked_file(file).ok()?;
  let path = parts.iter().fold(game_data, |p, s| p.join(s));
  path.is_file().then_some(path)
}

fn tool_text(tool: &Option<PathBuf>) -> Option<String> {
  tool.as_ref().map(|t| t.to_string_lossy().into_owned())
}

/// The plan of the install (`gw_merge plan --all-files`, no merges): the decisions of the engine, a record of every
/// text file the layers serve (the sides of any fragment by the plan alone); `Err` — none (why): the views say so and
/// decide nothing (00-roadmap.md §5а decision 63 п.4).
async fn plan_for(r: &Resolved, tool: &Option<PathBuf>) -> Result<Arc<Plan>, Unavailable> {
  let lines = conflict_lines(&r.ctx);
  let game_data = r.ctx.layout.as_ref().map(addon_slots::game_data_dir);
  merge_plan::plan_of(&r.ctx, &lines, tool.as_deref(), game_data.as_deref(), false, true).await.map(Arc::new)
}

/// (`unavailable`, the reason, the detail) of the DTOs.
fn unavailable_of<T>(plan: &Result<T, Unavailable>) -> (bool, String, String) {
  match plan {
    Ok(_) => (false, String::new(), String::new()),
    Err(u) => (true, u.reason.to_string(), u.detail.clone()),
  }
}

/// The addons, the lines of `[conflicts]` and the sides of `file` now by the plan (none without one; the walk of the
/// files of the addons: off the async runtime).
async fn installed_of(r: &Resolved, file: &str, plan: Option<Arc<Plan>>) -> Result<(Installation, Vec<(String, String)>, Vec<mp::MergeSide>), String> {
  let ctx = r.ctx.clone();
  let file = file.to_string();
  tokio::task::spawn_blocking(move || {
    let installed = inst::scan(&ctx);
    let lines = conflict_lines(&ctx);
    let sides = plan.as_ref().map(|plan| mp::sides_of_plan(plan, &file)).unwrap_or_default();
    (installed, lines, sides)
  })
  .await
  .map_err(|e| e.to_string())
}

async fn list_view(r: &Resolved, tool: &Option<PathBuf>) -> Result<PatchListView, String> {
  let plan = plan_for(r, tool).await;
  let (unavailable, unavailable_reason, unavailable_detail) = unavailable_of(&plan);
  let plan = plan.ok();
  let ctx = r.ctx.clone();
  let (patches, game_too_old) = tokio::task::spawn_blocking(move || (mp::list_patches(&inst::scan(&ctx), plan), inst::first_party_gap(&ctx)))
    .await
    .map_err(|e| e.to_string())?;
  Ok(PatchListView { patches, merge_tool: tool_text(tool), game_too_old, unavailable, unavailable_reason, unavailable_detail })
}

/// The compatibility patches of the install and the state of their fragments (`patch_stale` as the engine decides it).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_patch_list(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
) -> Result<PatchListView, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let tool = tool_of(&app_config, &r).await;
  list_view(&r, &tool).await
}

/// Opens the editor of the fragment of `file`: of a conflict of `atom` between `addons` (the patch `patch_<addons>`,
/// new or the launcher's), or of the patch `patchId` of the list (the launcher's).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_patch_open(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  file: String,
  atom: Option<String>,
  addons: Option<Vec<String>>,
  patchId: Option<String>,
) -> Result<PatchEditorState, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let (name, parts, kind) = mp::checked_file(&file).map_err(err)?;
  let tool = tool_of(&app_config, &r).await;
  let plan = plan_for(&r, &tool).await;
  let (unavailable, unavailable_reason, unavailable_detail) = unavailable_of(&plan);
  let plan = plan.ok();
  let (installed, lines, sides) = installed_of(&r, &file, plan.clone()).await?;
  let (id, targets) = match patchId.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
    Some(id) => {
      let patch = installed.find(id).ok_or_else(|| AddonError::new(inst::ERR_NOT_INSTALLED, id.to_string())).map_err(err)?;
      let targets = patch.manifest.as_ref().map(|m| mp::manifest_targets(id, &m.patches)).unwrap_or_default();
      if !mp::is_own(patch) || targets.len() < 2 {
        return Err(err(AddonError::new(mp::ERR_EXISTS, patch.dir.display().to_string())));
      }
      (id.to_string(), targets)
    }
    None => {
      let targets = mp::patch_targets(&addons.unwrap_or_default(), &installed).map_err(err)?;
      (mp::patch_id(&targets), targets)
    }
  };
  let dir = r.ctx.paths.addons_dir.join(&id);
  let exists = std::fs::symlink_metadata(&dir).is_ok();
  if exists {
    let own = installed.find(&id).is_some_and(|a| {
      inst::same_path(&a.dir, &dir)
        && mp::is_own(a)
        && a.manifest.as_ref().is_some_and(|m| {
          let have = mp::manifest_targets(&id, &m.patches);
          have.len() == targets.len() && have.iter().all(|t| targets.contains(t))
        })
    });
    if !own {
      return Err(err(AddonError::new(mp::ERR_EXISTS, dir.display().to_string())));
    }
  }
  let fragment_file = mp::fragment_path(&dir, &parts);
  let saved = std::fs::read(&fragment_file).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
  let patch_name = std::fs::read(dir.join(inst::MANIFEST)).map(|b| mp::manifest_name(&b)).unwrap_or_default();

  let base = base_of(&r, &file);
  let atom = atom.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
  let (variants, variants_error) = match (&atom, &tool) {
    (None, _) => (None, None),
    (Some(_), None) => (None, Some(mp::VARIANTS_NO_TOOL.to_string())),
    // The sides of the conflict come from the plan only
    (Some(_), Some(_)) if plan.is_none() => (None, Some(mp::VARIANTS_NO_PLAN.to_string())),
    (Some(a), Some(t)) => match mp::atom_variants(t, base.as_deref(), &file, &sides, a).await {
      Ok(v) => (Some(v), None),
      Err(e) => (None, Some(e)),
    },
  };
  // A new fragment starts from what the game serves now: the variant of the top side that has the atom
  let fragment = match (&saved, &variants, &atom) {
    (Some(text), _, _) => text.clone(),
    (None, Some(v), Some(a)) => v
      .variants
      .iter()
      .rev()
      .find(|x| !x.base && x.present)
      .and_then(|x| mp::with_atom(&file, "", a, &x.text, v.ltx_header.as_deref()).ok())
      .unwrap_or_default(),
    _ => String::new(),
  };
  let rule_file = addons_ltx::normalize_rule_file(&file).unwrap_or_else(|| name.clone());
  let rule_winner = atom.as_ref().and_then(|a| {
    merge_report::stored_rules(&lines)
      .into_iter()
      .find(|rule| rule.kind == "atom" && rule.target == rule_file && addons_ltx::same_rule_atom(&rule.atom, a))
      .map(|rule| rule.value)
  });
  Ok(PatchEditorState {
    fragment_state: mp::patch_fragment_state(&installed, &id, &file, plan),
    id,
    targets,
    file: name,
    kind: kind.to_string(),
    atom,
    name: patch_name,
    exists,
    fragment,
    fragment_exists: saved.is_some(),
    variants,
    variants_error,
    sides: sides.iter().map(|s| s.id.clone()).collect(),
    merge_tool: tool_text(&tool),
    base_available: base.is_some(),
    rule_winner,
    game_too_old: inst::first_party_gap(&r.ctx),
    unavailable,
    unavailable_reason,
    unavailable_detail,
  })
}

/// The fragment with a variant of the atom in its place (`merge_patch::with_atom`); nothing is written.
#[tauri::command]
#[allow(non_snake_case)]
pub fn merge_patch_with_atom(file: String, fragment: String, atom: String, variant: String, ltxHeader: Option<String>) -> Result<String, String> {
  mp::with_atom(&file, &fragment, &atom, &variant, ltxHeader.as_deref()).map_err(err)
}

/// The fragment checked alone and the file merged with it by `gw_merge` (nothing is written into the game).
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_patch_preview(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  versionName: Option<String>,
  id: String,
  targets: Vec<String>,
  file: String,
  atom: Option<String>,
  fragment: String,
) -> Result<PatchPreview, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  mp::checked_file(&file).map_err(err)?;
  if fragment.len() > mp::MAX_FRAGMENT_BYTES {
    return Err(err(AddonError::new(mp::ERR_EMPTY, format!("{}: {} bytes", file, fragment.len()))));
  }
  if !addon_slots::is_valid_addon_id(&id) || targets.len() < 2 || targets.iter().any(|t| !addon_slots::is_valid_addon_id(t)) {
    return Err(err(AddonError::new(mp::ERR_TARGETS, format!("{}: {}", id, targets.join(", ")))));
  }
  let tool = tool_of(&app_config, &r).await;
  let plan = plan_for(&r, &tool).await;
  let (_, lines, sides) = installed_of(&r, &file, plan.as_ref().ok().cloned()).await?;
  let base = base_of(&r, &file);
  let rules = merge_report::stored_rules(&lines);
  let atom = atom.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
  let plan = plan.as_ref().map(|p| p.as_ref());
  Ok(mp::preview(tool.as_deref(), base.as_deref(), &file, &sides, &rules, &id, &targets, &fragment, atom.as_deref(), plan).await)
}

/// Saves the fragment of `file` into the patch `id` of `targets` (a new folder `patch_<targets>`, or the launcher's
/// patch) with the fingerprints of the files of the targets, and puts the patch into appdata\addons.ltx enabled
/// (`trust = local`). Not while the game runs, one operation of the addons at a time. No `gw_merge plan` — refused
/// (`MERGE_PATCH_ERR_NO_PLAN: <reason>: <detail>`): the sides of the targets are not known.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn merge_patch_save(
  app: tauri::AppHandle,
  app_config: tauri::State<'_, Arc<Mutex<AppConfig>>>,
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  game_tracker: tauri::State<'_, Arc<GameTracker>>,
  versionName: Option<String>,
  id: String,
  targets: Vec<String>,
  file: String,
  name: String,
  fragment: String,
) -> Result<PatchSaveResult, String> {
  let r = resolve(&app, &app_config, &service, versionName.as_deref()).await?;
  let _guard = begin(&game_tracker, &r).await?;
  let revoked = revoked_of(&r.ctx).await;
  let save = PatchSave {
    id: id.trim().to_ascii_lowercase(),
    targets: targets.iter().map(|t| t.trim().to_ascii_lowercase()).collect(),
    name,
    file,
    fragment,
  };
  let tool = tool_of(&app_config, &r).await;
  // The sides of the targets (their fingerprints) as the engine has them now, the state after the save by a new plan
  let before = plan_for(&r, &tool).await.map_err(|u| err(AddonError::new(mp::ERR_NO_PLAN, format!("{}: {}", u.reason, u.detail))))?;
  let ctx = r.ctx.clone();
  let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
  let (patch_id, patch_file) = (save.id.clone(), save.file.clone());
  let outcome = blocking(move || mp::save_patch(&ctx, &save, &revoked, &now, before)).await?;
  let after = plan_for(&r, &tool).await.ok();
  let ctx = r.ctx.clone();
  let state = tokio::task::spawn_blocking(move || mp::patch_fragment_state(&inst::scan(&ctx), &patch_id, &patch_file, after))
    .await
    .map_err(|e| e.to_string())?;
  Ok(PatchSaveResult {
    dir: outcome.dir,
    warnings: outcome.warnings,
    fragment_state: state.unwrap_or_else(|| mp::FragmentState { status: mp::STATE_UNKNOWN.to_string(), ..Default::default() }),
    list: list_view(&r, &tool).await?,
  })
}
