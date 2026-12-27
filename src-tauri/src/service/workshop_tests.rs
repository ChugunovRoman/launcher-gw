//! The workshop (plans/addon_workshop): the template and its placeholders, the whitelist `.gitignore`, the id, the
//! update of the service files, git (the token only in the environment, explicit paths), the safety of the paths, the
//! URL of the request. No network: git runs only on local temp repos, and only when git is installed.

use std::path::{Path, PathBuf};

use base64::Engine;

use super::*;
use crate::service::addon_author::{self as author, Findings};
use crate::service::addon_author_publish::{create_release_body, NewRelease};
use crate::service::workshop_git as git;
use crate::service::workshop_github as gh;
use crate::service::workshop_template as tpl;

/// A temp folder of one test, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
  fn new(tag: &str) -> Self {
    let dir = std::env::temp_dir().join(format!("gw_workshop_{}_{}_{}", tag, std::process::id(), uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
  }
}

impl Drop for TempDir {
  fn drop(&mut self) {
    let _ = remove_dir_force(&self.0);
  }
}

fn request(id: &str, type_name: &str) -> CreateRequest {
  CreateRequest {
    id: id.into(),
    type_name: type_name.into(),
    name: "Мой аддон; лучший".into(),
    name_en: Some("My addon".into()),
    summary: None,
    description: Some("Описание\r\nв две строки".into()),
    authors: Some("Иван, Пётр".into()),
    maintainer: Some("@ivan-petrov".into()),
    license: String::new(),
    root: "D:/GW Addons".into(),
    game: None,
    game_version: None,
  }
}

fn file_text<'a>(files: &'a [(String, Vec<u8>)], path: &str) -> &'a str {
  let bytes = &files.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("no {}", path)).1;
  std::str::from_utf8(bytes).unwrap()
}

fn write_files(dir: &Path, files: &[(String, Vec<u8>)]) {
  for (path, bytes) in files {
    let dest = dir.join(path);
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(dest, bytes).unwrap();
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The template

#[test]
fn the_template_is_embedded_with_its_launcher_files() {
  assert!(tpl::template_version() >= 2);
  assert!(tpl::file("addon.ltx").is_some() && tpl::file("catalog/catalog.ltx").is_some());
  assert!(tpl::file(tpl::GITIGNORE_CARD).is_some());
  let files = tpl::addon_files();
  let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
  // The files of the launcher never go into an addon
  assert!(!paths.iter().any(|p| p.starts_with("history/") || *p == "TEMPLATE_VERSION" || *p == "gitignore.card"));
  for want in ["addon.ltx", "catalog/catalog.ltx", "catalog/description.md", "README.md", ".gitignore", ".gitattributes", ".github/workflows/validate.yml"] {
    assert!(paths.contains(&want), "{} missing in {:?}", want, paths);
  }
  // Every current service file has a snapshot in the history.
  for (path, bytes) in tpl::service_files(true) {
    let known = tpl::known_versions(&path);
    assert!(known.iter().any(|(v, t)| *v == tpl::template_version() && *t == tpl::text_lf(&bytes)), "{} is missing in the current template history", path);
  }
  assert!(tpl::service_files(false).iter().all(|(p, _)| !p.starts_with(".github/workflows/")));
}

#[test]
fn placeholders_are_filled_as_the_bot_fills_them() {
  let files = new_addon_files(&request("my_addon", "script"), "0.2.3");
  let manifest = file_text(&files, "addon.ltx");
  let catalog = file_text(&files, "catalog/catalog.ltx");
  for text in [manifest, catalog] {
    // Only the explanation of the template in a comment may still name a placeholder
    for line in text.lines() {
      let value = line.split(';').next().unwrap_or("");
      assert!(!value.contains("{{"), "a placeholder is left: {}", line);
    }
  }
  // newaddon.py: ';' of a value becomes ',', the summary is the name when empty, '@' of the login goes, the license is
  // CC-BY-NC-4.0 when empty
  let ini = Ltx::parse(catalog, true).unwrap();
  assert_eq!(ini.get("catalog", "name"), Some("Мой аддон, лучший"));
  assert_eq!(ini.get("catalog", "summary"), Some("Мой аддон, лучший"));
  assert_eq!(ini.get("catalog", "name_en"), Some("My addon"));
  assert_eq!(ini.get("catalog", "maintainers"), Some("ivan-petrov"));
  assert_eq!(ini.get("catalog", "authors"), Some("Иван, Пётр"));
  assert_eq!(ini.get("catalog", "license"), Some("CC-BY-NC-4.0"));
  assert_eq!(ini.get("catalog", "source"), None);

  // The type script: api_min, [lua] entry uncommented, the entry script exists
  let m = Ltx::parse(manifest, false).unwrap();
  assert_eq!(m.get("addon", "id"), Some("my_addon"));
  assert_eq!(m.get("addon", "type"), Some("script"));
  assert_eq!(m.get("addon", "version"), Some("0.1.0"));
  assert_eq!(m.get("addon", "api_min"), Some("0.2.3"));
  assert_eq!(m.get("addon", "game"), Some("Global-War-Dev"));
  assert_eq!(m.get("lua", "entry"), Some("my_addon_main"));
  let script = file_text(&files, "gamedata/scripts/my_addon_main.script");
  assert!(script.contains("function on_load(ctx)"));
  assert_eq!(file_text(&files, "catalog/description.md"), "Описание\nв две строки\n");
  // The whole new addon passes the check of the author without errors
  let t = TempDir::new("check");
  write_files(&t.0, &files);
  let check = author::check_folder(&t.0, None, Some("my_addon"));
  assert_eq!(check.errors, 0, "{:?}", check.findings);
  assert!(!check.findings.iter().any(|f| f.code == "manifest_no_game"));

  // A content addon: no api_min, no [lua], no script
  let files = new_addon_files(&request("my_textures", "graphics"), "0.2.3");
  let m = Ltx::parse(file_text(&files, "addon.ltx"), false).unwrap();
  assert_eq!(m.get("addon", "api_min"), None);
  assert_eq!(m.get("addon", "game"), Some("Global-War-Dev"));
  assert!(!m.has_section("lua"));
  assert!(!files.iter().any(|(p, _)| p.starts_with("gamedata/")));
  let mut f = Findings::default();
  let summary = author::check_manifest(file_text(&files, "addon.ltx").as_bytes(), &mut f, Some("my_textures")).unwrap();
  assert_eq!(f.errors(), 0, "{:?}", f.0);
  assert_eq!(summary.type_name, "graphics");
}

#[test]
fn fill_replaces_every_placeholder_of_the_bot() {
  let fields = tpl::Fields {
    id: "a_b".into(),
    type_name: "UI".into(),
    name: "N\nx".into(),
    summary: "S".into(),
    authors: "A;B".into(),
    maintainer: "@m".into(),
    license: "MIT".into(),
    source: "https://s".into(),
    permission: "https://p".into(),
  };
  let text = "{{id}} {{type}} {{name}} {{summary}} {{authors}} {{maintainer}} {{license}} {{source}} {{permission}}";
  assert_eq!(tpl::fill(text, &fields), "a_b ui N x S A,B m MIT https://s https://p");
}

#[test]
fn the_new_gitignore_is_the_whitelist_of_the_card() {
  let files = tpl::addon_files();
  let gitignore = file_text(&files, ".gitignore");
  assert_eq!(gitignore, tpl::text_lf(tpl::file(tpl::GITIGNORE_CARD).unwrap()));
  assert!(gitignore.lines().any(|l| l == "/*"));
  for keep in ["!/addon.ltx", "!/catalog/", "!/README*", "!/LICENSE*", "!/.github/", "!/.gitignore", "!/.gitattributes"] {
    assert!(gitignore.lines().any(|l| l == keep), "{} missing", keep);
  }
  assert!(tpl::gitignore_hides_gamedata(gitignore));
  // The rules of the check of gamedata/
  assert!(tpl::gitignore_hides_gamedata("gamedata/\n"));
  assert!(tpl::gitignore_hides_gamedata("*\n"));
  assert!(tpl::gitignore_hides_gamedata("/gamedata\n"));
  assert!(!tpl::gitignore_hides_gamedata("dist/\n*.zip\n__pycache__/\n"));
  assert!(!tpl::gitignore_hides_gamedata("/*\n!/gamedata/\n"));
  assert!(!tpl::gitignore_hides_gamedata("gamedata/scripts/\n"));
  assert!(!tpl::gitignore_hides_gamedata(""));

  // The real git agrees: the card is tracked, the files of the addon are not
  if git::version().is_none() {
    return;
  }
  let t = TempDir::new("ignore");
  write_files(&t.0, &new_addon_files(&request("my_addon", "script"), "0.1.0"));
  std::fs::write(t.0.join("gamedata").join("textures.dds"), b"x").unwrap();
  std::fs::create_dir_all(t.0.join("slots")).unwrap();
  std::fs::write(t.0.join("slots").join("a.ltx"), b"x").unwrap();
  git::init(&t.0).unwrap();
  let check = |p: &str| git::run(Some(&t.0), &["check-ignore", "-q", p], None, std::time::Duration::from_secs(30)).unwrap().ok();
  assert!(check("gamedata/scripts/my_addon_main.script"));
  assert!(check("gamedata/textures.dds"));
  assert!(check("slots/a.ltx"));
  assert!(!check("addon.ltx"));
  assert!(!check("catalog/catalog.ltx"));
  assert!(!check("README.md"));
  assert!(!check(".github/workflows/validate.yml"));
}

// ---------------------------------------------------------------------------------------------------------------------
// The id

#[test]
fn the_id_format_and_the_reserved_ids() {
  for ok in ["my_addon", "a", "x1_2", &"a".repeat(64)] {
    assert!(id_format_ok(ok), "{}", ok);
  }
  for bad in ["", "My_addon", "my-addon", "my addon", "мой", &"a".repeat(65), "a.b"] {
    assert!(!id_format_ok(bad), "{}", bad);
  }
  // gw_*, reserved_ids.ltx, the service repos and core
  for reserved in ["gw_eoc", "gw_anything", "addons", "global_war", "globalwar", "index", "template", "sdk", "core"] {
    assert!(id_reserved(reserved), "{}", reserved);
  }
  for free in ["gwd_quests", "my_addon", "gw", "cores"] {
    assert!(!id_reserved(free), "{}", free);
  }
  let (ids, prefixes) = parse_reserved(RESERVED_IDS_LTX);
  assert!(ids.contains(&"gw_eoc".to_string()) && prefixes.contains(&"gw_".to_string()));

  let t = TempDir::new("id");
  std::fs::create_dir_all(t.0.join("taken_folder")).unwrap();
  let other = t.0.join("other");
  std::fs::create_dir_all(&other).unwrap();
  std::fs::write(other.join("addon.ltx"), "[addon]\nid = renamed\nversion = 1.0.0\ntype = ui\n").unwrap();
  let entries = vec![WorkshopEntry {
    path: other.to_string_lossy().into_owned(),
    id: "listed".into(),
    mode: WorkshopMode::None,
    repo: None,
    issue: None,
    template_version: None,
    own_index_repo: None,
  }];
  let c = check_id_local("taken_folder", Some(&t.0), &entries);
  assert!(c.format_ok && !c.reserved && c.folder_taken && !c.workshop_taken && c.catalog_taken.is_none());
  assert!(check_id_local("listed", Some(&t.0), &entries).workshop_taken);
  // The id in addon.ltx of a listed folder counts too
  assert!(check_id_local("renamed", Some(&t.0), &entries).workshop_taken);
  let c = check_id_local("Bad-Id", Some(&t.0), &entries);
  assert!(!c.format_ok && !c.reserved && !c.folder_taken);
  assert!(check_id_local("gw_x", None, &[]).reserved);
  // The JSON the frontend reads
  let json = serde_json::to_value(check_id_local("free_id", None, &[])).unwrap();
  assert_eq!(json, serde_json::json!({ "format_ok": true, "reserved": false, "folder_taken": false, "workshop_taken": false, "catalog_taken": null }));
}

#[test]
fn create_validates_the_generated_module_and_target_releases() {
  let long = "x".repeat(60);
  for id in ["3d_hud", &long] {
    assert!(validate_create(&request(id, "script")).unwrap_err().starts_with(ERR_SCRIPT_ID));
    assert!(validate_create(&request(id, "content")).is_ok());
  }
  let mut r = request(&"a".repeat(59), "script");
  r.game_version = Some("Local build".into());
  r.game = Some("0.5*-Beta, Global-War-Dev >= patch3".into());
  validate_create(&r).unwrap();
  let files = new_addon_files(&r, "0.2.3");
  let ini = Ltx::parse(file_text(&files, "addon.ltx"), false).unwrap();
  assert_eq!(ini.get("addon", "game"), r.game.as_deref());
  assert_eq!(ini.get("addon", "api_min"), Some("0.2.3"));
  assert_eq!(ini.get("lua", "entry").unwrap().len(), 64);
  assert!(files.iter().any(|(p, _)| p == &format!("gamedata/scripts/{}_main.script", r.id)));
  for bad in ["", "  ", "Dev>=", "Dev,\nOther", "Dev,"] {
    r.game = Some(bad.into());
    assert!(validate_create(&r).unwrap_err().starts_with(ERR_BAD_GAME));
  }
}

#[test]
fn create_requests_are_checked() {
  assert!(validate_create(&request("my_addon", "script")).is_ok());
  let err = |r: CreateRequest| validate_create(&r).unwrap_err();
  assert!(err(request("gw_mine", "script")).starts_with(ERR_ID_RESERVED));
  assert!(err(request("My", "script")).starts_with(ERR_BAD_ID));
  assert!(err(request("my_addon", "total_conversion")).starts_with(ERR_BAD_TYPE));
  let mut r = request("my_addon", "ui");
  r.name = " ".into();
  assert!(err(r).starts_with(ERR_BAD_NAME));
  let mut r = request("my_addon", "ui");
  r.maintainer = Some("not a login".into());
  assert!(err(r).starts_with(ERR_BAD_FIELD));
  let mut r = request("my_addon", "ui");
  r.root = String::new();
  assert!(err(r).starts_with(ERR_NO_ROOT));
  // The request as the frontend sends it (`type`, nulls)
  let r: CreateRequest = serde_json::from_value(serde_json::json!({
    "id": "my_addon", "type": "script", "name": "X", "name_en": null, "summary": null, "description": null,
    "authors": null, "maintainer": null, "license": "MIT", "root": "D:/A", "game_version": null
  }))
  .unwrap();
  assert_eq!(r.type_name, "script");
}

// ---------------------------------------------------------------------------------------------------------------------
// The update of the template files

#[test]
fn template_diff_states() {
  let current = "new\n";
  let known = vec!["old\n".to_string(), "new\n".to_string()];
  assert_eq!(tpl::file_state_with(".gitattributes", None, current, &known), tpl::FileState::New);
  assert_eq!(tpl::file_state_with(".gitattributes", Some("new\r\n"), current, &known), tpl::FileState::Same);
  assert_eq!(tpl::file_state_with(".gitattributes", Some("old\n"), current, &known), tpl::FileState::Changed);
  assert_eq!(tpl::file_state_with(".gitattributes", Some("mine\n"), current, &known), tpl::FileState::UserChanged);
  // A .gitignore that would let gamedata/ into the repo is never written
  assert_eq!(tpl::file_state_with(".gitignore", Some("old\n"), "dist/\n", &known), tpl::FileState::Blocked);
  assert_eq!(tpl::file_state_with(".gitignore", None, "/*\n!/addon.ltx\n", &known), tpl::FileState::New);

  // A folder made from the template: everything is the same; a file changed by the author and a removed one
  let t = TempDir::new("diff");
  write_files(&t.0, &new_addon_files(&request("my_addon", "ui"), "0.1.0"));
  let diff = tpl::diff(&t.0, Some(1), true);
  assert_eq!(diff.to, tpl::template_version());
  assert!(diff.files.iter().all(|f| f.state == tpl::FileState::Same), "{:?}", diff.files.iter().map(|f| (&f.path, f.state)).collect::<Vec<_>>());
  assert_eq!(tpl::detect_version(&t.0), Some(tpl::template_version()));
  std::fs::write(t.0.join(".gitattributes"), "* text=auto\n").unwrap();
  std::fs::remove_file(t.0.join(".github").join("dependabot.yml")).unwrap();
  let diff = tpl::diff(&t.0, Some(1), true);
  let state = |p: &str| diff.files.iter().find(|f| f.path == p).unwrap().state;
  assert_eq!(state(".gitattributes"), tpl::FileState::UserChanged);
  assert_eq!(state(".github/dependabot.yml"), tpl::FileState::New);
  assert_eq!(state(".gitignore"), tpl::FileState::Same);
  assert_eq!(tpl::detect_version(&t.0), None);
  // "Own GitHub" without an index: no workflows in the diff
  assert!(tpl::diff(&t.0, Some(1), false).files.iter().all(|f| !f.path.starts_with(".github/workflows/")));
  // The JSON the frontend reads
  let json = serde_json::to_value(&diff).unwrap();
  assert_eq!(json["from"], 1);
  assert!(json["files"].as_array().unwrap().iter().any(|f| f["state"] == "user_changed" && f["old"].is_string()));
  assert!(json["files"].as_array().unwrap().iter().any(|f| f["state"] == "new" && f["old"].is_null()));

  // Applying writes only service files
  let written = apply_template(&t.0, &[".gitattributes".into(), ".github/dependabot.yml".into(), ".gitignore".into()], true).unwrap();
  assert_eq!(written, [".gitattributes", ".github/dependabot.yml"]);
  assert_eq!(tpl::detect_version(&t.0), Some(tpl::template_version()));
  assert!(apply_template(&t.0, &["addon.ltx".into()], true).unwrap_err().starts_with(ERR_BAD_FIELD));
  assert!(apply_template(&t.0, &["../x".into()], true).is_err());
}

// ---------------------------------------------------------------------------------------------------------------------
// git

#[test]
fn the_token_goes_only_into_the_environment() {
  let token = "ghp_SECRET0123456789";
  let env = git::git_env(Some(token));
  let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
  assert_eq!(get("GIT_CONFIG_COUNT").as_deref(), Some("1"));
  assert_eq!(get("GIT_CONFIG_KEY_0").as_deref(), Some("http.https://github.com/.extraHeader"));
  let basic = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{}", token));
  assert_eq!(get("GIT_CONFIG_VALUE_0"), Some(format!("Authorization: Basic {}", basic)));
  assert_eq!(get("GIT_TERMINAL_PROMPT").as_deref(), Some("0"));
  assert_eq!(get("GCM_INTERACTIVE").as_deref(), Some("never"));
  // Never in the arguments
  for args in [&["push", "--quiet", "-u", "origin", "HEAD"][..], &["clone", "--quiet", "https://github.com/o/r.git", "D:/x"][..], &["pull", "--rebase"][..]] {
    let full = git::full_args(args);
    assert!(full.iter().all(|a| !a.contains(token) && !a.contains(&basic) && !a.contains("Authorization")), "{:?}", full);
    assert!(full.windows(2).any(|w| w[0] == "-c" && w[1] == "credential.helper="));
  }
  // No token — no header at all
  let env = git::git_env(None);
  assert!(env.iter().all(|(k, _)| !k.starts_with("GIT_CONFIG_")));
  assert!(git::git_env(Some("")).iter().all(|(k, _)| !k.starts_with("GIT_CONFIG_")));
}

#[test]
fn git_versions_and_outputs() {
  assert_eq!(git::parse_version("git version 2.51.0.windows.2"), Some((2, 51, 0)));
  assert_eq!(git::parse_version("git version 2.31.1"), Some((2, 31, 1)));
  assert_eq!(git::parse_version("git version 2.30"), Some((2, 30, 0)));
  assert_eq!(git::parse_version("nope"), None);
  assert!(git::version_ok((2, 31, 0)) && git::version_ok((3, 0, 0)) && !git::version_ok((2, 30, 9)));

  let p = git::parse_porcelain(
    "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n\
     1 .M N... 100644 100644 100644 aaa bbb addon.ltx\n\
     2 R. N... 100644 100644 100644 aaa bbb R100 catalog/new name.md\tcatalog/old.md\n\
     ? gamedata/scripts/x.script\n? catalog/screenshots/01.webp\n",
  );
  assert_eq!(p.branch.as_deref(), Some("main"));
  assert_eq!(p.upstream.as_deref(), Some("origin/main"));
  assert_eq!((p.ahead, p.behind), (2, 1));
  assert_eq!(p.changed, ["addon.ltx", "catalog/new name.md", "gamedata/scripts/x.script", "catalog/screenshots/01.webp"]);
  assert!(git::parse_porcelain("# branch.head (detached)\n").branch.is_none());

  let log = git::parse_log("h1\u{1f}Fix card\u{1f}Ivan\u{1f}2026-12-01T10:00:00+03:00\u{1e}\nh2\u{1f}Create x\u{1f}Ivan\u{1f}2026-11-30T10:00:00+03:00\u{1e}\n", &["h1".to_string()]);
  assert_eq!(log.len(), 2);
  assert_eq!((log[0].hash.as_str(), log[0].message.as_str(), log[0].pushed), ("h1", "Fix card", false));
  assert!(log[1].pushed);

  assert_eq!(git::strip_credentials("https://user:secret@github.com/o/r.git"), "https://github.com/o/r.git");
  assert_eq!(git::strip_credentials("https://github.com/o/r.git"), "https://github.com/o/r.git");
  assert_eq!(repo_of_remote("https://x-access-token:t@github.com/Global-War-Addons/my_addon.git").as_deref(), Some("Global-War-Addons/my_addon"));
  assert_eq!(repo_of_remote("git@github.com:ivan/my_addon.git").as_deref(), Some("ivan/my_addon"));
  assert_eq!(repo_of_remote("https://gitlab.com/ivan/my_addon.git"), None);
}

#[test]
fn only_the_card_goes_into_git() {
  for card in ["addon.ltx", "catalog/catalog.ltx", "catalog/screenshots/01.webp", "README.md", "README.EN.md", "LICENSE", ".github/workflows/a.yml", ".gitignore", ".gitattributes"] {
    assert!(git::is_card_path(card), "{}", card);
  }
  for other in ["gamedata/scripts/a.script", "slots/x/gamedata/a.ltx", "merge/a.ltx", "notes.txt", "docs/README.md", "../addon.ltx", ".git/config", ".vscode/settings.json"] {
    assert!(!git::is_card_path(other), "{}", other);
  }
  if git::version().is_none() {
    return;
  }
  let t = TempDir::new("commit");
  write_files(&t.0, &new_addon_files(&request("my_addon", "script"), "0.1.0"));
  std::fs::write(t.0.join("notes.txt"), "local").unwrap();
  git::init(&t.0).unwrap();
  let run = |args: &[&str]| git::run_ok(Some(&t.0), args, None, std::time::Duration::from_secs(30)).unwrap();
  run(&["config", "user.name", "Test"]);
  run(&["config", "user.email", "test@example.org"]);
  let legacy = "catalog/old.PNG";
  std::fs::write(t.0.join(legacy), b"unwanted").unwrap();
  assert!(git::commit_paths(&t.0, &[legacy.into()], "Reject PNG").unwrap_err().starts_with(ERR_IMAGE));
  assert!(run(&["status", "--porcelain", "--", legacy]).stdout.is_empty());
  std::fs::remove_file(t.0.join(legacy)).unwrap();
  // Even when asked for the files of the addon, only the card is committed
  let mut paths = git::card_files(&t.0);
  paths.push("gamedata/scripts/my_addon_main.script".into());
  paths.push("notes.txt".into());
  assert!(git::commit_paths(&t.0, &paths, "Create my_addon from the template").unwrap());
  let tracked = run(&["ls-files"]).stdout;
  assert!(tracked.lines().any(|l| l == "addon.ltx") && tracked.lines().any(|l| l == "catalog/catalog.ltx"));
  assert!(!tracked.contains("gamedata/") && !tracked.contains("notes.txt"), "{}", tracked);
  assert!(!git::commit_paths(&t.0, &paths, "again").unwrap(), "nothing to commit");
  // A change of the card: status names it, gamedata never
  std::fs::write(t.0.join("catalog").join("description.md"), "changed\n").unwrap();
  std::fs::write(t.0.join("gamedata").join("scripts").join("my_addon_main.script"), "-- changed\n").unwrap();
  let state = git::status(&t.0, false, None).unwrap();
  assert!(state.has_git && state.remote.is_none());
  assert_eq!(state.branch.as_deref(), Some("main"));
  assert_eq!(state.dirty, ["catalog/description.md"]);
  assert_eq!(git::unpushed(&t.0).unwrap(), 0, "no remote: nothing to lose on GitHub");
  let log = git::log(&t.0, 10).unwrap();
  assert_eq!(log.len(), 1);
  assert_eq!(log[0].message, "Create my_addon from the template");
  // A removed card file is committed as a removal
  std::fs::remove_file(t.0.join("README.EN.md")).unwrap();
  let paths = git::card_paths_to_commit(&t.0).unwrap();
  assert!(paths.contains(&"README.EN.md".to_string()));
  assert!(git::commit_paths(&t.0, &paths, "Update the card").unwrap());
  assert!(!run(&["ls-files"]).stdout.contains("README.EN.md"));
  assert!(git::commit_paths(&t.0, &paths, "  ").unwrap_err().starts_with(git::ERR_EMPTY_MESSAGE));
}

fn local_git(dir: &Path, args: &[&str]) -> String {
  git::run_ok(Some(dir), args, None, std::time::Duration::from_secs(30)).unwrap().stdout.trim().to_string()
}

fn init_card(dir: &Path, text: &str) {
  git::init(dir).unwrap();
  local_git(dir, &["config", "user.name", "Test"]);
  local_git(dir, &["config", "user.email", "test@example.org"]);
  std::fs::write(dir.join("addon.ltx"), text).unwrap();
  git::commit_paths(dir, &["addon.ltx".into()], "Initial card").unwrap();
}

#[test]
fn adopting_a_clone_preserves_the_original_repo_and_its_index() {
  if git::version().is_none() {
    return;
  }
  let local = TempDir::new("adopt");
  let clone = TempDir::new("clone");
  init_card(&local.0, "local");
  init_card(&clone.0, "bot");
  let original = git::head(&local.0).unwrap();
  local_git(&local.0, &["branch", "my_work"]);
  std::fs::write(local.0.join("notes.txt"), "staged only").unwrap();
  local_git(&local.0, &["add", "--", "notes.txt"]);
  std::fs::write(local.0.join("notes.txt"), "working copy").unwrap();
  adopt_clone(&local.0, &clone.0).unwrap();
  assert_eq!(local_git(&local.0, &["show", "HEAD:addon.ltx"]), "local");
  assert_eq!(local_git(&local.0, &["--git-dir=.git/gw-local-backup", "rev-parse", "my_work"]), original);
  assert_eq!(local_git(&local.0, &["--git-dir=.git/gw-local-backup", "show", ":notes.txt"]), "staged only");
  assert_eq!(std::fs::read_to_string(local.0.join("notes.txt")).unwrap(), "working copy");
  assert_eq!(git::card_files(&local.0), ["addon.ltx"]);
}

#[test]
fn adopting_a_clone_leaves_a_linked_worktree_untouched() {
  let local = TempDir::new("worktree");
  let clone = TempDir::new("incoming");
  let gitfile = local.0.join(".git");
  std::fs::write(&gitfile, "gitdir: ../main/.git/worktrees/addon\n").unwrap();
  std::fs::write(clone.0.join("README.md"), "remote card").unwrap();
  assert!(adopt_clone(&local.0, &clone.0).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  assert_eq!(std::fs::read_to_string(gitfile).unwrap(), "gitdir: ../main/.git/worktrees/addon\n");
  assert!(!local.0.join("README.md").exists());
}

#[test]
fn push_refuses_private_history_even_after_a_file_is_deleted() {
  if !git::version().is_some_and(|(_, version)| git::version_ok(version)) {
    return;
  }
  let local = TempDir::new("push");
  let remote = TempDir::new("remote");
  init_card(&local.0, "card");
  std::fs::write(local.0.join("README.md"), "description").unwrap();
  git::commit_paths(&local.0, &["README.md".into()], "Add a readme").unwrap();
  local_git(&remote.0, &["init", "--bare", "--initial-branch=main"]);
  git::set_remote(&local.0, remote.0.to_str().unwrap()).unwrap();
  git::push(&local.0, None).unwrap();
  let first = git::head(&local.0).unwrap();
  assert_eq!(local_git(&local.0, &["rev-parse", "@{u}"]), first);
  std::fs::create_dir(local.0.join("gamedata")).unwrap();
  std::fs::write(local.0.join("gamedata/data.txt"), "private").unwrap();
  local_git(&local.0, &["add", "--", "gamedata/data.txt"]);
  local_git(&local.0, &["commit", "-m", "private"]);
  local_git(&local.0, &["rm", "--", "gamedata/data.txt"]);
  local_git(&local.0, &["commit", "-m", "removed"]);
  assert_eq!(git::push(&local.0, None).unwrap_err(), format!("{}: gamedata/data.txt", git::ERR_PRIVATE_HISTORY));
  assert_eq!(git::head(&remote.0).unwrap(), first);
  let tip = git::head(&local.0).unwrap();
  assert!(git::check_card_history(&local.0, &tip, None).is_err());
  std::fs::write(local.0.join("addon.ltx"), "edited").unwrap();
  git::commit_paths(&local.0, &["addon.ltx".into()], "Changed card").unwrap();
  git::check_card_history(&local.0, &git::head(&local.0).unwrap(), Some(&tip)).unwrap();
}

#[test]
fn own_repo_removes_only_unmodified_template_workflows() {
  let dir = TempDir::new("workflows");
  write_files(&dir.0, &new_addon_files(&request("my_addon", "script"), "0.1.0"));
  let release = dir.0.join(".github/workflows/release.yml");
  std::fs::write(&release, "name: My own release\n").unwrap();
  let removed = remove_template_workflows(&dir.0).unwrap();
  assert_eq!(std::fs::read_to_string(release).unwrap(), "name: My own release\n");
  assert!(removed.iter().any(|name| name.ends_with("/validate.yml")));
  assert!(removed.iter().all(|name| !dir.0.join(name).exists()));
  assert!(remove_template_workflows(&dir.0).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------------
// Paths

#[test]
fn folders_of_the_game_are_never_deleted_or_used() {
  let t = TempDir::new("paths");
  let game = t.0.join("GW");
  let addons = game.join("addons");
  let root = t.0.join("GW Addons");
  let addon = root.join("my_addon");
  for d in [&addons, &addon] {
    std::fs::create_dir_all(d).unwrap();
  }
  std::fs::write(addon.join("addon.ltx"), "[addon]\nid = my_addon\n").unwrap();
  let in_game = addons.join("my_addon");
  std::fs::create_dir_all(&in_game).unwrap();
  std::fs::write(in_game.join("addon.ltx"), "[addon]\nid = my_addon\n").unwrap();
  let dirs = vec![game.clone(), addons.clone()];

  assert!(check_deletable(&addon, &dirs, Some(&root)).is_ok());
  // Inside a game install, the install itself, a folder above it
  assert!(check_deletable(&in_game, &dirs, Some(&root)).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  assert!(check_deletable(&game, &dirs, Some(&root)).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  assert!(check_deletable(&t.0, &dirs, Some(&root)).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  // The folder of the addons itself; a folder without addon.ltx; a relative path
  assert!(check_deletable(&root, &dirs, Some(&root)).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  let plain = root.join("plain");
  std::fs::create_dir_all(&plain).unwrap();
  assert!(check_deletable(&plain, &dirs, Some(&root)).unwrap_err().starts_with(ERR_NOT_ADDON));
  assert!(check_deletable(Path::new("relative/x"), &dirs, None).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  // Spelled another way: still inside the game
  let sneaky = root.join("..").join("GW").join("addons").join("my_addon");
  assert!(check_deletable(&sneaky, &dirs, Some(&root)).is_err());
  if cfg!(windows) {
    let upper = PathBuf::from(in_game.to_string_lossy().to_uppercase());
    assert!(game_conflict(&upper, &dirs).is_some());
  }

  // A relocation or the folder of the addons inside a game install is refused
  assert!(game_conflict(&addons.join("new_place"), &dirs).is_some());
  assert!(game_conflict(&root.join("new_place"), &dirs).is_none());
  assert!(check_root(&addons.join("mine"), &dirs).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  assert!(check_root(&t.0, &dirs).unwrap_err().starts_with(ERR_UNSAFE_PATH), "a folder holding the game");
  assert_eq!(check_root(&root, &dirs), Ok(false));
  assert!(check_root(Path::new("relative"), &dirs).unwrap_err().starts_with(ERR_ROOT));
  assert!(is_inside(&addon, &root) && !is_inside(&root, &addon) && !is_inside(&t.0.join("GW Addons2"), &root));

  // The removal takes read-only files (git objects on Windows) too
  let ro = addon.join("ro.txt");
  std::fs::write(&ro, "x").unwrap();
  let mut perms = std::fs::metadata(&ro).unwrap().permissions();
  perms.set_readonly(true);
  std::fs::set_permissions(&ro, perms).unwrap();
  remove_dir_force(&addon).unwrap();
  assert!(!addon.exists());
}

// ---------------------------------------------------------------------------------------------------------------------
// The request, the releases, the publication

#[test]
fn the_url_of_the_request_has_every_field_encoded() {
  let url = gh::application_url(&gh::ApplicationFields {
    id: "my_addon".into(),
    type_name: "script".into(),
    name: "Мой аддон & co".into(),
    summary: "One line: a+b=c?".into(),
    source: "https://example.org/x?y=1".into(),
    license: "CC-BY-NC-4.0".into(),
    authors: "Ivan, Petr".into(),
    permission: String::new(),
    maintainer: "@ivan-petrov".into(),
  });
  assert!(url.starts_with("https://github.com/Global-War-Addons/index/issues/new?template=new-addon.yml&title=New%20addon%3A%20my_addon&"), "{}", url);
  let query = url.split_once('?').unwrap().1;
  let params: Vec<(&str, String)> = query.split('&').map(|kv| {
    let (k, v) = kv.split_once('=').unwrap();
    (k, urlencoding::decode(v).unwrap().into_owned())
  }).collect();
  let get = |k: &str| params.iter().find(|(key, _)| *key == k).map(|(_, v)| v.as_str());
  assert_eq!(get("title"), Some("New addon: my_addon"));
  assert_eq!(get("addon_id"), Some("my_addon"));
  assert_eq!(get("type"), Some("script"));
  assert_eq!(get("name"), Some("Мой аддон & co"));
  assert_eq!(get("summary"), Some("One line: a+b=c?"));
  assert_eq!(get("source"), Some("https://example.org/x?y=1"));
  assert_eq!(get("authors"), Some("Ivan, Petr"));
  assert_eq!(get("maintainer"), Some("ivan-petrov"));
  assert_eq!(get("permission"), None, "an empty field is left out");
  // Nothing of a value breaks the query
  assert_eq!(params.len(), 10);
  assert!(!url.contains(' ') && !url.contains("Мой"));
}

#[test]
fn the_body_of_a_request_names_its_id() {
  let body = "### Addon id / id аддона\n\nmy_addon\n\n### Type / тип\n\nscript\n";
  assert_eq!(gh::body_addon_id(body).as_deref(), Some("my_addon"));
  assert_eq!(gh::body_addon_id("### Name / название\n\nx\n"), None);
  assert_eq!(gh::token_kind("github_pat_x", None), Some("fine_grained"));
  assert_eq!(gh::token_kind("ghp_x", None), Some("classic"));
  assert_eq!(gh::token_kind("x", Some(&vec!["repo".into()])), Some("classic"));
  assert_eq!(gh::token_kind("x", None), None);
  assert_eq!(gh::parse_scopes("repo, workflow,  "), ["repo", "workflow"]);
  // The template has workflows: a push of them needs `workflow` too
  assert!(gh::scopes_allow_public_repos(&["public_repo".into(), "workflow".into()]));
  assert!(gh::scopes_allow_public_repos(&["repo".into(), "workflow".into()]));
  assert!(!gh::scopes_allow_public_repos(&["public_repo".into()]) && !gh::scopes_allow_public_repos(&["gist".into()]));
  assert_eq!(gh::missing_scopes(&["public_repo".into()]), ["workflow"]);
  assert_eq!(gh::missing_scopes(&[]), ["public_repo", "workflow"]);
}

#[test]
fn release_states_of_the_index() {
  let state = serde_json::json!({
    "id": "my_addon",
    "repo": "Global-War-Addons/my_addon",
    "versions": {
      "1.0.0": { "status": "listed", "reason": "approved by a moderator", "checked_at": "2026-12-01T11:49:49Z", "issue": 3 },
      "1.1.0": { "status": "invalid", "issue": 7 },
      "1.2.0": { "status": "pending" },
      "0.9.0": { "status": "rejected", "reason": "no license" },
      "0.8.0": { "status": "yanked", "reason": "a package asset changed after the check" },
      "0.7.0": { "status": "gone" }
    }
  });
  let list = release_statuses(&state);
  let versions: Vec<&str> = list.iter().map(|r| r.version.as_str()).collect();
  assert_eq!(versions, ["1.2.0", "1.1.0", "1.0.0", "0.9.0", "0.8.0", "0.7.0"]);
  let of = |v: &str| list.iter().find(|r| r.version == v).unwrap();
  assert_eq!(of("1.2.0").status, "pending");
  assert_eq!(of("1.1.0").status, "invalid");
  assert_eq!(of("1.1.0").url.as_deref(), Some("https://github.com/Global-War-Addons/my_addon/issues/7"));
  assert_eq!(of("1.0.0").status, "listed");
  assert_eq!(of("1.0.0").date.as_deref(), Some("2026-12-01T11:49:49Z"));
  assert_eq!(of("0.9.0").status, "rejected");
  assert_eq!(of("0.9.0").reason.as_deref(), Some("no license"));
  assert_eq!(of("0.8.0").status, "yanked");
  assert_eq!(of("0.7.0").status, "unknown");
  assert!(release_statuses(&serde_json::json!({})).is_empty());
}

#[test]
fn a_release_is_made_at_the_commit_of_the_card() {
  let mut new = NewRelease { tag: "v1.0.0".into(), name: "1.0.0".into(), body: String::new(), draft: true, prerelease: false, target_commitish: None };
  assert!(create_release_body(&new).get("target_commitish").is_none());
  new.target_commitish = Some("0123abcd".into());
  assert_eq!(create_release_body(&new)["target_commitish"], "0123abcd");
  // The options of the view: camelCase as the other options, snake_case accepted too
  let o: crate::service::addon_author_publish::PublishOptions = serde_json::from_str(r#"{"targetCommitish": "abc"}"#).unwrap();
  assert_eq!(o.target_commitish.as_deref(), Some("abc"));
  let o: crate::service::addon_author_publish::PublishOptions = serde_json::from_str(r#"{"target_commitish": "def"}"#).unwrap();
  assert_eq!(o.target_commitish.as_deref(), Some("def"));
  let o: crate::service::addon_author_publish::PublishOptions = serde_json::from_str("{}").unwrap();
  assert!(o.target_commitish.is_none());
}

// ---------------------------------------------------------------------------------------------------------------------
// The manifest and the card

#[test]
fn the_manifest_is_edited_in_place() {
  let files = new_addon_files(&request("my_addon", "script"), "0.1.0");
  let old = file_text(&files, "addon.ltx").to_string();
  let t = TempDir::new("manifest");
  write_files(&t.0, &files);
  let mut m = read_manifest(&t.0).unwrap();
  assert_eq!(m.lua_entry.as_deref(), Some("my_addon_main"));
  assert_eq!(m.api_min.as_deref(), Some("0.1.0"));
  assert!(m.capabilities.is_empty());
  m.version = "1.2.0".into();
  m.depends = vec!["gw_npc".into(), "other_addon >=1.2.0".into()];
  m.load_after = vec!["other_addon".into()];
  m.capabilities = vec!["fs_write".into()];
  // [addon] game: written as the validator normalizes it
  m.game = Some(" 0.5*-Beta,Global-War-Dev>=p3 ".into());
  let saved = save_manifest(&t.0, &m).unwrap();
  assert_eq!(saved.version, "1.2.0");
  assert_eq!(saved.depends, ["gw_npc", "other_addon >=1.2.0"]);
  assert_eq!(saved.load_after, ["other_addon"]);
  assert_eq!(saved.capabilities, ["fs_write"]);
  assert_eq!(saved.game.as_deref(), Some("0.5*-Beta, Global-War-Dev >= p3"));
  let text = std::fs::read_to_string(t.0.join("addon.ltx")).unwrap();
  // The comments of the template stay
  let comments_before = old.lines().filter(|l| l.trim_start().starts_with(';') && l.len() > 20).count();
  let comments_after = text.lines().filter(|l| l.trim_start().starts_with(';') && l.len() > 20).count();
  assert!(comments_after + 4 >= comments_before, "{}", text);
  let mut f = Findings::default();
  author::check_manifest(text.as_bytes(), &mut f, Some("my_addon")).unwrap();
  assert_eq!(f.errors(), 0, "{:?}\n{}", f.0, text);
  // An unchanged `game` stays as the author wrote it: only a changed one is normalized
  std::fs::write(t.0.join("addon.ltx"), text.replace("0.5*-Beta, Global-War-Dev >= p3", "0.5*-Beta,Global-War-Dev>=p3")).unwrap();
  let mut kept = read_manifest(&t.0).unwrap();
  assert_eq!(kept.game.as_deref(), Some("0.5*-Beta,Global-War-Dev>=p3"));
  kept.version = "1.2.1".into();
  assert_eq!(save_manifest(&t.0, &kept).unwrap().game.as_deref(), Some("0.5*-Beta,Global-War-Dev>=p3"));
  m.version = "1.2.1".into();

  // The capability off, no lua, no api_min
  m.capabilities.clear();
  m.lua_entry = None;
  m.api_min = None;
  m.depends.clear();
  m.game = None;
  let saved = save_manifest(&t.0, &m).unwrap();
  assert!(saved.capabilities.is_empty() && saved.lua_entry.is_none() && saved.api_min.is_none() && saved.depends.is_empty() && saved.game.is_none());
  // Wrong values are refused before anything is written
  let mut bad = saved.clone();
  bad.version = "1.2".into();
  assert!(save_manifest(&t.0, &bad).unwrap_err().starts_with(ERR_MANIFEST));
  let mut bad = saved.clone();
  bad.depends = vec!["x; y".into()];
  assert!(save_manifest(&t.0, &bad).is_err());
  let mut bad = saved.clone();
  bad.capabilities = vec!["net".into()];
  assert!(save_manifest(&t.0, &bad).is_err());
  let mut bad = saved.clone();
  bad.game = Some("0.4 Alpha".into());
  assert!(save_manifest(&t.0, &bad).unwrap_err().starts_with(ERR_MANIFEST));

  assert_eq!(bump("1.2.3", "patch").as_deref(), Some("1.2.4"));
  assert_eq!(bump("1.2.3", "minor").as_deref(), Some("1.3.0"));
  assert_eq!(bump("1.2.3", "major").as_deref(), Some("2.0.0"));
  assert_eq!(bump("1.2", "patch"), None);
  assert_eq!(bump_version(&t.0, "minor").unwrap().version, "1.3.0");
  // The JSON the frontend reads: `type`, snake_case
  let json = serde_json::to_value(read_manifest(&t.0).unwrap()).unwrap();
  assert_eq!(json["type"], "script");
  assert!(json.get("lua_entry").is_some() && json.get("load_after").is_some());
}

#[test]
fn the_card_is_written_only_into_catalog() {
  let t = TempDir::new("card");
  write_files(&t.0, &new_addon_files(&request("my_addon", "ui"), "0.1.0"));
  let mut card = read_card(&t.0).unwrap();
  // `name =` of the template is shown as ru (the card edits ru and en)
  assert_eq!(card.name.get("ru").map(String::as_str), Some("Мой аддон, лучший"));
  assert!(!card.name.contains_key(""));
  assert_eq!(card.name.get("en").map(String::as_str), Some("My addon"));
  card.name.remove("en");
  card.name.insert("ru".into(), "Мой".into());
  card.summary.insert("en".into(), "Short".into());
  card.tags = vec!["Gameplay".into(), "ui".into()];
  card.homepage = "https://example.org//page".into();
  card.description.insert("en".into(), "English".into());
  card.description.remove("");
  // A 1x1 PNG
  let png = base64::engine::general_purpose::STANDARD
    .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
    .unwrap();
  let webp = base64::engine::general_purpose::STANDARD.decode(concat!(
    "UklGRigBAABXRUJQVlA4WAoAAAAQAAAA/wAA/wAAQUxQSBoAAAABDzD/ERGCTNqm/k33nIMuov8TQAZ0PvgqIFZQOCDo",
    "AAAA8BQAnQEqAAEAAT4xGItEIiGhEhi8ACADBLS3cLsAjQ4D8AABHsDNki5ZBQ2SLlkFDZIuWQUNki5ZBQ2SLlkFDZI",
    "uVwUrgsbls/ptgMI0wFkCQuMgoRvWFDYpuxMVqbpgLIEhcZBQjesKGxTdiYrU3TAWQJC4yChG9YUNim7ExWpumAsgSF",
    "xkFCN6wobEktFRKvYDde0OjaiYrYFkFDZIuWQUNki5ZBQ2SLlkFDZIfAAA/v/p1kAAT/++jv//5xLHU7u7P//153Od",
    "RqHnTnTnTnTnTkvLwws0xZpizTFmmLNMWZgAAAAAAA==",
  )).unwrap();
  let legacy_path = t.0.join("catalog").join(author::LEGACY_ICON_NAME);
  let webp_path = t.0.join("catalog").join(author::ICON_NAME);
  std::fs::write(&legacy_path, &png).unwrap();
  assert_eq!(read_card(&t.0).unwrap().icon, Some(data_url(&png, "image/png")));
  let mislabeled = ImagesArg::Images(CardImages { icon: Some(data_url(&png, "image/webp")), screenshots: None });
  assert!(save_card(&t.0, &card, Some(&mislabeled)).unwrap_err().ends_with("catalog_icon_format"));
  for shot in [data_url(&png, "image/png"), data_url(&png, "image/webp"), "old.PNG".to_string()] {
    let bad = ImagesArg::Images(CardImages { icon: None, screenshots: Some(vec![shot]) });
    assert!(save_card(&t.0, &card, Some(&bad)).unwrap_err().starts_with(ERR_IMAGE));
  }
  let mut small = webp.clone();
  small[24] = 127;
  let wrong_size = ImagesArg::Images(CardImages { icon: Some(data_url(&small, "image/webp")), screenshots: None });
  assert!(save_card(&t.0, &card, Some(&wrong_size)).unwrap_err().ends_with("catalog_icon_size"));
  let images = ImagesArg::Images(CardImages {
    icon: Some(data_url(&webp, "image/webp")),
    screenshots: Some(vec![data_url(&webp, "image/webp")]),
  });
  std::fs::create_dir(&webp_path).unwrap();
  assert!(save_card(&t.0, &card, Some(&images)).is_err());
  assert_eq!(std::fs::read(&legacy_path).unwrap(), png);
  std::fs::remove_dir(&webp_path).unwrap();

  let saved = save_card(&t.0, &card, Some(&images)).unwrap();
  assert_eq!(saved.name.get("ru").map(String::as_str), Some("Мой"));
  assert!(!saved.name.contains_key("en"));
  assert_eq!(saved.summary.get("en").map(String::as_str), Some("Short"));
  assert_eq!(saved.tags, ["gameplay", "ui"]);
  assert_eq!(saved.homepage, "https://example.org//page");
  assert_eq!(saved.description.keys().collect::<Vec<_>>(), ["en"]);
  assert_eq!(saved.icon, Some(data_url(&webp, "image/webp")));
  assert_eq!(std::fs::read(&webp_path).unwrap(), webp);
  assert!(!legacy_path.exists());
  assert_eq!(saved.screenshots.len(), 1);
  assert!(t.0.join("catalog").join("screenshots").join("01.webp").is_file());
  assert!(!t.0.join("catalog").join("description.md").exists());
  // Keep the screenshot by its name, drop the icon
  std::fs::write(&legacy_path, &png).unwrap();
  assert_eq!(read_card(&t.0).unwrap().icon, saved.icon);
  let images = ImagesArg::Images(CardImages { icon: Some(String::new()), screenshots: Some(vec!["01.webp".into()]) });
  let saved = save_card(&t.0, &saved, Some(&images)).unwrap();
  assert!(saved.icon.is_none() && saved.screenshots.len() == 1);
  assert!(!legacy_path.exists() && !webp_path.exists());
  // Names outside screenshots/ and wrong links are refused
  let images = ImagesArg::Images(CardImages { icon: None, screenshots: Some(vec!["../../addon.ltx".into()]) });
  assert!(save_card(&t.0, &saved, Some(&images)).unwrap_err().starts_with(ERR_IMAGE));
  let mut bad = saved.clone();
  bad.source = "javascript:alert(1)".into();
  assert!(save_card(&t.0, &bad, None).unwrap_err().starts_with(ERR_CARD));
  let mut bad = saved.clone();
  bad.name.insert("../x".into(), "y".into());
  assert!(save_card(&t.0, &bad, None).is_err());
  // The `images` argument: a flag or the images
  assert_eq!(serde_json::from_value::<ImagesArg>(serde_json::json!(false)).unwrap(), ImagesArg::Flag(false));
  assert!(matches!(serde_json::from_value::<ImagesArg>(serde_json::json!({ "icon": null })).unwrap(), ImagesArg::Images(_)));
  // The check of the author reads the card without errors of the card
  let check = author::check_folder(&t.0, None, Some("my_addon"));
  assert!(check.findings.iter().all(|f| !f.code.starts_with("catalog_") || f.level != author::Level::Error), "{:?}", check.findings);
}

#[test]
fn a_workshop_tile_reads_the_folder() {
  let t = TempDir::new("tile");
  write_files(&t.0, &new_addon_files(&request("my_addon", "script"), "0.1.0"));
  let entry = WorkshopEntry {
    path: t.0.to_string_lossy().into_owned(),
    id: "my_addon".into(),
    mode: WorkshopMode::Official,
    repo: None,
    issue: Some(5),
    template_version: Some(tpl::template_version()),
    own_index_repo: None,
  };
  let view = addon_view(&entry, vec!["GW 1.4".into()], false);
  assert!(view.exists && !view.id_mismatch && !view.template_update);
  assert_eq!(view.name.as_deref(), Some("Мой аддон, лучший"));
  assert_eq!(view.version.as_deref(), Some("0.1.0"));
  assert_eq!(view.type_name.as_deref(), Some("script"));
  assert!(view.git.is_none());
  let json = serde_json::to_value(&view).unwrap();
  assert_eq!(json["type"], "script");
  assert_eq!(json["mode"], "official");
  assert_eq!(json["linked_versions"], serde_json::json!(["GW 1.4"]));
  assert_eq!(json["issue"], 5);
  // A folder that is gone; an id changed by hand
  let gone = WorkshopEntry { path: t.0.join("nope").to_string_lossy().into_owned(), ..entry.clone() };
  assert!(!addon_view(&gone, Vec::new(), false).exists);
  let renamed = WorkshopEntry { id: "old_id".into(), ..entry.clone() };
  assert!(addon_view(&renamed, Vec::new(), false).id_mismatch);
  let imported = import_entry(&t.0).unwrap();
  assert_eq!((imported.id.as_str(), imported.mode, imported.template_version), ("my_addon", WorkshopMode::None, Some(tpl::template_version())));
}

#[test]
fn the_ltx_editor_keeps_the_layout() {
  let text = "; head\r\n[addon]\r\nid       = x       ; = the repo\r\n; api_min = 0.1.0       ; note\r\n\r\n[capabilities]\r\n; fs_write   ; io.open\r\n";
  let mut doc = LtxDoc::parse(text, false);
  doc.set("addon", "id", "longer_id");
  doc.set("addon", "api_min", "0.2.0");
  doc.set("addon", "depends", "a, b");
  doc.set_flag("capabilities", "fs_write", true);
  doc.set_flag("capabilities", "ffi", true);
  let out = doc.render();
  assert!(out.contains("\r\n") && !out.replace("\r\n", "").contains('\n'), "CRLF kept");
  let ini = Ltx::parse(&out, false).unwrap();
  assert_eq!(ini.get("addon", "id"), Some("longer_id"));
  assert_eq!(ini.get("addon", "api_min"), Some("0.2.0"));
  assert_eq!(ini.get("addon", "depends"), Some("a, b"));
  assert!(ini.has_key("capabilities", "fs_write") && ini.has_key("capabilities", "ffi"));
  assert!(out.contains("; = the repo") && out.contains("; note") && out.contains("; io.open"), "{}", out);
  let mut doc = LtxDoc::parse(&out, false);
  doc.set_flag("capabilities", "fs_write", false);
  doc.remove_key("addon", "depends");
  let ini = Ltx::parse(&doc.render(), false).unwrap();
  assert!(!ini.has_key("capabilities", "fs_write") && ini.get("addon", "depends").is_none());
  // catalog.ltx: a link with "//" is a value
  let mut doc = LtxDoc::parse("[catalog]\n; homepage  = https://...\n", true);
  doc.set("catalog", "homepage", "https://a.org//b");
  assert_eq!(Ltx::parse(&doc.render(), true).unwrap().get("catalog", "homepage"), Some("https://a.org//b"));
}

#[test]
fn a_saved_card_keeps_ru_instead_of_the_key_without_a_language() {
  let t = TempDir::new("card_ru");
  write_files(&t.0, &new_addon_files(&request("my_addon", "content"), "0.1.0"));
  let card = read_card(&t.0).unwrap();
  save_card(&t.0, &card, None).unwrap();
  let text = std::fs::read_to_string(t.0.join("catalog").join("catalog.ltx")).unwrap();
  assert!(text.lines().any(|l| l.trim_start().starts_with("name_ru")), "{}", text);
  assert!(!text.lines().any(|l| l.split('=').next().is_some_and(|k| k.trim() == "name")), "{}", text);
  assert_eq!(read_card(&t.0).unwrap().name, card.name);
}

#[test]
fn open_target_opens_only_the_folder_and_text_files_of_the_card() {
  let t = TempDir::new("open");
  write_files(&t.0, &new_addon_files(&request("my_addon", "content"), "0.1.0"));
  std::fs::create_dir_all(t.0.join("gamedata")).unwrap();
  std::fs::write(t.0.join("gamedata").join("run.bat"), "echo").unwrap();
  std::fs::write(t.0.join("tool.exe"), "MZ").unwrap();
  std::fs::write(t.0.join("README.md"), "# x").unwrap();
  assert!(open_target(&t.0, "").is_ok());
  assert!(open_target(&t.0, "gamedata").is_ok());
  assert!(open_target(&t.0, "addon.ltx").is_ok());
  assert!(open_target(&t.0, "README.md").is_ok());
  assert!(open_target(&t.0, "catalog/catalog.ltx").is_ok());
  for bad in ["gamedata/run.bat", "tool.exe", "../x", "C:/Windows", "missing.ltx", "catalog/../tool.exe"] {
    assert!(open_target(&t.0, bad).is_err(), "{}", bad);
  }
}

#[test]
fn a_folder_above_the_home_or_with_other_addons_is_not_deleted() {
  let t = TempDir::new("protect");
  let home = t.0.join("home");
  let a = t.0.join("addons").join("a");
  let b = t.0.join("addons").join("a").join("b");
  assert!(check_not_protected(&a, &[home.clone()], &[a.clone()]).is_ok());
  assert!(check_not_protected(&t.0, &[home.clone()], &[]).unwrap_err().starts_with(ERR_UNSAFE_PATH));
  assert!(check_not_protected(&home, &[home.clone()], &[]).is_err());
  assert!(check_not_protected(&a, &[home], &[a.clone(), b]).unwrap_err().starts_with(ERR_UNSAFE_PATH));
}

#[test]
fn a_kept_screenshot_is_a_bare_image_name() {
  let t = TempDir::new("shots");
  write_files(&t.0, &new_addon_files(&request("my_addon", "content"), "0.1.0"));
  let card = read_card(&t.0).unwrap();
  for bad in ["C:foo.webp", "../x.webp", "a/b.webp", "notes.txt", "01.webp:evil"] {
    let images = ImagesArg::Images(CardImages { icon: None, screenshots: Some(vec![bad.into()]) });
    assert!(save_card(&t.0, &card, Some(&images)).unwrap_err().starts_with(ERR_IMAGE), "{}", bad);
  }
}
