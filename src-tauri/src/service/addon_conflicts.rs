//! Conflicts of the files of the enabled addons, before the game starts (plans/addons_api_support/
//! 11-catalog-distribution.md §8.5 "report of the conflicts of files", stage K7; the rules of wiki/doc/addons/files.md
//! "Who wins", the engine's `ApplyPairRules`, `ApplyFileRules`, `ResolveContentConflict` in
//! `xray-16/src/xrGame/addon_content.cpp`).
//!
//! A conflict: one path of `<addon>\gamedata\` in the common content of two enabled addons or more. Not a conflict
//! (as in the engine): a file of `[private]`, a patch `configs\...\mod_*.ltx|xml` (they are all applied), the content
//! of a location pack (`type = location` with `gamedata\spawns\all.spawn`: it is mounted only as the active pack), the
//! sets of the slot providers that are not chosen (the plan has the chosen ones).
//!
//! Who wins, as the engine decides it: `file:<file> = <id|core>` of `[conflicts]` (`player`), else the top of the
//! stack — the order of the addons with the `pair:` rules applied (`pair`), `load_after` of the winner naming a loser
//! (`load_after`), else `order` (the addon lower in the list).
//!
//! A text file of the base (`.ltx`, `.xml`, `.script`) replaced whole by several addons is merged by the engine
//! (15-merge-implementation.md).
//!
//! Where the decisions come from (00-roadmap.md §5а decision 63, reviews/2026-11-06-review.md §4.2 #2): `gw_merge plan`
//! (`merge_plan`) — the code of the engine over the folders: the stack, the sides, the rules, the patches, the deltas,
//! the conflicts of the files with their winners; with a loose base its `--merge` predicts the merges (the conflicts
//! of the atoms, the compatibility patches whose targets all replace the file, each with its own targets, the `atom:`
//! rules whose winner takes part, the deltas the engine applies). A player's base packed into `database\` is the list
//! `addons_base_files.txt` of the engine: the files are known, the merges are left to the engine at the start (no
//! download of the texts of the base, decision 48).
//!
//! `gw_merge.exe` ships with the game (decision 63 п.4): the launcher has no ports of these rules. No plan (no
//! `gw_merge`, one without the command `plan` or of another `plan_format`, no base, an error) — the view is empty and
//! says why ([`ConflictsView::unavailable`]); nothing is computed by the launcher itself.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::addon_install::AddonsContext;
use super::addons_ltx;
use super::merge_plan;
use super::merge_report::{AtomConflict, FileConflict, RebaseConflict, StoredRule};

/// How many conflicts the view gets at most (the count is whole).
pub const MAX_LISTED: usize = 2000;

/// The kinds of files the engine merges (`cm::KindOfName`, xrCore/ContentMerge/ContentMerge.cpp: `ltx`, `xml`,
/// `script` and `lua` — the last two are the kind `lua` of the engine, `script` here).
pub(crate) fn kind_of(file: &str) -> &'static str {
  let lower = file.to_ascii_lowercase();
  let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
  match ext {
    "ltx" => "ltx",
    "xml" => "xml",
    "script" | "lua" => "script",
    _ => "other",
  }
}

/// A patch of `ContentPatches` (`IsPatchFile`, xrCore/ContentPatches.cpp): a file of `configs\` (`$game_config$`) with
/// an extension, named `mod_<stem>_<rest>.<ext>` in any case (`ContentPatchIsModName`, `ContentPatchSplit`), the
/// `<stem>` and the `<rest>` not empty (`ContentPatchListFolder`: a `_` past the first character of the part after
/// `mod_`, something after it). Applied whatever the order, no conflict. The engine also needs the target
/// `<stem>.<ext>` in the same folder of the game data; the base packed in `database\` cannot be listed here, so a name
/// of that shape is taken as a patch (`mod_x.ltx`, `mod_x_.ltx` never are: plain files that conflict).
pub(crate) fn is_patch_file(file: &str) -> bool {
  // The target is taken as there: with every target there, the first stem (no '_' in it) always fits, so this is the
  // shape of the name only
  is_patch_file_with(file, |_| true)
}

/// `IsPatchFile` (xrCore/ContentMerge/ContentMerge.h — the reference; ContentPatches.h is the same rule): `vpath`
/// (relative to `gamedata\`, `\` or `/`, any case) lies under `configs\`, its leaf is `mod_<rest>.<ext>` (`mod_` in any
/// ASCII case, `<ext>` after the last `.`), and the folder has `<stem>.<ext>` — asked through `exists` with the ASCII
/// lower case path — whose leaf does not start with `mod_`, `<rest>` being `<stem>_<x>` with a non-empty `<x>` (the
/// stems from the longest one; one is enough).
pub(crate) fn is_patch_file_with(vpath: &str, exists: impl Fn(&str) -> bool) -> bool {
  let name = vpath.to_ascii_lowercase().replace('/', "\\");
  const CONFIGS: &str = "configs\\";
  if name.len() <= CONFIGS.len() || !name.starts_with(CONFIGS) {
    return false;
  }
  let slash = name.rfind('\\').expect("under configs\\");
  let (folder, leaf) = (&name[..slash + 1], &name[slash + 1..]);
  let Some(dot) = leaf.rfind('.') else { return false };
  if dot == 0 || dot + 1 >= leaf.len() || leaf.len() <= 4 || !leaf.starts_with("mod_") {
    return false;
  }
  let ext = &leaf[dot..];
  let rest = if dot > 4 { &leaf[4..dot] } else { "" };
  let mut search = rest.len();
  while let Some(pos) = rest[..search].rfind('_') {
    if pos == 0 {
      break;
    }
    search = pos;
    if pos + 1 >= rest.len() {
      continue; // "mod_x_.ltx": nothing after the stem
    }
    let stem = &rest[..pos];
    if stem.starts_with("mod_") {
      continue; // a stem is never a patch name
    }
    if exists(&format!("{}{}{}", folder, stem, ext)) {
      return true;
    }
  }
  false
}

/// One file of several addons, before the merge is predicted.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PredictedConflict {
  /// `file`: relative to `gamedata\` as the rules keep it; `addons`: the owners bottom to top; `winner`: the addon
  /// (or `core` by a `file:` rule) that serves it whole — a `mergeable` one the engine merges instead when the base
  /// has it; `resolved_by`: `player` | `pair` | `load_after` | `order`;
  /// `player_winner`: the winner of the `file:` rule; `note`: why a rule does not hold.
  #[serde(flatten)]
  pub conflict: FileConflict,
  /// `ltx` | `xml` | `script` | `other`.
  pub kind: String,
  /// A text file without a `file:` rule: the engine merges it when the base has it (15 §1.1).
  pub mergeable: bool,
  pub merge: Option<MergeForecast>,
}

/// What the merge of a file will be.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeForecast {
  /// `engine` — not predicted (no `--merge` asked): the engine merges it at the start; `noBase` — the text of the
  /// file of the base is not here (packed into `database\`): left to the engine; `predicted` — `gw_merge plan --merge`
  /// merged it (`error` — what the merge of the file reported).
  pub status: String,
  /// `predicted`: the status of `gw_merge` (`merged` | `merged_lines` | `fallback` | ...).
  pub merge_status: String,
  pub atoms_merged: u64,
  pub unresolved: u64,
  /// The conflicts of atoms (the winner as the order of the stack, `pair:` and `atom:` decide it).
  pub conflicts: Vec<AtomConflict>,
  pub rebase_conflicts: Vec<RebaseConflict>,
  pub error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictsView {
  pub files: Vec<PredictedConflict>,
  /// All conflicting files (`files` may be cut at [`MAX_LISTED`]).
  pub total: usize,
  /// Not merged and decided only by the order of the addons (no rule of the player, no `load_after` of the author):
  /// what the launch button warns of.
  pub by_order: usize,
  /// Text files the engine merges.
  pub mergeable: usize,
  /// The `gw_merge` the prediction uses; none — not found.
  pub merge_tool: Option<String>,
  /// The merges were predicted (`predict` was asked and the tool is there).
  pub predicted: bool,
  /// The atoms the predicted merges leave to the order (unresolved, 15 §5.4).
  pub unresolved_atoms: u64,
  /// No `gw_merge plan` (00-roadmap.md §5а decision 63 п.4): the conflicts are not known — `files` empty, the counts 0.
  pub unavailable: bool,
  /// unavailable: why (`merge_plan::REASON_*`: `noTool` | `tooOld` | `noBase` | `failed`) and the detail of it (the
  /// error of `gw_merge`; "" for `noTool`).
  pub unavailable_reason: String,
  pub unavailable_detail: String,
}

impl ConflictsView {
  /// The view without a plan: nothing decided, the reason.
  pub fn without_plan(u: merge_plan::Unavailable, merge_tool: Option<String>) -> Self {
    ConflictsView { merge_tool, unavailable: true, unavailable_reason: u.reason.to_string(), unavailable_detail: u.detail, ..Default::default() }
  }
}

/// `gw_merge` of the launcher: the one set in the settings, else beside the engine (`<engine bin>\gw_merge[.exe]`).
pub fn find_merge_tool(configured: Option<&Path>, engine_dir: Option<&Path>) -> Option<PathBuf> {
  if let Some(p) = configured.filter(|p| p.is_file()) {
    return Some(p.to_path_buf());
  }
  let name = if cfg!(windows) { "gw_merge.exe" } else { "gw_merge" };
  engine_dir.map(|d| d.join(name)).filter(|p| p.is_file())
}

/// The conflicts of the enabled addons of an install, from `gw_merge plan` (`tool`; [`plan_conflicts`]); no plan — the
/// view says why ([`ConflictsView::without_plan`]). `predict` — the merges of the text files predicted when the base lies
/// loose in `game_data`; `rules_lines` — the lines of `[conflicts]` (`addon_slots::read_conflict_lines`).
pub async fn conflicts_of(ctx: &AddonsContext, rules_lines: &[(String, String)], predict: bool, tool: Option<PathBuf>, game_data: Option<PathBuf>) -> ConflictsView {
  match plan_conflicts(ctx, rules_lines, predict, tool.as_deref(), game_data.as_deref()).await {
    Ok(view) => view,
    Err(u) => ConflictsView::without_plan(u, tool.map(|t| t.to_string_lossy().into_owned())),
  }
}

/// The conflicts of the install from `gw_merge plan` (with `--merge` when `predict` and the base is loose).
pub(crate) async fn plan_conflicts(
  ctx: &AddonsContext,
  rules_lines: &[(String, String)],
  predict: bool,
  tool: Option<&Path>,
  game_data: Option<&Path>,
) -> Result<ConflictsView, merge_plan::Unavailable> {
  let plan = merge_plan::plan_of(ctx, rules_lines, tool, game_data, predict, false).await?;
  let rules = super::merge_report::stored_rules(rules_lines);
  let mut view = view_of_plan(&plan, &rules, predict);
  view.merge_tool = tool.map(|t| t.to_string_lossy().into_owned());
  Ok(view)
}

/// The owner of a layer of the plan as the view names a winner (the winner, the layer): an addon id, `core` (the
/// base), else the word of the plan (`none`).
fn winner_of_layer(plan: &merge_plan::Plan, layer: &str) -> (String, String) {
  match layer {
    "base" => (addons_ltx::CORE_WINNER.to_string(), String::new()),
    "" | "none" => ("none".to_string(), String::new()),
    _ => (plan.layer_owner(layer).unwrap_or(layer).to_string(), layer.to_string()),
  }
}

/// The forecast of the merge of a file of the plan: `predicted` (the result of `--merge`), `noBase` (no text of the
/// base here: the engine merges it at the start), `engine` (not asked).
fn forecast_of_plan(file: &merge_plan::PlanFile, predict: bool, rules: &[StoredRule]) -> MergeForecast {
  let Some(result) = file.result.as_ref() else {
    let status = if predict && file.note == "no_base_text" { "noBase" } else { "engine" };
    return MergeForecast { status: status.to_string(), ..Default::default() };
  };
  let mut conflicts: Vec<AtomConflict> = result.conflicts.iter().map(|c| c.to_report()).collect();
  for c in conflicts.iter_mut() {
    c.unresolved = c.patch_stale || !matches!(c.resolved_by.as_str(), "player" | "patch");
    c.player_winner = rules
      .iter()
      .find(|r| r.kind == "atom" && r.target == file.file && addons_ltx::same_rule_atom(&r.atom, &c.atom))
      .map(|r| r.value.clone());
  }
  let mut rebase_conflicts = result.rebase_conflicts.clone();
  for rc in rebase_conflicts.iter_mut() {
    super::merge_report::annotate_rebase_conflict(rc, rules, &file.file);
  }
  MergeForecast {
    status: "predicted".to_string(),
    merge_status: file.status.clone(),
    atoms_merged: result.atoms_merged,
    unresolved: result.unresolved,
    conflicts,
    rebase_conflicts,
    error: file.error.clone(),
  }
}

/// The view of the conflicts of a plan: each conflict of the files with the winner of the engine; a file the merge
/// serves is `mergeable`, its winner the layer that serves it when the merge does not hold (`fallback_winner`; a
/// `gw_merge` before it — `merged`); a file the engine tries to merge has its forecast.
pub(crate) fn view_of_plan(plan: &merge_plan::Plan, rules: &[StoredRule], predict: bool) -> ConflictsView {
  let mut files: Vec<PredictedConflict> = Vec::with_capacity(plan.conflicts.len());
  let mut unresolved_atoms = 0u64;
  for c in &plan.conflicts {
    let mergeable = c.resolved_by == "merge";
    let record = plan.file(&c.file);
    let ((winner, winner_layer), resolved_by, note) = if !mergeable {
      (winner_of_layer(plan, &c.winner), c.resolved_by.clone(), c.note.clone())
    } else if !c.fallback_winner.is_empty() {
      (winner_of_layer(plan, &c.fallback_winner), c.fallback_resolved_by.clone(), String::new())
    } else {
      (("merged".to_string(), "addons_merged".to_string()), c.resolved_by.clone(), String::new())
    };
    let merge = record.filter(|r| r.merge || r.note == "no_base_text").map(|r| forecast_of_plan(r, predict, rules));
    unresolved_atoms += merge.as_ref().filter(|m| m.status == "predicted").map(|m| m.unresolved).unwrap_or(0);
    let rule_file = addons_ltx::normalize_rule_file(&c.file).unwrap_or_else(|| c.file.clone());
    files.push(PredictedConflict {
      conflict: FileConflict {
        file: c.file.clone(),
        winner,
        winner_layer,
        addons: c.owners.clone(),
        layers: c.layers.clone(),
        resolved_by,
        note,
        player_winner: rules.iter().find(|r| r.kind == "file" && r.target == rule_file).map(|r| r.value.clone()),
      },
      kind: kind_of(&c.file).to_string(),
      mergeable,
      merge,
    });
  }
  let mut view = ConflictsView {
    total: files.len(),
    by_order: files.iter().filter(|f| f.conflict.resolved_by == "order" && !f.mergeable).count(),
    mergeable: files.iter().filter(|f| f.mergeable).count(),
    predicted: predict,
    unresolved_atoms,
    ..Default::default()
  };
  files.truncate(MAX_LISTED);
  view.files = files;
  view
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn patches() {
    assert!(is_patch_file("configs\\items\\mod_weapons_ak.ltx"));
    assert!(is_patch_file("configs\\ui\\mod_hud_x.xml"));
    // mod_hud.xml: no "<stem>_<rest>" (ContentPatchListFolder) - a plain file for the engine
    assert!(!is_patch_file("configs\\ui\\mod_hud.xml"));
    assert!(!is_patch_file("scripts\\mod_x.script"));
  }

  #[test]
  fn patch_files_are_is_patch_file() {
    // xrCore/ContentPatches.cpp:396 IsPatchFile = ContentPatchSplit (337: under $game_config$ = configs\, an
    // extension) + ContentPatchIsModName (83: "mod_" in any case, more than 4 chars) + a target stem
    // (ContentPatchListFolder 296-313: "mod_<stem>_<rest>", a '_' past the first char of the part after "mod_",
    // something after it)
    assert!(is_patch_file("configs\\items\\mod_weapons_ak.ltx"));
    assert!(is_patch_file("configs\\MOD_System_x.LTX"));
    assert!(is_patch_file("configs/gameplay/mod_dialogs_my.xml"));
    // any extension the folder listing has a target of
    assert!(is_patch_file("configs\\text\\mod_st_x.txt"));
    assert!(!is_patch_file("configs\\mod_system.ltx")); // no "_<rest>"
    assert!(!is_patch_file("configs\\mod_system_.ltx")); // "mod_x_.ltx": nothing after the stem
    assert!(!is_patch_file("configs\\mod__x.ltx")); // pos > 0: no empty stem
    assert!(!is_patch_file("configs\\mod_a_b")); // no extension
    assert!(!is_patch_file("configs\\mod_a_b.")); // nothing after the dot
    assert!(!is_patch_file("configs\\mod_.ltx"));
    assert!(!is_patch_file("scripts\\mod_a_b.script")); // not under $game_config$
    assert!(!is_patch_file("configsx\\mod_a_b.ltx"));
    assert!(!is_patch_file("configs\\items\\weapons_mod_a.ltx"));
  }

  #[test]
  fn the_tool_is_found_beside_the_engine_or_set() {
    let root = std::env::temp_dir().join(format!("gw_merge_tool_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(find_merge_tool(None, Some(&root)), None);
    let name = if cfg!(windows) { "gw_merge.exe" } else { "gw_merge" };
    std::fs::write(root.join(name), b"").unwrap();
    assert_eq!(find_merge_tool(None, Some(&root)), Some(root.join(name)));
    let other = root.join("custom");
    std::fs::write(&other, b"").unwrap();
    assert_eq!(find_merge_tool(Some(&other), Some(&root)), Some(other.clone()));
    assert_eq!(find_merge_tool(Some(&root.join("missing")), Some(&root)), Some(root.join(name)));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn kinds_are_kind_of_name() {
    // xrCore/ContentMerge/ContentMerge.cpp:123 KindOfName: the extension after the last '.', any case
    assert_eq!(kind_of("configs\\a.LTX"), "ltx");
    assert_eq!(kind_of("configs\\ui\\a.xml"), "xml");
    assert_eq!(kind_of("scripts\\a.script"), "script");
    assert_eq!(kind_of("scripts\\a.lua"), "script");
    assert_eq!(kind_of("textures\\a.dds"), "other");
    assert_eq!(kind_of("configs\\ltx"), "other");
    assert_eq!(kind_of("configs.ltx\\readme"), "other");
  }

  /// Review 2026-11-06 B21: `IsPatchFile` of ContentMerge.h — the target `<stem>.<ext>` in the folder, the stems from
  /// the longest one, never a stem `mod_...`; the launcher without the base takes the target as there.
  #[test]
  fn patch_files_as_the_reference_rule() {
    let asked = std::cell::RefCell::new(Vec::<String>::new());
    let has = |files: &'static [&'static str]| {
      let asked = &asked;
      move |p: &str| {
        asked.borrow_mut().push(p.to_string());
        files.contains(&p)
      }
    };
    assert!(is_patch_file_with("Configs/Misc/MOD_Items_My.LTX", has(&["configs\\misc\\items.ltx"])));
    // The longest stem first; the lower case path is asked
    assert!(is_patch_file_with("configs\\mod_a_b_c.ltx", has(&["configs\\a.ltx"])));
    assert_eq!(*asked.borrow(), ["configs\\misc\\items.ltx", "configs\\a_b.ltx", "configs\\a.ltx"]);
    // No target: an ordinary file
    assert!(!is_patch_file_with("configs\\mod_x_y.ltx", has(&[])));
    // A stem that is a patch name is never a target; nothing after the stem; out of configs\; no "mod_"
    assert!(!is_patch_file_with("configs\\mod_mod_x_y.ltx", has(&["configs\\mod_x.ltx"])));
    assert!(is_patch_file_with("configs\\mod_mod_x_y.ltx", has(&["configs\\mod.ltx"])));
    assert!(!is_patch_file_with("configs\\mod_x_.ltx", has(&["configs\\x.ltx"])));
    assert!(!is_patch_file_with("configs\\mod__x.ltx", has(&["configs\\.ltx"])));
    assert!(!is_patch_file_with("scripts\\mod_x_y.ltx", has(&["scripts\\x.ltx"])));
    assert!(!is_patch_file_with("configs\\x_y.ltx", has(&["configs\\x.ltx"])));
    assert!(!is_patch_file_with("configs\\", has(&[])) && !is_patch_file_with("configs\\mod_x_y", has(&["configs\\x"])));
    // The ext of the target is the one of the patch
    assert!(!is_patch_file_with("configs\\mod_x_y.xml", has(&["configs\\x.ltx"])));
    // Without the base the target is taken as there: the shape only
    assert!(is_patch_file("configs\\mod_x_y.ltx") && !is_patch_file("configs\\mod_x.ltx") && !is_patch_file("configs\\mod_x_.ltx"));
  }
}
