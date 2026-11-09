//! The decisions of the merge and of the conflicts of the files from `gw_merge plan` (00-roadmap.md §5а decision 63,
//! reviews/2026-11-06-review.md §4.2 #2): the layers, the sides of each file, the `[private]` / `@...` / hidden /
//! `mod_*` files, the `pair:` / `file:` / `atom:` rules with the selection of the engine, the compatibility patches and
//! the delta of each addon — the code of the engine (`xray-16/src/xrCore/ContentMerge/Plan.h`, the same as
//! `addon_merge.cpp` / `addon_content.cpp`) run over the folders by `xray-16/src/utils/gw_merge/main.cpp` `CmdPlan`.
//! The launcher reads its JSON (`plan_format` 1) instead of porting the rules.
//!
//! What the launcher passes:
//! - the base: `--base <$game_data$>` when the base lies loose (a game folder of development: `configs\system.ltx`
//!   loose) — the merges can then be predicted (`--merge`); else `--base-list <$logs$\addons_base_files.txt>` the
//!   engine writes (a player: the base in `database\*.db`, the files known, their texts not: `no_base_text`); else no
//!   plan;
//! - the stack: `--addon <dir>` for each addon the last start of the engine made active, in the order of
//!   `addons_report.json`, when the report agrees with the install (`appdata\addons.ltx` not changed since the build
//!   the report shows, each enabled addon in it with its version, each active one enabled); otherwise `--list
//!   --addons-dir --game-root` (the states as `gw_merge` approximates them);
//! - the rules: a copy of `appdata\addons.ltx` with `[conflicts]` replaced by the lines the caller passes (the slots,
//!   the list as they are);
//! - `--all-files` for the editor of the patches: a record of every text file the layers serve, so the sides of a file
//!   and the files not merged come from the records alone (no guess by the names in the launcher).
//!
//! A plan of another `plan_format` or of a `revision` before [`MIN_REVISION`] is taken as one of a too old tool.
//!
//! `gw_merge.exe` ships with the game beside the engine (`<game>\bin\gw_merge.exe`, 00-roadmap.md §5а decision 63 п.4):
//! the launcher has no ports of these rules. Not available (no `gw_merge`, one without the command `plan` or of
//! another `plan_format`, no base — the game was never started on a player's install, an error): the callers decide
//! nothing and show the reason ([`Unavailable`]: `unavailable`, `unavailableReason`, `unavailableDetail` of their
//! views).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::addon_install::{self as inst, AddonsContext, Installation};
use super::addon_slots;
use super::merge_report::{self, AtomConflict, RebaseConflict, ReportAddon};

/// The format of the plan this launcher reads (`kPlanFormat` of gw_merge): another one — the tool is taken as too old
/// (or too new): no plan.
pub const PLAN_FORMAT: u64 = 1;
/// The oldest revision of the results of `gw_merge` (`kResultRevision`: `revision` of its plan and of `gw_merge
/// version`) the launcher takes: an older tool merges otherwise than the engine of today (revision 3: the gaps of
/// LTX / XML, the adjacent edits) — its plan is refused as [`REASON_TOO_OLD`]. The same minimum as
/// `GlobalWar/utils/addons_snapshot/gwmerge.py` `MIN_REVISION`.
pub const MIN_REVISION: u64 = 3;
/// `<$logs$>\addons_base_files.txt`: the files of the base the engine writes when it builds the stack
/// (addon_content.cpp `WriteContentBaseFiles`).
pub const BASE_FILES_NAME: &str = "addons_base_files.txt";
/// How long one `gw_merge plan` may run (with `--merge` it merges every planned file).
const PLAN_TIMEOUT: Duration = Duration::from_secs(180);
/// How long `gw_merge version` may run (it prints three numbers).
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// Why there is no plan ([`Unavailable::reason`]).
pub const REASON_NO_TOOL: &str = "noTool";
/// `gw_merge` has no command `plan` (or its options), or writes another `plan_format`.
pub const REASON_TOO_OLD: &str = "tooOld";
/// No loose base and no `addons_base_files.txt` (the game has not been started yet).
pub const REASON_NO_BASE: &str = "noBase";
pub const REASON_FAILED: &str = "failed";

/// The plan could not be made: the callers show the reason and decide nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
  /// [`REASON_NO_TOOL`] | [`REASON_TOO_OLD`] | [`REASON_NO_BASE`] | [`REASON_FAILED`].
  pub reason: &'static str,
  pub detail: String,
}

impl Unavailable {
  fn new(reason: &'static str, detail: impl Into<String>) -> Self {
    Unavailable { reason, detail: detail.into() }
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The JSON of `gw_merge plan` (plan_format 1). Unknown members are skipped, missing ones take their defaults.

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Plan {
  pub plan_format: u64,
  pub algorithm: String,
  pub revision: u64,
  /// `windows` | `posix`: the case of the names.
  pub case: String,
  pub base: String,
  /// `folder` | `snapshot` | `list`.
  pub base_source: String,
  pub game_tag: String,
  /// `--merge` was given: `files[].result` is there for the merged files.
  pub merged: bool,
  /// `--all-files` was given: `files[]` has a record of every text file a layer of an addon serves.
  pub all_files: bool,
  pub guessed_addons: Vec<String>,
  pub approximations: Vec<String>,
  pub warnings: Vec<String>,
  pub addons: Vec<PlanAddon>,
  pub layers: Vec<PlanLayer>,
  pub rules: Vec<PlanRule>,
  pub files: Vec<PlanFile>,
  pub conflicts: Vec<PlanConflict>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanAddon {
  pub id: String,
  /// The folder, with the trailing separator.
  pub dir: String,
  #[serde(rename = "type")]
  pub type_name: String,
  pub enabled: bool,
  pub active: bool,
  pub reason: String,
  pub load_after: Vec<String>,
  pub depends: Vec<String>,
  pub patches: Vec<String>,
  pub game_version: String,
  /// `[private]` as written.
  pub private: Vec<String>,
  pub guessed: bool,
  /// The delta the engine reads (`<dir>\.gw_merge\delta.json`); `None` — none.
  pub delta: Option<PlanDelta>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanDelta {
  /// Relative to the folder of the addon (`.gw_merge\delta.json`).
  pub file: String,
  /// Not used at all (broken, another version of the parse).
  pub stale: bool,
  pub error: String,
  pub algo: String,
  pub game: String,
  /// vpath -> why its entry does not agree with the format.
  pub inconsistent: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanLayer {
  /// `addon:<id>`, `slot:<slot>:<id>`, `level_pack:<id>`.
  pub id: String,
  pub owner: String,
  pub folder: String,
  pub pack: bool,
  /// The files a `file:` rule took from the layer.
  pub yielded: Vec<String>,
}

/// The status of a rule of `[conflicts]` (`kind`: `pair` | `file` | `atom`; `target`: the loser, the file,
/// `<file>|<atom>`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanRule {
  pub kind: String,
  pub winner: String,
  pub target: String,
  pub applied: bool,
  pub note: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanFile {
  /// The index name (`scripts\ranks.script`, lower case on Windows).
  pub file: String,
  pub kind: String,
  /// The engine merges the file (`MergePlanned`); else `status` is `skipped` (`note` says why).
  pub merge: bool,
  /// One addon replaces it (for its delta or an `atom:` rule).
  pub alone: bool,
  /// `--all-files`: a file the merge plans nothing for (`status` `skipped`, the side that serves it; `note` — the one a
  /// record of the merge would have, else `one_addon`). A file no layer serves (`[private]`, given up by a `file:` rule,
  /// under `@...`, hidden) has no record at all.
  pub extra: bool,
  /// With `--merge`: `merged` | `merged_lines` | `single` | `unchanged` | `fallback` | `skipped`; without: `skipped`
  /// or empty.
  pub status: String,
  /// skipped: `file_rule`, `pack`, `no_base`, `no_base_text`, `patch_file`, `read_error`, `one_addon`.
  pub note: String,
  pub error: String,
  pub base_sha256: String,
  pub sides: Vec<PlanSide>,
  pub patches: Vec<PlanPatch>,
  /// The `atom:` rules the engine passes to the merge (their winner takes part).
  pub rules: Vec<PlanAtomRule>,
  /// `--merge` and `merge`.
  pub result: Option<PlanResult>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanSide {
  pub addon: String,
  pub layer: String,
  /// The file of the side on disk.
  pub path: String,
  /// `base` | `delta:<tag>` | `current_base_guessed` | `stale_delta`.
  pub ancestor: String,
  pub ancestor_note: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanPatch {
  pub id: String,
  pub targets: Vec<String>,
  /// `applied` | `stale` | `skipped`.
  pub status: String,
  pub note: String,
  pub stale_targets: Vec<String>,
  pub resolved: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanAtomRule {
  pub atom: String,
  pub winner: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanResult {
  pub served: bool,
  pub text_sha256: String,
  pub changed: Vec<String>,
  pub atoms_merged: u64,
  pub adjacent: u64,
  pub unresolved: u64,
  pub rules_applied: Vec<String>,
  pub rules_changed: bool,
  pub conflicts: Vec<PlanAtomConflict>,
  pub rebase_conflicts: Vec<RebaseConflict>,
}

/// A conflict of an atom of the plan (`stale` — decided by a stale compatibility patch: unresolved).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanAtomConflict {
  pub atom: String,
  pub addons: Vec<String>,
  pub winner: String,
  pub resolved_by: String,
  pub lost: Vec<String>,
  pub base_line: u64,
  pub stale: bool,
}

impl PlanAtomConflict {
  /// As the report of the engine names it (`patch_stale`).
  pub fn to_report(&self) -> AtomConflict {
    AtomConflict {
      atom: self.atom.clone(),
      addons: self.addons.clone(),
      winner: self.winner.clone(),
      resolved_by: self.resolved_by.clone(),
      lost: self.lost.clone(),
      base_line: self.base_line,
      patch_stale: self.stale,
      player_winner: None,
      unresolved: false,
    }
  }
}

/// A file the layers of two addons give (or one a `file:` rule took from a layer).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlanConflict {
  pub file: String,
  pub text: bool,
  /// The layers that give it, bottom up, and their owners.
  pub layers: Vec<String>,
  pub owners: Vec<String>,
  /// The layer that serves it, `addons_merged` (the merge serves it), `base`, `none`.
  pub winner: String,
  /// `merge`, `player`, `pack`, `slot`, `pair`, `load_after`, `order`.
  pub resolved_by: String,
  pub note: String,
  /// `false` — the merge was not run (no `--merge`, or no text of the base): it is taken to serve.
  pub merge_checked: Option<bool>,
  /// `merge`: the layer that serves the file when the merged text does not hold, and why (a newer `gw_merge`).
  pub fallback_winner: String,
  pub fallback_resolved_by: String,
}

impl Plan {
  /// The record of the file `name` (any separator; the case of the plan).
  pub fn file(&self, name: &str) -> Option<&PlanFile> {
    let name = self.name_of(name);
    self.files.iter().find(|f| f.file == name)
  }

  pub fn addon(&self, id: &str) -> Option<&PlanAddon> {
    self.addons.iter().find(|a| a.id == id)
  }

  /// The owner of a layer id; `None` — no such layer.
  pub fn layer_owner(&self, layer: &str) -> Option<&str> {
    self.layers.iter().find(|l| l.id == layer).map(|l| l.owner.as_str())
  }

  /// A name as the plan spells it: `\`, ASCII lower case when the plan is of the Windows index.
  pub fn name_of(&self, name: &str) -> String {
    let name = name.trim().replace('/', "\\");
    if self.case == "posix" {
      name
    } else {
      name.to_ascii_lowercase()
    }
  }

  /// The winner of the `file:` rule of `name` (as the plan read `[conflicts]`).
  pub fn file_rule_winner(&self, name: &str) -> Option<String> {
    let name = self.name_of(name);
    self.rules.iter().find(|r| r.kind == "file" && r.target == name).map(|r| r.winner.clone())
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// What the launcher passes

/// The base of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanBase {
  /// `--base <folder>`: the base lies loose, its texts are there.
  Folder(PathBuf),
  /// `--base-list <addons_base_files.txt>`: the files only.
  List(PathBuf),
}

/// The addons of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanStack {
  /// `--addon <dir>` each, in the order of the engine (the active addons of `addons_report.json`).
  Addons(Vec<PathBuf>),
  /// `--list <list> --addons-dir <dir> --game-root <root>`: `gw_merge` reads the states from the list.
  Listed,
}

/// The base loose in `$game_data$`: its root config `configs\system.ltx` lies there (a game folder of development).
pub fn loose_base(game_data: Option<&Path>) -> bool {
  game_data.is_some_and(|d| d.join("configs").join("system.ltx").is_file())
}

/// The base for the plan: `game_data` when the base lies loose there, else the list of the engine when it is there,
/// else none. A folder without `configs\system.ltx` is not a base: the base of a player lies in `database\*.db`, the
/// few loose files of `gamedata\` would make every other file "not in the base" (`no_base`: not merged, the order
/// decides) while the engine merges it — until the game writes the list there is no plan (`noBase`).
pub fn plan_base(game_data: Option<&Path>, base_list: Option<&Path>) -> Option<PlanBase> {
  if let Some(dir) = game_data.filter(|_| loose_base(game_data)) {
    return Some(PlanBase::Folder(dir.to_path_buf()));
  }
  base_list.filter(|p| p.is_file()).map(|list| PlanBase::List(list.to_path_buf()))
}

/// The stack of the last start when the report agrees with the install: each enabled addon (with a manifest) is in
/// the report with its version, each addon the report has active is enabled — the active ones, in the order of the
/// report (the load order of the engine). `None` — no report, or the install changed since.
pub fn report_stack(installed: &Installation, report: &[ReportAddon]) -> Option<Vec<PathBuf>> {
  if report.is_empty() {
    return None;
  }
  let enabled: Vec<&inst::InstalledAddon> = installed.addons.iter().filter(|a| a.enabled && a.manifest.is_some()).collect();
  for a in &enabled {
    let r = report.iter().find(|r| r.id == a.id)?;
    if r.version != a.version().unwrap_or_default() {
      return None;
    }
  }
  let mut dirs = Vec::new();
  for r in report.iter().filter(|r| r.state == "active") {
    dirs.push(enabled.iter().find(|a| a.id == r.id)?.dir.clone());
  }
  // No active addon: `gw_merge plan` needs `--addon` or `--addons-dir` (the list gives the same empty stack)
  (!dirs.is_empty()).then_some(dirs)
}

/// `appdata\addons.ltx` with its `[conflicts]` replaced by `lines` (key = value each), the rest as it is: the plan
/// reads the rules the caller passes.
pub fn list_with_rules(list: Option<&[u8]>, lines: &[(String, String)]) -> String {
  let bytes = list.unwrap_or_default();
  let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
  let text = String::from_utf8_lossy(bytes);
  let mut out = String::new();
  let mut in_conflicts = false;
  for line in text.lines() {
    let t = line.trim();
    if t.starts_with('[') {
      let name = t[1..].split(']').next().unwrap_or_default().trim();
      in_conflicts = name.eq_ignore_ascii_case("conflicts");
    }
    if in_conflicts || (line.is_empty() && out.is_empty()) {
      continue;
    }
    out.push_str(line.trim_end_matches('\r'));
    out.push('\n');
  }
  if !lines.is_empty() {
    out.push_str("\n[conflicts]\n");
    for (key, value) in lines {
      out.push_str(&format!("{} = {}\n", key, value));
    }
  }
  out
}

/// One run of `gw_merge plan`.
#[derive(Debug, Clone)]
pub struct PlanRequest {
  pub base: PlanBase,
  pub stack: PlanStack,
  /// The list the plan reads ([`list_with_rules`]).
  pub list: PathBuf,
  pub addons_dir: PathBuf,
  pub game_root: PathBuf,
  /// `--merge` (only with a base folder: a list has no texts).
  pub merge: bool,
  /// `--all-files`: a record of every text file the layers serve (the editor of the patches decides the sides of any
  /// file by the plan alone, [`Plan::file`]).
  pub all_files: bool,
}

/// The arguments of `gw_merge plan` (the JSON on stdout).
pub fn plan_args(req: &PlanRequest, check_lua: Option<OsString>) -> Vec<OsString> {
  let mut args: Vec<OsString> = vec!["plan".into()];
  match &req.base {
    PlanBase::Folder(dir) => {
      args.push("--base".into());
      args.push(dir.into());
    }
    PlanBase::List(list) => {
      args.push("--base-list".into());
      args.push(list.into());
    }
  }
  match &req.stack {
    PlanStack::Addons(dirs) => {
      for dir in dirs {
        args.push("--addon".into());
        args.push(dir.into());
      }
    }
    PlanStack::Listed => {
      args.push("--addons-dir".into());
      args.push(req.addons_dir.clone().into());
      args.push("--game-root".into());
      args.push(req.game_root.clone().into());
    }
  }
  args.push("--list".into());
  args.push(req.list.clone().into());
  if req.all_files {
    args.push("--all-files".into());
  }
  if req.merge && matches!(req.base, PlanBase::Folder(_)) {
    args.push("--merge".into());
    if let Some(lua) = check_lua {
      args.push(lua);
    }
  }
  args.push("-o".into());
  args.push("-".into());
  args
}

struct Output {
  code: Option<i32>,
  stdout: Vec<u8>,
  stderr: String,
}

async fn run(tool: &Path, args: &[OsString], limit: Duration) -> Result<Output, Unavailable> {
  let mut cmd = tokio::process::Command::new(tool);
  cmd.args(args);
  cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
  cmd.kill_on_drop(true);
  #[cfg(windows)]
  cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
  match tokio::time::timeout(limit, cmd.output()).await {
    Err(_) => {
      let command = args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
      Err(Unavailable::new(REASON_FAILED, format!("gw_merge {}: more than {} s", command, limit.as_secs())))
    }
    Ok(Err(e)) => Err(Unavailable::new(REASON_FAILED, format!("gw_merge: {}", e))),
    Ok(Ok(o)) => Ok(Output { code: o.status.code(), stdout: o.stdout, stderr: String::from_utf8_lossy(&o.stderr).into_owned() }),
  }
}

/// A `gw_merge` before the command `plan` prints its usage for it (no `gw_merge plan` line in it); one before an option
/// of it refuses the option.
fn too_old(out: &Output) -> bool {
  out.code == Some(2) && ((out.stderr.contains("usage:") && !out.stderr.contains("gw_merge plan")) || out.stderr.contains("unknown option"))
}

/// The JSON of a plan: `plan_format` [`PLAN_FORMAT`], `revision` [`MIN_REVISION`] or newer (else
/// [`REASON_TOO_OLD`]).
pub fn parse_plan(bytes: &[u8]) -> Result<Plan, Unavailable> {
  let plan: Plan = serde_json::from_slice(bytes).map_err(|e| Unavailable::new(REASON_FAILED, format!("gw_merge plan: {}", e)))?;
  if plan.plan_format != PLAN_FORMAT {
    return Err(Unavailable::new(REASON_TOO_OLD, format!("plan_format {}, the launcher reads {}", plan.plan_format, PLAN_FORMAT)));
  }
  if plan.revision < MIN_REVISION {
    return Err(Unavailable::new(REASON_TOO_OLD, format!("revision {}, the launcher needs {} or newer", plan.revision, MIN_REVISION)));
  }
  Ok(plan)
}

/// Runs `gw_merge plan` (the LuaJIT check of the merged scripts as the engine does it when LuaJIT is beside the tool; a
/// missing LuaJIT — again without it).
pub async fn run_plan(tool: &Path, req: &PlanRequest) -> Result<Plan, Unavailable> {
  let lua = req.merge.then(|| super::merge_patch::check_lua_arg(tool));
  let mut out = run(tool, &plan_args(req, lua.clone()), PLAN_TIMEOUT).await?;
  if lua.is_some() && out.code == Some(2) && out.stderr.contains("--check-lua") {
    out = run(tool, &plan_args(req, None), PLAN_TIMEOUT).await?;
  }
  if too_old(&out) {
    return Err(Unavailable::new(REASON_TOO_OLD, out.stderr.trim().lines().next().unwrap_or_default().to_string()));
  }
  if out.code != Some(0) {
    let text: String = out.stderr.trim().chars().take(500).collect();
    return Err(Unavailable::new(REASON_FAILED, format!("gw_merge plan: exit {:?}: {}", out.code, text)));
  }
  parse_plan(&out.stdout)
}

/// Where the plan of an install looks: the loose base (`game_data`), the list of the base and the report of the last
/// start (from the layout of the version; none in a bare context).
#[derive(Debug, Clone, Default)]
pub struct PlanSources {
  pub game_data: Option<PathBuf>,
  pub base_list: Option<PathBuf>,
  pub report: Vec<ReportAddon>,
}

impl PlanSources {
  pub fn of(ctx: &AddonsContext, game_data: Option<&Path>) -> Self {
    let (base_list, report) = match ctx.layout.as_ref() {
      // The report only while the list is the one of its start (a reorder, an enable, a rule since: the list decides)
      Some(layout) => (Some(addon_slots::app_paths(layout).1.join(BASE_FILES_NAME)), merge_report::read_report_addons_unchanged(layout)),
      None => (None, Vec::new()),
    };
    PlanSources { game_data: game_data.map(Path::to_path_buf), base_list, report }
  }
}

/// A temporary folder of a plan (its list), removed with it.
struct WorkDir(PathBuf);

impl Drop for WorkDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

/// The plan of the install: `lines` — the lines of `[conflicts]` it decides by; `merge` — predict the merges (a loose
/// base only); `all_files` — a record of every text file the layers serve (`--all-files`: the editor of the patches
/// takes the sides and the files not merged from the records only). Blocking work (the scan, the list) runs off the
/// async runtime.
pub async fn plan_of(
  ctx: &AddonsContext,
  lines: &[(String, String)],
  tool: Option<&Path>,
  game_data: Option<&Path>,
  merge: bool,
  all_files: bool,
) -> Result<Plan, Unavailable> {
  let Some(tool) = tool else { return Err(Unavailable::new(REASON_NO_TOOL, "")) };
  let task_ctx = ctx.clone();
  let task_lines = lines.to_vec();
  let game_data = game_data.map(Path::to_path_buf);
  let prepared = tokio::task::spawn_blocking(move || -> Result<(WorkDir, PlanRequest), Unavailable> {
    let sources = PlanSources::of(&task_ctx, game_data.as_deref());
    let base = plan_base(sources.game_data.as_deref(), sources.base_list.as_deref())
      .ok_or_else(|| Unavailable::new(REASON_NO_BASE, "no loose base and no addons_base_files.txt"))?;
    let installed = inst::scan(&task_ctx);
    let stack = report_stack(&installed, &sources.report).map(PlanStack::Addons).unwrap_or(PlanStack::Listed);
    let work = WorkDir(std::env::temp_dir().join(format!("gw_merge_plan_{}_{}", std::process::id(), uuid::Uuid::new_v4().simple())));
    std::fs::create_dir_all(&work.0).map_err(|e| Unavailable::new(REASON_FAILED, format!("{}: {}", work.0.display(), e)))?;
    let list = work.0.join("addons.ltx");
    let original = std::fs::read(&task_ctx.paths.addons_ltx).ok();
    std::fs::write(&list, list_with_rules(original.as_deref(), &task_lines)).map_err(|e| Unavailable::new(REASON_FAILED, format!("{}: {}", list.display(), e)))?;
    let request = PlanRequest {
      base,
      stack,
      list,
      addons_dir: task_ctx.paths.addons_dir.clone(),
      game_root: task_ctx.paths.game_root.clone(),
      merge,
      all_files,
    };
    Ok((work, request))
  })
  .await
  .map_err(|e| Unavailable::new(REASON_FAILED, e.to_string()))?;
  let (work, request) = prepared?;
  let plan = run_plan(tool, &request).await;
  drop(work);
  if let Err(u) = &plan {
    log::info!("merge: no gw_merge plan ({}: {}): the conflicts and the merges are not known", u.reason, u.detail);
  }
  plan
}

// ---------------------------------------------------------------------------------------------------------------------
// gw_merge version

/// `gw_merge version` (`{"algorithm": "gw-merge/2", "revision": 3, "delta_format": 1}`): the version of the parse (the
/// `algo` of the deltas) and of the results of the library the tool is built of — the engine beside it is built of the
/// same sources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolVersion {
  pub algorithm: String,
  /// `None` — not there or not a number.
  pub revision: Option<u64>,
}

/// The output of `gw_merge version`; `None` — not a JSON object with a non-empty `algorithm`. `revision` is read
/// leniently: a number, an integral float, or a text starting with digits (`"3"`, `"3.1"`).
pub fn parse_tool_version(bytes: &[u8]) -> Option<ToolVersion> {
  let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
  let object = value.as_object()?;
  let algorithm = object.get("algorithm")?.as_str()?.trim().to_string();
  if algorithm.is_empty() {
    return None;
  }
  let revision = match object.get("revision") {
    Some(serde_json::Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f <= u64::MAX as f64).map(|f| f as u64)),
    Some(serde_json::Value::String(s)) => {
      let digits: String = s.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
      digits.parse().ok()
    }
    _ => None,
  };
  Some(ToolVersion { algorithm, revision })
}

/// Runs `gw_merge version`; `None` — the tool does not run, has no such command (an old one) or prints no version.
pub async fn tool_version(tool: &Path) -> Option<ToolVersion> {
  let out = run(tool, &["version".into()], VERSION_TIMEOUT).await.ok()?;
  if out.code != Some(0) {
    return None;
  }
  parse_tool_version(&out.stdout)
}

/// The versions already asked, by the tool and its size and time (one `gw_merge version` per build of the tool).
static TOOL_VERSIONS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<(PathBuf, u64, Option<std::time::SystemTime>), Option<ToolVersion>>>> =
  std::sync::LazyLock::new(Default::default);

/// [`tool_version`], asked once per build of the tool.
pub async fn tool_version_cached(tool: &Path) -> Option<ToolVersion> {
  let meta = std::fs::metadata(tool).ok()?;
  let key = (tool.to_path_buf(), meta.len(), meta.modified().ok());
  let known = crate::utils::locks::lock(&TOOL_VERSIONS).get(&key).cloned();
  if let Some(known) = known {
    return known;
  }
  let version = tool_version(tool).await;
  crate::utils::locks::lock(&TOOL_VERSIONS).insert(key, version.clone());
  version
}

/// The `algo` of the deltas the engine applies: the one it wrote into the report of its last start (`reported`), else
/// the one of the `gw_merge` beside it (`gw_merge version`: the same library), else the constant of the launcher
/// ([`super::merge_delta::ENGINE_ALGO`], the last resort: no report and no `gw_merge`).
pub async fn engine_algo_with_tool(reported: Option<String>, tool: Option<&Path>) -> String {
  if let Some(algo) = reported {
    return algo;
  }
  if let Some(tool) = tool {
    if let Some(version) = tool_version_cached(tool).await {
      return version.algorithm;
    }
  }
  super::merge_delta::ENGINE_ALGO.to_string()
}

#[cfg(test)]
#[path = "merge_plan_tests.rs"]
mod tests;
