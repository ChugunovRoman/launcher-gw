//! The shared test vectors (`testdata/vectors/*.json`): the launcher side.
//!
//! The canonical files are `catalog/validator/testvectors/` of the GW workspace (they ship with the validator to the
//! index repo); `testdata/vectors/` is their copy, kept identical by `GlobalWar/utils/testvectors/sync.py`
//! ([`copy_matches_the_canonical_files`] checks it when the workspace is there). The same vectors run against the
//! engine (`GlobalWar/utils/testvectors/engine_stand.py`: the engine functions copied out of `xray-16` and built with `cl`) and
//! the validator (`catalog/validator/tests/test_vectors.py`). A failing vector means the launcher drifted from the
//! engine: fix the code, not the vector (unless the rule itself changed — then every side).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::addon_author::{self, Findings, Level, Ltx};
use super::addon_catalog::{self, Compat};
use super::addon_slots;
use super::addons_ltx;
use super::unpack;

const FILES: [&str; 5] = ["api_version.json", "game_tags.json", "addons_ltx.json", "package_paths.json", "addon_game.json"];

fn copy_dir() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join("vectors")
}

fn load(name: &str) -> Value {
  let path = copy_dir().join(name);
  let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
  serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
  v[key].as_str().unwrap_or_else(|| panic!("no string '{}' in {}", key, v))
}

fn cases<'a>(v: &'a Value, key: &str) -> &'a Vec<Value> {
  v[key].as_array().unwrap_or_else(|| panic!("no array '{}'", key))
}

/// A temp folder of one test, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
  fn new(tag: &str, n: usize) -> Self {
    let dir = std::env::temp_dir().join(format!("gw_vectors_{}_{}_{}", tag, std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
  }
}

impl Drop for TempDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

#[test]
fn copy_matches_the_canonical_files() {
  let canonical = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("catalog").join("validator").join("testvectors");
  if !canonical.is_dir() {
    eprintln!("testvectors: no catalog/validator/testvectors next to launcher-new (not the GW workspace), skipped");
    return;
  }
  for name in FILES {
    let a = std::fs::read(canonical.join(name)).unwrap();
    let b = std::fs::read(copy_dir().join(name)).unwrap();
    assert!(a == b, "testdata/vectors/{} differs from catalog/validator/testvectors: run GlobalWar/utils/testvectors/sync.py", name);
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// api_min (engine ParseVersion / ParseAddonVersion / ApiMinFit)

#[test]
fn api_parse() {
  let v = load("api_version.json");
  for c in cases(&v, "parse") {
    let input = str_of(c, "in");
    let value = c["value"].as_str();
    let strict = c["strict"].as_bool().unwrap();
    // The lenient reader of manifests (api_compat) — the engine's ParseVersion
    assert_eq!(addon_catalog::parse_api(input).map(|v| v.to_string()).as_deref(), value, "parse_api({:?})", input);
    // The strict form of author mode — the catalog's parse_api_version
    let want = if strict { value } else { None };
    assert_eq!(addon_author::parse_api_version(input).map(addon_author::version_str).as_deref(), want, "parse_api_version({:?})", input);
  }
}

#[test]
fn api_compat() {
  let v = load("api_version.json");
  for c in cases(&v, "compat") {
    let engine = addon_catalog::parse_api(str_of(c, "engine"));
    let got = match addon_catalog::api_compat(str_of(c, "api_min"), engine) {
      Compat::Unknown => "unset",
      Compat::Compatible => "ok",
      Compat::NeedsNewerGame => "newer_game",
      Compat::NeedsAddonUpdate => "addon_update",
      Compat::EngineUnknown => "engine_unknown",
      // The releases of the game (`[addon] game`) are not a result of api_compat
      other @ (Compat::OtherGame | Compat::NoGame | Compat::GameUnknown) => panic!("api_compat gave {:?}", other),
    };
    assert_eq!(got, str_of(c, "expect"), "{}", c);
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// [addon] game (addon_catalog parse_games / mask_matches / the condition of a patch; gwcat parse_games)

fn strings<'a>(v: &'a Value, key: &str) -> Vec<&'a str> {
  cases(v, key).iter().map(|s| s.as_str().unwrap_or_else(|| panic!("'{}' of {}: not a string", key, v))).collect()
}

#[test]
fn game_parse() {
  let v = load("addon_game.json");
  for c in cases(&v, "parse") {
    let input = str_of(c, "in");
    let expect = &c["expect"];
    let got = addon_catalog::parse_games(input);
    match str_of(expect, "kind") {
      "unset" => assert_eq!(got.as_deref().ok(), Some(&[][..]), "{:?}: {:?}", input, got),
      "ok" => assert_eq!(got.map(|items| addon_catalog::games_text(&items)).as_deref(), Ok(str_of(expect, "value")), "{:?}", input),
      "error" => assert!(got.is_err(), "{:?} ({}): {:?}", input, str_of(expect, "why"), got),
      other => panic!("unknown kind '{}' in {}", other, c),
    }
  }
}

#[test]
fn game_match() {
  let v = load("addon_game.json");
  for c in cases(&v, "match") {
    let (mask, tag) = (str_of(c, "mask"), str_of(c, "tag"));
    let expect = c["expect"].as_bool().unwrap();
    assert_eq!(addon_catalog::mask_matches(mask, tag), expect, "{} ~ {}", mask, tag);
    // The same through an item of `[addon] game` against a release of that tag
    let release = addon_catalog::GameRelease { tag: tag.to_string(), ..Default::default() };
    assert_eq!(addon_catalog::games_compat(mask, Some(&release)).is_none(), expect, "games = {} on {}", mask, tag);
  }
}

#[test]
fn game_patch() {
  let v = load("addon_game.json");
  for c in cases(&v, "patch") {
    let release = addon_catalog::tests::release("Global-War-Dev", &strings(c, "chain"), &strings(c, "installed"));
    let cond = str_of(c, "cond");
    let expect = c["expect"].as_bool().unwrap();
    assert_eq!(release.has_patch_or_later(cond), expect, "{}", c);
    let games = format!("Global-War-Dev >= {}", cond);
    assert_eq!(addon_catalog::games_compat(&games, Some(&release)).is_none(), expect, "games = {}: {}", games, c);
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// appdata\addons.ltx (engine ParseSimpleIni + ReadLauncherList)

fn ltx_bytes(c: &Value) -> Vec<u8> {
  match c["hex"].as_str() {
    Some(hex) => (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect(),
    None => str_of(c, "text").as_bytes().to_vec(),
  }
}

#[test]
fn addons_ltx() {
  let v = load("addons_ltx.json");
  for (n, c) in cases(&v, "cases").iter().enumerate() {
    let name = str_of(c, "name");
    let bytes = ltx_bytes(c);
    let e = &c["expect"];
    let readable = if addon_slots::check_addons_ltx(&bytes).is_err() {
      "syntax"
    } else if addons_ltx::has_no_section(&bytes) {
      "no_section"
    } else {
      "ok"
    };
    assert_eq!(readable, str_of(e, "readable"), "{}: readable", name);

    // The other reader of the file (the slots, the rules of [conflicts]): the same syntax verdict
    let dir = TempDir::new("ltx", n);
    let file = dir.0.join("addons.ltx");
    std::fs::write(&file, &bytes).unwrap();
    assert_eq!(addon_slots::read_conflict_lines(&file).is_err(), readable == "syntax", "{}: read_conflict_lines", name);
    if readable != "ok" {
      continue;
    }

    let list = addons_ltx::read_list(&bytes);
    assert_eq!(list.is_list, e["is_list"].as_bool().unwrap(), "{}: is_list", name);
    let want = cases(e, "entries");
    let ids: Vec<&str> = list.entries.iter().map(|x| x.id.as_str()).collect();
    let want_ids: Vec<&str> = want.iter().map(|x| str_of(x, "id")).collect();
    assert_eq!(ids, want_ids, "{}: entries", name);
    for (got, want) in list.entries.iter().zip(want) {
      let utf8 = want["path_utf8"].as_bool().unwrap();
      assert_eq!(!got.path_not_utf8, utf8, "{}: [addon.{}] path_utf8", name, got.id);
      if utf8 {
        assert_eq!(got.get("path").unwrap_or(""), str_of(want, "path"), "{}: [addon.{}] path", name, got.id);
      }
      assert_eq!(got.enabled(), want["enabled"].as_bool().unwrap(), "{}: [addon.{}] enabled", name, got.id);
    }
  }
}

#[test]
fn addons_ltx_syntax_of_the_author_reader() {
  // Author mode reads addon.ltx with the strict reader of the validator (the same ParseSimpleIni): its input is text
  let v = load("addons_ltx.json");
  for c in cases(&v, "cases") {
    let Ok(text) = String::from_utf8(ltx_bytes(c)) else {
      continue;
    };
    let syntax = str_of(&c["expect"], "readable") == "syntax";
    assert_eq!(Ltx::parse(&text, false).is_err(), syntax, "{}", str_of(c, "name"));
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Package paths and the root of a working folder

#[test]
fn package_excluded_lists() {
  let v = load("package_paths.json");
  let list = |key: &str| -> Vec<String> { cases(&v["excluded"], key).iter().map(|x| x.as_str().unwrap().to_string()).collect() };
  assert_eq!(addon_author::EXCLUDED_DIRS.to_vec(), list("dirs"));
  assert_eq!(addon_author::EXCLUDED_FILES.to_vec(), list("files"));
  assert_eq!(crate::utils::exclude::DEFAULT_EXCLUDE_PATTERNS.to_vec(), list("masks"));
}

#[test]
fn package_names() {
  let v = load("package_paths.json");
  for c in cases(&v, "names") {
    let name = str_of(c, "in");
    let want = str_of(c, "expect");
    let mut f = Findings::default();
    let ok = addon_author::check_name(name, &mut f);
    let first_error = f.0.iter().find(|x| x.level == Level::Error).map(|x| x.code.as_str());
    assert_eq!(if ok { "ok" } else { first_error.unwrap_or("?") }, want, "check_name({:?})", name);
    let warnings: Vec<&str> = f.0.iter().filter(|x| x.level == Level::Warning).map(|x| x.code.as_str()).collect();
    assert_eq!(warnings, c["warning"].as_str().into_iter().collect::<Vec<_>>(), "check_name({:?}) warnings", name);
    // The installer (zip entries): the windows-name part of the rule
    if want == "ok" || want == "package_windows_name" {
      assert_eq!(unpack::is_portable_path(Path::new(name)), want == "ok", "is_portable_path({:?})", name);
    }
  }
}

#[test]
fn package_root_exclusions() {
  let v = load("package_paths.json");
  for (n, c) in cases(&v, "root").iter().enumerate() {
    let path = str_of(c, "path");
    let is_dir = c["dir"].as_bool().unwrap();
    let dir = TempDir::new("root", n);
    std::fs::write(dir.0.join("addon.ltx"), "[addon]\n").unwrap();
    let full = path.split('/').fold(dir.0.clone(), |p, part| p.join(part));
    std::fs::create_dir_all(if is_dir { full.as_path() } else { full.parent().unwrap() }).unwrap();
    let inner = if is_dir { format!("{}/x.bin", path) } else { path.to_string() };
    std::fs::write(inner.split('/').fold(dir.0.clone(), |p, part| p.join(part)), "x").unwrap();
    let mut f = Findings::default();
    let listing = addon_author::folder_files(&dir.0, &mut f);
    assert_eq!(!listing.files.contains_key(&inner), c["excluded"].as_bool().unwrap(), "{}", c);
    assert!(listing.files.contains_key("addon.ltx"));
  }
}
