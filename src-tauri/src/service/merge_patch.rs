//! Local compatibility patches of the player (plans/addons_api_support/15-merge-implementation.md §6.1 "local patch of
//! the player", 13 §4.7 "Разрешить"; stage M11): the editor of the screen "Addon conflicts" makes
//! `addons\patch_<A>_<B>` — an addon of the same format as a compatibility patch of the catalog (wiki
//! doc/addons/patches.md "Патчи совместимости"), so the player may send it to the catalog as is:
//!
//! ```text
//! addon.ltx                 "; <name>" (a comment), [addon] id, version, type = content, patches = A, B
//! merge\gamedata\<file>     the fragment: only the atoms the patch gives (an atom it lacks is "not touched");
//!                           not mounted — the merge reads it as the upper side of the file
//! merge\targets.ltx         [<file>] <addon> = <sha256 of the file of the addon> (`gw_merge targets`): another file
//!                           of a target later — `patch_stale`
//! .gw_addon.json            the marker of the launcher, `source = local`: "remove" deletes the folder; no list of
//!                           files (the player edits them, "Verify files" has nothing to compare)
//! ```
//!
//! The patch goes into `appdata\addons.ltx` (`trust = local`, enabled) through the writers of `addon_install` (the guard
//! `ADDONS_ERR_GAME_TOO_OLD`, the order of §8.5). It has no plugin: no consent. The addons it patches are only read.
//!
//! The source of truth for the format and the resolution: `xray-16/src/xrGame/addon_merge.cpp` (`MergeReadTargets`,
//! the patch sides of `PlanContentMerge`, `MergeCountPatches`) and `addon_host.cpp` (`[addon] patches`,
//! `CheckPatchTargets`); the test addon `GlobalWar\addons\tests\test_merge_patch`. The variants of an atom and the
//! preview come from `gw_merge` (the library of the engine): `merge --markers` (every side of a conflict between
//! git-like markers), `merge --patch` (the result with the fragment), `check [--check-lua]` (the fragment alone).

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::addon_catalog;
use super::addon_conflicts;
use super::addon_install::{
  self as inst, AResult, AddonError, AddonWarning, AddonsContext, Installation, InstalledAddon, Marker, ERR_FIRST_PARTY, ERR_IO,
  ERR_LOCAL_EXISTS, MARKER_FILE, MARKER_SCHEMA,
};
use super::addon_local::SOURCE_LOCAL;
use super::addon_slots;
use super::addons_ltx;
use super::merge_delta;
use super::merge_plan::{Plan, Unavailable};
use super::merge_report::{AtomConflict, StoredRule};

/// The id of a new patch: `patch_<A>_<B>` (13 §4.7).
pub const PATCH_PREFIX: &str = "patch_";
pub const PATCH_VERSION: &str = "1.0.0";
pub const PATCH_TYPE: &str = "content";
/// `<patch>\merge\` — not mounted, read by the merge only.
pub const MERGE_DIR: &str = "merge";
pub const TARGETS_FILE: &str = "targets.ltx";
/// The owner of the base in the reports and the markers of `gw_merge` (`cm::kBaseOwner`).
pub const BASE_OWNER: &str = addons_ltx::CORE_WINNER;
/// The biggest fragment the editor writes.
pub const MAX_FRAGMENT_BYTES: usize = 4 * 1024 * 1024;
/// How long one run of `gw_merge` may take.
const TOOL_TIMEOUT: Duration = Duration::from_secs(30);
/// The merged text of the preview the view gets at most.
const MAX_MERGED_BYTES: usize = 2 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 200;

/// Fewer than two addons to patch, a bad id, or a new patch not named `patch_<targets>`.
pub const ERR_TARGETS: &str = "MERGE_PATCH_ERR_TARGETS";
/// The file is not a safe relative path of an `.ltx`, `.xml` or `.script`.
pub const ERR_FILE: &str = "MERGE_PATCH_ERR_FILE";
/// A patch of `ContentPatches` (`configs\...\mod_<stem>_<rest>.<ext>`, `IsPatchFile`): the engine never merges it
/// (`PlanContentMerge`: "not merged (a patch file ...)"), a fragment of it would never be read.
pub const ERR_PATCH_FILE: &str = "MERGE_PATCH_ERR_PATCH_FILE";
/// `addons\<id>` is there and is not a patch the launcher made for these addons.
pub const ERR_EXISTS: &str = "MERGE_PATCH_ERR_EXISTS";
/// The fragment is empty (or too big).
pub const ERR_EMPTY: &str = "MERGE_PATCH_ERR_EMPTY";
/// The name of the atom is not understood: the variant cannot be placed into the fragment.
pub const ERR_ATOM: &str = "MERGE_PATCH_ERR_ATOM";
/// The fragment has the atom already in a form the editor does not replace: the player edits it by hand.
pub const ERR_ATOM_EXISTS: &str = "MERGE_PATCH_ERR_ATOM_EXISTS";
/// No `gw_merge plan` (`MERGE_PATCH_ERR_NO_PLAN: <reason>: <detail>`, `merge_plan::REASON_*`): the sides of the targets
/// (their fingerprints) are not known, the patch is not saved.
pub const ERR_NO_PLAN: &str = "MERGE_PATCH_ERR_NO_PLAN";

/// The states of a fragment ([`fragment_state`]).
pub const STATE_OK: &str = "ok";
/// A target has another file than the one of `targets.ltx`: the engine applies the fragment, its conflicts count as
/// unresolved (`patch_stale`).
pub const STATE_STALE: &str = "stale";
/// `targets.ltx` has no section of the file: the engine applies it without the check.
pub const STATE_UNCHECKED: &str = "unchecked";
/// A target does not replace the file (now): the engine skips the fragment (`not_a_side`).
pub const STATE_NOT_A_SIDE: &str = "notASide";
/// A target is off, not installed or does not load (`patches: <id> is not active`), or the patch itself (off, a
/// `depends` missing): the engine skips the whole patch.
pub const STATE_INACTIVE: &str = "inactive";
/// The engine does not merge the file at all (`PlanContentMerge`: the item `skipped`, "not merged (...)"), so no patch
/// of it is read; the reason is in [`FragmentState::reason`].
pub const STATE_NOT_MERGED: &str = "notMerged";
/// No `gw_merge plan` (no `gw_merge`, too old, no base, an error): what the engine will do with the fragment is not
/// known (00-roadmap.md §5а decision 63 п.4: the launcher has no ports of the rules).
pub const STATE_UNKNOWN: &str = "unknown";
/// [`STATE_NOT_MERGED`]: a `file:<file>` rule of `appdata\addons.ltx [conflicts]` chose its layer (the note
/// `file_rule`); the winner is in [`FragmentState::rule_winner`].
pub const REASON_FILE_RULE: &str = "fileRule";
/// [`STATE_NOT_MERGED`]: a patch of `ContentPatches` (`IsPatchFile`, the note `patch_file`): each one is applied.
pub const REASON_PATCH_FILE: &str = "patchFile";

/// Why the variants of an atom are not there ([`atom_variants`]); another text — an error of `gw_merge`.
pub const VARIANTS_NO_TOOL: &str = "noTool";
/// No `gw_merge plan`: the sides of the conflict are not known (the reason is in the view of the editor).
pub const VARIANTS_NO_PLAN: &str = "noPlan";
pub const VARIANTS_NO_BASE: &str = "noBase";
pub const VARIANTS_NOT_REPLACED: &str = "notReplaced";
pub const VARIANTS_ATOM_NOT_FOUND: &str = "atomNotFound";
pub const VARIANTS_MARKERS: &str = "markers";

// ---------------------------------------------------------------------------------------------------------------------
// Names and paths

fn hex_sha256(bytes: &[u8]) -> String {
  crate::utils::hash::hex_lower(&Sha256::digest(bytes))
}

/// `patch_<a>_<b>`; longer than an id may be (64) — cut, with 8 hex of the sha256 of the targets.
pub fn patch_id(targets: &[String]) -> String {
  let id = format!("{}{}", PATCH_PREFIX, targets.join("_"));
  if id.len() <= 64 {
    return id;
  }
  let hash = hex_sha256(targets.join(",").as_bytes());
  format!("{}_{}", &id[..55], &hash[..8])
}

/// The addons a patch of a conflict is for: the owners of the conflict without the compatibility patches among them
/// (the report names a patch side too), each once, in their order. Fewer than two — [`ERR_TARGETS`].
pub fn patch_targets(addons: &[String], installed: &Installation) -> AResult<Vec<String>> {
  let mut out: Vec<String> = Vec::new();
  for a in addons {
    let id = a.trim().to_ascii_lowercase();
    if !addon_slots::is_valid_addon_id(&id) {
      return Err(AddonError::new(ERR_TARGETS, format!("'{}' is not an addon id", a)));
    }
    let is_patch = installed.find(&id).and_then(|x| x.manifest.as_ref()).is_some_and(|m| !m.patches.trim().is_empty());
    if !is_patch && !out.contains(&id) {
      out.push(id);
    }
  }
  if out.len() < 2 {
    return Err(AddonError::new(ERR_TARGETS, format!("a patch needs two addons or more: {}", out.join(", "))));
  }
  Ok(out)
}

/// `[addon] patches` as the engine keeps it: valid ids, not the addon itself, each once.
pub fn manifest_targets(id: &str, value: &str) -> Vec<String> {
  let mut out: Vec<String> = Vec::new();
  for item in addon_catalog::parse_id_list(value) {
    if item != id && !out.contains(&item) {
      out.push(item);
    }
  }
  out
}

/// The parts of a file of `gamedata\` as the report names it (`scripts\ranks.script`): relative, no drive, no `..`;
/// no name Windows would change (a trailing dot or space: `...` is a way out there) or refuse (`<>"|?*`, control).
fn file_parts(file: &str) -> Option<Vec<String>> {
  let text = file.trim().replace('/', "\\");
  if text.is_empty() || text.contains(':') || text.starts_with('\\') {
    return None;
  }
  let parts: Vec<String> = text.split('\\').map(str::to_string).collect();
  let bad = |p: &String| {
    p.is_empty() || p.trim() != p || p.ends_with('.') || p.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
  };
  if parts.iter().any(bad) {
    return None;
  }
  Some(parts)
}

/// The name of the file in the index of the engine (`MergeIndexName`): `\`, ASCII lower case on Windows only.
pub fn index_name(file: &str) -> String {
  let name = file.trim().replace('/', "\\");
  if cfg!(windows) {
    name.to_ascii_lowercase()
  } else {
    name
  }
}

/// The kind of the merge of a file: `ltx`, `xml`, `script` (`.script` and `.lua`); other files are not merged.
pub fn kind_of(file: &str) -> Option<&'static str> {
  let lower = file.to_ascii_lowercase();
  match lower.rsplit_once('.').map(|(_, e)| e) {
    Some("ltx") => Some("ltx"),
    Some("xml") => Some("xml"),
    Some("script") | Some("lua") => Some("script"),
    _ => None,
  }
}

/// The file checked: (its index name, its parts, its kind). A patch file of `ContentPatches` is refused
/// ([`ERR_PATCH_FILE`]): the engine does not merge it. A check of the input, not a decision of the merge: the shape of
/// the name (`IsPatchFile` with every target taken as present) can only refuse more than the engine skips — a
/// `mod_<x>_<y>` without `<x>` is merged by the engine but refused here — never let a fragment through that the engine
/// ignores; it also runs where there is no plan (the file of the base, the preview, the save before its plan). What
/// the engine does with a fragment is decided by the plan ([`not_merged_by_plan`]).
pub fn checked_file(file: &str) -> AResult<(String, Vec<String>, &'static str)> {
  let parts = file_parts(file).ok_or_else(|| AddonError::new(ERR_FILE, file.to_string()))?;
  let kind = kind_of(file).ok_or_else(|| AddonError::new(ERR_FILE, format!("{}: not an .ltx, .xml or .script", file)))?;
  let name = index_name(file);
  if addon_conflicts::is_patch_file(&name) {
    return Err(AddonError::new(ERR_PATCH_FILE, file.to_string()));
  }
  Ok((name, parts, kind))
}

fn join_parts(root: &Path, parts: &[String]) -> PathBuf {
  parts.iter().fold(root.to_path_buf(), |p, s| p.join(s))
}

/// `<patch>\merge\gamedata\<file>`.
pub fn fragment_path(patch_dir: &Path, parts: &[String]) -> PathBuf {
  join_parts(&patch_dir.join(MERGE_DIR).join("gamedata"), parts)
}

/// `<patch>\merge\targets.ltx`.
pub fn targets_path(patch_dir: &Path) -> PathBuf {
  patch_dir.join(MERGE_DIR).join(TARGETS_FILE)
}

// ---------------------------------------------------------------------------------------------------------------------
// addon.ltx

fn clean_name(name: &str) -> String {
  let text: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
  text.trim().chars().take(MAX_NAME_CHARS).collect::<String>().trim().to_string()
}

/// The manifest of a patch, as `test_merge_patch\addon.ltx` has it; the name (shown in the editor; the manifest has no
/// key for it) is the comment of the first line.
pub fn manifest_text(id: &str, version: &str, name: &str, targets: &[String]) -> String {
  let mut out = String::new();
  let name = clean_name(name);
  if !name.is_empty() {
    out.push_str(&format!("; {}\n", name));
  }
  out.push_str("[addon]\n");
  out.push_str(&format!("id          = {}\n", id));
  out.push_str(&format!("version     = {}\n", version));
  out.push_str(&format!("type        = {}\n", PATCH_TYPE));
  out.push_str(&format!("patches     = {}\n", targets.join(", ")));
  out
}

/// The name of [`manifest_text`]: the comment of the first line that is not empty.
pub fn manifest_name(bytes: &[u8]) -> String {
  let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes));
  for line in text.lines() {
    let line = line.trim();
    if line.is_empty() {
      continue;
    }
    return line.strip_prefix(';').map(|n| n.trim().to_string()).unwrap_or_default();
  }
  String::new()
}

// ---------------------------------------------------------------------------------------------------------------------
// merge\targets.ltx

/// file ([`targets_section`]) -> addon -> sha256 (lower case).
pub type TargetMap = BTreeMap<String, BTreeMap<String, String>>;

/// The name of the section of a file in `targets.ltx`: `\`, ASCII lower case on every OS (addon_merge.cpp
/// `MergeReadTargets`: `MergeLower(MergeIndexName(...))`; the engine looks the file up by `MergeLower` of its index
/// name).
pub fn targets_section(file: &str) -> String {
  file.trim().replace('/', "\\").to_ascii_lowercase()
}

const TARGETS_TRIM: &[char] = &[' ', '\t', '\r'];

/// The sections of `targets.ltx` in their order, read as `MergeReadTargets` reads them: a BOM, `;` comments (to the
/// end of the line), `[file]` (trimmed, [`targets_section`]), `addon = sha256` (both lower case); a key out of a section or
/// a header without `]` is skipped; a key or a section twice — the last value.
fn target_sections(bytes: &[u8]) -> Vec<(String, Vec<(String, String)>)> {
  let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
  let text = String::from_utf8_lossy(bytes);
  let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
  let mut section: Option<usize> = None;
  for raw in text.split('\n') {
    let line = raw.split(';').next().unwrap_or_default().trim_matches(TARGETS_TRIM);
    if line.is_empty() {
      continue;
    }
    if line.starts_with('[') {
      section = line.find(']').map(|close| targets_section(line[1..close].trim_matches(TARGETS_TRIM))).filter(|n| !n.is_empty()).map(|name| {
        match out.iter().position(|(s, _)| *s == name) {
          Some(at) => at,
          None => {
            out.push((name, Vec::new()));
            out.len() - 1
          }
        }
      });
      continue;
    }
    let (Some(at), Some(eq)) = (section, line.find('=')) else { continue };
    let key = line[..eq].trim_matches(TARGETS_TRIM).to_ascii_lowercase();
    let value = line[eq + 1..].trim_matches(TARGETS_TRIM).to_ascii_lowercase();
    let entries = &mut out[at].1;
    match entries.iter_mut().find(|(k, _)| *k == key) {
      Some(entry) => entry.1 = value,
      None => entries.push((key, value)),
    }
  }
  out
}

/// `targets.ltx` as the engine reads it.
pub fn parse_targets(bytes: &[u8]) -> TargetMap {
  target_sections(bytes).into_iter().map(|(s, entries)| (s, entries.into_iter().collect())).collect()
}

/// `targets.ltx` with the section of `file` set to `hashes` (addon, sha256), the other sections kept in their order;
/// each section as `gw_merge targets` prints it (`[file]`, `addon = sha256`), a blank line between them.
pub fn targets_text(existing: Option<&[u8]>, file: &str, hashes: &[(String, String)]) -> String {
  let mut sections = existing.map(target_sections).unwrap_or_default();
  let name = targets_section(file);
  let entries: Vec<(String, String)> = hashes.iter().map(|(a, h)| (a.to_ascii_lowercase(), h.to_ascii_lowercase())).collect();
  match sections.iter_mut().find(|(s, _)| *s == name) {
    Some(section) => section.1 = entries,
    None => sections.push((name, entries)),
  }
  let mut out = String::new();
  for (i, (section, entries)) in sections.iter().enumerate() {
    if i > 0 {
      out.push('\n');
    }
    out.push_str(&format!("[{}]\n", section));
    for (k, v) in entries {
      out.push_str(&format!("{} = {}\n", k, v));
    }
  }
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// The state of the patches

/// A fragment of a patch and what the engine will do with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FragmentState {
  /// The index name (`scripts\ranks.script`).
  pub file: String,
  /// [`STATE_OK`] | [`STATE_STALE`] | [`STATE_UNCHECKED`] | [`STATE_NOT_A_SIDE`] | [`STATE_INACTIVE`] |
  /// [`STATE_NOT_MERGED`] | [`STATE_UNKNOWN`].
  pub status: String,
  /// stale: the targets whose file is not the one of `targets.ltx`.
  pub stale_targets: Vec<String>,
  /// notASide / inactive: the targets that do not replace the file (no file, `[private]`, no common content mounted) /
  /// are off or do not load (all of them loaded — the patch itself).
  pub missing_targets: Vec<String>,
  /// notMerged: [`REASON_FILE_RULE`] | [`REASON_PATCH_FILE`]; "" otherwise.
  pub reason: String,
  /// notMerged by a `file:` rule: its winner (an addon id or `core`); "" otherwise.
  pub rule_winner: String,
}

/// What the engine decides for the fragment of `file` (`PlanContentMerge`): every target must replace the file (else
/// `not_a_side`); no section in `targets.ltx` — not checked; a written hash against the sha256 of the raw bytes of the
/// file of the target now — `patch_stale` (a target without a hash is not checked). `target_file`: the file of an
/// enabled target, `None` — it does not replace it.
pub fn fragment_state(file: &str, targets: &[String], hashes: &TargetMap, target_file: impl Fn(&str) -> Option<PathBuf>) -> FragmentState {
  let name = index_name(file);
  let mut state = FragmentState { file: name.clone(), ..Default::default() };
  let files: Vec<(String, Option<PathBuf>)> = targets.iter().map(|t| (t.clone(), target_file(t))).collect();
  state.missing_targets = files.iter().filter(|(_, f)| f.is_none()).map(|(t, _)| t.clone()).collect();
  if !state.missing_targets.is_empty() {
    state.status = STATE_NOT_A_SIDE.to_string();
    return state;
  }
  let Some(section) = hashes.get(&targets_section(file)) else {
    state.status = STATE_UNCHECKED.to_string();
    return state;
  };
  for (target, path) in &files {
    let Some(expected) = section.get(target) else { continue };
    let now = path.as_ref().and_then(|p| std::fs::read(p).ok()).map(|b| hex_sha256(&b));
    if now.as_deref() != Some(expected.as_str()) {
      state.stale_targets.push(target.clone());
    }
  }
  state.status = if state.stale_targets.is_empty() { STATE_OK } else { STATE_STALE }.to_string();
  state
}

/// What the engine knows of the install for the state of a fragment (`PlanContentMerge`), from `gw_merge plan` (made
/// over the install and the lines of `[conflicts]` it decides by): the addons it loads (`ResolveDependencies`), the
/// sides of each file (the common content mounted, `[private]`), the files not merged (`file:` rules, patch files).
/// No plan — no view: the states are [`STATE_UNKNOWN`] (00-roadmap.md §5а decision 63 п.4).
pub struct EngineView {
  loaded: Vec<String>,
  plan: Arc<Plan>,
}

impl EngineView {
  pub fn of(plan: Arc<Plan>) -> Self {
    EngineView { loaded: plan.addons.iter().filter(|a| a.active).map(|a| a.id.clone()).collect(), plan }
  }

  /// The targets the engine does not load (off, not installed, broken, a `depends` missing): the patch is skipped.
  pub fn inactive(&self, targets: &[String]) -> Vec<String> {
    targets.iter().filter(|t| !self.loaded.contains(t)).cloned().collect()
  }

  /// The file of `id` that is a side of the merge of `name` (`ContentLayerServes`: its common content is mounted, has
  /// the file, and no mask of its `[private]` keeps it back), by the record of the plan ([`plan_side_file`]). `None` —
  /// it does not replace the file.
  pub fn side_file(&self, id: &str, name: &str) -> Option<PathBuf> {
    plan_side_file(&self.plan, id, name)
  }

  /// [`not_merged_by_plan`].
  pub fn not_merged(&self, name: &str) -> Option<(&'static str, String)> {
    not_merged_by_plan(&self.plan, name)
  }

  /// The state of the fragment of `file` of the patch `id` of `targets` as the engine decides it: a target not loaded,
  /// or the patch itself (off, a `depends` missing; `PlanContentMerge` reads the patches of `info.active` only) —
  /// [`STATE_INACTIVE`] (the whole patch is skipped; the targets, else the patch); the file not merged —
  /// [`STATE_NOT_MERGED`] (the item is skipped before its patches are read); else [`fragment_state`] over the sides.
  pub fn fragment_state(&self, id: &str, file: &str, targets: &[String], hashes: &TargetMap) -> FragmentState {
    let name = index_name(file);
    let mut inactive = self.inactive(targets);
    if inactive.is_empty() && !self.loaded.iter().any(|l| l == id) {
      inactive.push(id.to_string());
    }
    if !inactive.is_empty() {
      return FragmentState { file: name, status: STATE_INACTIVE.to_string(), missing_targets: inactive, ..Default::default() };
    }
    if let Some((reason, winner)) = self.not_merged(&name) {
      return FragmentState { file: name, status: STATE_NOT_MERGED.to_string(), reason: reason.to_string(), rule_winner: winner, ..Default::default() };
    }
    fragment_state(file, targets, hashes, |t| self.side_file(t, &name))
  }
}

/// The file of `id` that is a side of `name` by the plan: its side in the record of the file (`gw_merge plan
/// --all-files` has a record of every text file a layer serves: one addon alone — an `extra` record with its side). No
/// record — no layer serves the file (`[private]`, given up by a `file:` rule, under `@...`, hidden), so it has no side.
/// Nothing is guessed by the names here: `[private]`, the layers and the rules are decided by the plan.
fn plan_side_file(plan: &Plan, id: &str, name: &str) -> Option<PathBuf> {
  let record = plan.file(name)?;
  record.sides.iter().find(|s| s.addon == id).map(|s| PathBuf::from(&s.path)).filter(|p| p.is_file())
}

/// Why the engine does not merge the file `name` at all, by the plan: its record skipped with the note `patch_file`
/// or `file_rule` (the winner of the rule as the plan read `[conflicts]`). No record (the plan of `--all-files` has one
/// of every text file a layer serves) — no layer serves it: nothing to merge, the targets are no sides of it (the state
/// of a fragment says [`STATE_NOT_A_SIDE`]).
pub fn not_merged_by_plan(plan: &Plan, name: &str) -> Option<(&'static str, String)> {
  let record = plan.file(name)?;
  if record.merge {
    return None;
  }
  match record.note.as_str() {
    "patch_file" => Some((REASON_PATCH_FILE, String::new())),
    "file_rule" => Some((REASON_FILE_RULE, plan.file_rule_winner(name).unwrap_or_default())),
    _ => None,
  }
}

/// The fragments of a patch: the files under `merge\gamedata\` the merge reads (`.ltx`, `.xml`, `.script`; index names,
/// sorted).
pub fn fragment_files(patch_dir: &Path) -> Vec<String> {
  let root = patch_dir.join(MERGE_DIR).join("gamedata");
  let mut out: Vec<String> = walkdir::WalkDir::new(&root)
    .follow_links(false)
    .into_iter()
    .flatten()
    .filter(|e| e.file_type().is_file())
    .filter_map(|e| e.path().strip_prefix(&root).ok().map(|r| index_name(&r.to_string_lossy())))
    .filter(|name| kind_of(name).is_some())
    .collect();
  out.sort();
  out.dedup();
  out
}

/// A patch the launcher made (`.gw_addon.json` of its id, `source = local`, in the game's `addons\`): the editor may
/// change it.
pub fn is_own(addon: &InstalledAddon) -> bool {
  addon.in_addons_dir && addon.marker.as_ref().is_some_and(|m| m.id == addon.id && m.source == SOURCE_LOCAL)
}

/// A compatibility patch the launcher made ([`is_own`], `type = content` with targets in `[addon] patches`, as
/// [`manifest_text`] writes it): of the install it was made in, so it names no release of the game (`[addon] game`).
pub fn is_own_patch(addon: &InstalledAddon) -> bool {
  is_own(addon) && addon.manifest.as_ref().is_some_and(|m| m.type_name == PATCH_TYPE && !manifest_targets(&addon.id, &m.patches).is_empty())
}

/// An installed compatibility patch (any `[addon] patches`, not only the ones of the launcher).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchView {
  pub id: String,
  pub dir: String,
  /// The comment of the first line of addon.ltx ([`manifest_name`]).
  pub name: String,
  pub targets: Vec<String>,
  pub enabled: bool,
  pub listed: bool,
  /// [`is_own`].
  pub own: bool,
  /// The targets that are off, not installed or do not load: the engine skips the patch.
  pub inactive_targets: Vec<String>,
  pub files: Vec<FragmentState>,
}

/// A fragment whose state is not known (no plan).
fn unknown_state(file: &str) -> FragmentState {
  FragmentState { file: index_name(file), status: STATE_UNKNOWN.to_string(), ..Default::default() }
}

/// The compatibility patches of the install with the state of their fragments as the plan of the install decides them
/// (`gw_merge plan` over the lines of `[conflicts]`); no plan — the patches and their fragments, each
/// [`STATE_UNKNOWN`], no inactive targets told.
pub fn list_patches(installed: &Installation, plan: Option<Arc<Plan>>) -> Vec<PatchView> {
  let engine = plan.map(EngineView::of);
  let mut out: Vec<PatchView> = installed
    .addons
    .iter()
    .filter_map(|a| {
      let m = a.manifest.as_ref()?;
      let targets = manifest_targets(&a.id, &m.patches);
      if targets.is_empty() {
        return None;
      }
      let inactive = engine.as_ref().map(|e| e.inactive(&targets)).unwrap_or_default();
      let hashes = std::fs::read(targets_path(&a.dir)).map(|b| parse_targets(&b)).unwrap_or_default();
      let files = fragment_files(&a.dir)
        .into_iter()
        .map(|file| match &engine {
          Some(e) => e.fragment_state(&a.id, &file, &targets, &hashes),
          None => unknown_state(&file),
        })
        .collect();
      Some(PatchView {
        id: a.id.clone(),
        dir: a.dir.to_string_lossy().into_owned(),
        name: std::fs::read(a.dir.join(inst::MANIFEST)).map(|b| manifest_name(&b)).unwrap_or_default(),
        targets,
        enabled: a.enabled,
        listed: a.listed,
        own: is_own(a),
        inactive_targets: inactive,
        files,
      })
    })
    .collect();
  out.sort_by(|a, b| a.id.cmp(&b.id));
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// Writing a patch

#[derive(Debug, Clone)]
pub struct PatchSave {
  pub id: String,
  pub targets: Vec<String>,
  pub name: String,
  /// The file of the fragment (as the report names it).
  pub file: String,
  pub fragment: String,
}

fn io_error(path: &Path, e: impl std::fmt::Display) -> AddonError {
  AddonError::new(ERR_IO, format!("{}: {}", path.display(), e))
}

fn same_set(a: &[String], b: &[String]) -> bool {
  a.len() == b.len() && a.iter().all(|x| b.contains(x))
}

/// Writes the folder `addons_dir\<id>`: a new one (named [`patch_id`] of the targets), or a patch the launcher made for
/// the same targets (its marker, `[addon] id` and `patches`) — anything else is [`ERR_EXISTS`]. addon.ltx (the version
/// of the old one kept), the marker, the fragment of the file, the section of the file in `targets.ltx` with the sha256
/// of the raw bytes of `target_files` (the targets that replace the file now; a target without a file gets no line —
/// the engine does not check it). Only the patch folder is written: the targets are read.
pub fn write_patch(addons_dir: &Path, save: &PatchSave, target_files: &[(String, PathBuf)], now: &str) -> AResult<PathBuf> {
  if !addon_slots::is_valid_addon_id(&save.id) {
    return Err(AddonError::new(ERR_TARGETS, format!("'{}' is not an addon id", save.id)));
  }
  if save.targets.len() < 2 || save.targets.iter().any(|t| !addon_slots::is_valid_addon_id(t) || *t == save.id) {
    return Err(AddonError::new(ERR_TARGETS, save.targets.join(", ")));
  }
  let (_, parts, _) = checked_file(&save.file)?;
  if save.fragment.trim().is_empty() {
    return Err(AddonError::new(ERR_EMPTY, save.file.clone()));
  }
  if save.fragment.len() > MAX_FRAGMENT_BYTES {
    return Err(AddonError::new(ERR_EMPTY, format!("{}: {} bytes", save.file, save.fragment.len())));
  }
  let dir = addons_dir.join(&save.id);
  let mut version = PATCH_VERSION.to_string();
  let mut installed_at = now.to_string();
  if std::fs::symlink_metadata(&dir).is_ok() {
    let marker = inst::read_marker(&dir);
    let manifest = addon_slots::read_manifest_info(&dir).ok();
    let own = marker.as_ref().is_some_and(|m| m.id == save.id && m.source == SOURCE_LOCAL)
      && manifest.as_ref().is_some_and(|m| m.id == save.id && same_set(&manifest_targets(&m.id, &m.patches), &save.targets));
    if !own {
      return Err(AddonError::new(ERR_EXISTS, dir.display().to_string()));
    }
    if let Some(m) = manifest.filter(|m| !m.version.trim().is_empty()) {
      version = m.version;
    }
    if let Some(m) = marker.filter(|m| !m.installed_at.is_empty()) {
      installed_at = m.installed_at;
    }
  } else if save.id != patch_id(&save.targets) {
    return Err(AddonError::new(ERR_TARGETS, format!("a new patch of {} is {}, not {}", save.targets.join(", "), patch_id(&save.targets), save.id)));
  }

  // The hashes first: a target that cannot be read leaves the folder as it was
  let mut hashes: Vec<(String, String)> = Vec::new();
  for target in &save.targets {
    if let Some((_, path)) = target_files.iter().find(|(t, _)| t == target) {
      let bytes = std::fs::read(path).map_err(|e| io_error(path, e))?;
      hashes.push((target.clone(), hex_sha256(&bytes)));
    }
  }

  let is_new = std::fs::symlink_metadata(&dir).is_err();
  let marker = Marker {
    schema: MARKER_SCHEMA,
    id: save.id.clone(),
    source: SOURCE_LOCAL.to_string(),
    catalog: String::new(),
    catalog_url: String::new(),
    repo: String::new(),
    version: version.clone(),
    installed_at,
    pinned: false,
    assets: Vec::new(),
    files: Vec::new(),
    location: dir.to_string_lossy().into_owned(),
  };
  let marker_json = serde_json::to_vec_pretty(&marker).map_err(|e| io_error(&dir.join(MARKER_FILE), e))?;
  let existing_targets = std::fs::read(targets_path(&dir)).ok();
  // (the path in the folder, the bytes): the fragment first — a failure later leaves the old addon.ltx and marker,
  // still the launcher's patch of these addons
  let files: Vec<(PathBuf, Vec<u8>)> = vec![
    (fragment_path(Path::new(""), &parts), fragment_text(&save.fragment).into_bytes()),
    (targets_path(Path::new("")), targets_text(existing_targets.as_deref(), &save.file, &hashes).into_bytes()),
    (PathBuf::from(inst::MANIFEST), manifest_text(&save.id, &version, &save.name, &save.targets).into_bytes()),
    (PathBuf::from(MARKER_FILE), marker_json),
  ];
  if !is_new {
    for (rel, bytes) in &files {
      write_file(&dir.join(rel), bytes)?;
    }
    return Ok(dir);
  }
  // A new patch is made whole in `addons\.staging\` (the scan skips it) and moved into place: a folder half written
  // (no marker) would be "not the launcher's" — ERR_EXISTS for good
  let staging_root = addons_dir.join(inst::STAGING_DIR);
  let staging = staging_root.join(format!("{}-{}", save.id, uuid::Uuid::new_v4().simple()));
  let result = files
    .iter()
    .try_for_each(|(rel, bytes)| write_file(&staging.join(rel), bytes))
    .and_then(|_| std::fs::rename(&staging, &dir).map_err(|e| io_error(&dir, e)));
  if result.is_err() {
    let _ = std::fs::remove_dir_all(&staging);
  }
  let _ = std::fs::remove_dir(&staging_root); // only when empty
  result.map(|_| dir)
}

/// The text of a fragment as the merge writes its files (15 §3.1, decision 47): UTF-8 without a BOM, LF, the last line
/// ended.
pub fn fragment_text(text: &str) -> String {
  let mut out = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
  if !out.ends_with('\n') {
    out.push('\n');
  }
  out
}

/// A file of the patch through a temporary one beside it (`.<name>.<pid>.tmp`: not a fragment, [`kind_of`]): a failure
/// leaves the old file whole.
fn write_file(path: &Path, bytes: &[u8]) -> AResult<()> {
  let parent = path.parent().ok_or_else(|| io_error(path, "no folder"))?;
  std::fs::create_dir_all(parent).map_err(|e| io_error(parent, e))?;
  let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
  let tmp = parent.join(format!(".{}.{}.tmp", name, std::process::id()));
  if let Err(e) = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)) {
    let _ = std::fs::remove_file(&tmp);
    return Err(io_error(path, e));
  }
  Ok(())
}

/// The result of a save.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveOutcome {
  pub dir: String,
  pub warnings: Vec<AddonWarning>,
}

/// Saves the patch and puts it into `appdata\addons.ltx` enabled (`trust = local`). Refused before anything is written:
/// `ADDONS_ERR_GAME_TOO_OLD`, a broken list, an official id, an addon of this id elsewhere, a patch file of
/// `ContentPatches`. The sides of the targets (their fingerprints) come from `before` — the plan of the install before
/// the save (no plan, no save: the caller refuses it, [`ERR_NO_PLAN`]); the state of the fragment after the save is
/// the caller's (a new plan, [`patch_fragment_state`]).
pub fn save_patch(ctx: &AddonsContext, save: &PatchSave, revoked: &[String], now: &str, before: Arc<Plan>) -> AResult<SaveOutcome> {
  inst::ensure_first_party_known(ctx)?;
  inst::read_list_text(ctx)?;
  if ctx.is_first_party_id(&save.id) {
    return Err(AddonError::new(ERR_FIRST_PARTY, save.id.clone()));
  }
  let installed = inst::scan(ctx);
  let target_dir = ctx.paths.addons_dir.join(&save.id);
  if let Some(a) = installed.find(&save.id) {
    if !inst::same_path(&a.dir, &target_dir) {
      return Err(AddonError::new(ERR_LOCAL_EXISTS, format!("{}: {}", save.id, a.dir.display())));
    }
  }
  let (name, _, _) = checked_file(&save.file)?;
  // The fingerprints of the targets that are sides of the file now (the files the engine checks)
  let engine = EngineView::of(before);
  let target_files: Vec<(String, PathBuf)> = save
    .targets
    .iter()
    .filter_map(|t| engine.side_file(t, &name).map(|p| (t.clone(), p)))
    .collect();
  let dir = write_patch(&ctx.paths.addons_dir, save, &target_files, now)?;
  inst::put_into_list(ctx, &save.id, true, revoked)?;
  let warnings = inst::set_enabled(ctx, &save.id, true, revoked)?;
  log::info!("merge: the compatibility patch {} of {} saved ({})", save.id, save.targets.join(", "), save.file);
  Ok(SaveOutcome { dir: dir.to_string_lossy().into_owned(), warnings })
}

/// The state of the fragment of `file` of the patch `id` now as the plan of the install decides it (`None` — no such
/// patch or fragment); no plan — [`STATE_UNKNOWN`].
pub fn patch_fragment_state(installed: &Installation, id: &str, file: &str, plan: Option<Arc<Plan>>) -> Option<FragmentState> {
  let patch = installed.find(id)?;
  let targets = manifest_targets(id, &patch.manifest.as_ref()?.patches);
  let parts = file_parts(file)?;
  if !fragment_path(&patch.dir, &parts).is_file() {
    return None;
  }
  let Some(plan) = plan else { return Some(unknown_state(file)) };
  let hashes = std::fs::read(targets_path(&patch.dir)).map(|b| parse_targets(&b)).unwrap_or_default();
  Some(EngineView::of(plan).fragment_state(id, file, &targets, &hashes))
}

// ---------------------------------------------------------------------------------------------------------------------
// gw_merge

/// A side of the merge of a file: an enabled addon that replaces it, its file, its delta (`.gw_merge\delta.json`).
#[derive(Debug, Clone)]
pub struct MergeSide {
  pub id: String,
  pub file: PathBuf,
  pub delta: Option<PathBuf>,
}

/// The sides of `file` by the plan (its record: the sides bottom up with their files); the delta of a side — the one
/// the engine carries it over by (`ancestor` `delta:<tag>`: `merge_delta::plan_delta_file`). No record, or an `extra`
/// one of `--all-files` (a file the merge plans nothing for) — no merge.
pub fn sides_of_plan(plan: &Plan, file: &str) -> Vec<MergeSide> {
  let Some(record) = plan.file(file).filter(|r| !r.extra) else { return Vec::new() };
  record
    .sides
    .iter()
    .map(|s| MergeSide {
      id: s.addon.clone(),
      file: PathBuf::from(&s.path),
      delta: s.ancestor.starts_with("delta:").then(|| plan.addon(&s.addon).and_then(merge_delta::plan_delta_file)).flatten(),
    })
    .collect()
}

/// The `atom:` rules the merge of `file` takes with the fragment of the patch `patch_id` over it, by the plan: the
/// ones of its record (the winner takes part) and the rules of the file naming the patch (a new patch is not in the
/// plan yet). No record (the plan merges no such file: no sides either) — the rules naming the patch only.
pub fn atom_rules_by_plan(plan: &Plan, rules: &[StoredRule], file: &str, sides: &[MergeSide], patch_id: &str) -> Vec<(String, String)> {
  let name = index_name(file);
  // The preview passes the sides and this patch only: a rule of another applied patch would name a winner gw_merge
  // does not know (taken for the base), so it is left out
  let takes_part = |w: &str| w == addons_ltx::CORE_WINNER || w == patch_id || sides.iter().any(|s| s.id == w);
  let mut out: Vec<(String, String)> = plan
    .file(&name)
    .map(|record| record.rules.iter().filter(|r| takes_part(&r.winner)).map(|r| (r.atom.clone(), r.winner.clone())).collect())
    .unwrap_or_default();
  let rule_name = addons_ltx::normalize_rule_file(&name).unwrap_or_else(|| name.clone());
  for r in rules.iter().filter(|r| r.kind == "atom" && r.target == rule_name && r.value == patch_id) {
    if !out.iter().any(|(atom, _)| addons_ltx::same_rule_atom(atom, &r.atom)) {
      out.push((r.atom.clone(), r.value.clone()));
    }
  }
  out
}

/// The report of `gw_merge merge` (its `JsonReport`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ToolReport {
  status: String,
  unresolved: u64,
  conflicts: Vec<AtomConflict>,
  error: String,
}

/// A temporary folder of the runs, removed with it.
struct WorkDir(PathBuf);

impl WorkDir {
  fn new() -> Result<Self, String> {
    let dir = std::env::temp_dir().join(format!("gw_merge_patch_{}_{}", std::process::id(), uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    Ok(Self(dir))
  }
}

impl Drop for WorkDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

struct ToolOutput {
  code: Option<i32>,
  stdout: String,
  stderr: String,
}

async fn run_tool(tool: &Path, args: &[OsString]) -> Result<ToolOutput, String> {
  let mut cmd = tokio::process::Command::new(tool);
  cmd.args(args);
  cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
  cmd.kill_on_drop(true);
  #[cfg(windows)]
  cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
  match tokio::time::timeout(TOOL_TIMEOUT, cmd.output()).await {
    Err(_) => Err(format!("gw_merge: more than {} s", TOOL_TIMEOUT.as_secs())),
    Ok(Err(e)) => Err(format!("gw_merge: {}", e)),
    Ok(Ok(o)) => Ok(ToolOutput {
      code: o.status.code(),
      stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
      stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }),
  }
}

/// `--check-lua=<LuaJIT beside gw_merge>` (the one of the engine), else `--check-lua` (the default names).
pub(crate) fn check_lua_arg(tool: &Path) -> OsString {
  let lib = if cfg!(windows) {
    "LuaJIT.dll"
  } else if cfg!(target_os = "macos") {
    "libluajit-5.1.2.dylib"
  } else {
    "libluajit-5.1.so.2"
  };
  match tool.parent().map(|d| d.join(lib)).filter(|p| p.is_file()) {
    Some(path) => {
      let mut arg = OsString::from("--check-lua=");
      arg.push(path.as_os_str());
      arg
    }
    None => OsString::from("--check-lua"),
  }
}

/// The library of `--check-lua` is not there (`gw_merge: --check-lua: ...`): the run goes again without the check.
fn lua_missing(out: &ToolOutput) -> bool {
  out.code == Some(2) && out.stderr.contains("--check-lua")
}

struct MergeCall<'a> {
  base: &'a Path,
  file: &'a str,
  sides: &'a [MergeSide],
  deltas: bool,
  rules: Vec<(String, String)>,
  /// (id, the fragment, the targets).
  patch: Option<(&'a str, &'a Path, &'a [String])>,
  markers: bool,
  check_lua: Option<OsString>,
  out: PathBuf,
  report: PathBuf,
}

fn merge_args(c: &MergeCall) -> Vec<OsString> {
  let mut args: Vec<OsString> = vec!["merge".into(), "auto".into(), "--base".into(), c.base.into(), "--name".into(), c.file.into()];
  for side in c.sides {
    let mut spec = OsString::from(format!("{}=", side.id));
    spec.push(side.file.as_os_str());
    args.push("--side".into());
    args.push(spec);
  }
  if c.deltas {
    for (n, side) in c.sides.iter().enumerate() {
      if let Some(delta) = &side.delta {
        args.push("--delta-of".into());
        args.push((n + 1).to_string().into());
        args.push(delta.into());
      }
    }
  }
  for (atom, winner) in &c.rules {
    args.push("--rule".into());
    args.push(format!("{}={}", atom, winner).into());
  }
  if let Some((id, fragment, targets)) = c.patch {
    let mut spec = OsString::from(format!("{}=", id));
    spec.push(fragment.as_os_str());
    args.push("--patch".into());
    args.push(spec);
    args.push("--patches".into());
    args.push(targets.join(",").into());
  }
  if c.markers {
    args.push("--markers".into());
  }
  if let Some(lua) = &c.check_lua {
    args.push(lua.clone());
  }
  args.push("-o".into());
  args.push(c.out.clone().into());
  args.push("--report".into());
  args.push(c.report.clone().into());
  args
}

/// One `gw_merge merge`: (the merged text, the report, the Lua was compiled). A missing LuaJIT — again without
/// `--check-lua`; exit 2 — an error.
async fn run_merge(tool: &Path, mut call: MergeCall<'_>) -> Result<(String, ToolReport, bool), String> {
  let _ = std::fs::remove_file(&call.report);
  let mut out = run_tool(tool, &merge_args(&call)).await?;
  let mut lua_checked = call.check_lua.is_some();
  if lua_checked && lua_missing(&out) {
    call.check_lua = None;
    lua_checked = false;
    out = run_tool(tool, &merge_args(&call)).await?;
  }
  if !matches!(out.code, Some(0) | Some(1)) {
    let text: String = out.stderr.trim().chars().take(500).collect();
    return Err(format!("gw_merge: exit {:?}: {}", out.code, text));
  }
  let report: ToolReport = std::fs::read(&call.report)
    .map_err(|e| e.to_string())
    .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    .map_err(|e| format!("gw_merge report: {}", e))?;
  let merged = std::fs::read(&call.out).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
  Ok((merged, report, lua_checked))
}

/// The text of one side of a conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtomVariant {
  /// An addon id, or [`BASE_OWNER`].
  pub owner: String,
  pub base: bool,
  /// The side has the atom (an empty text — it deleted it, or the base has no such atom).
  pub present: bool,
  pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtomVariants {
  pub atom: String,
  /// The base first, then the sides of the conflict bottom to top.
  pub variants: Vec<AtomVariant>,
  /// ltx, a key: the header of its section in the merged text (with its parents: a fragment header without them would
  /// change the parents of the section).
  pub ltx_header: Option<String>,
  /// The file of the base is not loose (packed into `database\`): the variants of the addons only, against an empty
  /// base (a script only: its atoms are top level statements).
  pub without_base: bool,
}

/// A conflict between `<<<<<<< a` / `||||||| core` / `======= b` / `>>>>>>> b` (`Merger::Conflict` and the line regions
/// of `AtomMerge.cpp` with `markers`): (owner, text) in the order of the markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerBlock {
  /// The byte of `<<<<<<<` in the text.
  pub start: usize,
  pub parts: Vec<(String, String)>,
}

const MARK_START: &str = "<<<<<<< ";
const MARK_BASE: &str = "||||||| ";
const MARK_SIDE: &str = "======= ";
const MARK_END: &str = ">>>>>>> ";

/// The next marker line from `from`: right there (an empty text) or after a `\n` — (the end of the text before it, the
/// byte of the marker).
fn next_marker(text: &str, from: usize) -> Option<(usize, usize)> {
  let rest = &text[from..];
  if [MARK_BASE, MARK_SIDE, MARK_END].iter().any(|m| rest.starts_with(m)) {
    return Some((from, from));
  }
  [MARK_BASE, MARK_SIDE, MARK_END]
    .iter()
    .filter_map(|m| rest.find(&format!("\n{}", m)))
    .min()
    .map(|at| (from + at + 1, from + at + 1))
}

/// The conflicts of a text merged with `--markers`, in the order of the text — the order of `conflicts` of its report
/// (each conflict without a rule writes one block). A `<<<<<<<` may stand inside a line (the text of an xml node).
pub fn parse_marker_blocks(text: &str) -> Vec<MarkerBlock> {
  let mut out = Vec::new();
  let mut pos = 0;
  while let Some(rel) = text[pos..].find(MARK_START) {
    let start = pos + rel;
    let mut cur = start + MARK_START.len();
    let Some(nl) = text[cur..].find('\n') else { break };
    let mut owner = text[cur..cur + nl].trim_end_matches('\r').to_string();
    cur += nl + 1;
    let mut parts = Vec::new();
    let mut closed = false;
    while let Some((body_end, marker)) = next_marker(text, cur) {
      parts.push((owner, text[cur..body_end].to_string()));
      let line_end = text[marker..].find('\n').map(|n| marker + n).unwrap_or(text.len());
      let mark = &text[marker..marker + MARK_END.len()];
      owner = text[marker + MARK_END.len()..line_end].trim_end_matches('\r').to_string();
      cur = (line_end + 1).min(text.len());
      if mark == MARK_END {
        closed = true;
        break;
      }
    }
    if !closed {
      break;
    }
    out.push(MarkerBlock { start, parts });
    pos = cur;
  }
  out
}

/// The header line of section `section` (lower case) above `offset`: the nearest `[...]` line, if it is that section
/// (the comment cut off).
pub fn ltx_header_before(text: &str, offset: usize, section: &str) -> Option<String> {
  for line in text[..offset.min(text.len())].lines().rev() {
    let t = line.trim();
    if !t.starts_with('[') {
      continue;
    }
    let close = t.find(']')?;
    if t[1..close].trim().to_ascii_lowercase() != section {
      return None;
    }
    return Some(t.split(';').next().unwrap_or(t).trim().to_string());
  }
  None
}

/// The variants of `atom` of `file`: `gw_merge merge --markers` over the sides (with their deltas) without the rules and
/// the patches; the conflict of the atom is found by its label in the report and by its number among the blocks. No base
/// — a script against an empty base (its functions are whole atoms), the other kinds cannot ([`VARIANTS_NO_BASE`]).
pub async fn atom_variants(tool: &Path, base: Option<&Path>, file: &str, sides: &[MergeSide], atom: &str) -> Result<AtomVariants, String> {
  let kind = kind_of(file).unwrap_or_default();
  if base.is_none() && kind != "script" {
    return Err(VARIANTS_NO_BASE.to_string());
  }
  if sides.len() < 2 {
    return Err(VARIANTS_NOT_REPLACED.to_string());
  }
  let work = WorkDir::new()?;
  let base_path = match base {
    Some(b) => b.to_path_buf(),
    None => {
      let empty = work.0.join("empty_base");
      std::fs::write(&empty, b"").map_err(|e| e.to_string())?;
      empty
    }
  };
  let call = MergeCall {
    base: &base_path,
    file,
    sides,
    deltas: base.is_some(),
    rules: Vec::new(),
    patch: None,
    markers: true,
    check_lua: None,
    out: work.0.join("merged.txt"),
    report: work.0.join("report.json"),
  };
  let (merged, report, _) = run_merge(tool, call).await?;
  let index = report.conflicts.iter().position(|c| c.atom == atom).ok_or_else(|| VARIANTS_ATOM_NOT_FOUND.to_string())?;
  let blocks = parse_marker_blocks(&merged);
  if blocks.len() != report.conflicts.len() {
    log::warn!("merge: {} conflict(s), {} block(s) of markers in the merge of {}", report.conflicts.len(), blocks.len(), file);
    return Err(VARIANTS_MARKERS.to_string());
  }
  let block = &blocks[index];
  let mut variants: Vec<AtomVariant> = block
    .parts
    .iter()
    .map(|(owner, text)| AtomVariant { owner: owner.clone(), base: owner == BASE_OWNER, present: !text.is_empty(), text: text.clone() })
    .collect();
  variants.sort_by_key(|v| !v.base); // stable: the base first, the sides keep their order
  let ltx_header = match (kind, ltx_atom(atom)) {
    ("ltx", LtxAtom::Key(section, _)) => Some(ltx_header_before(&merged, block.start, &section).unwrap_or_else(|| format!("[{}]", section))),
    _ => None,
  };
  Ok(AtomVariants { atom: atom.to_string(), variants, ltx_header, without_base: base.is_none() })
}

/// The preview of a patch: the fragment checked alone and the file merged with it.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchPreview {
  /// `merged` — `gw_merge` merged the file with the fragment; `noTool`; `noPlan` (no `gw_merge plan`: `reason` — its
  /// `merge_plan::REASON_*`, `error` — the detail; the fragment is checked alone only); `noBase` (the file of the base is not loose:
  /// the engine merges it at the start); `noSides` (fewer than two enabled addons replace the file now); `notASide`
  /// (the targets in `error` do not replace the file: the engine skips the fragment); `notMerged` (the engine does not
  /// merge the file: [`STATE_NOT_MERGED`], `reason` — [`REASON_FILE_RULE`] with the winner of the rule in `error`);
  /// `failed` (`error`).
  pub state: String,
  /// notMerged: [`REASON_FILE_RULE`] | [`REASON_PATCH_FILE`]; noPlan: `merge_plan::REASON_*`.
  pub reason: String,
  /// The status of the merge: `merged` | `merged_lines` | `fallback` | ...
  pub status: String,
  pub unresolved: u64,
  pub conflicts: Vec<AtomConflict>,
  pub error: String,
  /// The conflict of the atom the editor is for: found in the result and how it is decided (`patch` — by the fragment).
  pub atom_found: bool,
  pub atom_resolved_by: String,
  /// The result of a script was compiled by LuaJIT (`--check-lua`).
  pub lua_checked: bool,
  /// `gw_merge check` of the fragment ran; `fragment_error` — what it says ("" — passed).
  pub fragment_checked: bool,
  pub fragment_error: String,
  pub merged: String,
  pub merged_truncated: bool,
}

/// `gw_merge check auto <fragment> --name <file> [--check-lua]`: (ran, the error, "" — ok).
async fn check_fragment(tool: &Path, fragment: &Path, file: &str, lua: bool) -> (bool, String) {
  let mut args: Vec<OsString> = vec!["check".into(), "auto".into(), fragment.into(), "--name".into(), file.into()];
  if lua {
    args.push(check_lua_arg(tool));
  }
  let mut out = match run_tool(tool, &args).await {
    Ok(o) => o,
    Err(e) => return (false, e),
  };
  if lua && lua_missing(&out) {
    args.pop();
    out = match run_tool(tool, &args).await {
      Ok(o) => o,
      Err(e) => return (false, e),
    };
  }
  match out.code {
    Some(0) => (true, String::new()),
    Some(1) => (true, out.stdout.trim().to_string()),
    _ => (false, format!("gw_merge: exit {:?}: {}", out.code, out.stderr.trim().chars().take(500).collect::<String>())),
  }
}

/// Merges `file` with the fragment as the engine does: the sides (with their deltas), the `atom:` rules of the file, the
/// fragment as the side of the patch `patch_id` for `targets` over them; the Lua compiled when LuaJIT is there. The
/// sides and the files not merged come from the plan of the install (`plan`); no plan — the fragment is checked alone
/// and the state is `noPlan`.
#[allow(clippy::too_many_arguments)]
pub async fn preview(
  tool: Option<&Path>,
  base: Option<&Path>,
  file: &str,
  sides: &[MergeSide],
  rules: &[StoredRule],
  patch_id: &str,
  targets: &[String],
  fragment: &str,
  atom: Option<&str>,
  plan: Result<&Plan, &Unavailable>,
) -> PatchPreview {
  let mut view = PatchPreview::default();
  let Some(tool) = tool else {
    view.state = "noTool".to_string();
    return view;
  };
  let failed = |mut view: PatchPreview, error: String| {
    view.state = "failed".to_string();
    view.error = error;
    view
  };
  let work = match WorkDir::new() {
    Ok(w) => w,
    Err(e) => return failed(view, e),
  };
  let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
  let fragment_file = work.0.join(format!("fragment.{}", ext));
  if let Err(e) = std::fs::write(&fragment_file, fragment) {
    return failed(view, e.to_string());
  }
  let lua = kind_of(file) == Some("script");
  let (checked, error) = check_fragment(tool, &fragment_file, file, lua).await;
  view.fragment_checked = checked;
  view.fragment_error = error;
  let name = index_name(file);
  let plan = match plan {
    Ok(plan) => plan,
    Err(u) => {
      view.state = "noPlan".to_string();
      view.reason = u.reason.to_string();
      view.error = u.detail.clone();
      return view;
    }
  };
  // The engine does not merge a file of a `file:` rule (or a patch file): no fragment of it is read
  if let Some((reason, winner)) = not_merged_by_plan(plan, &name) {
    view.state = STATE_NOT_MERGED.to_string();
    view.reason = reason.to_string();
    view.error = winner;
    return view;
  }
  let Some(base) = base else {
    view.state = "noBase".to_string();
    return view;
  };
  if sides.len() < 2 {
    view.state = "noSides".to_string();
    return view;
  }
  // The engine skips the fragment when a target does not replace the file (`not_a_side`); gw_merge would apply it
  let missing: Vec<&str> = targets.iter().filter(|t| !sides.iter().any(|s| s.id == **t)).map(String::as_str).collect();
  if !missing.is_empty() {
    view.state = "notASide".to_string();
    view.error = missing.join(", ");
    return view;
  }
  let call = MergeCall {
    base,
    file,
    sides,
    deltas: true,
    // The `atom:` rules whose winner takes part (the base, a side, the patch), as `PlanContentMerge` passes them:
    // gw_merge would take another winner for the base
    rules: atom_rules_by_plan(plan, rules, file, sides, patch_id),
    patch: Some((patch_id, &fragment_file, targets)),
    markers: false,
    check_lua: lua.then(|| check_lua_arg(tool)),
    out: work.0.join("merged.txt"),
    report: work.0.join("report.json"),
  };
  let (mut merged, report, lua_checked) = match run_merge(tool, call).await {
    Ok(r) => r,
    Err(e) => return failed(view, e),
  };
  view.state = "merged".to_string();
  view.status = report.status;
  view.unresolved = report.unresolved;
  view.error = report.error;
  view.lua_checked = lua_checked;
  if let Some(atom) = atom {
    if let Some(c) = report.conflicts.iter().find(|c| c.atom == atom) {
      view.atom_found = true;
      view.atom_resolved_by = c.resolved_by.clone();
    }
  }
  view.conflicts = report.conflicts;
  for c in view.conflicts.iter_mut() {
    c.unresolved = !matches!(c.resolved_by.as_str(), "player" | "patch");
  }
  if merged.len() > MAX_MERGED_BYTES {
    let mut cut = MAX_MERGED_BYTES;
    while !merged.is_char_boundary(cut) {
      cut -= 1;
    }
    merged.truncate(cut);
    view.merged_truncated = true;
  }
  view.merged = merged;
  view
}

// ---------------------------------------------------------------------------------------------------------------------
// A variant into the fragment

/// An atom of ltx (`LtxSegments.cpp`): `[sec]` (the whole section), `[sec]:parents` (its header), `[sec] key` (a key or
/// an `#include` inside it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LtxAtom {
  Section(String),
  Header(String),
  Key(String, String),
  Other,
}

pub fn ltx_atom(atom: &str) -> LtxAtom {
  let Some(rest) = atom.strip_prefix('[') else { return LtxAtom::Other };
  let Some(close) = rest.find(']') else { return LtxAtom::Other };
  let section = rest[..close].to_string();
  let tail = &rest[close + 1..];
  if tail.is_empty() {
    LtxAtom::Section(section)
  } else if tail == ":parents" {
    LtxAtom::Header(section)
  } else if let Some(key) = tail.strip_prefix(' ').filter(|k| !k.is_empty()) {
    LtxAtom::Key(section, key.to_string())
  } else {
    LtxAtom::Other
  }
}

/// A step of the path of an xml atom: `string[id=ls_header]`, `text`, `btn#2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlStep {
  /// The step as the label has it (the key of the node among its siblings).
  pub label: String,
  pub tag: String,
  pub key: Option<(String, String)>,
  /// `#n`: the n-th node of this key (1 — none).
  pub dup: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlTail {
  /// The node itself.
  Node,
  /// `#text`: the text in the node.
  Text,
  /// `@attr`.
  Attr(String),
}

/// Splits outside the brackets of the keys.
fn split_outside(text: &str, sep: char) -> Vec<&str> {
  let mut out = Vec::new();
  let mut depth = 0i32;
  let mut from = 0;
  for (i, c) in text.char_indices() {
    match c {
      '[' => depth += 1,
      ']' => depth -= 1,
      c if c == sep && depth == 0 => {
        out.push(&text[from..i]);
        from = i + c.len_utf8();
      }
      _ => {}
    }
  }
  out.push(&text[from..]);
  out
}

fn xml_step(label: &str) -> Option<XmlStep> {
  let name_end = label.find(['[', '#']).unwrap_or(label.len());
  let tag = label[..name_end].to_string();
  if tag.is_empty() {
    return None;
  }
  let mut rest = &label[name_end..];
  let mut key = None;
  if rest.starts_with('[') {
    let close = rest.rfind(']')?;
    let (k, v) = rest[1..close].split_once('=')?;
    key = Some((k.to_string(), v.to_string()));
    rest = &rest[close + 1..];
  }
  let dup = match rest.strip_prefix('#') {
    Some(n) => n.parse::<usize>().ok().filter(|n| *n >= 1)?,
    None if rest.is_empty() => 1,
    None => return None,
  };
  Some(XmlStep { label: label.to_string(), tag, key, dup })
}

/// An xml atom (`XmlSegments.cpp`, the labels of `XmlOverrideLabel`): `w/main_wnd/btn[id=x]`, `...@attr`, `...#text`.
/// `#doc` (the text out of the nodes) — `None`.
pub fn xml_label(atom: &str) -> Option<(Vec<XmlStep>, XmlTail)> {
  let mut steps_text = split_outside(atom, '/');
  let last = steps_text.pop()?;
  let (last, tail) = if let Some(node) = last.strip_suffix("#text") {
    (node, XmlTail::Text)
  } else {
    let parts = split_outside(last, '@');
    if parts.len() == 2 {
      (parts[0], XmlTail::Attr(parts[1].to_string()))
    } else {
      (last, XmlTail::Node)
    }
  };
  steps_text.push(last);
  let steps: Option<Vec<XmlStep>> = steps_text.iter().map(|s| xml_step(s)).collect();
  let steps = steps?;
  if let XmlTail::Attr(name) = &tail {
    if name.is_empty() {
      return None;
    }
  }
  Some((steps, tail))
}

/// The key of a Lua atom without the module (`ranks.parse_ranks` of `scripts\ranks.script` -> `parse_ranks`).
pub fn lua_key(file: &str, atom: &str) -> String {
  let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
  let module = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
  atom.strip_prefix(&format!("{}.", module)).unwrap_or(atom).to_string()
}

fn with_newline(text: &str) -> String {
  let mut out = text.to_string();
  if !out.ends_with('\n') {
    out.push('\n');
  }
  out
}

/// `existing` + a blank line + `snippet`.
fn append(existing: &str, snippet: &str) -> String {
  if existing.trim().is_empty() {
    return with_newline(snippet);
  }
  let mut out = with_newline(existing);
  if !out.ends_with("\n\n") {
    out.push('\n');
  }
  out.push_str(&with_newline(snippet));
  out
}

/// (the byte of the start, the byte after the line) of each line.
fn line_spans(text: &str) -> Vec<(usize, usize)> {
  let mut out = Vec::new();
  let mut at = 0;
  for line in text.split_inclusive('\n') {
    out.push((at, at + line.len()));
    at += line.len();
  }
  out
}

fn is_ident_char(c: char) -> bool {
  c.is_ascii_alphanumeric() || c == '_'
}

/// A top level definition of `key` (`function a.b(`, `a.b = function`, `local function f(`, `local f =`) at the start
/// of the line.
fn lua_defines(line: &str, key: &str) -> bool {
  let (local, name) = match key.strip_prefix("local ") {
    Some(n) => (true, n),
    None => (false, key),
  };
  if name.is_empty() || !name.chars().all(|c| is_ident_char(c) || c == '.' || c == ':') {
    return false;
  }
  let call_after = |rest: &str| rest.trim_start().strip_prefix(name).is_some_and(|r| r.trim_start().starts_with('('));
  let assign_after = |rest: &str, function: bool| {
    rest.strip_prefix(name).is_some_and(|r| {
      let r = r.trim_start();
      r.strip_prefix('=').is_some_and(|v| !v.starts_with('=') && (!function || v.trim_start().starts_with("function")))
    })
  };
  if local {
    line.strip_prefix("local function ").is_some_and(call_after) || line.strip_prefix("local ").is_some_and(|r| assign_after(r.trim_start(), false))
  } else {
    line.strip_prefix("function ").is_some_and(call_after) || assign_after(line, true)
  }
}

/// `end` closing a top level definition: at the start of the line, a whole word.
fn lua_closes(line: &str) -> bool {
  line.strip_prefix("end").is_some_and(|r| !r.starts_with(is_ident_char))
}

/// The bytes of the top level definition of `key` in a fragment, with the comment lines right above it: from its line
/// to the first `end` at the start of a line (or its own line when it ends with `end`). `None` — not found so.
fn lua_span(text: &str, key: &str) -> Option<(usize, usize)> {
  let lines = line_spans(text);
  let line = |i: usize| text[lines[i].0..lines[i].1].trim_end_matches(['\r', '\n']);
  let def = (0..lines.len()).find(|&i| lua_defines(line(i), key))?;
  let head = line(def).trim_end();
  let single = head.ends_with(" end") || head.ends_with(")end");
  // `local x = 1`, `x = {`: a value, not a function — its lines go on indented or with the closing bracket (the
  // `end` of the next function is not its end)
  let value = !head.starts_with("function ")
    && !head.starts_with("local function ")
    && !head.split_once('=').is_some_and(|(_, v)| v.trim_start().starts_with("function"));
  let last = if value {
    (def + 1..lines.len()).take_while(|&i| line(i).starts_with([' ', '\t', '}', ')', ']'])).last().unwrap_or(def)
  } else if single {
    def
  } else {
    (def + 1..lines.len()).find(|&i| lua_closes(line(i)))?
  };
  let mut first = def;
  while first > 0 && line(first - 1).starts_with("--") {
    first -= 1;
  }
  Some((lines[first].0, lines[last].1))
}

fn lua_with(file: &str, existing: &str, atom: &str, variant: &str) -> String {
  match lua_span(existing, &lua_key(file, atom)) {
    Some((from, to)) => format!("{}{}{}", &existing[..from], with_newline(variant.trim_start_matches('\n')), &existing[to..]),
    None => append(existing, variant),
  }
}

fn ltx_section_name(line: &str) -> Option<String> {
  let t = line.trim();
  if !t.starts_with('[') {
    return None;
  }
  let close = t.find(']')?;
  Some(t[1..close].trim().to_ascii_lowercase())
}

fn ltx_key_of(line: &str) -> Option<String> {
  let t = line.trim();
  if t.is_empty() || t.starts_with(';') || t.starts_with("//") || t.starts_with('[') {
    return None;
  }
  let t = t.split(';').next().unwrap_or(t);
  let key = t.split('=').next().unwrap_or(t).trim();
  (!key.is_empty()).then(|| key.to_ascii_lowercase())
}

fn ltx_with(existing: &str, atom: &LtxAtom, variant: &str, header: Option<&str>) -> AResult<String> {
  let lines = line_spans(existing);
  let line = |i: usize| &existing[lines[i].0..lines[i].1];
  // (name, the header line, the line after the section)
  let mut sections: Vec<(String, usize, usize)> = Vec::new();
  for i in 0..lines.len() {
    if let Some(name) = ltx_section_name(line(i)) {
      if let Some(last) = sections.last_mut() {
        last.2 = i;
      }
      sections.push((name, i, lines.len()));
    }
  }
  let find = |name: &str| sections.iter().find(|(n, _, _)| n == name).cloned();
  let variant = with_newline(variant.trim_start_matches('\n'));
  let replace = |from: usize, to: usize, with: &str| format!("{}{}{}", &existing[..from], with, &existing[to..]);
  match atom {
    LtxAtom::Key(section, key) => {
      let Some((_, head, end)) = find(&section.to_ascii_lowercase()) else {
        let head = header.map(str::to_string).unwrap_or_else(|| format!("[{}]", section));
        return Ok(append(existing, &format!("{}\n{}", head.trim(), variant)));
      };
      let wanted = key.to_ascii_lowercase();
      if let Some(i) = (head + 1..end).find(|&i| ltx_key_of(line(i)).as_deref() == Some(wanted.as_str())) {
        return Ok(replace(lines[i].0, lines[i].1, &variant));
      }
      let after = (head..end).rev().find(|&i| !line(i).trim().is_empty()).unwrap_or(head);
      let at = lines[after].1;
      let lead = if existing[..at].ends_with('\n') { "" } else { "\n" };
      Ok(format!("{}{}{}{}", &existing[..at], lead, variant, &existing[at..]))
    }
    LtxAtom::Header(section) => match find(&section.to_ascii_lowercase()) {
      Some((_, head, _)) => Ok(replace(lines[head].0, lines[head].1, &variant)),
      None => Ok(append(existing, &variant)),
    },
    LtxAtom::Section(section) => match find(&section.to_ascii_lowercase()) {
      Some(_) => Err(AddonError::new(ERR_ATOM_EXISTS, format!("[{}]", section))),
      None => Ok(append(existing, &variant)),
    },
    LtxAtom::Other => Ok(append(existing, &variant)),
  }
}

/// A node of a fragment, as the lenient scanner of `XmlSegments.cpp` sees it.
#[derive(Debug, Clone)]
struct XmlNode {
  tag: String,
  /// `[id=x]` (else `[name=x]`), `""` — no key.
  key_attr: String,
  /// The key among its siblings as the label has it (`tag[id=x]`, `tag#2`).
  label: String,
  /// The bytes of `<`, after the last attribute (the place of a new one), after `>`, of `</`, after the end.
  start: usize,
  attrs_end: usize,
  open_end: usize,
  close_start: usize,
  end: usize,
  self_close: bool,
  /// (name, the bytes of the attribute with the spaces before it).
  attrs: Vec<(String, usize, usize)>,
  children: Vec<usize>,
}

/// The nodes of an xml text and the top level ones (comments, CDATA, `<? ?>`, `<! >` skipped; an unclosed node is
/// closed by the end tag of its parent or by the end of the text).
fn xml_scan(text: &str) -> (Vec<XmlNode>, Vec<usize>) {
  let b = text.as_bytes();
  let mut nodes: Vec<XmlNode> = Vec::new();
  let mut roots: Vec<usize> = Vec::new();
  let mut stack: Vec<usize> = Vec::new();
  let skip_to = |from: usize, end: &str| text[from..].find(end).map(|p| from + p + end.len()).unwrap_or(text.len());
  let mut i = 0;
  while i < b.len() {
    if b[i] != b'<' {
      i += 1;
      continue;
    }
    let rest = &text[i..];
    if rest.starts_with("<!--") {
      i = skip_to(i, "-->");
      continue;
    }
    if rest.starts_with("<![CDATA[") {
      i = skip_to(i, "]]>");
      continue;
    }
    if rest.starts_with("<?") {
      i = skip_to(i, "?>");
      continue;
    }
    if rest.starts_with("<!") {
      i = skip_to(i, ">");
      continue;
    }
    if rest.starts_with("</") {
      let close = skip_to(i, ">");
      let name = text[i + 2..close.saturating_sub(1).max(i + 2)].trim();
      if let Some(pos) = stack.iter().rposition(|&n| nodes[n].tag == name) {
        for &n in &stack[pos + 1..] {
          nodes[n].close_start = i;
          nodes[n].end = i;
        }
        nodes[stack[pos]].close_start = i;
        nodes[stack[pos]].end = close;
        stack.truncate(pos);
      }
      i = close;
      continue;
    }
    // A start tag: the name, the attributes (quoted values may hold '>'), '>' or '/>'
    let mut j = i + 1;
    while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
      j += 1;
    }
    let tag = text[i + 1..j].to_string();
    if tag.is_empty() {
      i += 1;
      continue;
    }
    let mut attrs: Vec<(String, usize, usize)> = Vec::new();
    let mut values: Vec<(String, String)> = Vec::new();
    let mut attrs_end = j;
    let mut self_close = false;
    loop {
      let ws = j;
      while j < b.len() && b[j].is_ascii_whitespace() {
        j += 1;
      }
      if j >= b.len() {
        break;
      }
      if b[j] == b'>' {
        j += 1;
        break;
      }
      if b[j] == b'/' {
        self_close = text[j..].starts_with("/>");
        j = skip_to(j, ">");
        break;
      }
      let name_start = j;
      while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'=' && b[j] != b'>' && b[j] != b'/' {
        j += 1;
      }
      let name = text[name_start..j].to_string();
      let mut value = String::new();
      let mut k = j;
      while k < b.len() && b[k].is_ascii_whitespace() {
        k += 1;
      }
      if k < b.len() && b[k] == b'=' {
        k += 1;
        while k < b.len() && b[k].is_ascii_whitespace() {
          k += 1;
        }
        if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
          let quote = b[k] as char;
          let close = text[k + 1..].find(quote).map(|p| k + 1 + p).unwrap_or(text.len());
          value = text[(k + 1).min(text.len())..close].to_string();
          j = (close + 1).min(text.len());
        } else {
          let from = k;
          while k < b.len() && !b[k].is_ascii_whitespace() && b[k] != b'>' {
            k += 1;
          }
          value = text[from..k].to_string();
          j = k;
        }
      }
      if name.is_empty() {
        j += 1;
        continue;
      }
      attrs.push((name.clone(), ws, j));
      values.push((name, value));
      attrs_end = j;
    }
    let key_attr = ["id", "name"]
      .iter()
      .find_map(|k| values.iter().find(|(n, _)| n == k).map(|(n, v)| format!("[{}={}]", n, v)))
      .unwrap_or_default();
    let index = nodes.len();
    nodes.push(XmlNode {
      tag,
      key_attr,
      label: String::new(),
      start: i,
      attrs_end,
      open_end: j,
      close_start: j,
      end: j,
      self_close,
      attrs,
      children: Vec::new(),
    });
    match stack.last() {
      Some(&parent) => nodes[parent].children.push(index),
      None => roots.push(index),
    }
    if !self_close {
      stack.push(index);
    }
    i = j;
  }
  for &n in &stack {
    nodes[n].close_start = text.len();
    nodes[n].end = text.len();
  }
  // The keys among the siblings, as `XmlSegments::Node` counts them
  fn label(nodes: &mut [XmlNode], list: &[usize]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut unkeyed: HashMap<String, usize> = HashMap::new();
    for &n in list {
      let key = format!("{}{}", nodes[n].tag, nodes[n].key_attr);
      let count = if nodes[n].key_attr.is_empty() { unkeyed.entry(nodes[n].tag.clone()) } else { seen.entry(key.clone()) }.or_insert(0);
      *count += 1;
      nodes[n].label = if *count > 1 { format!("{}#{}", key, count) } else { key };
      let children = nodes[n].children.clone();
      label(nodes, &children);
    }
  }
  let top = roots.clone();
  label(&mut nodes, &top);
  (nodes, roots)
}

fn xml_open(step: &XmlStep) -> String {
  match &step.key {
    Some((k, v)) if v.contains('"') => format!("<{} {}='{}'>", step.tag, k, v),
    Some((k, v)) => format!("<{} {}=\"{}\">", step.tag, k, v),
    None => format!("<{}>", step.tag),
  }
}

/// The nodes of `steps[i..]` around the variant, indented by their depth; `missing` empty nodes of the same key go
/// before the node of step `i` (its `#n`).
fn xml_wrap(steps: &[XmlStep], i: usize, missing: usize, tail: &XmlTail, variant: &str) -> String {
  let step = &steps[i];
  let indent = "\t".repeat(i);
  let close = format!("</{}>", step.tag);
  let mut out = String::new();
  for _ in 0..missing {
    out.push_str(&format!("{}{}{}\n", indent, xml_open(step), close));
  }
  if i + 1 < steps.len() {
    out.push_str(&format!("{}{}\n", indent, xml_open(step)));
    out.push_str(&xml_wrap(steps, i + 1, steps[i + 1].dup - 1, tail, variant));
    out.push_str(&format!("{}{}\n", indent, close));
    return out;
  }
  match tail {
    XmlTail::Text => out.push_str(&format!("{}{}{}{}\n", indent, xml_open(step), variant.strip_suffix('\n').unwrap_or(variant), close)),
    XmlTail::Node => out.push_str(&format!("{}{}\n", indent, variant.trim())),
    XmlTail::Attr(_) => {
      let open = xml_open(step);
      let attr = variant.trim_end_matches('\n');
      let attr = if attr.starts_with(char::is_whitespace) { attr.to_string() } else { format!(" {}", attr) };
      out.push_str(&format!("{}{}{}>{}\n", indent, &open[..open.len() - 1], attr, close));
    }
  }
  out
}

const XML_DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";

fn xml_with(existing: &str, atom: &str, variant: &str) -> AResult<String> {
  let (steps, tail) = xml_label(atom).ok_or_else(|| AddonError::new(ERR_ATOM, atom.to_string()))?;
  if existing.trim().is_empty() {
    return Ok(format!("{}{}", XML_DECLARATION, xml_wrap(&steps, 0, steps[0].dup - 1, &tail, variant)));
  }
  let (nodes, roots) = xml_scan(existing);
  let mut list = roots;
  let mut parent: Option<usize> = None;
  let mut level = 0;
  while level < steps.len() {
    match list.iter().find(|&&n| nodes[n].label == steps[level].label) {
      Some(&n) => {
        parent = Some(n);
        list = nodes[n].children.clone();
        level += 1;
      }
      None => break,
    }
  }
  if level == steps.len() {
    let node = &nodes[parent.expect("matched")];
    return match &tail {
      XmlTail::Node => Ok(format!("{}{}{}", &existing[..node.start], variant.trim(), &existing[node.end..])),
      XmlTail::Text if node.self_close => {
        let slash = existing[..node.open_end].rfind('/').unwrap_or(node.open_end);
        let text = variant.strip_suffix('\n').unwrap_or(variant);
        Ok(format!("{}>{}</{}>{}", &existing[..slash], text, node.tag, &existing[node.open_end..]))
      }
      XmlTail::Text if node.children.is_empty() => {
        let text = variant.strip_suffix('\n').unwrap_or(variant);
        Ok(format!("{}{}{}", &existing[..node.open_end], text, &existing[node.close_start..]))
      }
      XmlTail::Text => Err(AddonError::new(ERR_ATOM_EXISTS, atom.to_string())),
      XmlTail::Attr(name) => {
        let attr = variant.trim_end_matches('\n');
        let attr = if attr.starts_with(char::is_whitespace) { attr.to_string() } else { format!(" {}", attr) };
        match node.attrs.iter().find(|(n, _, _)| n == name) {
          Some((_, from, to)) => Ok(format!("{}{}{}", &existing[..*from], attr, &existing[*to..])),
          None => Ok(format!("{}{}{}", &existing[..node.attrs_end], attr, &existing[node.attrs_end..])),
        }
      }
    };
  }
  // The node of step `level` is not there: the rest goes into its parent, after the nodes of its key it has
  let step = &steps[level];
  let base_key = format!("{}{}", step.tag, step.key.as_ref().map(|(k, v)| format!("[{}={}]", k, v)).unwrap_or_default());
  let have = list.iter().filter(|&&n| format!("{}{}", nodes[n].tag, nodes[n].key_attr) == base_key).count();
  let snippet = xml_wrap(&steps, level, (step.dup - 1).saturating_sub(have), &tail, variant);
  match parent {
    None => Ok(append(existing, &snippet)),
    Some(p) if nodes[p].self_close => {
      let node = &nodes[p];
      let slash = existing[..node.open_end].rfind('/').unwrap_or(node.open_end);
      let indent = "\t".repeat(level - 1);
      Ok(format!("{}>\n{}{}</{}>{}", existing[..slash].trim_end(), snippet, indent, node.tag, &existing[node.open_end..]))
    }
    Some(p) => {
      let at = nodes[p].close_start;
      let lead = if existing[..at].ends_with('\n') { "" } else { "\n" };
      let indent = "\t".repeat(level - 1);
      let line_start = existing[..at].rfind('\n').map(|n| n + 1).unwrap_or(0);
      // `</tag>` alone on its line (after its indent): the snippet goes before that line
      if existing[line_start..at].trim().is_empty() {
        return Ok(format!("{}{}{}", &existing[..line_start], snippet, &existing[line_start..]));
      }
      Ok(format!("{}{}{}{}{}", &existing[..at], lead, snippet, indent, &existing[at..]))
    }
  }
}

/// `existing` (the fragment of `file` in the editor) with the variant of `atom` (the text of a side between the
/// markers) in its place: a fragment holds whole atoms in the syntax of the file —
/// - script: the definition as is (a definition of the same name at the start of a line is replaced, else added);
/// - ltx: a key under the header of its section (`ltx_header` — with its parents; a key of the same name replaced),
///   a header, a whole section;
/// - xml: the node, the text or the attribute inside the nodes of its path (`[id=...]` keys; the nodes the fragment
///   has already are reused).
pub fn with_atom(file: &str, existing: &str, atom: &str, variant: &str, ltx_header: Option<&str>) -> AResult<String> {
  let (_, _, kind) = checked_file(file)?;
  if variant.len() > MAX_FRAGMENT_BYTES || existing.len() > MAX_FRAGMENT_BYTES {
    return Err(AddonError::new(ERR_EMPTY, format!("{}: too big", file)));
  }
  match kind {
    "script" => Ok(lua_with(file, existing, atom, variant)),
    "ltx" => ltx_with(existing, &ltx_atom(atom), variant, ltx_header),
    _ => xml_with(existing, atom, variant),
  }
}

#[cfg(test)]
#[path = "merge_patch_tests.rs"]
mod tests;
