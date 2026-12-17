//! Tests of the local compatibility patches (`merge_patch`): the files as the engine reads them (compared with the test
//! addon `GlobalWar\addons\tests\test_merge_patch`), the state of a fragment as `PlanContentMerge` decides it, the
//! markers of `gw_merge merge --markers`, a variant placed into a fragment, the save with the list of the launcher.

use super::*;
use crate::service::addon_slots::AddonPaths;
use crate::service::merge_plan::{PlanAddon, PlanFile, PlanLayer, PlanRule, PlanSide};

fn temp(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("gw_merge_patch_test_{}_{}", name, std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap();
  dir
}

fn write(path: &Path, bytes: &[u8]) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, bytes).unwrap();
}

fn read(path: &Path) -> String {
  String::from_utf8(std::fs::read(path).unwrap()).unwrap()
}

fn ids(list: &[&str]) -> Vec<String> {
  list.iter().map(|s| s.to_string()).collect()
}

/// `GlobalWar\addons\tests` of the workspace (absent outside of it: the test is skipped).
fn test_addons() -> Option<PathBuf> {
  let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("GlobalWar").join("addons").join("tests");
  dir.join("test_merge_patch").join("addon.ltx").is_file().then_some(dir)
}

#[test]
fn the_id_of_a_patch() {
  assert_eq!(patch_id(&ids(&["test_merge_a", "test_merge_d"])), "patch_test_merge_a_test_merge_d");
  let long = patch_id(&ids(&["a_very_long_addon_identifier_one", "a_very_long_addon_identifier_two"]));
  assert_eq!(long.len(), 64);
  assert!(addon_slots::is_valid_addon_id(&long));
  assert_ne!(long, patch_id(&ids(&["a_very_long_addon_identifier_one", "a_very_long_addon_identifier_three"])));
}

#[test]
fn files_and_kinds() {
  assert_eq!(checked_file("scripts\\ranks.script").unwrap().2, "script");
  assert_eq!(checked_file("configs/ai_tweaks/xr_help_wounded.ltx").unwrap().1, ids(&["configs", "ai_tweaks", "xr_help_wounded.ltx"]));
  assert_eq!(checked_file("configs\\text\\rus\\ui_st_loadscreen.xml").unwrap().2, "xml");
  for bad in ["..\\x.script", "\\scripts\\x.script", "c:\\x.ltx", "scripts\\\\x.script", "textures\\x.dds", "", "...\\x.ltx", "a.\\x.ltx", "a\\x?.ltx", "a\\x\u{1}.ltx"] {
    assert_eq!(checked_file(bad).unwrap_err().code, ERR_FILE, "{}", bad);
  }
}

/// The manifest the editor writes is read as the one of `test_merge_patch` (the parser of the launcher, the same rules
/// as `addon_host.cpp`): id, version, type, `patches`.
#[test]
fn the_manifest_as_the_engine_reads_it() {
  let dir = temp("manifest");
  let text = manifest_text("patch_a_b", "1.0.0", "Патч совместимости a + b\n(второй ряд)", &ids(&["a", "b"]));
  assert!(text.starts_with("; Патч совместимости a + b (второй ряд)\n[addon]\n"));
  write(&dir.join("addon.ltx"), text.as_bytes());
  let m = addon_slots::read_manifest_info(&dir).unwrap();
  assert_eq!((m.id.as_str(), m.version.as_str(), m.type_name.as_str()), ("patch_a_b", "1.0.0", "content"));
  assert_eq!(manifest_targets(&m.id, &m.patches), ids(&["a", "b"]));
  assert!(!m.has_plugin);
  assert_eq!(manifest_name(text.as_bytes()), "Патч совместимости a + b (второй ряд)");
  assert_eq!(manifest_name(b"[addon]\nid = x\n"), "");
  if let Some(tests) = test_addons() {
    let theirs = addon_slots::read_manifest_info(&tests.join("test_merge_patch")).unwrap();
    assert_eq!(manifest_targets(&theirs.id, &theirs.patches), ids(&["test_merge_a", "test_merge_d"]));
    assert_eq!(theirs.type_name, PATCH_TYPE);
  }
  let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn targets_read_and_written_as_the_engine() {
  let text = b"\xEF\xBB\xBF; comment\n[scripts/ranks.script] ; the file\r\nTest_Merge_A = ABCDEF ; a\nb=1\n\nkey out\n[configs\\x.ltx]\na = 2\n[scripts\\ranks.script]\nb = 3\n[]\nc = 4\n[broken\nd = 5\n";
  let map = parse_targets(text);
  let ranks = index_name("scripts\\ranks.script");
  assert_eq!(map[&ranks]["test_merge_a"], "abcdef");
  assert_eq!(map[&ranks]["b"], "3", "a section twice: the last value");
  assert_eq!(map[&index_name("configs\\x.ltx")]["a"], "2");
  assert_eq!(map.len(), 2, "[] and a header without ']' have no keys");

  let hashes = vec![("test_merge_a".to_string(), "AA".to_string()), ("test_merge_d".to_string(), "bb".to_string())];
  let first = targets_text(None, "scripts\\ranks.script", &hashes);
  assert_eq!(first, "[scripts\\ranks.script]\ntest_merge_a = aa\ntest_merge_d = bb\n");
  let second = targets_text(Some(first.as_bytes()), "configs\\x.ltx", &hashes[..1]);
  assert_eq!(second, "[scripts\\ranks.script]\ntest_merge_a = aa\ntest_merge_d = bb\n\n[configs\\x.ltx]\ntest_merge_a = aa\n");
  let third = targets_text(Some(second.as_bytes()), "scripts/ranks.script", &hashes[1..]);
  assert_eq!(third, "[scripts\\ranks.script]\ntest_merge_d = bb\n\n[configs\\x.ltx]\ntest_merge_a = aa\n");
}

/// The sections and the keys of `targets.ltx` in ASCII lower case on every OS (MergeReadTargets: `MergeLower` of the
/// index name; the engine looks the file up by `MergeLower` of its name), written so and looked up so.
#[test]
fn targets_in_lower_case_on_every_os() {
  let map = parse_targets(b"[Scripts\\Ranks.Script]\nTest_A = 00\n[Configs/\xD0\x90.ltx]\nb = 1\n");
  assert_eq!(map["scripts\\ranks.script"]["test_a"], "00");
  // ASCII only: a Cyrillic capital stays
  assert_eq!(map["configs\\\u{0410}.ltx"]["b"], "1");
  assert_eq!(targets_section("Scripts/Ranks.SCRIPT"), "scripts\\ranks.script");
  let written = targets_text(None, "Scripts\\Ranks.Script", &[("Test_A".to_string(), "AB".to_string())]);
  assert_eq!(written, "[scripts\\ranks.script]\ntest_a = ab\n");
  // The fragment of a file named in another case finds its section
  let dir = temp("targets_case");
  let file = dir.join("ranks.script");
  std::fs::write(&file, b"x").unwrap();
  let hashes = parse_targets(targets_text(None, "scripts\\ranks.script", &[("a".into(), hex_sha256(b"x"))]).as_bytes());
  let state = fragment_state("Scripts\\Ranks.Script", &["a".to_string()], &hashes, |_| Some(file.clone()));
  assert_eq!(state.status, STATE_OK);
  let _ = std::fs::remove_dir_all(&dir);
}

/// The editor writes for `test_merge_a` + `test_merge_d` what `test_merge_patch` has: the same fragment file, the same
/// fingerprints in `targets.ltx` (`gw_merge targets`, the sha256 of the raw bytes), the same `patches`.
#[test]
fn a_patch_as_test_merge_patch() {
  let Some(tests) = test_addons() else { return };
  let theirs = tests.join("test_merge_patch");
  let fragment = read(&theirs.join("merge").join("gamedata").join("scripts").join("ranks.script"));
  let addons = temp("as_test");
  let targets = ids(&["test_merge_a", "test_merge_d"]);
  let save = PatchSave {
    id: patch_id(&targets),
    targets: targets.clone(),
    name: "Compatibility patch test_merge_a + test_merge_d".into(),
    file: "scripts\\ranks.script".into(),
    fragment: fragment.clone(),
  };
  let target_files: Vec<(String, PathBuf)> =
    targets.iter().map(|t| (t.clone(), tests.join(t).join("gamedata").join("scripts").join("ranks.script"))).collect();
  let dir = write_patch(&addons, &save, &target_files, "2026-11-06T00:00:00Z").unwrap();
  assert_eq!(dir, addons.join("patch_test_merge_a_test_merge_d"));
  assert_eq!(read(&dir.join("merge").join("gamedata").join("scripts").join("ranks.script")), fragment);
  assert_eq!(
    parse_targets(&std::fs::read(targets_path(&dir)).unwrap()),
    parse_targets(&std::fs::read(theirs.join("merge").join("targets.ltx")).unwrap()),
    "the fingerprints of test_merge_patch"
  );
  let mine = addon_slots::read_manifest_info(&dir).unwrap();
  let reference = addon_slots::read_manifest_info(&theirs).unwrap();
  assert_eq!(manifest_targets(&mine.id, &mine.patches), manifest_targets(&reference.id, &reference.patches));
  assert_eq!(mine.type_name, reference.type_name);
  let marker = inst::read_marker(&dir).unwrap();
  assert_eq!((marker.id.as_str(), marker.source.as_str(), marker.files.len()), ("patch_test_merge_a_test_merge_d", SOURCE_LOCAL, 0));
  assert!(!dir.join("gamedata").exists(), "a patch has nothing to mount");
  // The targets are only read
  assert_eq!(hex_sha256(&std::fs::read(&target_files[0].1).unwrap()), "79c0c680664601cd20ec45e4fddb3a7b9d116eeb1a08c4d2c0cadeb6c5f83475");
  let _ = std::fs::remove_dir_all(&addons);
}

#[test]
fn a_patch_folder_is_written_only_when_it_is_the_launchers() {
  let root = temp("own");
  let addons = root.join("addons");
  write(&root.join("a.script"), b"function f() end\n");
  let targets = ids(&["a", "b"]);
  let mut save = PatchSave { id: "patch_a_b".into(), targets: targets.clone(), name: "n".into(), file: "scripts\\x.script".into(), fragment: "function f() return 1 end".into() };
  let files = vec![("a".to_string(), root.join("a.script"))];

  // A new patch is patch_<targets>
  let wrong = PatchSave { id: "my_patch".into(), ..save.clone() };
  assert_eq!(write_patch(&addons, &wrong, &files, "t1").unwrap_err().code, ERR_TARGETS);
  assert_eq!(write_patch(&addons, &PatchSave { targets: ids(&["a"]), ..save.clone() }, &files, "t1").unwrap_err().code, ERR_TARGETS);
  assert_eq!(write_patch(&addons, &PatchSave { fragment: " \n".into(), ..save.clone() }, &files, "t1").unwrap_err().code, ERR_EMPTY);

  let dir = write_patch(&addons, &PatchSave { fragment: "\u{feff}function f()\r\n  return 1\r\nend".into(), ..save.clone() }, &files, "t1").unwrap();
  assert_eq!(read(&targets_path(&dir)), format!("[scripts\\x.script]\na = {}\n", hex_sha256(b"function f() end\n")), "b has no file: no line");
  assert_eq!(read(&dir.join("merge/gamedata/scripts/x.script")), "function f()\n  return 1\nend\n", "UTF-8 without a BOM, LF");
  assert!(!addons.join(inst::STAGING_DIR).exists(), "a new patch is moved out of the staging folder");
  write_patch(&addons, &save, &files, "t1").unwrap();
  assert_eq!(read(&dir.join("merge/gamedata/scripts/x.script")), "function f() return 1 end\n");
  // A temporary file left by a crash is not a fragment
  write(&dir.join("merge/gamedata/scripts/.x.script.1.tmp"), b"x");
  assert_eq!(fragment_files(&dir), vec![index_name("scripts\\x.script")]);
  std::fs::remove_file(dir.join("merge/gamedata/scripts/.x.script.1.tmp")).unwrap();

  // Saved again: the version of the player and the time of the creation kept, another file added
  let manifest = read(&dir.join("addon.ltx")).replace("1.0.0", "1.2.0");
  write(&dir.join("addon.ltx"), manifest.as_bytes());
  save.file = "configs\\y.ltx".into();
  save.fragment = "[s]\nk = 1\n".into();
  write_patch(&addons, &save, &[], "t2").unwrap();
  assert_eq!(addon_slots::read_manifest_info(&dir).unwrap().version, "1.2.0");
  assert_eq!(inst::read_marker(&dir).unwrap().installed_at, "t1");
  assert_eq!(fragment_files(&dir), vec![index_name("configs\\y.ltx"), index_name("scripts\\x.script")]);
  assert!(read(&targets_path(&dir)).ends_with("\n[configs\\y.ltx]\n"));

  // Other targets, no marker, a marker of another source: not the launcher's patch of these addons
  assert_eq!(write_patch(&addons, &PatchSave { targets: ids(&["a", "c"]), ..save.clone() }, &[], "t3").unwrap_err().code, ERR_EXISTS);
  std::fs::remove_file(dir.join(MARKER_FILE)).unwrap();
  assert_eq!(write_patch(&addons, &save, &[], "t3").unwrap_err().code, ERR_EXISTS);
  write(&dir.join(MARKER_FILE), br#"{"schema":1,"id":"patch_a_b","source":"index","version":"1.0.0"}"#);
  assert_eq!(write_patch(&addons, &save, &[], "t3").unwrap_err().code, ERR_EXISTS);
  let _ = std::fs::remove_dir_all(&root);
}

/// `PlanContentMerge`: every target replaces the file, else `not_a_side`; no section — not checked; a hash against the
/// file now — `patch_stale`; a target without a hash is not checked.
#[test]
fn the_state_of_a_fragment() {
  let root = temp("state");
  let a = root.join("a.script");
  let b = root.join("b.script");
  write(&a, b"A\n");
  write(&b, b"B\n");
  let targets = ids(&["a", "b"]);
  let hashes = parse_targets(targets_text(None, "scripts\\x.script", &[("a".into(), hex_sha256(b"A\n")), ("b".into(), hex_sha256(b"B\n"))]).as_bytes());
  let files = |t: &str| Some(if t == "a" { a.clone() } else { b.clone() });
  assert_eq!(fragment_state("scripts\\x.script", &targets, &hashes, files).status, STATE_OK);
  assert_eq!(fragment_state("scripts\\y.script", &targets, &hashes, files).status, STATE_UNCHECKED);
  let missing = fragment_state("scripts\\x.script", &targets, &hashes, |t| (t == "a").then(|| a.clone()));
  assert_eq!((missing.status.as_str(), missing.missing_targets.clone()), (STATE_NOT_A_SIDE, ids(&["b"])));
  write(&b, b"B2\n");
  let stale = fragment_state("scripts\\x.script", &targets, &hashes, files);
  assert_eq!((stale.status.as_str(), stale.stale_targets.clone()), (STATE_STALE, ids(&["b"])));
  let only_a = parse_targets(targets_text(None, "scripts\\x.script", &[("a".into(), hex_sha256(b"A\n"))]).as_bytes());
  assert_eq!(fragment_state("scripts\\x.script", &targets, &only_a, files).status, STATE_OK, "b is not checked");
  let _ = std::fs::remove_dir_all(&root);
}

/// The blocks as `Merger::Conflict` writes them with `markers`: the first side, the base, the other sides; an empty
/// text (a side that deleted the atom, no atom in the base); a block inside a line (the text of an xml node).
#[test]
fn the_markers_of_gw_merge() {
  let text = "local x = 1\n<<<<<<< test_merge_a\nfunction f()\n  return \"a\"\nend\n||||||| core\nfunction f()\nend\n======= test_merge_d\nfunction f()\n  return \"d\"\nend\n>>>>>>> test_merge_d\n\
<text><<<<<<< a\nПодсказки (a)\n||||||| core\nПодсказки\n======= b\nПодсказки (b)\n>>>>>>> b\n</text>\n\
<<<<<<< a\n[s] k = 1\n||||||| core\n======= b\n>>>>>>> b\ntail\n";
  let blocks = parse_marker_blocks(text);
  assert_eq!(blocks.len(), 3);
  assert_eq!(blocks[0].start, "local x = 1\n".len());
  assert_eq!(
    blocks[0].parts,
    vec![
      ("test_merge_a".to_string(), "function f()\n  return \"a\"\nend\n".to_string()),
      ("core".to_string(), "function f()\nend\n".to_string()),
      ("test_merge_d".to_string(), "function f()\n  return \"d\"\nend\n".to_string()),
    ]
  );
  assert_eq!(blocks[1].parts[0], ("a".to_string(), "Подсказки (a)\n".to_string()));
  assert_eq!(blocks[2].parts, vec![("a".to_string(), "[s] k = 1\n".to_string()), ("core".to_string(), String::new()), ("b".to_string(), String::new())]);
  assert!(parse_marker_blocks("<<<<<<< a\nno end\n").is_empty(), "an unclosed block is not a block");
}

#[test]
fn the_header_of_a_section_above_a_conflict() {
  let text = "[other]\nx = 1\n[Settings]:base, more ; comment\ny = 2\n<<<<<<< a\nk = 1\n";
  let at = text.find("<<<<<<<").unwrap();
  assert_eq!(ltx_header_before(text, at, "settings").as_deref(), Some("[Settings]:base, more"));
  assert_eq!(ltx_header_before(text, at, "other"), None);
  assert_eq!(ltx_header_before("k = 1\n<<<<<<< a\n", 6, "s"), None);
}

#[test]
fn the_atoms_of_ltx_and_xml() {
  assert_eq!(ltx_atom("[settings] always_help_distance"), LtxAtom::Key("settings".into(), "always_help_distance".into()));
  assert_eq!(ltx_atom("[s]:parents"), LtxAtom::Header("s".into()));
  assert_eq!(ltx_atom("[s]"), LtxAtom::Section("s".into()));
  assert_eq!(ltx_atom("#include \"x.ltx\""), LtxAtom::Other);

  let (steps, tail) = xml_label("string_table/string[id=ls_header]/text#text").unwrap();
  assert_eq!(steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), vec!["string_table", "string[id=ls_header]", "text"]);
  assert_eq!(steps[1].key, Some(("id".to_string(), "ls_header".to_string())));
  assert_eq!(tail, XmlTail::Text);
  let (steps, tail) = xml_label("w/main_wnd/btn[id=a/b@c]#2@x").unwrap();
  assert_eq!(steps.len(), 3);
  assert_eq!((steps[2].tag.as_str(), steps[2].dup), ("btn", 2));
  assert_eq!(steps[2].key, Some(("id".to_string(), "a/b@c".to_string())));
  assert_eq!(tail, XmlTail::Attr("x".into()));
  assert_eq!(xml_label("w/item#3").unwrap().0[1].dup, 3);
  assert!(xml_label("#doc").is_none());
  assert_eq!(lua_key("scripts\\ranks.script", "ranks.parse_ranks"), "parse_ranks");
  assert_eq!(lua_key("scripts\\ranks.script", "ranks.local f"), "local f");
}

#[test]
fn a_lua_variant_into_the_fragment() {
  let file = "scripts\\ranks.script";
  let a = "-- comment of f\nfunction parse_ranks(s, tbl)\n  return \"a\"\nend\n";
  let first = with_atom(file, "", "ranks.parse_ranks", a, None).unwrap();
  assert_eq!(first, a);
  // The same atom again: replaced with its comments
  let d = "-- comment of f\nfunction parse_ranks(s, tbl)\n  return \"d\"\nend\n";
  assert_eq!(with_atom(file, &first, "ranks.parse_ranks", d, None).unwrap(), d);
  // Another one: added after a blank line; then the first replaced in place
  let two = with_atom(file, &first, "ranks.get_rank_name", "function get_rank_name()\nend", None).unwrap();
  assert_eq!(two, format!("{}\nfunction get_rank_name()\nend\n", a));
  assert_eq!(with_atom(file, &two, "ranks.parse_ranks", d, None).unwrap(), format!("{}\nfunction get_rank_name()\nend\n", d));
  // `x = function`, `local function`; a longer name is not the atom
  let assigned = "parse_ranks2 = 1\nparse_ranks = function(s)\n  return 1\nend\n";
  assert_eq!(with_atom(file, assigned, "ranks.parse_ranks", "function parse_ranks(s)\nend\n", None).unwrap(), "parse_ranks2 = 1\nfunction parse_ranks(s)\nend\n");
  // A value is not a function: the `end` of the next function is not its end
  let values = "local limit = {\n  a = 1,\n}\nfunction g()\nend\n";
  assert_eq!(with_atom(file, values, "ranks.local limit", "local limit = 2\n", None).unwrap(), "local limit = 2\nfunction g()\nend\n");
  assert_eq!(with_atom(file, "local n = 1\nfunction g()\nend\n", "ranks.local n", "local n = 3\n", None).unwrap(), "local n = 3\nfunction g()\nend\n");
  let local = "local function helper(x)\n  if x then\n    return 1\n  end\nend\n";
  assert_eq!(with_atom(file, local, "ranks.local helper", "local function helper(x)\nend\n", None).unwrap(), "local function helper(x)\nend\n");
}

#[test]
fn an_ltx_variant_into_the_fragment() {
  let file = "configs\\ai_tweaks\\xr_help_wounded.ltx";
  let atom = "[settings] always_help_distance";
  let header = Some("[settings]:base");
  let first = with_atom(file, "", atom, "always_help_distance = 900.0\n", header).unwrap();
  assert_eq!(first, "[settings]:base\nalways_help_distance = 900.0\n");
  // The key again: its line replaced; another key of the section: under it; another section: at the end
  let replaced = with_atom(file, &first, atom, "always_help_distance = 900.00\n", header).unwrap();
  assert_eq!(replaced, "[settings]:base\nalways_help_distance = 900.00\n");
  let two = with_atom(file, &format!("{}\n[other]\nx = 1\n", replaced), "[settings] anim_free_type", "anim_free_type = 1.0\n", header).unwrap();
  assert_eq!(two, "[settings]:base\nalways_help_distance = 900.00\nanim_free_type = 1.0\n\n[other]\nx = 1\n");
  let three = with_atom(file, "[other]\nx = 1", atom, "always_help_distance = 1\n", header).unwrap();
  assert_eq!(three, "[other]\nx = 1\n\n[settings]:base\nalways_help_distance = 1\n");
  // A header, a whole section
  assert_eq!(with_atom(file, &first, "[settings]:parents", "[settings]:base2\n", None).unwrap(), "[settings]:base2\nalways_help_distance = 900.0\n");
  assert_eq!(with_atom(file, &first, "[settings]", "[settings]\nk = 1\n", None).unwrap_err().code, ERR_ATOM_EXISTS);
  assert_eq!(with_atom(file, &first, "[new]", "[new]\nk = 1\n", None).unwrap(), format!("{}\n[new]\nk = 1\n", first));
}

#[test]
fn an_xml_variant_into_the_fragment() {
  let file = "configs\\text\\rus\\ui_st_loadscreen.xml";
  let atom = "string_table/string[id=ls_header]/text#text";
  let first = with_atom(file, "", atom, "Подсказки (патч)\n", None).unwrap();
  assert_eq!(
    first,
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<string_table>\n\t<string id=\"ls_header\">\n\t\t<text>Подсказки (патч)</text>\n\t</string>\n</string_table>\n"
  );
  // The text again: replaced in the node
  let replaced = with_atom(file, &first, atom, "Другое", None).unwrap();
  assert!(replaced.contains("<text>Другое</text>") && !replaced.contains("патч"));
  // Another string: into string_table, before its end tag
  let two = with_atom(file, &first, "string_table/string[id=ls_tip_number]/text#text", "Совет №\n", None).unwrap();
  assert_eq!(
    two,
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<string_table>\n\t<string id=\"ls_header\">\n\t\t<text>Подсказки (патч)</text>\n\t</string>\n\t<string id=\"ls_tip_number\">\n\t\t<text>Совет №</text>\n\t</string>\n</string_table>\n"
  );
  // The scanner sees the nodes as the engine keys them: both strings are found again
  let (nodes, roots) = xml_scan(&two);
  let table = &nodes[roots[0]];
  assert_eq!(table.children.iter().map(|&c| nodes[c].label.as_str()).collect::<Vec<_>>(), vec!["string[id=ls_header]", "string[id=ls_tip_number]"]);
  // An attribute: replaced or added; a whole node: replaced
  let ui = "<w>\n\t<btn id=\"x\" width=\"10\"/>\n</w>\n";
  assert_eq!(with_atom("configs\\ui\\a.xml", ui, "w/btn[id=x]@width", " width=\"20\"", None).unwrap(), "<w>\n\t<btn id=\"x\" width=\"20\"/>\n</w>\n");
  assert_eq!(with_atom("configs\\ui\\a.xml", ui, "w/btn[id=x]@height", "height=\"5\"", None).unwrap(), "<w>\n\t<btn id=\"x\" width=\"10\" height=\"5\"/>\n</w>\n");
  assert_eq!(with_atom("configs\\ui\\a.xml", ui, "w/btn[id=x]", "\n\t<btn id=\"x\"/>\n", None).unwrap(), "<w>\n\t<btn id=\"x\"/>\n</w>\n");
  // The second node of a tag: an empty first one before it
  let second = with_atom("configs\\ui\\a.xml", "", "w/item#2/text#text", "t", None).unwrap();
  assert!(second.ends_with("<w>\n\t<item></item>\n\t<item>\n\t\t<text>t</text>\n\t</item>\n</w>\n"), "{}", second);
  assert_eq!(with_atom("configs\\ui\\a.xml", "", "#doc", "x", None).unwrap_err().code, ERR_ATOM);
  // Text in a node with child nodes: by hand
  assert_eq!(with_atom("configs\\ui\\a.xml", "<w><a/></w>", "w#text", "x", None).unwrap_err().code, ERR_ATOM_EXISTS);
}

fn context(root: &Path, first_party: Option<Vec<String>>) -> AddonsContext {
  AddonsContext {
    paths: AddonPaths {
      game_root: root.to_path_buf(),
      addons_dir: root.join("addons"),
      addons_ltx: root.join("appdata").join("addons.ltx"),
      addons_data: root.join("appdata").join("addons"),
    },
    layout: None,
    engine_api: addon_catalog::parse_api("0.1.0"),
    game_release: Some(addon_catalog::GameRelease { tag: "Global-War-Dev".into(), ..Default::default() }),
    first_party,
    dev_first_party: Vec::new(),
    first_party_plugins: HashMap::new(),
    engine_algo: merge_delta::ENGINE_ALGO.to_string(),
    allow_beta: false,
    cache_dir: root.join("cache"),
    catalog_cache_dir: root.join("catalog-cache"),
    cache_limit_bytes: u64::MAX,
  }
}

/// A plan as `gw_merge plan` gives it for an install of `addons`: `active` — the addons the engine loads (a layer of
/// the common content each); `files` — the records of the files several addons give (the sides with their files, the
/// note of a file not merged); `rules` — the rules of `[conflicts]` as the plan read them.
fn plan(addons: &Path, active: &[&str], files: Vec<PlanFile>, rules: Vec<PlanRule>) -> Arc<Plan> {
  let dir = |id: &str| format!("{}{}", addons.join(id).display(), std::path::MAIN_SEPARATOR);
  Arc::new(Plan {
    plan_format: crate::service::merge_plan::PLAN_FORMAT,
    case: if cfg!(windows) { "windows" } else { "posix" }.into(),
    addons: active.iter().map(|id| PlanAddon { id: id.to_string(), dir: dir(id), enabled: true, active: true, ..Default::default() }).collect(),
    layers: active
      .iter()
      .map(|id| PlanLayer { id: format!("addon:{}", id), owner: id.to_string(), folder: format!("{}gamedata{}", dir(id), std::path::MAIN_SEPARATOR), ..Default::default() })
      .collect(),
    files,
    rules,
    ..Default::default()
  })
}

/// The record of `file` the engine merges (`merge`), or skips (`note`), with the sides `(id, the file of the side)`.
fn record(addons: &Path, file: &str, sides: &[&str], note: &str) -> PlanFile {
  let parts = file_parts(file).unwrap();
  PlanFile {
    file: index_name(file),
    merge: note.is_empty(),
    status: if note.is_empty() { String::new() } else { "skipped".into() },
    note: note.into(),
    sides: sides
      .iter()
      .map(|id| PlanSide { addon: id.to_string(), layer: format!("addon:{}", id), path: join_parts(&addons.join(id).join("gamedata"), &parts).to_string_lossy().into_owned(), ancestor: "base".into(), ..Default::default() })
      .collect(),
    ..Default::default()
  }
}

/// The save: the folder, the list of the launcher (`trust = local`, enabled), the fingerprints of the sides the plan
/// gives; the list of the patches and the states of their fragments by the plan (none — unknown); the guard of an old
/// release.
#[test]
fn a_patch_saved_and_listed() {
  let root = temp("save");
  let addons = root.join("addons");
  for id in ["mod_a", "mod_b"] {
    write(&addons.join(id).join("addon.ltx"), format!("[addon]\nid = {id}\nversion = 1.0.0\ntype = script\n").as_bytes());
    write(&addons.join(id).join("gamedata/scripts/x.script"), format!("function f() return '{id}' end\n").as_bytes());
  }
  let save = PatchSave {
    id: "patch_mod_a_mod_b".into(),
    targets: ids(&["mod_a", "mod_b"]),
    name: "Патч".into(),
    file: "scripts\\x.script".into(),
    fragment: "function f() return 'both' end\n".into(),
  };
  let records = || vec![record(&addons, "scripts\\x.script", &["mod_a", "mod_b"], "")];
  let before = plan(&addons, &["mod_a", "mod_b"], records(), Vec::new());

  // An old release (the official addons not known): nothing written
  let old = context(&root, None);
  assert_eq!(save_patch(&old, &save, &[], "t", before.clone()).unwrap_err().code, inst::ERR_GAME_TOO_OLD);
  assert!(!addons.join("patch_mod_a_mod_b").exists());
  assert!(!old.paths.addons_ltx.exists());

  let ctx = context(&root, Some(ids(&["gw_release"])));
  let outcome = save_patch(&ctx, &save, &[], "t", before.clone()).unwrap();
  let list = addons_ltx::read_list(&std::fs::read(&ctx.paths.addons_ltx).unwrap());
  let entry = list.find("patch_mod_a_mod_b").expect("listed");
  assert_eq!(entry.get(inst::KEY_TRUST), Some(inst::TRUST_LOCAL));
  assert!(entry.enabled());
  // Both sides fingerprinted
  let hashes = parse_targets(&std::fs::read(targets_path(Path::new(&outcome.dir))).unwrap());
  assert_eq!(hashes.get(&targets_section("scripts\\x.script")).map(|h| h.len()), Some(2));

  // The plan after the save: the patch loads too
  let after = plan(&addons, &["mod_a", "mod_b", "patch_mod_a_mod_b"], records(), Vec::new());
  let installed = inst::scan(&ctx);
  let patches = list_patches(&installed, Some(after.clone()));
  assert_eq!(patches.len(), 1);
  assert!(patches[0].own && patches[0].enabled);
  assert_eq!(patches[0].name, "Патч");
  assert_eq!(patches[0].files, vec![FragmentState { file: index_name("scripts\\x.script"), status: STATE_OK.into(), ..Default::default() }]);
  // No plan: listed, the state unknown
  let unknown = list_patches(&installed, None);
  assert_eq!((unknown[0].files[0].status.as_str(), unknown[0].inactive_targets.len()), (STATE_UNKNOWN, 0));

  // A target updated: stale; a target the engine does not load: the patch is inactive
  write(&addons.join("mod_b/gamedata/scripts/x.script"), b"function f() return 'b2' end\n");
  let state = patch_fragment_state(&inst::scan(&ctx), "patch_mod_a_mod_b", "scripts\\x.script", Some(after.clone())).unwrap();
  assert_eq!((state.status.as_str(), state.stale_targets.clone()), (STATE_STALE, ids(&["mod_b"])));
  let without_a = plan(&addons, &["mod_b", "patch_mod_a_mod_b"], records(), Vec::new());
  let patches = list_patches(&inst::scan(&ctx), Some(without_a));
  assert_eq!(patches[0].inactive_targets, ids(&["mod_a"]));
  assert_eq!(patches[0].files[0].status, STATE_INACTIVE);

  // The targets loaded, the patch itself not: the engine reads the patches of the active addons only
  let patches = list_patches(&inst::scan(&ctx), Some(before.clone()));
  assert!(patches[0].inactive_targets.is_empty());
  assert_eq!((patches[0].files[0].status.as_str(), patches[0].files[0].missing_targets.clone()), (STATE_INACTIVE, ids(&["patch_mod_a_mod_b"])));

  // Saved again: the fingerprints refreshed; the targets of a conflict without the patch among them
  save_patch(&ctx, &save, &[], "t2", before).unwrap();
  assert_eq!(patch_fragment_state(&inst::scan(&ctx), "patch_mod_a_mod_b", "scripts\\x.script", Some(after)).unwrap().status, STATE_OK);
  assert_eq!(patch_fragment_state(&inst::scan(&ctx), "patch_mod_a_mod_b", "scripts\\x.script", None).unwrap().status, STATE_UNKNOWN);
  assert!(patch_fragment_state(&inst::scan(&ctx), "patch_mod_a_mod_b", "scripts\\none.script", None).is_none());
  let installed = inst::scan(&ctx);
  assert_eq!(patch_targets(&ids(&["mod_a", "MOD_B", "patch_mod_a_mod_b", "mod_a"]), &installed).unwrap(), ids(&["mod_a", "mod_b"]));
  assert_eq!(patch_targets(&ids(&["mod_a", "patch_mod_a_mod_b"]), &installed).unwrap_err().code, ERR_TARGETS);
  assert_eq!(patch_targets(&ids(&["mod_a", "bad id"]), &installed).unwrap_err().code, ERR_TARGETS);
  let _ = std::fs::remove_dir_all(&root);
}

/// An addon of the tests in `addons\\<id>`: its manifest (`extra` — more lines of it) and files of `gamedata\\`.
fn test_addon(addons: &Path, id: &str, extra: &str, files: &[&str]) {
  write(&addons.join(id).join("addon.ltx"), format!("[addon]\nid = {id}\nversion = 1.0.0\ntype = script\n{extra}").as_bytes());
  for f in files {
    write(&addons.join(id).join("gamedata").join(f), format!("{f} of {id}\n").as_bytes());
  }
}

/// The states of the fragments as the plan decides them (`PlanContentMerge` in the engine): a target that is no side of
/// the file (`[private]`: `not_a_side`, its file gets no fingerprint); a file of a `file:` rule and a patch file `mod_*`
/// are not merged at all (`file_rule`, `patch_file`: the patches of the file are not read).
#[test]
fn the_state_of_a_fragment_as_the_plan_decides_it() {
  let root = temp("engine_state");
  let addons = root.join("addons");
  let files = ["scripts\\x.script", "scripts\\p.script", "configs\\r.ltx", "configs\\items\\mod_w_x.ltx"];
  test_addon(&addons, "mod_a", "", &files);
  test_addon(&addons, "mod_b", "[private]\nscripts\\p*\n", &files);
  let ctx = context(&root, Some(ids(&["gw_release"])));
  let file_rule = PlanRule { kind: "file".into(), winner: "mod_a".into(), target: index_name("configs\\r.ltx"), applied: true, ..Default::default() };
  let records = || {
    vec![
      record(&addons, "scripts\\x.script", &["mod_a", "mod_b"], ""),
      // [private] of mod_b: one side, not merged
      record(&addons, "scripts\\p.script", &["mod_a"], "one_addon"),
      record(&addons, "configs\\r.ltx", &[], "file_rule"),
      // A patch file of ContentPatches: gw_merge plan names it (the launcher does not guess it by the name)
      record(&addons, "configs\\items\\mod_w_x.ltx", &["mod_a", "mod_b"], "patch_file"),
      // --all-files: a file of one addon, nothing to merge - its side only
      PlanFile { extra: true, ..record(&addons, "scripts\\solo.script", &["mod_a"], "one_addon") },
    ]
  };
  let before = plan(&addons, &["mod_a", "mod_b"], records(), vec![file_rule.clone()]);
  let after = plan(&addons, &["mod_a", "mod_b", "patch_mod_a_mod_b"], records(), vec![file_rule]);
  let save = |file: &str, fragment: &str| PatchSave {
    id: "patch_mod_a_mod_b".into(),
    targets: ids(&["mod_a", "mod_b"]),
    name: "Патч".into(),
    file: file.into(),
    fragment: fragment.into(),
  };
  let state = |file: &str| patch_fragment_state(&inst::scan(&ctx), "patch_mod_a_mod_b", file, Some(after.clone())).unwrap();

  // The usual file: a side of both
  let ok = save_patch(&ctx, &save("scripts\\x.script", "function f() end\n"), &[], "t", before.clone()).unwrap();
  assert_eq!(state("scripts\\x.script").status, STATE_OK);
  let dir = PathBuf::from(&ok.dir);

  // Not a side of mod_b: only mod_a is fingerprinted (the engine checks the sides only)
  save_patch(&ctx, &save("scripts\\p.script", "function p() end\n"), &[], "t", before.clone()).unwrap();
  let p = state("scripts\\p.script");
  assert_eq!((p.status.as_str(), p.missing_targets.clone()), (STATE_NOT_A_SIDE, ids(&["mod_b"])));
  let hashes = parse_targets(&std::fs::read(targets_path(&dir)).unwrap());
  let of_p = hashes.get(&targets_section("scripts\\p.script")).unwrap();
  assert!(of_p.contains_key("mod_a") && !of_p.contains_key("mod_b"), "{:?}", of_p);

  // A file: rule: the file is not merged, the rule names its winner
  save_patch(&ctx, &save("configs\\r.ltx", "[s]\nk = 1\n"), &[], "t", before.clone()).unwrap();
  assert_eq!(
    state("configs/R.ltx"),
    FragmentState {
      file: index_name("configs/R.ltx"),
      status: STATE_NOT_MERGED.into(),
      reason: REASON_FILE_RULE.into(),
      rule_winner: "mod_a".into(),
      ..Default::default()
    }
  );

  // A patch file mod_*: the editor refuses it, nothing is written
  let patch_file = "configs\\items\\mod_w_x.ltx";
  assert_eq!(checked_file(patch_file).unwrap_err().code, ERR_PATCH_FILE);
  assert_eq!(checked_file("configs/items/MOD_w_x.ltx").unwrap_err().code, ERR_PATCH_FILE);
  assert_eq!(save_patch(&ctx, &save(patch_file, "[s]\nk = 1\n"), &[], "t", before).unwrap_err().code, ERR_PATCH_FILE);
  assert!(!fragment_path(&dir, &ids(&["configs", "items", "mod_w_x.ltx"])).exists());
  // ... and a fragment of it put by hand is "not merged" (the note patch_file of its record)
  write(&fragment_path(&dir, &ids(&["configs", "items", "mod_w_x.ltx"])), b"[s]\nk = 1\n");
  // The plan alone decides the sides: a file of one addon (an extra record of --all-files) has that side only; a file
  // the plan has no record of is served by no layer - no side, nothing guessed from the folders (mod_a has it on disk)
  write(&addons.join("mod_a/gamedata/scripts/solo.script"), b"solo\n");
  write(&addons.join("mod_a/gamedata/scripts/unplanned.script"), b"unplanned\n");
  for f in ["solo.script", "unplanned.script"] {
    write(&fragment_path(&dir, &ids(&["scripts", f])), b"function s() end\n");
  }
  let engine = EngineView::of(after.clone());
  assert!(engine.side_file("mod_a", &index_name("scripts\\solo.script")).is_some());
  assert!(engine.side_file("mod_b", &index_name("scripts\\solo.script")).is_none());
  assert!(engine.side_file("mod_a", &index_name("scripts\\unplanned.script")).is_none());
  assert_eq!(engine.not_merged(&index_name("scripts\\unplanned.script")), None);
  assert_eq!(engine.not_merged(&index_name("configs\\items\\mod_w_x.ltx")), Some((REASON_PATCH_FILE, String::new())));
  // An extra record is no merge: no sides for the preview
  assert!(sides_of_plan(&after, "scripts\\solo.script").is_empty());
  assert_eq!(sides_of_plan(&after, "scripts\\x.script").len(), 2);
  let list = list_patches(&inst::scan(&ctx), Some(after));
  let status_of = |file: &str| list[0].files.iter().find(|f| f.file == index_name(file)).cloned().unwrap();
  assert_eq!(status_of("scripts\\x.script").status, STATE_OK);
  assert_eq!(status_of("scripts\\p.script").status, STATE_NOT_A_SIDE);
  assert_eq!(status_of("configs\\r.ltx").reason, REASON_FILE_RULE);
  let by_patch_file = status_of(patch_file);
  assert_eq!((by_patch_file.status.as_str(), by_patch_file.reason.as_str()), (STATE_NOT_MERGED, REASON_PATCH_FILE));
  let solo = status_of("scripts\\solo.script");
  assert_eq!((solo.status.as_str(), solo.missing_targets.clone()), (STATE_NOT_A_SIDE, ids(&["mod_b"])));
  let unplanned = status_of("scripts\\unplanned.script");
  assert_eq!((unplanned.status.as_str(), unplanned.missing_targets.clone()), (STATE_NOT_A_SIDE, ids(&["mod_a", "mod_b"])));
  let _ = std::fs::remove_dir_all(&root);
}

/// The preview: a file the plan does not merge (a `file:` rule) — "not merged", the winner of the rule, no merge run;
/// another file without a loose base — `noBase`; no plan — `noPlan` with the reason.
#[tokio::test]
async fn the_preview_by_the_plan() {
  let root = temp("preview");
  let addons = root.join("addons");
  let file_rule = PlanRule { kind: "file".into(), winner: "mod_b".into(), target: index_name("configs\\r.ltx"), applied: true, ..Default::default() };
  let plan = plan(&addons, &["mod_a", "mod_b"], vec![record(&addons, "configs\\r.ltx", &[], "file_rule")], vec![file_rule]);
  let rules = crate::service::merge_report::stored_rules(&[]);
  let tool = std::env::temp_dir().join("gw_merge_patch_test_no_such_tool.exe");
  let targets = ids(&["mod_a", "mod_b"]);
  let fragment = "[s]\nk = 1\n";
  let view = preview(Some(&tool), None, "configs\\r.ltx", &[], &rules, "patch_mod_a_mod_b", &targets, fragment, None, Ok(&plan)).await;
  assert_eq!((view.state.as_str(), view.reason.as_str(), view.error.as_str()), (STATE_NOT_MERGED, REASON_FILE_RULE, "mod_b"));
  // Another file: the usual way (no base here)
  let other = preview(Some(&tool), None, "configs\\q.ltx", &[], &rules, "patch_mod_a_mod_b", &targets, fragment, None, Ok(&plan)).await;
  assert_eq!(other.state, "noBase");
  // No plan
  let u = crate::service::merge_plan::plan_of(&context(&root, None), &[], None, None, false, false).await.unwrap_err();
  let view = preview(Some(&tool), None, "configs\\r.ltx", &[], &rules, "patch_mod_a_mod_b", &targets, fragment, None, Err(&u)).await;
  assert_eq!((view.state.as_str(), view.reason.as_str()), ("noPlan", crate::service::merge_plan::REASON_NO_TOOL));
  let _ = std::fs::remove_dir_all(&root);
}
