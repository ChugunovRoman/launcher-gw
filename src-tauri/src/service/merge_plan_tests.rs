//! Tests of `merge_plan`: what the launcher passes to `gw_merge plan`, how it reads the plan (a fixture of the JSON) and
//! what the views say without one (00-roadmap.md §5а decision 63 п.4: `gw_merge.exe` ships with the game, the launcher
//! has no ports of the rules). The tests of the real tool need a `gw_merge` built from the current sources
//! (`GW_MERGE_TOOL=<path>`, `cmake -S xray-16/src/utils/gw_merge`) and, for the fixtures, the test addons of the workspace
//! (`GlobalWar\addons\tests`, the loose base `GlobalWar\gamedata`); without them they are skipped. Their assertions are
//! structural: the merges themselves (xrCore/ContentMerge) may change.

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::service::addon_conflicts::{self, ConflictsView};
use crate::service::addon_slots::AddonPaths;
use crate::service::merge_patch as mp;

fn temp(name: &str) -> PathBuf {
  static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
  let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("gw_merge_plan_test_{}_{}_{}", name, std::process::id(), n));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap();
  dir
}

fn write(path: &Path, bytes: &[u8]) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, bytes).unwrap();
}

fn lines(list: &[(&str, &str)]) -> Vec<(String, String)> {
  list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn context(root: &Path) -> AddonsContext {
  AddonsContext {
    paths: AddonPaths {
      game_root: root.to_path_buf(),
      addons_dir: root.join("addons"),
      addons_ltx: root.join("appdata").join("addons.ltx"),
      addons_data: root.join("appdata").join("addons"),
    },
    layout: None,
    engine_api: crate::service::addon_catalog::parse_api("0.1.0"),
    game_release: Some(crate::service::addon_catalog::GameRelease { tag: "Global-War-Dev".into(), ..Default::default() }),
    first_party: Some(Vec::new()),
    dev_first_party: Vec::new(),
    first_party_plugins: HashMap::new(),
    engine_algo: crate::service::merge_delta::ENGINE_ALGO.to_string(),
    allow_beta: false,
    cache_dir: root.join("cache"),
    catalog_cache_dir: root.join("catalog-cache"),
    cache_limit_bytes: u64::MAX,
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Without gw_merge

#[test]
fn the_rules_the_caller_passes_replace_conflicts_of_the_list() {
  let list = b"\xEF\xBB\xBF[addons]\r\n[addon.a]\r\nenabled = true\r\n\r\n[conflicts]\r\npair:a = b\r\nfile:x.ltx = a\r\n[slots]\r\nui.main_menu = a\r\n";
  let text = list_with_rules(Some(list), &lines(&[("atom:configs\\x.ltx|[s] k", "core")]));
  assert_eq!(text, "[addons]\n[addon.a]\nenabled = true\n\n[slots]\nui.main_menu = a\n\n[conflicts]\natom:configs\\x.ltx|[s] k = core\n");
  // No list: the rules alone (gw_merge scans the folders then, as the engine)
  assert_eq!(list_with_rules(None, &lines(&[("pair:a", "b")])), "\n[conflicts]\npair:a = b\n");
  assert_eq!(list_with_rules(None, &[]), "");
}

#[test]
fn the_base_and_the_stack_of_the_plan() {
  let root = temp("base");
  let game_data = root.join("gamedata");
  let list = root.join("logs").join(BASE_FILES_NAME);
  // Nothing: no plan
  assert_eq!(plan_base(Some(&game_data), Some(&list)), None);
  // The list of the engine (a player: the base in archives, a few loose files)
  write(&game_data.join("configs").join("misc").join("fix.ltx"), b"");
  write(&list, b"# gw_base_files 1\nconfigs\\system.ltx\n");
  assert_eq!(plan_base(Some(&game_data), Some(&list)), Some(PlanBase::List(list.clone())));
  // A loose base wins: its texts are there
  write(&game_data.join("configs").join("system.ltx"), b"");
  assert!(loose_base(Some(&game_data)));
  assert_eq!(plan_base(Some(&game_data), Some(&list)), Some(PlanBase::Folder(game_data.clone())));
  // No list yet: the few loose files of a player are no base (the engine merges the files of the archives), no plan
  std::fs::remove_file(game_data.join("configs").join("system.ltx")).unwrap();
  assert_eq!(plan_base(Some(&game_data), None), None);

  // The stack of the report: only while it agrees with the install
  let ctx = context(&root);
  for (id, version) in [("a", "1.0.0"), ("b", "1.0.0"), ("c", "1.0.0")] {
    write(&ctx.paths.addons_dir.join(id).join("addon.ltx"), format!("[addon]\nid = {id}\nversion = {version}\ntype = content\n").as_bytes());
  }
  let installed = inst::scan(&ctx);
  let report = |list: &[(&str, &str, &str)]| -> Vec<ReportAddon> {
    list.iter().map(|(id, version, state)| ReportAddon { id: id.to_string(), version: version.to_string(), state: state.to_string(), ..Default::default() }).collect()
  };
  let dirs = |ids: &[&str]| ids.iter().map(|id| ctx.paths.addons_dir.join(id)).collect::<Vec<_>>();
  // The order of the report, the failed one left out
  let r = report(&[("c", "1.0.0", "active"), ("a", "1.0.0", "active"), ("b", "1.0.0", "failed")]);
  assert_eq!(report_stack(&installed, &r), Some(dirs(&["c", "a"])));
  // An enabled addon the report has not, another version, an active one that is gone: the list decides
  assert_eq!(report_stack(&installed, &report(&[("c", "1.0.0", "active"), ("a", "1.0.0", "active")])), None);
  assert_eq!(report_stack(&installed, &report(&[("c", "1.0.0", "active"), ("a", "0.9.0", "active"), ("b", "1.0.0", "active")])), None);
  assert_eq!(report_stack(&installed, &report(&[("c", "1.0.0", "active"), ("a", "1.0.0", "active"), ("b", "1.0.0", "active"), ("z", "1.0.0", "active")])), None);
  assert_eq!(report_stack(&installed, &[]), None);
  // No active addon (all failed at the last start): `--addon` would be none, the list decides
  let r = report(&[("c", "1.0.0", "failed"), ("a", "1.0.0", "failed"), ("b", "1.0.0", "failed")]);
  assert_eq!(report_stack(&installed, &r), None);

  // The arguments
  let req = PlanRequest {
    base: PlanBase::List(list.clone()),
    stack: PlanStack::Addons(dirs(&["c", "a"])),
    list: root.join("plan.ltx"),
    addons_dir: ctx.paths.addons_dir.clone(),
    game_root: root.clone(),
    merge: true,
    all_files: false,
  };
  let text = |args: Vec<OsString>| args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
  let args = text(plan_args(&req, Some("--check-lua".into())));
  assert_eq!(args[..3], ["plan".to_string(), "--base-list".into(), list.to_string_lossy().into_owned()]);
  assert_eq!(args.iter().filter(|a| *a == "--addon").count(), 2);
  assert!(!args.contains(&"--merge".to_string()), "a list has no texts: no merge");
  assert_eq!(args[args.len() - 2..], ["-o".to_string(), "-".into()]);
  let folder = PlanRequest { base: PlanBase::Folder(game_data.clone()), stack: PlanStack::Listed, ..req };
  let args = text(plan_args(&folder, Some("--check-lua".into())));
  assert!(args.contains(&"--merge".to_string()) && args.contains(&"--check-lua".to_string()) && args.contains(&"--addons-dir".to_string()));
  assert!(!args.contains(&"--all-files".to_string()));
  // The editor of the patches: a record of every text file the layers serve
  let all = PlanRequest { all_files: true, ..folder };
  assert!(text(plan_args(&all, None)).contains(&"--all-files".to_string()));
  let _ = std::fs::remove_dir_all(&root);
}

/// A plan as `gw_merge plan --merge` writes it (plan_format 1): the view of the conflicts, the sides, the files not
/// merged, the delta of an addon.
const SAMPLE: &str = r#"{
  "plan_format": 1, "algorithm": "gw-merge/2", "revision": 3, "case": "windows", "base": "B", "base_source": "folder",
  "game_tag": "", "merged": true, "future_member": [1, 2],
  "addons": [
    {"id": "a", "dir": "A\\", "type": "content", "enabled": true, "active": true, "reason": "", "load_after": [],
     "depends": [], "patches": [], "game_version": "", "private": [], "guessed": false, "delta": null},
    {"id": "d", "dir": "D\\", "type": "content", "enabled": true, "active": true, "reason": "", "load_after": [],
     "depends": [], "patches": [], "game_version": "", "private": [], "guessed": false,
     "delta": {"file": ".gw_merge\\delta.json", "stale": true, "error": "algo", "algo": "gw-merge/1", "game": "v1", "inconsistent": {}}},
    {"id": "off", "dir": "O\\", "type": "content", "enabled": false, "active": false, "reason": "disabled", "load_after": [],
     "depends": [], "patches": [], "game_version": "", "private": [], "guessed": false, "delta": null}
  ],
  "layers": [{"id": "addon:a", "owner": "a", "folder": "A\\gamedata\\", "pack": false, "yielded": []},
             {"id": "addon:d", "owner": "d", "folder": "D\\gamedata\\", "pack": false, "yielded": ["configs\\r.ltx"]}],
  "rules": [{"kind": "file", "winner": "a", "target": "configs\\r.ltx", "applied": true, "note": ""}],
  "guessed_addons": [],
  "files": [
    {"file": "scripts\\x.script", "kind": "lua", "merge": true, "alone": false, "status": "merged", "note": "", "error": "",
     "base_sha256": "", "sides": [{"addon": "a", "layer": "addon:a", "path": "A\\gamedata\\scripts\\x.script", "ancestor": "base", "ancestor_note": ""},
                                  {"addon": "d", "layer": "addon:d", "path": "D\\gamedata\\scripts\\x.script", "ancestor": "stale_delta", "ancestor_note": "x"}],
     "patches": [], "rules": [{"atom": "x.f", "winner": "core"}, {"atom": "x.z", "winner": "patch_other"}],
     "result": {"served": true, "text_sha256": "", "changed": ["a", "d"], "atoms_merged": 2, "adjacent": 0, "unresolved": 2,
                "rules_applied": [], "rules_changed": false,
                "conflicts": [{"atom": "x.g", "addons": ["a", "d"], "winner": "d", "resolved_by": "order", "lost": ["a"], "base_line": 3, "stale": false},
                              {"atom": "x.h", "addons": ["a", "d", "p"], "winner": "p", "resolved_by": "patch", "lost": [], "base_line": 0, "stale": true}],
                "rebase_conflicts": [{"atom": "x.k", "addon": "a", "reason": "both_changed", "winner": "a", "resolved_by": "rebase"}],
                "lines": []}},
    {"file": "configs\\r.ltx", "kind": "ltx", "merge": false, "alone": false, "status": "skipped", "note": "file_rule", "error": "",
     "base_sha256": "", "sides": [], "patches": [], "rules": []}
  ],
  "conflicts": [
    {"file": "configs\\r.ltx", "text": true, "layers": ["addon:a", "addon:d"], "owners": ["a", "d"], "winner": "addon:a", "resolved_by": "player", "note": ""},
    {"file": "scripts\\x.script", "text": true, "layers": ["addon:a", "addon:d"], "owners": ["a", "d"], "winner": "addons_merged", "resolved_by": "merge",
     "note": "2 conflict(s) of atoms decided by the order", "fallback_winner": "addon:d", "fallback_resolved_by": "order"},
    {"file": "textures\\t.dds", "text": false, "layers": ["addon:a", "addon:d"], "owners": ["a", "d"], "winner": "addon:d", "resolved_by": "order", "note": ""}
  ],
  "approximations": [], "warnings": []
}"#;

#[test]
fn a_plan_read_as_the_view_of_the_conflicts() {
  let plan = parse_plan(SAMPLE.as_bytes()).unwrap();
  let rules = merge_report::stored_rules(&lines(&[("file:configs/R.ltx", "a"), ("atom:scripts\\x.script|x.g", "a")]));
  let view = addon_conflicts::view_of_plan(&plan, &rules, true);
  assert_eq!((view.total, view.by_order, view.mergeable, view.unresolved_atoms, view.unavailable), (3, 1, 1, 2, false));
  assert!(view.unavailable_reason.is_empty() && view.predicted);
  let by = |f: &str| view.files.iter().find(|c| c.conflict.file == f).unwrap();
  let r = by("configs\\r.ltx");
  assert_eq!((r.conflict.winner.as_str(), r.conflict.winner_layer.as_str(), r.conflict.resolved_by.as_str()), ("a", "addon:a", "player"));
  assert_eq!(r.conflict.player_winner.as_deref(), Some("a"));
  assert!(!r.mergeable && r.merge.is_none());
  // A merged file: the winner if the merge fails, the forecast of --merge (a stale patch: unresolved)
  let x = by("scripts\\x.script");
  assert!(x.mergeable);
  assert_eq!((x.conflict.winner.as_str(), x.conflict.resolved_by.as_str(), x.conflict.note.as_str()), ("d", "order", ""));
  let m = x.merge.as_ref().unwrap();
  assert_eq!((m.status.as_str(), m.merge_status.as_str(), m.atoms_merged, m.unresolved), ("predicted", "merged", 2, 2));
  assert!(m.conflicts.iter().all(|c| c.unresolved));
  assert!(m.conflicts[1].patch_stale);
  assert_eq!(m.conflicts[0].player_winner.as_deref(), Some("a"));
  // The rebase conflict: left to the rebase (unresolved), a rule may choose it
  assert_eq!(m.rebase_conflicts.len(), 1);
  assert!(m.rebase_conflicts[0].unresolved && m.rebase_conflicts[0].choosable && m.rebase_conflicts[0].player_winner.is_none());
  assert_eq!(by("textures\\t.dds").conflict.resolved_by, "order");
  // Without --merge asked: no forecast of the merged file, the conflicts as they are
  let unpredicted = addon_conflicts::view_of_plan(&plan, &rules, false);
  assert!(!unpredicted.predicted);
  assert_eq!(unpredicted.files.iter().find(|c| c.conflict.file == "configs\\r.ltx").unwrap().conflict.resolved_by, "player");

  // The editor: the sides (a stale delta is not passed), the files not merged, the state of the addons
  let sides = mp::sides_of_plan(&plan, "Scripts/X.script");
  assert_eq!(sides.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a", "d"]);
  assert!(sides.iter().all(|s| s.delta.is_none()));
  assert_eq!(mp::not_merged_by_plan(&plan, "configs\\r.ltx"), Some((mp::REASON_FILE_RULE, "a".to_string())));
  assert_eq!(mp::not_merged_by_plan(&plan, "scripts\\x.script"), None);
  assert!(crate::service::merge_delta::plan_delta_file(plan.addon("d").unwrap()).is_none());
  let rules_of = mp::atom_rules_by_plan(&plan, &merge_report::stored_rules(&lines(&[("atom:scripts\\x.script|x.k", "patch_p")])), "scripts\\x.script", &sides, "patch_p");
  // x.z of another patch: the preview does not pass that patch, its rule is left out
  assert_eq!(rules_of, [("x.f".to_string(), "core".to_string()), ("x.k".to_string(), "patch_p".to_string())]);

  // Another format: the tool is taken as too old (or too new)
  let other = SAMPLE.replacen("\"plan_format\": 1", "\"plan_format\": 2", 1);
  assert_eq!(parse_plan(other.as_bytes()).unwrap_err().reason, REASON_TOO_OLD);
  assert_eq!(parse_plan(b"not json").unwrap_err().reason, REASON_FAILED);
  // A revision of the results before MIN_REVISION (or none): a tool that merges otherwise than the engine - too old
  for revision in ["\"revision\": 2", "\"revision\": 0"] {
    let old = SAMPLE.replacen("\"revision\": 3", revision, 1);
    let u = parse_plan(old.as_bytes()).unwrap_err();
    assert_eq!(u.reason, REASON_TOO_OLD, "{}", revision);
    assert!(u.detail.contains("revision"), "{}", u.detail);
  }
  let newer = SAMPLE.replacen("\"revision\": 3", "\"revision\": 4", 1);
  assert_eq!(parse_plan(newer.as_bytes()).unwrap().revision, 4);
}

#[test]
fn the_version_of_gw_merge_is_read_leniently() {
  let v = |text: &str| parse_tool_version(text.as_bytes());
  let full = v("{\n  \"algorithm\": \"gw-merge/2\",\n  \"revision\": 3,\n  \"delta_format\": 1\n}\n").unwrap();
  assert_eq!(full, ToolVersion { algorithm: "gw-merge/2".into(), revision: Some(3) });
  assert_eq!(v(r#"{"algorithm": " gw-merge/3 ", "revision": "4"}"#).unwrap(), ToolVersion { algorithm: "gw-merge/3".into(), revision: Some(4) });
  assert_eq!(v(r#"{"algorithm": "gw-merge/2", "revision": "3.1-dev"}"#).unwrap().revision, Some(3));
  assert_eq!(v(r#"{"algorithm": "gw-merge/2", "revision": 3.0}"#).unwrap().revision, Some(3));
  assert_eq!(v(r#"{"algorithm": "gw-merge/2", "revision": 3.5}"#).unwrap().revision, None);
  assert_eq!(v(r#"{"algorithm": "gw-merge/2", "revision": -1}"#).unwrap().revision, None);
  assert_eq!(v(r#"{"algorithm": "gw-merge/2"}"#).unwrap().revision, None);
  // No version: not JSON, not an object, no algorithm
  for bad in ["usage: gw_merge ...", "[1]", r#"{"revision": 3}"#, r#"{"algorithm": ""}"#, r#"{"algorithm": 2}"#] {
    assert_eq!(v(bad), None, "{}", bad);
  }
}

/// The algo of the deltas: the report, else `gw_merge version` of the tool, else the constant of the launcher.
#[tokio::test]
async fn the_algo_of_the_engine_by_the_report_the_tool_the_constant() {
  let root = temp("algo");
  let missing = root.join("gw_merge_missing.exe");
  assert_eq!(engine_algo_with_tool(Some("gw-merge/7".into()), Some(&missing)).await, "gw-merge/7");
  assert_eq!(engine_algo_with_tool(None, Some(&missing)).await, crate::service::merge_delta::ENGINE_ALGO);
  assert_eq!(engine_algo_with_tool(None, None).await, crate::service::merge_delta::ENGINE_ALGO);
  if let Some(tool) = tool() {
    let version = tool_version(&tool).await.expect("gw_merge version");
    assert!(version.revision.is_some_and(|r| r >= MIN_REVISION), "{:?}", version);
    assert_eq!(engine_algo_with_tool(None, Some(&tool)).await, version.algorithm);
    assert_eq!(tool_version_cached(&tool).await, Some(version));
  }
  let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_old_gw_merge_is_told_by_its_answer() {
  let out = |code: i32, stderr: &str| Output { code: Some(code), stdout: Vec::new(), stderr: stderr.to_string() };
  assert!(too_old(&out(2, "usage:\n  gw_merge atoms   <kind> ...\n  gw_merge version\n")));
  assert!(too_old(&out(2, "gw_merge: plan: unknown option '--base-list'\n")));
  assert!(!too_old(&out(2, "usage:\n  gw_merge plan    (--base <gamedata> ...\n")));
  assert!(!too_old(&out(2, "gw_merge: plan: --base 'x' is not a folder\n")));
}

#[tokio::test]
async fn no_tool_or_no_base_is_no_plan() {
  let root = temp("none");
  let ctx = context(&root);
  assert_eq!(plan_of(&ctx, &[], None, None, false, false).await.unwrap_err().reason, REASON_NO_TOOL);
  let tool = root.join("gw_merge_missing.exe");
  assert_eq!(plan_of(&ctx, &[], Some(&tool), Some(&root.join("no_gamedata")), false, false).await.unwrap_err().reason, REASON_NO_BASE);
  // A folder without configs\system.ltx is no base either
  assert_eq!(plan_of(&ctx, &[], Some(&tool), Some(&root), false, false).await.unwrap_err().reason, REASON_NO_BASE);
  write(&root.join("configs").join("system.ltx"), b"");
  let failed = plan_of(&ctx, &[], Some(&tool), Some(&root), false, false).await.unwrap_err();
  assert_eq!(failed.reason, REASON_FAILED);
  assert!(!failed.detail.is_empty());
  let _ = std::fs::remove_dir_all(&root);
}

/// No plan: the views decide nothing and say why (no ports of the rules in the launcher).
#[tokio::test]
async fn without_a_plan_the_views_say_why() {
  let root = temp("unavailable");
  let ctx = context(&root);
  // Two enabled addons with the same file: a conflict the engine would see — the launcher does not compute it
  for id in ["a", "b"] {
    write(&ctx.paths.addons_dir.join(id).join("addon.ltx"), format!("[addon]\nid = {id}\nversion = 1.0.0\ntype = content\n").as_bytes());
    write(&ctx.paths.addons_dir.join(id).join("gamedata").join("textures").join("t.dds"), id.as_bytes());
  }
  write(&ctx.paths.addons_ltx, b"[addons]\n[addon.a]\nenabled = true\n[addon.b]\nenabled = true\n");
  let empty = |view: &ConflictsView| view.files.is_empty() && view.total == 0 && view.by_order == 0 && view.mergeable == 0 && !view.predicted;

  // No gw_merge
  let view = addon_conflicts::conflicts_of(&ctx, &[], true, None, Some(root.clone())).await;
  assert!(view.unavailable && empty(&view), "{:?}", view);
  assert_eq!((view.unavailable_reason.as_str(), view.unavailable_detail.as_str(), view.merge_tool.as_deref()), (REASON_NO_TOOL, "", None));

  // gw_merge there, but no base (a player's install before the first start: no addons_base_files.txt)
  let tool = root.join("gw_merge_missing.exe");
  let view = addon_conflicts::conflicts_of(&ctx, &[], false, Some(tool.clone()), Some(root.join("gamedata"))).await;
  assert!(view.unavailable && empty(&view));
  assert_eq!(view.unavailable_reason, REASON_NO_BASE);
  assert_eq!(view.merge_tool.as_deref(), Some(tool.to_string_lossy().as_ref()));

  // A base, but the tool does not run: failed, with the error
  write(&root.join("gamedata").join("configs").join("system.ltx"), b"");
  let view = addon_conflicts::conflicts_of(&ctx, &[], false, Some(tool.clone()), Some(root.join("gamedata"))).await;
  assert!(view.unavailable && empty(&view));
  assert_eq!(view.unavailable_reason, REASON_FAILED);
  assert!(!view.unavailable_detail.is_empty());

  // The patches without a plan: listed, the states of their fragments unknown, nothing told inactive
  let patch = ctx.paths.addons_dir.join("patch_a_b");
  write(&patch.join("addon.ltx"), b"[addon]\nid = patch_a_b\nversion = 1.0.0\ntype = content\npatches = a, b\n");
  write(&patch.join("merge").join("gamedata").join("scripts").join("x.script"), b"function f() end\n");
  let installed = inst::scan(&ctx);
  let list = mp::list_patches(&installed, None);
  assert_eq!(list.len(), 1);
  assert!(list[0].inactive_targets.is_empty());
  assert_eq!(list[0].files.iter().map(|f| f.status.as_str()).collect::<Vec<_>>(), [mp::STATE_UNKNOWN]);
  let state = mp::patch_fragment_state(&installed, "patch_a_b", "scripts\\x.script", None).unwrap();
  assert_eq!(state.status, mp::STATE_UNKNOWN);
  // The preview: the fragment is not merged without the plan, the reason is told
  let u = Unavailable::new(REASON_NO_BASE, "no loose base");
  let rules = merge_report::stored_rules(&[]);
  let ids = vec!["a".to_string(), "b".to_string()];
  let preview = mp::preview(Some(&tool), None, "scripts\\x.script", &[], &rules, "patch_a_b", &ids, "function f() end\n", None, Err(&u)).await;
  assert_eq!((preview.state.as_str(), preview.reason.as_str(), preview.error.as_str()), ("noPlan", REASON_NO_BASE, "no loose base"));
  let preview = mp::preview(None, None, "scripts\\x.script", &[], &rules, "patch_a_b", &ids, "function f() end\n", None, Err(&u)).await;
  assert_eq!(preview.state, "noTool");
  let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------------------------------------------------
// The real gw_merge (GW_MERGE_TOOL): structural checks only, the merges themselves may change

fn tool() -> Option<PathBuf> {
  std::env::var_os("GW_MERGE_TOOL").map(PathBuf::from).filter(|p| p.is_file())
}

/// (`GlobalWar\addons\tests`, `GlobalWar\gamedata`) of the workspace.
fn fixtures() -> Option<(PathBuf, PathBuf)> {
  let gw = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("GlobalWar");
  let tests = gw.join("addons").join("tests");
  let base = gw.join("gamedata");
  (tests.join("test_merge_a").join("addon.ltx").is_file() && loose_base(Some(&base))).then_some((tests, base))
}

const FIXTURES: [&str; 13] = [
  "test_merge_a",
  "test_merge_b",
  "test_merge_bad",
  "test_merge_c",
  "test_merge_d",
  "test_merge_old",
  "test_merge_patch",
  "test_conflict_a",
  "test_conflict_b",
  "test_patch_a",
  "test_patch_b",
  "test_slot",
  "test_alias",
];

/// An install whose list names the test addons where they lie (`path = <absolute>`): nothing of them is copied.
fn fixture_install(name: &str, tests: &Path, ids: &[&str]) -> (PathBuf, AddonsContext) {
  let root = temp(name);
  let ctx = context(&root);
  std::fs::create_dir_all(&ctx.paths.addons_dir).unwrap();
  let mut list = String::from("[addons]\n");
  for id in ids {
    let dir = tests.join(id);
    if dir.join("addon.ltx").is_file() {
      let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
      let text = dir.to_string_lossy().trim_start_matches(r"\\?\").to_string();
      list.push_str(&format!("\n[addon.{}]\npath = {}\nenabled = true\n", id, text));
    }
  }
  write(&ctx.paths.addons_ltx, list.as_bytes());
  (root, ctx)
}

/// The lines of an `atom:` rule as the launcher writes it.
fn atom_rule(file: &str, atom: &str, winner: &str) -> Vec<(String, String)> {
  crate::service::addons_ltx::atom_rule_edits(file, atom, winner).unwrap().into_iter().filter(|e| !e.value.is_empty()).map(|e| (e.key, e.value)).collect()
}

/// What holds for any view of a plan: the counts agree with the files, each conflict has two owners or more and a
/// winner among them (or the base, the merge), a merged file is a text one.
fn check_view(view: &ConflictsView, rules: &[(String, String)]) {
  assert!(!view.unavailable, "{:?}", view.unavailable_detail);
  assert_eq!(view.total, view.files.len());
  assert_eq!(view.by_order, view.files.iter().filter(|f| f.conflict.resolved_by == "order" && !f.mergeable).count());
  assert_eq!(view.mergeable, view.files.iter().filter(|f| f.mergeable).count());
  for f in &view.files {
    let c = &f.conflict;
    assert!(c.addons.len() >= 2, "{:?}", c);
    assert!(c.addons.contains(&c.winner) || ["core", "merged", "none"].contains(&c.winner.as_str()), "{:?}", c);
    assert!(!f.mergeable || f.kind != "other", "{:?}", f.conflict.file);
  }
  // A file: rule of the player whose winner gives the file decides it
  for (key, winner) in rules {
    let Some(file) = key.strip_prefix("file:") else { continue };
    let name = crate::service::addons_ltx::normalize_rule_file(file).unwrap();
    if let Some(f) = view.files.iter().find(|f| f.conflict.file == name && f.conflict.addons.contains(winner)) {
      assert_eq!((f.conflict.winner.as_str(), f.conflict.resolved_by.as_str()), (winner.as_str(), "player"), "{}", name);
      assert_eq!(f.conflict.player_winner.as_deref(), Some(winner.as_str()));
    }
  }
}

#[tokio::test]
async fn the_plan_of_the_test_addons() {
  let (Some(tool), Some((tests, base))) = (tool(), fixtures()) else {
    eprintln!("GW_MERGE_TOOL or the test addons of the workspace are not there: skipped");
    return;
  };
  let (root, ctx) = fixture_install("conflicts", &tests, &FIXTURES);
  let scenarios: Vec<Vec<(String, String)>> = vec![
    Vec::new(),
    lines(&[("pair:test_conflict_b", "test_conflict_a"), ("file:configs\\test_conflict\\probe_choice.ltx", "test_conflict_b")]),
    lines(&[("file:scripts\\ranks.script", "test_merge_a"), ("file:configs/text/eng/ui_st_loadscreen.xml", "core")]),
    lines(&[("pair:test_merge_a", "test_merge_d"), ("file:configs\\test_conflict\\probe.ltx", "test_merge_a")]),
    [atom_rule("scripts\\ranks.script", "ranks.parse_ranks", "test_merge_a"), atom_rule("configs\\ai_tweaks\\xr_help_wounded.ltx", "[settings] always_help_distance", "core")].concat(),
  ];
  for rules in &scenarios {
    let view = addon_conflicts::conflicts_of(&ctx, rules, false, Some(tool.clone()), Some(base.clone())).await;
    assert!(view.total > 0, "rules {:?}", rules);
    check_view(&view, rules);
    assert!(view.files.iter().all(|f| f.merge.as_ref().is_none_or(|m| m.status != "predicted")));

    // The merges predicted by gw_merge plan --merge: forecasts there, their unresolved atoms counted
    let view = addon_conflicts::conflicts_of(&ctx, rules, true, Some(tool.clone()), Some(base.clone())).await;
    check_view(&view, rules);
    assert!(view.predicted);
    let predicted: Vec<&addon_conflicts::MergeForecast> = view.files.iter().filter_map(|f| f.merge.as_ref()).filter(|m| m.status == "predicted").collect();
    assert!(!predicted.is_empty(), "rules {:?}", rules);
    assert_eq!(view.unresolved_atoms, predicted.iter().map(|m| m.unresolved).sum::<u64>());
  }

  // The editor of the patches: the sides of a file, the states of the fragments of test_merge_patch
  let installed = inst::scan(&ctx);
  let plan = Arc::new(plan_of(&ctx, &[], Some(&tool), Some(&base), false, true).await.unwrap());
  assert!(plan.all_files);
  let sides = mp::sides_of_plan(&plan, "scripts\\ranks.script");
  assert!(sides.len() >= 2 && sides.iter().all(|s| s.file.is_file()), "{:?}", sides);
  assert!(sides.iter().any(|s| s.delta.is_some()), "test_merge_old is carried over by its delta");
  let planned = mp::list_patches(&installed, Some(plan));
  let patch = planned.iter().find(|p| p.id == "test_merge_patch").expect("test_merge_patch listed");
  assert!(!patch.files.is_empty() && patch.files.iter().all(|f| f.status != mp::STATE_UNKNOWN), "{:?}", patch.files);
  let _ = std::fs::remove_dir_all(&root);
}

/// The states of the fragments of a patch as `PlanContentMerge` decides them (the plan of the real tool): `[private]`,
/// a `file:` rule, a patch file `mod_*`, a target that does not load, a target that is a location pack.
#[tokio::test]
async fn the_plan_decides_the_states_of_the_fragments() {
  let Some(tool) = tool() else {
    eprintln!("GW_MERGE_TOOL is not set: skipped");
    return;
  };
  let root = temp("fragments");
  let ctx = context(&root);
  let base = root.join("base");
  let addons = &ctx.paths.addons_dir;
  let files = ["scripts\\x.script", "scripts\\p.script", "configs\\r.ltx", "configs\\items\\mod_w_x.ltx"];
  // configs\system.ltx: a loose base (plan_base)
  for f in ["scripts\\x.script", "scripts\\p.script", "configs\\r.ltx", "configs\\items\\w.ltx", "configs\\system.ltx"] {
    write(&base.join(f.replace('\\', "/")), b"base\n");
  }
  let addon = |id: &str, extra: &str| {
    write(&addons.join(id).join("addon.ltx"), format!("[addon]\nid = {id}\nversion = 1.0.0\ntype = script\n{extra}").as_bytes());
    for f in files {
      write(&addons.join(id).join("gamedata").join(f.replace('\\', "/")), format!("{f} of {id}\n").as_bytes());
    }
  };
  addon("mod_a", "");
  addon("mod_b", "[private]\nscripts\\p*\n");
  let patch = addons.join("patch_mod_a_mod_b");
  write(&patch.join("addon.ltx"), b"[addon]\nid = patch_mod_a_mod_b\nversion = 1.0.0\ntype = content\npatches = mod_a, mod_b\n");
  for f in files {
    write(&patch.join("merge").join("gamedata").join(f.replace('\\', "/")), b"[s]\nk = 1\n");
  }
  let states = |rules: Vec<(String, String)>| {
    let (ctx, tool, base) = (ctx.clone(), tool.clone(), base.clone());
    async move {
      let installed = inst::scan(&ctx);
      let plan = plan_of(&ctx, &rules, Some(&tool), Some(&base), false, true).await.unwrap_or_else(|u| panic!("no plan: {:?}", u));
      let list = mp::list_patches(&installed, Some(Arc::new(plan)));
      (list[0].inactive_targets.clone(), list[0].files.clone())
    }
  };
  let (inactive, list) = states(lines(&[("file:configs/R.ltx", "mod_a")])).await;
  assert!(inactive.is_empty());
  let status_of = |list: &[mp::FragmentState], file: &str| list.iter().find(|s| s.file == mp::index_name(file)).map(|s| (s.status.clone(), s.reason.clone(), s.missing_targets.clone())).unwrap();
  assert_eq!(status_of(&list, "scripts\\x.script").0, mp::STATE_UNCHECKED);
  assert_eq!(status_of(&list, "scripts\\p.script"), (mp::STATE_NOT_A_SIDE.to_string(), String::new(), vec!["mod_b".to_string()]));
  assert_eq!(status_of(&list, "configs\\r.ltx").0, mp::STATE_NOT_MERGED);
  assert_eq!(status_of(&list, "configs\\r.ltx").1, mp::REASON_FILE_RULE);
  assert_eq!(status_of(&list, "configs\\items\\mod_w_x.ltx").1, mp::REASON_PATCH_FILE);
  // file: = core: not merged either; no rule: the fragment is checked as usual
  assert_eq!(status_of(&states(lines(&[("file:configs\\r.ltx", "core")])).await.1, "configs\\r.ltx").0, mp::STATE_NOT_MERGED);
  assert_eq!(status_of(&states(Vec::new()).await.1, "configs\\r.ltx").0, mp::STATE_UNCHECKED);
  // mod_b needs an addon that is not there: the patch is skipped
  addon("mod_b", "depends = mod_missing\n");
  let (inactive, list) = states(Vec::new()).await;
  assert_eq!(inactive, ["mod_b"]);
  assert!(list.iter().all(|s| s.status == mp::STATE_INACTIVE), "{:?}", list);
  // mod_b a location pack: not a side of the common content
  addon("mod_b", "");
  let manifest = addons.join("mod_b").join("addon.ltx");
  write(&manifest, std::fs::read_to_string(&manifest).unwrap().replace("type = script", "type = location").as_bytes());
  write(&addons.join("mod_b/gamedata/spawns/all.spawn"), b"spawn");
  assert!(states(Vec::new()).await.1.iter().any(|s| s.status == mp::STATE_NOT_A_SIDE));
  // A location addon without all.spawn is plain content (decision 37): a side again
  std::fs::remove_file(addons.join("mod_b/gamedata/spawns/all.spawn")).unwrap();
  assert_eq!(status_of(&states(Vec::new()).await.1, "scripts\\x.script").0, mp::STATE_UNCHECKED);
  let _ = std::fs::remove_dir_all(&root);
}
