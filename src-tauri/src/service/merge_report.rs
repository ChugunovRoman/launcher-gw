//! The report of the merge of the addons: `<$logs$>\addons_report.json` the game writes at each build of the content
//! stack (`xray-16/src/xrGame/addon_content.cpp` WriteAddonsReport, `addon_merge.h` ContentMergeFile;
//! plans/addons_api_support/15-merge-implementation.md §5.3–5.4, stage M11).
//!
//! Read-only here: the keys the launcher shows (`merges`, `merge_summary`, `file_conflicts`, `rules`,
//! `patch_conflicts`, the list of `addons`); unknown keys are skipped, missing ones take their defaults, a field of
//! another type or `null` takes its default and a broken element of a list is skipped ([`parse_report`]), so a report
//! of an older or newer engine still reads as far as it goes. The choices of the player go to `appdata\addons.ltx
//! [conflicts]` through `service::addons_ltx`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::addon_slots::{self, GameLayout};
use super::addons_ltx;
use super::merge_delta;

pub const REPORT_NAME: &str = "addons_report.json";
/// The report format this reader knows (`kContentReportFormat`); a newer one is read as far as it goes.
pub const REPORT_FORMAT: u64 = 1;
/// `-addon_strict` (addon_merge.cpp AddonStrictMode: a substring of the command line).
pub const STRICT_KEY: &str = "-addon_strict";

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct ReportAddon {
  #[serde(deserialize_with = "lenient")]
  pub id: String,
  #[serde(deserialize_with = "lenient")]
  pub version: String,
  #[serde(rename(deserialize = "type"))]
  #[serde(deserialize_with = "lenient")]
  pub addon_type: String,
  #[serde(deserialize_with = "lenient")]
  pub state: String,
  #[serde(deserialize_with = "lenient")]
  pub reason: String,
}

/// `rules[]`: the status of a rule of `[conflicts]` (`kind`: `pair` | `file` | `atom`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct RuleStatus {
  #[serde(deserialize_with = "lenient")]
  pub kind: String,
  #[serde(deserialize_with = "lenient")]
  pub winner: String,
  #[serde(deserialize_with = "lenient")]
  pub file: String,
  #[serde(deserialize_with = "lenient")]
  pub atom: String,
  #[serde(deserialize_with = "lenient")]
  pub loser: String,
  #[serde(deserialize_with = "lenient")]
  pub applied: bool,
  #[serde(deserialize_with = "lenient")]
  pub note: String,
}

/// `file_conflicts[]`: a file several layers give.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct FileConflict {
  #[serde(deserialize_with = "lenient")]
  pub file: String,
  /// The addon of the winner layer; `base`, `none`, `merged` (the layer of the merged files), `""`.
  #[serde(deserialize_with = "lenient")]
  pub winner: String,
  #[serde(deserialize_with = "lenient")]
  pub winner_layer: String,
  #[serde(deserialize_with = "lenient_vec")]
  pub addons: Vec<String>,
  #[serde(deserialize_with = "lenient_vec")]
  pub layers: Vec<String>,
  #[serde(deserialize_with = "lenient")]
  pub resolved_by: String,
  #[serde(deserialize_with = "lenient")]
  pub note: String,
  /// Filled by the launcher: the winner of `file:<file>` in addons.ltx now.
  #[serde(skip_deserializing)]
  pub player_winner: Option<String>,
}

/// `patch_conflicts[]`: DLTX / XMLOverride patches of several addons on one atom.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct PatchConflict {
  #[serde(deserialize_with = "lenient")]
  pub kind: String,
  #[serde(deserialize_with = "lenient")]
  pub file: String,
  #[serde(deserialize_with = "lenient")]
  pub atom: String,
  #[serde(deserialize_with = "lenient_vec")]
  pub addons: Vec<String>,
  #[serde(deserialize_with = "lenient")]
  pub winner: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct AtomConflict {
  #[serde(deserialize_with = "lenient")]
  pub atom: String,
  #[serde(deserialize_with = "lenient_vec")]
  pub addons: Vec<String>,
  #[serde(deserialize_with = "lenient")]
  pub winner: String,
  /// `order` | `load_after` | `pair` | `slot` (the order of the stack), `player` (`atom:`), `patch`.
  #[serde(deserialize_with = "lenient")]
  pub resolved_by: String,
  #[serde(deserialize_with = "lenient_vec")]
  pub lost: Vec<String>,
  #[serde(deserialize_with = "lenient")]
  pub base_line: u64,
  #[serde(deserialize_with = "lenient")]
  pub patch_stale: bool,
  /// Filled by the launcher: the winner of `atom:<file>|<atom>` in addons.ltx now.
  #[serde(skip_deserializing)]
  pub player_winner: Option<String>,
  /// Filled by the launcher: the conflict counts as unresolved (§5.4).
  #[serde(skip_deserializing)]
  pub unresolved: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct MergePatch {
  #[serde(deserialize_with = "lenient")]
  pub id: String,
  #[serde(rename(deserialize = "for"))]
  #[serde(deserialize_with = "lenient_vec")]
  pub targets: Vec<String>,
  /// `applied` | `stale` (patch_stale) | `skipped`.
  #[serde(deserialize_with = "lenient")]
  pub status: String,
  #[serde(deserialize_with = "lenient")]
  pub note: String,
  #[serde(deserialize_with = "lenient_vec")]
  pub stale_targets: Vec<String>,
  #[serde(deserialize_with = "lenient")]
  pub resolved: u64,
}

/// The `resolved_by` of a conflict of the rebase the addon won by the rule of the rebase: unresolved (15 §5.4).
pub const REBASE_UNRESOLVED: &str = "rebase";
/// The atom of a `rebase_failed` conflict: the whole file, no `atom:` rule decides it.
pub const REBASE_FILE_ATOM: &str = "@file";

/// `rebase_conflicts[]` (S9): an atom of the delta of `addon` the base changed too. `reason` — `both_changed` |
/// `base_deleted` | `both_added` | `rebase_failed`; `note` — why the delta is not carried over (`rebase_failed`) or an
/// explanation of another conflict (an atom placed without its anchor), empty or no key otherwise.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct RebaseConflict {
  #[serde(deserialize_with = "lenient")]
  pub atom: String,
  #[serde(deserialize_with = "lenient")]
  pub addon: String,
  #[serde(deserialize_with = "lenient")]
  pub reason: String,
  #[serde(deserialize_with = "lenient")]
  pub note: String,
  /// The variant served: `core` (the base), the addon, the winner of an `atom:` rule. An engine before the rules of
  /// the rebase has no key: the addon ([`annotate`]).
  #[serde(deserialize_with = "lenient")]
  pub winner: String,
  /// `rebase` — the addon won by the rule of the rebase (unresolved); `player` — an `atom:` rule decided it. No key
  /// (an engine before the rules of the rebase) — `rebase`.
  #[serde(deserialize_with = "lenient")]
  pub resolved_by: String,
  /// Filled by the launcher: the winner of the `atom:` rule of the atom in addons.ltx now (`@gap X` and `X` alike).
  #[serde(skip_deserializing)]
  pub player_winner: Option<String>,
  /// Filled by the launcher: `resolved_by` = `rebase`.
  #[serde(skip_deserializing)]
  pub unresolved: bool,
  /// Filled by the launcher: an `atom:` rule can decide it (not the whole file of `rebase_failed`).
  #[serde(skip_deserializing)]
  pub choosable: bool,
  /// Filled by the launcher: a rule = the addon can decide it. Not when the rebase itself served the base (`winner` =
  /// `core`, `resolved_by` = `rebase`: the code of a gap the base changed, a section or a node the base removed) — the
  /// edit has no place in the base, the engine reports such a rule as not applied (addon_merge.cpp MergeRebaseSide).
  #[serde(skip_deserializing)]
  pub addon_choosable: bool,
}

impl Default for RebaseConflict {
  fn default() -> Self {
    RebaseConflict {
      atom: String::new(),
      addon: String::new(),
      reason: String::new(),
      note: String::new(),
      winner: String::new(),
      resolved_by: REBASE_UNRESOLVED.to_string(),
      player_winner: None,
      unresolved: false,
      choosable: false,
      addon_choosable: false,
    }
  }
}

impl RebaseConflict {
  /// Counted as unresolved by the engine (`merge_summary.unresolved`): won by the rule of the rebase only.
  pub fn is_unresolved(&self) -> bool {
    self.resolved_by == REBASE_UNRESOLVED || self.resolved_by.is_empty()
  }
}

/// `merges[]`: a file several addons replace.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct MergeFile {
  #[serde(deserialize_with = "lenient")]
  pub file: String,
  #[serde(deserialize_with = "lenient")]
  pub kind: String,
  /// `merged` | `merged_lines` | `single` | `unchanged` | `fallback` | `skipped`.
  #[serde(deserialize_with = "lenient")]
  pub status: String,
  #[serde(deserialize_with = "lenient")]
  pub note: String,
  #[serde(deserialize_with = "lenient_vec")]
  pub addons: Vec<String>,
  #[serde(deserialize_with = "lenient_vec")]
  pub layers: Vec<String>,
  #[serde(deserialize_with = "lenient_vec")]
  pub changed: Vec<String>,
  #[serde(deserialize_with = "lenient")]
  pub cached: bool,
  #[serde(deserialize_with = "lenient")]
  pub served: bool,
  /// addon -> `base` | `delta:<tag>` | `current_base_guessed` | `stale_delta`.
  #[serde(deserialize_with = "lenient")]
  pub ancestors: BTreeMap<String, String>,
  #[serde(deserialize_with = "lenient")]
  pub atoms_merged: u64,
  #[serde(deserialize_with = "lenient")]
  pub adjacent: u64,
  #[serde(deserialize_with = "lenient_vec")]
  pub adjacent_atoms: Vec<String>,
  #[serde(deserialize_with = "lenient_vec")]
  pub reordered: Vec<String>,
  #[serde(deserialize_with = "lenient_vec")]
  pub conflicts: Vec<AtomConflict>,
  #[serde(deserialize_with = "lenient_vec")]
  pub patches: Vec<MergePatch>,
  #[serde(deserialize_with = "lenient_vec")]
  pub rules_applied: Vec<String>,
  #[serde(deserialize_with = "lenient_vec")]
  pub rebase_conflicts: Vec<RebaseConflict>,
  #[serde(deserialize_with = "lenient")]
  pub unresolved: u64,
  #[serde(deserialize_with = "lenient")]
  pub error: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct MergeSummary {
  #[serde(deserialize_with = "lenient")]
  pub files: u64,
  #[serde(deserialize_with = "lenient")]
  pub merged: u64,
  #[serde(deserialize_with = "lenient")]
  pub fallback: u64,
  #[serde(deserialize_with = "lenient")]
  pub unresolved: u64,
  #[serde(deserialize_with = "lenient")]
  pub patch_stale: u64,
  /// S9: the sides carried over by their deltas, the deltas not applied, the sides of an older game without a delta.
  #[serde(deserialize_with = "lenient")]
  pub rebased: u64,
  #[serde(deserialize_with = "lenient")]
  pub stale_delta: u64,
  #[serde(deserialize_with = "lenient")]
  pub guessed: u64,
  /// The addons without a delta whose `game_version` is older than the game (one warning each); no key — 0.
  #[serde(deserialize_with = "lenient")]
  pub guessed_addons: u64,
  /// The version of the parse into atoms of the engine (`kAlgorithmVersion`): the launcher takes the delta of this
  /// version (15 §7.2). Empty — an engine before M9.
  #[serde(deserialize_with = "lenient")]
  pub algo: String,
  /// The release tag of the game (`configs\gw_release.ltx`); empty — unknown.
  #[serde(deserialize_with = "lenient")]
  pub game: String,
  /// The run that wrote the report had `-addon_strict`.
  #[serde(deserialize_with = "lenient")]
  pub strict: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct Report {
  #[serde(deserialize_with = "lenient")]
  pub format: u64,
  /// Seconds since 1970 (UTC).
  #[serde(deserialize_with = "lenient")]
  pub written: u64,
  /// `init` (the addons before any content is mounted: no conflicts or merges in it), `startup` / `content` (the stack
  /// was built), `level`, `exit`, `console` (written again later, the stack as it was built).
  #[serde(deserialize_with = "lenient")]
  pub when: String,
  /// Seconds since 1970 (UTC): the time up to which the rules of the last build of the content stack (the one the
  /// report shows) were what `appdata\addons.ltx` had (`ConflictRulesReadAt` of the engine at that build). The engine
  /// reads `[conflicts]` once, at its start; a rule the game itself writes into a file nobody changed since moves that
  /// time (the rules of the game are the file's again) and the next build takes it, a write of the launcher does not
  /// (the game does not read the file again) — a file changed after this time has rules the report does not show. Not
  /// the time of the build itself or of the report (`written`: a report written at a level or the exit keeps this
  /// time). 0 or no key — not known (an engine before the key, or no stack built yet).
  #[serde(deserialize_with = "lenient")]
  pub content_built: u64,
  #[serde(deserialize_with = "lenient_vec")]
  pub addons: Vec<ReportAddon>,
  #[serde(deserialize_with = "lenient_vec")]
  pub rules: Vec<RuleStatus>,
  #[serde(deserialize_with = "lenient_vec")]
  pub file_conflicts: Vec<FileConflict>,
  #[serde(deserialize_with = "lenient_vec")]
  pub patch_conflicts: Vec<PatchConflict>,
  #[serde(deserialize_with = "lenient_vec")]
  pub merges: Vec<MergeFile>,
  /// `None` — an engine before the merge (no key).
  #[serde(deserialize_with = "lenient_object")]
  pub merge_summary: Option<MergeSummary>,
  /// Filled by the launcher ([`parse_report`]): the values of the report that did not read (another type, `null`, an
  /// element of a list that is no object) and took their defaults. Not 0 — what the screen shows may be incomplete (a
  /// count of 0, an empty list): the report is not the one this launcher knows, or the writer is broken.
  #[serde(skip_deserializing)]
  pub unread: u64,
}

/// A rule of `[conflicts]` as the file has it now.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredRule {
  /// `pair` | `file` | `atom`.
  pub kind: String,
  /// pair: the winner; file, atom: the file.
  pub target: String,
  /// atom: the atom (decoded).
  pub atom: String,
  /// pair: the losers; file, atom: the winner (addon id or core).
  pub value: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeReportState {
  pub game_root: String,
  pub report_path: String,
  pub report_exists: bool,
  /// The report cannot be read or parsed.
  pub report_error: Option<String>,
  pub report: Option<Report>,
  /// The format is newer than the one the launcher knows: shown as far as it reads.
  pub report_newer: bool,
  pub addons_ltx_path: String,
  /// addons.ltx cannot be used (the engine ignores it whole): no rule is written.
  pub addons_ltx_error: Option<String>,
  pub rules: Vec<StoredRule>,
  /// addons.ltx changed after the rules of the report were read ([`rules_changed_after`]): the rules take effect at the
  /// next build of the content (the next start of the game).
  pub rules_changed_after_report: bool,
  /// [`content_not_built`]: the report has no conflicts or merges to show.
  pub content_not_built: bool,
  /// The launch parameters of the launcher have `-addon_strict`.
  pub strict_launch: bool,
  /// The unresolved conflicts of the last report (`merge_summary.unresolved`).
  pub unresolved: u64,
  pub game_running: bool,
  /// The `algo` of the deltas the engine applies ([`engine_algo`]).
  pub engine_algo: String,
}

/// What the launch button needs: the conflicts of the last start.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeWarning {
  pub report_exists: bool,
  pub unresolved: u64,
  pub fallback: u64,
  /// The unresolved conflicts of the rebase (`resolved_by` = `rebase`).
  pub rebase_conflicts: u64,
  pub strict_launch: bool,
  pub written: u64,
  /// [`rules_changed_after`]: the counts are of the rules before the change.
  pub rules_changed_after_report: bool,
  /// [`content_not_built`]: the report knows no conflicts (none counted).
  pub content_not_built: bool,
}

pub fn strict_launch(cmd_params: &str) -> bool {
  cmd_params.contains(STRICT_KEY)
}

/// Parses a report (UTF-8, BOM allowed).
///
/// Tolerant, so that a report of a newer (or broken) engine is read as far as it goes: the JSON must be whole (a cut or
/// empty file is an error), but a field of another type or `null` takes its default, an element of a list that is no
/// object of the expected shape is skipped, unknown keys are ignored. A byte that is not UTF-8 becomes U+FFFD. What did
/// not read is counted in [`Report::unread`]: the tolerance must not pass a damaged report off as "no conflicts".
pub fn parse_report(bytes: &[u8]) -> Result<Report, String> {
  let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
  let text = String::from_utf8_lossy(bytes);
  let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
  if !value.is_object() {
    return Err("the report is no JSON object".to_string());
  }
  UNREAD.with(|c| c.set(0));
  let mut report = Report::deserialize(value).map_err(|e| e.to_string())?;
  report.unread = UNREAD.with(|c| c.replace(0));
  Ok(report)
}

thread_local! {
  /// The values the lenient readers below replaced by their defaults during one [`parse_report`] (serde runs them on
  /// the thread of the call).
  static UNREAD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn note_unread() {
  UNREAD.with(|c| c.set(c.get() + 1));
}

/// A field of the report: its value, or the default when it is of another type (or `null`).
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
  D: serde::Deserializer<'de>,
  T: serde::de::DeserializeOwned + Default,
{
  let value = serde_json::Value::deserialize(deserializer)?;
  Ok(T::deserialize(value).unwrap_or_else(|_| {
    note_unread();
    T::default()
  }))
}

/// An object of the report: `None` when it is no JSON object (serde would read a struct from a list too).
fn lenient_object<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
  D: serde::Deserializer<'de>,
  T: serde::de::DeserializeOwned,
{
  let value = serde_json::Value::deserialize(deserializer)?;
  let read = if value.is_object() { T::deserialize(value).ok() } else { None };
  if read.is_none() {
    note_unread();
  }
  Ok(read)
}

/// A list of the report: the elements that read (the others are skipped; no list of the report holds lists, so a list
/// is no element — serde would read a struct from it); not a list — empty.
fn lenient_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
  D: serde::Deserializer<'de>,
  T: serde::de::DeserializeOwned,
{
  Ok(match serde_json::Value::deserialize(deserializer)? {
    serde_json::Value::Array(items) => items
      .into_iter()
      .filter_map(|item| {
        let read = if item.is_array() { None } else { T::deserialize(item).ok() };
        if read.is_none() {
          note_unread();
        }
        read
      })
      .collect(),
    _ => {
      note_unread();
      Vec::new()
    }
  })
}

/// The rules of `[conflicts]` lines, as `ReadConflictRules` keeps them (the first rule of a file or an atom counts).
pub fn stored_rules(conflicts: &[(String, String)]) -> Vec<StoredRule> {
  let mut out: Vec<StoredRule> = Vec::new();
  let pairs = addons_ltx::pair_rules(conflicts);
  let mut winners: Vec<&String> = Vec::new();
  for (winner, _) in &pairs {
    if !winners.contains(&winner) {
      winners.push(winner);
    }
  }
  for winner in winners {
    let losers: Vec<&str> = pairs.iter().filter(|(w, _)| w == winner).map(|(_, l)| l.as_str()).collect();
    out.push(StoredRule {
      kind: "pair".into(),
      target: winner.clone(),
      atom: String::new(),
      value: losers.join(", "),
    });
  }
  let valid_winner = |w: &str| addon_slots::is_valid_addon_id(w) || w == addons_ltx::CORE_WINNER;
  for (key, value) in conflicts {
    let lower = key.to_ascii_lowercase();
    let winner = value.to_ascii_lowercase();
    if lower.starts_with(addons_ltx::FILE_PREFIX) {
      let Some(file) = addons_ltx::normalize_rule_file(key[addons_ltx::FILE_PREFIX.len()..].trim()) else {
        continue;
      };
      if !valid_winner(&winner) || out.iter().any(|r| r.kind == "file" && r.target == file) {
        continue;
      }
      out.push(StoredRule {
        kind: "file".into(),
        target: file,
        atom: String::new(),
        value: winner,
      });
    } else if lower.starts_with(addons_ltx::ATOM_PREFIX) {
      let Some((file, atom)) = addons_ltx::parse_atom_rule_key(&key[addons_ltx::ATOM_PREFIX.len()..]) else {
        continue;
      };
      // "@gap X" and "X" are one atom (ReadConflictRules: RuleAtomLabel): the first line of either spelling counts
      if !valid_winner(&winner) || out.iter().any(|r| r.kind == "atom" && r.target == file && addons_ltx::same_rule_atom(&r.atom, &atom)) {
        continue;
      }
      out.push(StoredRule {
        kind: "atom".into(),
        target: file,
        atom,
        value: winner,
      });
    }
  }
  out
}

/// The conflicts the engine counts as unresolved (15 §5.4): decided by the order of the stack only, or by a stale
/// patch. `player` and a fresh `patch` decide it.
fn atom_conflict_unresolved(conflict: &AtomConflict) -> bool {
  conflict.patch_stale || !matches!(conflict.resolved_by.as_str(), "player" | "patch")
}

/// The winner of the `atom:` rule of an atom of the rebase of `file` (normalized) in addons.ltx now: an exact label
/// first, else the other spelling (`@gap X` / `X`, the same atom for the rebase, addon_merge.cpp `MergeRuleOf`).
fn atom_rule_winner(rules: &[StoredRule], file: &str, atom: &str) -> Option<String> {
  let of_file = || rules.iter().filter(|r| r.kind == "atom" && r.target == file);
  of_file()
    .find(|r| r.atom == atom)
    .or_else(|| of_file().find(|r| addons_ltx::same_rule_atom(&r.atom, atom)))
    .map(|r| r.value.clone())
}

/// The launcher's fields of a rebase conflict of `file` (the normalized name of the rules): of the engine's report
/// ([`annotate`]) and of the forecast of `gw_merge plan --merge` (`addon_conflicts::view_of_plan`) alike — the winner of
/// an engine before the rules of the rebase, the rule of the player now, the unresolved mark, what a rule can choose.
pub(crate) fn annotate_rebase_conflict(conflict: &mut RebaseConflict, rules: &[StoredRule], file: &str) {
  if conflict.winner.is_empty() {
    conflict.winner = conflict.addon.clone(); // an engine before the rules of the rebase: the addon wins
  }
  conflict.player_winner = atom_rule_winner(rules, file, &conflict.atom);
  conflict.unresolved = conflict.is_unresolved();
  conflict.choosable =
    conflict.reason != "rebase_failed" && conflict.atom != REBASE_FILE_ATOM && !addons_ltx::rule_atom_label(&conflict.atom).is_empty();
  conflict.addon_choosable = conflict.choosable && !(conflict.winner == addons_ltx::CORE_WINNER && conflict.is_unresolved());
}

/// Fills what the launcher adds to the report: the rules of the player now and the unresolved marks.
pub fn annotate(report: &mut Report, rules: &[StoredRule]) {
  for merge in &mut report.merges {
    let file = addons_ltx::normalize_rule_file(&merge.file).unwrap_or_else(|| merge.file.clone());
    for conflict in &mut merge.conflicts {
      // The merge of the sides takes the exact label only (a rule `@gap X` does not decide it)
      conflict.player_winner = rules
        .iter()
        .find(|r| r.kind == "atom" && r.target == file && r.atom == conflict.atom)
        .map(|r| r.value.clone());
      conflict.unresolved = atom_conflict_unresolved(conflict);
    }
    for conflict in &mut merge.rebase_conflicts {
      annotate_rebase_conflict(conflict, rules, &file);
    }
  }
  for conflict in &mut report.file_conflicts {
    let file = addons_ltx::normalize_rule_file(&conflict.file).unwrap_or_else(|| conflict.file.clone());
    conflict.player_winner = rules.iter().find(|r| r.kind == "file" && r.target == file).map(|r| r.value.clone());
  }
}

/// The version of the parse into atoms the deltas must have, as the view of the report shows it: `merge_summary.algo`
/// the engine wrote into its last report, else [`merge_delta::ENGINE_ALGO`] (no report, an engine before M9). The
/// installs take it from the report, else from `gw_merge version` of the tool beside the engine, else the constant
/// (`merge_plan::engine_algo_with_tool`). The report is of the last start: right after an update of the engine it may
/// name the old version until the game starts again — the engine then reports `stale_delta` and the next install or
/// "Verify files" takes the new one.
pub fn engine_algo_of(report: Option<&Report>) -> String {
  reported_algo_of(report).unwrap_or_else(|| merge_delta::ENGINE_ALGO.to_string())
}

/// `merge_summary.algo` of the report; `None` — no report, it cannot be read, or an engine before M9: the version of
/// the engine is not known (15 §7.3 п.5: the deltas are not rewritten then).
pub fn reported_algo_of(report: Option<&Report>) -> Option<String> {
  report
    .and_then(|r| r.merge_summary.as_ref())
    .map(|s| s.algo.trim().to_string())
    .filter(|a| !a.is_empty())
}

/// [`reported_algo_of`] the report of the version.
pub fn reported_engine_algo(layout: &GameLayout) -> Option<String> {
  reported_algo_of(read_report(layout).as_ref())
}

/// The report of the last start of the version; `None` — none, or it cannot be read.
fn read_report(layout: &GameLayout) -> Option<Report> {
  let (_, report_path) = paths(layout);
  read_report_file(&report_path).1
}

/// `addons.ltx` changed (`addons_ltx_modified`, seconds since 1970) after the rules of the report were what the file had:
/// after `content_built` (the rules of the last build of the stack matched the file until then — a write of the launcher
/// while the game runs is not read by it, so the time stays and the change shows; a write of the game moves it at the
/// next build — until then its own rule shows as a change too, as it is not in the stack yet), else,
/// from an engine without the key, after the report was written.
pub fn rules_changed_after(report: &Report, addons_ltx_modified: u64) -> bool {
  let read_at = if report.content_built > 0 { report.content_built } else { report.written };
  read_at > 0 && addons_ltx_modified > read_at
}

/// The report was written before any content was mounted (`when = init`: the game ended or failed before the main
/// menu): it has no conflicts or merges, which does not mean there are none.
pub fn content_not_built(report: &Report) -> bool {
  report.when == "init"
}

/// `merge_summary.unresolved`; an engine without the key — the sum of the files.
fn unresolved_of(report: &Report) -> u64 {
  match &report.merge_summary {
    Some(summary) => summary.unresolved,
    None => report.merges.iter().map(|m| m.unresolved).sum(),
  }
}

fn read_report_file(path: &Path) -> (bool, Option<Report>, Option<String>) {
  match std::fs::read(path) {
    Ok(bytes) => match parse_report(&bytes) {
      Ok(report) => (true, Some(report), None),
      Err(e) => (true, None, Some(e)),
    },
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, None, None),
    Err(e) => (true, None, Some(e.to_string())),
  }
}

fn modified_secs(path: &Path) -> Option<u64> {
  let modified = std::fs::metadata(path).ok()?.modified().ok()?;
  modified.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Paths of the version: (addons.ltx, the report).
pub fn paths(layout: &GameLayout) -> (PathBuf, PathBuf) {
  let (addons_ltx, logs) = addon_slots::app_paths(layout);
  (addons_ltx, logs.join(REPORT_NAME))
}

/// Everything the screen shows. Never fails: what cannot be read is reported in the state.
pub fn read_state(layout: &GameLayout) -> MergeReportState {
  let (addons_ltx, report_path) = paths(layout);
  let (report_exists, mut report, report_error) = read_report_file(&report_path);
  if let Some(r) = report.as_ref().filter(|r| r.unread > 0) {
    log::warn!("merge: {}: {} value(s) of the report did not read (format {}), shown as far as it reads", report_path.display(), r.unread, r.format);
  }
  let (rules, addons_ltx_error) = match addon_slots::read_conflict_lines(&addons_ltx) {
    Ok(lines) => (stored_rules(&lines.unwrap_or_default()), None),
    Err(e) => (Vec::new(), Some(e)),
  };
  if let Some(report) = report.as_mut() {
    annotate(report, &rules);
  }
  let rules_changed_after_report = match (&report, modified_secs(&addons_ltx)) {
    (Some(report), Some(modified)) => rules_changed_after(report, modified),
    _ => false,
  };
  let content_not_built = report.as_ref().is_some_and(content_not_built);
  MergeReportState {
    game_root: layout.game_root.display().to_string(),
    report_path: report_path.display().to_string(),
    report_exists,
    report_error,
    report_newer: report.as_ref().is_some_and(|r| r.format > REPORT_FORMAT),
    unresolved: report.as_ref().map(unresolved_of).unwrap_or(0),
    engine_algo: engine_algo_of(report.as_ref()),
    report,
    addons_ltx_path: addons_ltx.display().to_string(),
    addons_ltx_error,
    rules,
    rules_changed_after_report,
    content_not_built,
    strict_launch: strict_launch(&layout.cmd_params),
    game_running: false,
  }
}

/// The addons of the report of the last start with the state the engine gave them (the view "Addons", 11 §9);
/// empty — no report, or it cannot be read.
pub fn read_report_addons(layout: &GameLayout) -> Vec<ReportAddon> {
  let (_, report_path) = paths(layout);
  read_report_file(&report_path).1.map(|r| r.addons).unwrap_or_default()
}

/// [`read_report_addons`] while `appdata\addons.ltx` is the one of the build the report shows ([`rules_changed_after`]):
/// the load order and the states of that start are still the install's. Empty — no report, or the list changed since
/// (the launcher moved, enabled or disabled an addon, wrote a rule: the order of the report is not the one now).
pub fn read_report_addons_unchanged(layout: &GameLayout) -> Vec<ReportAddon> {
  let (addons_ltx, report_path) = paths(layout);
  let Some(report) = read_report_file(&report_path).1 else { return Vec::new() };
  if modified_secs(&addons_ltx).is_some_and(|m| rules_changed_after(&report, m)) {
    return Vec::new();
  }
  report.addons
}

/// The warning before the start: the conflicts of the last report.
pub fn read_warning(layout: &GameLayout) -> MergeWarning {
  let (addons_ltx, report_path) = paths(layout);
  let (report_exists, report, _) = read_report_file(&report_path);
  let mut warning = MergeWarning {
    report_exists,
    strict_launch: strict_launch(&layout.cmd_params),
    ..Default::default()
  };
  if let Some(report) = report {
    warning.unresolved = unresolved_of(&report);
    warning.fallback = report.merge_summary.as_ref().map(|s| s.fallback).unwrap_or(0);
    warning.rebase_conflicts = report
      .merges
      .iter()
      .flat_map(|m| m.rebase_conflicts.iter())
      .filter(|c| c.is_unresolved())
      .count() as u64;
    warning.written = report.written;
    warning.rules_changed_after_report = modified_secs(&addons_ltx).is_some_and(|m| rules_changed_after(&report, m));
    warning.content_not_built = content_not_built(&report);
  }
  warning
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A report as WriteAddonsReport writes it (addon_content.cpp, ContentReportJson: two-space indent, the keys in its
  /// order), with the S9 keys of 15 §5.3 (`ancestors` other than base, `rebase_conflicts`) and a key the launcher does
  /// not know.
  const SAMPLE: &str = include_str!("testdata/addons_report_sample.json");

  #[test]
  fn reads_sample_report() {
    let report = parse_report(SAMPLE.as_bytes()).unwrap();
    assert_eq!(report.format, 1);
    assert_eq!(report.unread, 0);
    assert_eq!(report.addons.len(), 3);
    assert_eq!(report.addons[0].addon_type, "content");
    assert_eq!(report.rules.len(), 2);
    assert_eq!(report.rules[1].kind, "atom");
    assert_eq!(report.rules[1].atom, "[probe] k=1");
    assert!(!report.rules[1].applied);
    assert_eq!(report.file_conflicts.len(), 2);
    assert_eq!(report.file_conflicts[0].winner, "merged");
    assert_eq!(report.file_conflicts[0].resolved_by, "merge");
    assert_eq!(report.patch_conflicts.len(), 1);
    assert_eq!(report.merges.len(), 3);
    let merged = &report.merges[0];
    assert_eq!(merged.status, "merged");
    assert_eq!(merged.ancestors.get("test_merge_old").map(String::as_str), Some("delta:v0.0.1"));
    assert_eq!(merged.conflicts.len(), 2);
    assert_eq!(merged.conflicts[0].atom, "ranks.get_rank_name");
    assert_eq!(merged.conflicts[0].base_line, 41);
    assert_eq!(merged.patches[0].targets, vec!["test_merge_a", "test_merge_d"]);
    assert_eq!(merged.rebase_conflicts[0].reason, "both_changed");
    assert_eq!(merged.rebase_conflicts[0].resolved_by, "rebase");
    assert!(merged.rebase_conflicts[0].is_unresolved());
    let decided = &merged.rebase_conflicts[1];
    assert_eq!((decided.atom.as_str(), decided.winner.as_str(), decided.resolved_by.as_str()), ("@gap after ranks.init", "core", "player"));
    assert!(!decided.is_unresolved());
    assert_eq!(report.merges[1].status, "fallback");
    assert_eq!(report.merges[2].status, "skipped");
    let summary = report.merge_summary.as_ref().unwrap();
    assert_eq!((summary.files, summary.merged, summary.fallback, summary.unresolved), (3, 1, 1, 3));
    assert!(summary.strict);
    // The algo of the deltas: the one the engine wrote, else the constant (no report, an engine before M9)
    assert_eq!((summary.algo.as_str(), summary.game.as_str(), summary.rebased), ("gw-merge/7", "v0.0.2", 1));
    assert_eq!(summary.guessed_addons, 1);
    assert_eq!(engine_algo_of(Some(&report)), "gw-merge/7");
    assert_eq!(engine_algo_of(None), merge_delta::ENGINE_ALGO);
    let old = parse_report(b"{\"format\": 1, \"merge_summary\": {\"files\": 0}}").unwrap();
    assert_eq!(engine_algo_of(Some(&old)), merge_delta::ENGINE_ALGO);
  }

  #[test]
  fn annotates_with_player_rules() {
    let mut report = parse_report(SAMPLE.as_bytes()).unwrap();
    let lines = vec![
      ("pair:test_merge_a".to_string(), "test_merge_d".to_string()),
      ("atom:Scripts/Ranks.script|ranks.get_rank_name".to_string(), "Test_Merge_A".to_string()),
      ("file:textures\\ui\\x.dds".to_string(), "core".to_string()),
      ("file:textures\\ui\\x.dds".to_string(), "test_merge_b".to_string()), // the first one counts
      ("atom:x.ltx|a%zz".to_string(), "core".to_string()),                  // broken: skipped
    ];
    let rules = stored_rules(&lines);
    assert_eq!(rules.len(), 3);
    assert_eq!(
      rules[0],
      StoredRule {
        kind: "pair".into(),
        target: "test_merge_a".into(),
        atom: String::new(),
        value: "test_merge_d".into()
      }
    );
    annotate(&mut report, &rules);
    let conflicts = &report.merges[0].conflicts;
    if cfg!(windows) {
      assert_eq!(conflicts[0].player_winner.as_deref(), Some("test_merge_a"));
    }
    assert!(conflicts[0].unresolved); // the report was written before the rule
    assert_eq!(conflicts[1].player_winner, None);
    assert!(!conflicts[1].unresolved); // resolved_by = player
    assert_eq!(report.file_conflicts[1].player_winner.as_deref(), Some("core"));
    assert_eq!(unresolved_of(&report), 3);
  }

  /// The conflicts of the rebase: the rule of the atom in either spelling (`@gap X` / `X`), the unresolved ones, the
  /// whole file of `rebase_failed` that no rule decides.
  #[test]
  fn annotates_rebase_conflicts() {
    let mut report = parse_report(SAMPLE.as_bytes()).unwrap();
    report.merges[0].rebase_conflicts.push(RebaseConflict {
      atom: REBASE_FILE_ATOM.into(),
      addon: "test_merge_d".into(),
      reason: "rebase_failed".into(),
      note: "no anchor".into(),
      winner: "test_merge_d".into(),
      ..Default::default()
    });
    // The code of a gap the base changed: the rebase served the base, a rule = the addon has no place to put the edit
    report.merges[0].rebase_conflicts.push(RebaseConflict {
      atom: "@gap after ranks.get_rank_comm".into(),
      addon: "test_merge_old".into(),
      reason: "both_changed".into(),
      winner: addons_ltx::CORE_WINNER.into(),
      ..Default::default()
    });
    // An atom placed without its anchor: the addon won, its note explains where it went; both choices work
    report.merges[0].rebase_conflicts.push(RebaseConflict {
      atom: "ranks.new_func".into(),
      addon: "test_merge_old".into(),
      reason: "base_deleted".into(),
      note: "the anchor 'ranks.gone' is not in the base: the atom is put at the start of the file".into(),
      winner: "test_merge_old".into(),
      ..Default::default()
    });
    let lines = vec![
      ("atom:scripts\\ranks.script|after ranks.init".to_string(), "core".to_string()),
      ("atom:scripts\\ranks.script|@gap ranks.get_rank_comm".to_string(), "test_merge_old".to_string()),
      // The other spelling of the same atom: the engine keeps the first line only (ReadConflictRules)
      ("atom:scripts\\ranks.script|ranks.get_rank_comm".to_string(), "core".to_string()),
    ];
    assert_eq!(stored_rules(&lines).len(), 2);
    annotate(&mut report, &stored_rules(&lines));
    let rebase = &report.merges[0].rebase_conflicts;
    assert_eq!(rebase[0].player_winner.as_deref(), Some("test_merge_old"));
    assert!(rebase[0].unresolved && rebase[0].choosable);
    assert_eq!(rebase[1].player_winner.as_deref(), Some("core"));
    assert!(!rebase[1].unresolved && rebase[1].choosable);
    assert!(rebase[2].unresolved && !rebase[2].choosable && !rebase[2].addon_choosable);
    assert!(rebase[0].addon_choosable && rebase[1].addon_choosable);
    assert!(rebase[3].unresolved && rebase[3].choosable && !rebase[3].addon_choosable);
    assert!(rebase[4].unresolved && rebase[4].choosable && rebase[4].addon_choosable);
    // The atoms of the merge take the exact label only
    assert_eq!(report.merges[0].conflicts[0].player_winner, None);
  }

  /// A report of an engine before the rules of the rebase: no winner, no resolved_by, no guessed_addons — the addon
  /// won, unresolved.
  #[test]
  fn reads_rebase_conflicts_of_older_engine() {
    let json = br#"{"format": 1, "merges": [{"file": "scripts\\a.script", "rebase_conflicts": [
      {"atom": "a.f", "addon": "mod_a", "reason": "both_changed"}], "unresolved": 1}],
      "merge_summary": {"files": 1, "unresolved": 1}}"#;
    let mut report = parse_report(json).unwrap();
    assert_eq!(report.merge_summary.as_ref().unwrap().guessed_addons, 0);
    annotate(&mut report, &[]);
    let c = &report.merges[0].rebase_conflicts[0];
    assert_eq!((c.winner.as_str(), c.resolved_by.as_str()), ("mod_a", "rebase"));
    assert!(c.unresolved && c.choosable && c.addon_choosable && c.player_winner.is_none());
  }

  #[test]
  fn tolerates_older_and_broken_reports() {
    // An engine before the merge: no merges, no merge_summary
    let report = parse_report(b"\xEF\xBB\xBF{\"format\": 1, \"written\": 5, \"addons\": [], \"file_conflicts\": []}").unwrap();
    assert!(report.merge_summary.is_none() && report.merges.is_empty());
    assert_eq!(unresolved_of(&report), 0);
    assert!(parse_report(b"{\"format\": 1, \"merges\": [").is_err());
    assert!(strict_launch("-dbg -addon_strict -nointro") && !strict_launch("-dbg"));
  }

  /// The sample as a JSON value, `edit` applied, as bytes.
  fn sample_with(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut value: serde_json::Value = serde_json::from_str(SAMPLE).unwrap();
    edit(&mut value);
    serde_json::to_vec(&value).unwrap()
  }

  /// Review 2026-11-06 B8: one field of another type or `null` (a newer format, a broken writer) does not drop the
  /// report: the field takes its default, a broken element of a list is skipped, the rest reads.
  #[test]
  fn a_field_of_another_type_does_not_drop_the_report() {
    let whole = parse_report(SAMPLE.as_bytes()).unwrap();
    let read = |bytes: Vec<u8>| parse_report(&bytes).unwrap();
    // `null` where a text is
    let r = read(sample_with(|v| v["merges"][0]["note"] = serde_json::Value::Null));
    assert_eq!((r.merges.len(), r.merges[0].note.as_str(), r.merges[0].conflicts.len()), (3, "", 2));
    // A negative count, a number where the algo is
    let r = read(sample_with(|v| v["merges"][0]["unresolved"] = serde_json::json!(-1)));
    assert_eq!((r.merges[0].unresolved, r.merges[0].status.as_str()), (0, "merged"));
    let r = read(sample_with(|v| v["merge_summary"]["algo"] = serde_json::json!(2)));
    let summary = r.merge_summary.as_ref().unwrap();
    assert_eq!((summary.algo.as_str(), summary.unresolved), ("", 3));
    assert_eq!(reported_algo_of(Some(&r)), None);
    // What did not read is counted: a damaged count or list is not shown as "no conflicts" silently
    assert_eq!(r.unread, 1);
    let r = read(sample_with(|v| v["merge_summary"]["unresolved"] = serde_json::json!("3")));
    assert_eq!((r.merge_summary.as_ref().unwrap().unresolved, r.unread), (0, 1));
    let r = read(sample_with(|v| v["merges"] = serde_json::json!({"x": 1})));
    assert!(r.merges.is_empty() && r.unread == 1);
    assert_eq!(whole.unread, 0);
    // `null` reason of an addon; a summary of `null` or another type
    let r = read(sample_with(|v| v["addons"][0]["reason"] = serde_json::Value::Null));
    assert_eq!((r.addons.len(), r.addons[0].id.as_str()), (whole.addons.len(), whole.addons[0].id.as_str()));
    let r = read(sample_with(|v| v["merge_summary"] = serde_json::Value::Null));
    assert!(r.merge_summary.is_none() && r.merges.len() == 3);
    let r = read(sample_with(|v| v["merge_summary"] = serde_json::json!([1, 2])));
    assert!(r.merge_summary.is_none());
    // A list that is no list, an element that is no object: skipped
    let r = read(sample_with(|v| v["rules"] = serde_json::json!("x")));
    assert!(r.rules.is_empty() && r.file_conflicts.len() == whole.file_conflicts.len());
    let r = read(sample_with(|v| v["merges"].as_array_mut().unwrap().insert(0, serde_json::json!(7))));
    assert_eq!((r.merges.len(), r.unread), (3, 1));
    // A newer format with keys the launcher does not know
    let r = read(sample_with(|v| {
      v["format"] = serde_json::json!(2);
      v["new_key"] = serde_json::json!({"x": [1, 2]});
      v["merges"][0]["new_key"] = serde_json::json!(null);
    }));
    assert_eq!((r.format, r.merges.len()), (2, 3));
    // A byte that is not UTF-8 (the engine writes UTF-8): the text reads with U+FFFD
    let bytes = SAMPLE.replacen("\"when\": \"", "\"when\": \"\u{0}", 1).into_bytes();
    let bytes: Vec<u8> = bytes.into_iter().map(|b| if b == 0 { 0xC8 } else { b }).collect();
    assert!(read(bytes).when.starts_with('\u{FFFD}'));
    // Still errors: empty, cut, not an object
    assert!(parse_report(b"").is_err() && parse_report(&SAMPLE.as_bytes()[..SAMPLE.len() / 2]).is_err());
    assert!(parse_report(b"[1, 2]").is_err() && parse_report(b"null").is_err());
  }

  /// Review 2026-11-06 B7, B18, B24: when the rules of the report were read; `init` (no content built yet); the
  /// `algo` of the engine only when the report names it.
  #[test]
  fn the_build_of_the_stack_and_the_algo() {
    let mut report = parse_report(SAMPLE.as_bytes()).unwrap();
    report.written = 1000;
    // An engine without content_built: the time of the report
    assert!(rules_changed_after(&report, 1001) && !rules_changed_after(&report, 1000));
    // A report rewritten at a level (written 1000) of a stack built at 500: a rule of 700 is not in it
    report.content_built = 500;
    assert!(rules_changed_after(&report, 700) && !rules_changed_after(&report, 400));
    report.written = 0;
    report.content_built = 0;
    assert!(!rules_changed_after(&report, 700));
    assert!(!content_not_built(&report));
    report.when = "init".into();
    assert!(content_not_built(&report));
    let built = parse_report(b"{\"format\": 1, \"written\": 9, \"content_built\": 7, \"when\": \"level\"}").unwrap();
    assert_eq!((built.content_built, built.written), (7, 9));
    // The algo: the one of the report; none — the install takes the launcher's constant, the rewrite does nothing
    assert_eq!(reported_algo_of(None), None);
    assert_eq!(reported_algo_of(Some(&built)), None);
    assert_eq!(engine_algo_of(Some(&built)), merge_delta::ENGINE_ALGO);
    let with_algo = parse_report(b"{\"format\": 1, \"merge_summary\": {\"algo\": \" gw-merge/3 \"}}").unwrap();
    assert_eq!(reported_algo_of(Some(&with_algo)).as_deref(), Some("gw-merge/3"));
  }

  /// Review 2026-11-06 B24: without `$logs$` in fsgame.ltx the engine writes the report into `$app_data_root$`
  /// (WriteAddonsReport); the launcher reads it there.
  #[test]
  fn the_report_without_logs_lies_in_app_data() {
    let root = std::env::temp_dir().join(format!("gw_merge_report_nologs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("userdata")).unwrap();
    std::fs::write(root.join("fsgame.ltx"), "$app_data_root$ = true| false| $fs_root$| userdata\\\n").unwrap();
    std::fs::write(root.join("userdata").join(REPORT_NAME), b"{\"format\": 1, \"when\": \"init\", \"written\": 5}").unwrap();
    let layout = GameLayout {
      game_root: root.clone(),
      fsgame: root.join("fsgame.ltx"),
      user_ltx: None,
      cmd_params: String::new(),
      lang: "ru".into(),
    };
    let (addons_ltx, report_path) = paths(&layout);
    let state = read_state(&layout);
    let warning = read_warning(&layout);
    let algo = reported_engine_algo(&layout);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(report_path, root.join("userdata").join(REPORT_NAME));
    assert_eq!(addons_ltx, root.join("userdata").join("addons.ltx"));
    assert!(state.report_exists && state.content_not_built && warning.content_not_built);
    assert_eq!(algo, None);
  }

  #[test]
  fn reads_state_from_game_folder() {
    let root = std::env::temp_dir().join(format!("gw_merge_report_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("appdata").join("logs")).unwrap();
    std::fs::write(
      root.join("fsgame.ltx"),
      "$app_data_root$ = true| false| $fs_root$| appdata\\\n$logs$ = true| false| $app_data_root$| logs\\\n",
    )
    .unwrap();
    std::fs::write(root.join("appdata").join("logs").join(REPORT_NAME), SAMPLE).unwrap();
    std::fs::write(
      root.join("appdata").join("addons.ltx"),
      "[conflicts]\natom:scripts\\ranks.script|ranks.get_rank_name = core\n",
    )
    .unwrap();
    let layout = GameLayout {
      game_root: root.clone(),
      fsgame: root.join("fsgame.ltx"),
      user_ltx: None,
      cmd_params: "-addon_strict".into(),
      lang: "ru".into(),
    };
    let state = read_state(&layout);
    let warning = read_warning(&layout);
    let algo = reported_engine_algo(&layout).unwrap_or_default();
    // The list changed after the build of the report: its stack (the order, the states) is not the install's now
    let (addons, unchanged) = (read_report_addons(&layout), read_report_addons_unchanged(&layout));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!((addons.len(), unchanged.len()), (3, 0));
    assert!(state.report_exists && state.report_error.is_none() && state.addons_ltx_error.is_none());
    assert!(state.strict_launch && state.unresolved == 3);
    assert_eq!((state.engine_algo.as_str(), algo.as_str()), ("gw-merge/7", "gw-merge/7"));
    // The sample was written in 2026, addons.ltx just now
    assert!(state.rules_changed_after_report);
    let report = state.report.unwrap();
    assert_eq!(report.merges[0].conflicts[0].player_winner.as_deref(), Some("core"));
    assert_eq!((warning.unresolved, warning.fallback, warning.rebase_conflicts), (3, 1, 1));
  }
}
