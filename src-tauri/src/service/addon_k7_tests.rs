//! Tests of stage K7 (11-catalog-distribution.md §8.7, §8.2 "Verify files", §8.5 conflicts of files; decision 59):
//! the game folder and the fake network of `addon_install_tests`.

use std::io::Write as _;

use super::*;
use crate::service::addon_conflicts;
use crate::service::addon_local::{self, LocalKind, LocalRequest};
use crate::service::addon_media;
use crate::service::addon_verify::{self, VerifyMode};

/// A zip of `(name, bytes)` entries.
fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
  let opts = zip::write::SimpleFileOptions::default();
  for (name, bytes) in entries {
    zip.start_file(*name, opts).unwrap();
    zip.write_all(bytes).unwrap();
  }
  zip.finish().unwrap();
}

fn manifest(id: &str, version: &str, extra: &str) -> Vec<u8> {
  format!("[addon]\nid = {id}\nversion = {version}\ntype = ui\n{extra}").into_bytes()
}

fn local(g: &Game, kind: LocalKind, path: &Path, replace: bool) -> AResult<InstallReport> {
  let req = LocalRequest { kind, path: path.to_path_buf(), replace, expected_id: None };
  addon_local::install_local(&g.ctx, None, &req, &noop())
}

#[test]
fn install_from_a_zip() {
  let g = game("k7_zip");
  let files = g.root.join("downloads");
  // A zip of a GitHub repo: the addon in its one top folder
  let v1 = files.join("MyMod-main.zip");
  make_zip(&v1, &[
    ("MyMod-main/addon.ltx", &manifest("zip_mod", "1.0.0", "")),
    ("MyMod-main/gamedata/textures/a.dds", b"texture v1"),
    ("MyMod-main/.gw_addon.json", b"{\"schema\":1,\"id\":\"zip_mod\",\"source\":\"game\",\"version\":\"9.9.9\"}"),
  ]);
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &v1).unwrap();
  assert_eq!((plan.id.as_str(), plan.version.as_str(), plan.root.as_str(), plan.files), ("zip_mod", "1.0.0", "MyMod-main/", 3));
  // No `[addon] game`: a zip (the path of a developer) only warns, the install goes on
  assert!(plan.replaces.is_none() && plan.compat == Compat::NoGame);
  assert!(plan.warnings.iter().any(|w| w.code() == "noGame"));
  let releases = |name: &str, game: &str| {
    let zip = files.join(name);
    make_zip(&zip, &[("addon.ltx", &manifest("zip_mod", "1.0.0", &format!("game = {}\n", game)))]);
    addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &zip).unwrap()
  };
  let other = releases("alpha.zip", "0.4-Alpha");
  assert_eq!(other.compat, Compat::OtherGame);
  assert!(other.warnings.iter().any(|w| w.code() == "otherGame"));
  let fits = releases("dev.zip", "0.4-Alpha, global-war-*");
  assert_eq!(fits.compat, Compat::Unknown);
  assert!(!fits.warnings.iter().any(|w| ["noGame", "otherGame", "gameUnknown"].contains(&w.code())));
  let report = local(&g, LocalKind::Zip, &v1, false).unwrap();
  assert_eq!(report.done[0].action, StepAction::Install);
  let dir = g.ctx.paths.addons_dir.join("zip_mod");
  assert_eq!(std::fs::read(dir.join("gamedata/textures/a.dds")).unwrap(), b"texture v1");
  // The marker of the launcher replaces the one of the package: a zip never ships as official
  let marker = read_marker(&dir).unwrap();
  assert_eq!((marker.source.as_str(), marker.catalog.as_str(), marker.version.as_str()), ("zip", "", "1.0.0"));
  assert_eq!(marker.assets[0].sha256, sha(&std::fs::read(&v1).unwrap()));
  assert_eq!(marker.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["addon.ltx", "gamedata/textures/a.dds"]);
  let e = entry(&g, "zip_mod");
  assert_eq!((e.get(KEY_TRUST), e.get(KEY_CATALOG), e.enabled()), (Some(TRUST_LOCAL), None, true));
  assert!(!g.ctx.paths.addons_dir.join(STAGING_DIR).exists());

  // A newer zip with the addon at its root: it replaces the launcher's install only when the player says so
  let v2 = files.join("zip_mod-1.1.0.zip");
  make_zip(&v2, &[("addon.ltx", &manifest("zip_mod", "1.1.0", "")), ("gamedata/textures/a.dds", b"texture v2")]);
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &v2).unwrap();
  assert_eq!(plan.replaces.as_ref().map(|r| (r.source.as_str(), r.version.as_deref())), Some(("zip", Some("1.0.0"))));
  assert_eq!(local(&g, LocalKind::Zip, &v2, false).unwrap_err().code, ERR_LOCAL_EXISTS);
  let req = LocalRequest { kind: LocalKind::Zip, path: v2.clone(), replace: true, expected_id: Some("other".into()) };
  assert_eq!(addon_local::install_local(&g.ctx, None, &req, &noop()).unwrap_err().code, ERR_PACKAGE);
  assert_eq!(local(&g, LocalKind::Zip, &v2, true).unwrap().done[0].action, StepAction::Update);
  assert_eq!(std::fs::read(dir.join("gamedata/textures/a.dds")).unwrap(), b"texture v2");

  // Refused: a folder of the player, an official id, a bad package, another major, conflicts
  let bad = |name: &str, entries: &[(&str, &[u8])]| {
    let p = files.join(name);
    make_zip(&p, entries);
    addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &p).unwrap_err().code
  };
  assert_eq!(bad("player.zip", &[("addon.ltx", &manifest("my_local", "2.0.0", ""))]), ERR_LOCAL_EXISTS);
  assert_eq!(bad("official.zip", &[("addon.ltx", &manifest("gw_npc", "2.0.0", ""))]), ERR_FIRST_PARTY);
  assert_eq!(bad("none.zip", &[("readme.txt", b"no manifest")]), ERR_PACKAGE);
  assert_eq!(bad("two.zip", &[("a/addon.ltx", &manifest("x_a", "1.0.0", "")), ("b/addon.ltx", &manifest("x_b", "1.0.0", ""))]), ERR_PACKAGE);
  assert_eq!(bad("escape.zip", &[("addon.ltx", &manifest("x_esc", "1.0.0", "")), ("../evil.txt", b"x")]), ERR_PACKAGE);
  assert_eq!(bad("case.zip", &[("addon.ltx", &manifest("x_case", "1.0.0", "")), ("a.txt", b"1"), ("A.TXT", b"2")]), ERR_PACKAGE);
  assert_eq!(bad("broken.zip", &[("addon.ltx", b"[addon\n")]), ERR_PACKAGE);
  assert_eq!(bad("newer.zip", &[("addon.ltx", &manifest("x_new", "1.0.0", "api_min = 0.2.0\n"))]), ERR_INCOMPATIBLE);
  assert_eq!(bad("conflict.zip", &[("addon.ltx", &manifest("x_conf", "1.0.0", "conflicts = my_local\n"))]), ERR_CONFLICT);
  std::fs::write(files.join("not_a.zip"), b"not a zip").unwrap();
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &files.join("not_a.zip")).unwrap_err().code, ERR_PACKAGE);

  // The launcher's copy goes on removal
  remove_addon(&g.ctx, "zip_mod", &RemoveOptions::default(), &[]).unwrap();
  assert!(!dir.exists());
  assert!(files.join("zip_mod-1.1.0.zip").exists(), "the file of the player stays");

  // A release without its official addons: nothing is written
  let mut old = g.ctx.clone();
  old.first_party = None;
  assert_eq!(addon_local::plan_local(&old, None, LocalKind::Zip, &v2).unwrap_err().code, ERR_GAME_TOO_OLD);
}

/// Decision 63: a local addon without `[addon] type` is content, as the engine takes it (the catalog requires the type).
#[test]
fn a_local_zip_without_type_is_content() {
  let g = game("k7_zip_no_type");
  let z = g.root.join("downloads").join("plain.zip");
  make_zip(&z, &[("addon.ltx", b"[addon]\nid = plain_mod\nversion = 1.0.0\n"), ("gamedata/textures/p.dds", b"p")]);
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &z).unwrap();
  assert_eq!(plan.id, "plain_mod");
  local(&g, LocalKind::Zip, &z, false).unwrap();
  let installed = scan(&g.ctx);
  let addon = installed.find("plain_mod").unwrap();
  assert_eq!(addon.type_name(), "content");
  assert!(addon.manifest_error.is_none());
}

#[tokio::test]
async fn a_zip_replaces_an_install_of_the_catalog_only_when_asked() {
  let g = game("k7_zip_over_index");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let z = g.root.join("my_lib.zip");
  make_zip(&z, &[("addon.ltx", &manifest("my_lib", "1.2.0", ""))]);
  let plan = addon_local::plan_local(&g.ctx, Some(&c), LocalKind::Zip, &z).unwrap();
  assert_eq!(plan.replaces.as_ref().map(|r| r.source.as_str()), Some("index"));
  assert_eq!(plan.catalog_version.as_deref(), Some("1.1.0"));
  assert!(plan.warnings.iter().any(|w| w.code() == "inCatalog"));
  let req = LocalRequest { kind: LocalKind::Zip, path: z, replace: true, expected_id: Some("my_lib".into()) };
  addon_local::install_local(&g.ctx, Some(&c), &req, &noop()).unwrap();
  let e = entry(&g, "my_lib");
  assert_eq!((e.get(KEY_TRUST), e.get(KEY_CATALOG)), (Some(TRUST_LOCAL), None));
  // No update of the catalog is offered for it (§8.7)
  let view = overview(&g.ctx, Some(&c), &HashMap::new(), "ru");
  let lib = view.installed.iter().find(|a| a.id == "my_lib").unwrap();
  assert_eq!((lib.source.as_deref(), lib.update.as_deref()), (Some("zip"), None));
  // The catalog no longer replaces it
  assert_eq!(install(&g, &http, &c, "my_lib", Some("1.1.0"), false).await.unwrap_err().code, ERR_LOCAL_EXISTS);
}

#[test]
fn a_folder_copied_or_linked() {
  let g = game("k7_folder");
  // A copy: no .git, the marker `local`
  let src = g.root.join("work").join("copy_mod");
  write(&src.join("addon.ltx"), &manifest("copy_mod", "0.3.0", ""));
  write(&src.join("gamedata/configs/x.ltx"), b"[x]\n");
  write(&src.join(".git/HEAD"), b"ref");
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Folder, &src).unwrap();
  assert_eq!((plan.kind, plan.files), (LocalKind::Folder, 2));
  local(&g, LocalKind::Folder, &src, false).unwrap();
  let copy = g.ctx.paths.addons_dir.join("copy_mod");
  assert!(copy.join("gamedata/configs/x.ltx").is_file() && !copy.join(".git").exists());
  assert_eq!(read_marker(&copy).unwrap().source, "local");
  assert!(src.join(".git/HEAD").is_file(), "the source stays");

  // A link: the section names the folder (relative to the game), no copy, no marker
  let dev = g.root.join("work").join("dev_mod");
  write(&dev.join("addon.ltx"), &manifest("dev_mod", "0.1.0", "[plugin]\nname = dev_mod\n"));
  write(&plugin_path(&dev, "dev_mod"), b"dev dll");
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Link, &dev).unwrap();
  assert!(plan.has_plugin && plan.warnings.iter().any(|w| w.code() == "localPlugin"));
  let report = local(&g, LocalKind::Link, &dev, false).unwrap();
  assert!(report.warnings.iter().any(|w| w.code() == "pluginNeedsConsent"), "{:?}", report.warnings);
  let e = entry(&g, "dev_mod");
  assert_eq!((e.get(KEY_PATH), e.get(KEY_TRUST), e.enabled()), (Some(Path::new("work").join("dev_mod").to_string_lossy().as_ref()), Some(TRUST_LOCAL), true));
  assert!(read_marker(&dev).is_none());
  let found = scan(&g.ctx);
  let a = found.find("dev_mod").unwrap();
  assert!(a.enabled && !a.in_addons_dir);
  // Another folder with that id is refused; the same one again is fine
  let twin = g.root.join("work").join("twin");
  write(&twin.join("addon.ltx"), &manifest("dev_mod", "0.2.0", ""));
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Link, &twin).unwrap_err().code, ERR_ID_TAKEN);
  assert!(addon_local::plan_local(&g.ctx, None, LocalKind::Link, &dev).is_ok());
  // The launcher never deletes it: removal drops the section only
  remove_addon(&g.ctx, "dev_mod", &RemoveOptions::default(), &[]).unwrap();
  assert!(dev.join("addon.ltx").is_file());
  assert!(addons_ltx::read_list(list_text(&g).as_bytes()).find("dev_mod").is_none());

  // A folder inside the addons of the game is listed, never copied
  let inside = g.ctx.paths.addons_dir.join("Some-Name");
  write(&inside.join("addon.ltx"), &manifest("some_name", "1.0.0", ""));
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Folder, &inside).unwrap();
  assert_eq!(plan.kind, LocalKind::Link);
  local(&g, LocalKind::Folder, &inside, false).unwrap();
  let e = entry(&g, "some_name");
  assert_eq!((e.enabled(), e.get(KEY_PATH)), (true, Some(Path::new("addons").join("Some-Name").to_string_lossy().as_ref())));
  // .staging is no addon folder
  let staged = g.ctx.paths.addons_dir.join(STAGING_DIR).join("x");
  write(&staged.join("addon.ltx"), &manifest("x_staged", "1.0.0", ""));
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Link, &staged).unwrap_err().code, ERR_PACKAGE);

  // The game folder itself (it holds addons\): a copy would walk into its own .staging
  write(&g.root.join("addon.ltx"), &manifest("whole_game", "1.0.0", ""));
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Folder, &g.root).unwrap_err().code, ERR_PACKAGE);
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Link, &g.root).unwrap_err().code, ERR_PACKAGE);
  std::fs::remove_file(g.root.join("addon.ltx")).unwrap();

  // A folder whose path in the game starts with '$' would be an fsgame.ltx alias for the engine: written absolute
  let dollar = g.root.join("$dev").join("dollar_mod");
  write(&dollar.join("addon.ltx"), &manifest("dollar_mod", "1.0.0", ""));
  local(&g, LocalKind::Link, &dollar, false).unwrap();
  assert_eq!(entry(&g, "dollar_mod").get(KEY_PATH), Some(dollar.to_string_lossy().as_ref()));
  assert!(scan(&g.ctx).find("dollar_mod").is_some_and(|a| same_path(&a.dir, &dollar)));
}

#[tokio::test]
async fn workshop_disconnect_never_removes_an_install_of_the_same_id() {
  let g = game("k7_workshop_disconnect");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let dev = g.root.join("work");
  let file = dev.join(MANIFEST);
  write(&file, &manifest("renamed", "1.0.0", "game = 0.4-Alpha\ndepends = missing_lib\n[plugin]\nname = renamed\n"));
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Link, &dev).unwrap();
  for code in ["otherGame", "missingDependencies", "localPlugin"] {
    assert!(plan.warnings.iter().any(|w| w.code() == code), "{code}");
  }
  let req = LocalRequest { kind: LocalKind::Link, path: dev.clone(), replace: true, expected_id: Some("my_lib".into()) };
  assert_eq!(addon_local::install_local(&g.ctx, None, &req, &noop()).unwrap_err().code, ERR_PACKAGE);

  // A stale tile after an id change. Both disconnect and delete must leave the catalog install alone.
  local(&g, LocalKind::Link, &dev, false).unwrap();
  let before = list_text(&g);
  for disable_dependents in [false, true] {
    assert_eq!(unlink_addon(&g.ctx, "my_lib", &dev, disable_dependents).unwrap_err().code, ERR_LINK_CHANGED);
  }
  assert_eq!(installed_version(&g, "my_lib").as_deref(), Some("1.1.0"));
  write(&file, &manifest("another_id", "1.0.0", ""));
  assert_eq!(unlink_addon(&g.ctx, "renamed", &dev, false).unwrap_err().code, ERR_LINK_CHANGED);
  assert_eq!(list_text(&g), before);

  write(&file, &manifest("renamed", "1.0.0", ""));
  unlink_addon(&g.ctx, "renamed", &dev, false).unwrap();
  assert!(file.is_file());
  assert!(!list_ids(&g).iter().any(|id| id == "renamed"));
}

#[test]
fn workshop_relocation_changes_only_the_link_path() {
  let g = game("k7_workshop_move");
  let old = g.root.join("original");
  let new = g.root.join("moved");
  write(&old.join(MANIFEST), &manifest("dev_lib", "1.0.0", ""));
  write(&g.ctx.paths.addons_dir.join("consumer").join(MANIFEST), &manifest("consumer", "1.0.0", "depends = dev_lib\n"));
  local(&g, LocalKind::Link, &old, false).unwrap();
  set_enabled(&g.ctx, "consumer", true, &[]).unwrap();
  assert_eq!(unlink_addon(&g.ctx, "dev_lib", &old, false).unwrap_err().code, ERR_HAS_DEPENDENTS);
  set_enabled(&g.ctx, "dev_lib", false, &[]).unwrap();
  let before = list_text(&g);
  std::fs::rename(&old, &new).unwrap();
  let file = new.join(MANIFEST);
  write(&file, &manifest("another_id", "1.0.0", ""));
  assert_eq!(addon_local::relocate_link(&g.ctx, "dev_lib", &old, &new).unwrap_err().code, ERR_LINK_CHANGED);
  write(&file, &manifest("dev_lib", "1.0.0", "api_min = 0.2.0\n"));
  assert_eq!(addon_local::relocate_link(&g.ctx, "dev_lib", &old, &new).unwrap_err().code, ERR_INCOMPATIBLE);
  assert_eq!(list_text(&g), before);

  write(&file, &manifest("dev_lib", "1.0.0", ""));
  addon_local::relocate_link(&g.ctx, "dev_lib", &old, &new).unwrap();
  let after = list_text(&g);
  assert_eq!(after, before.replace("path = original", "path = moved"));
  assert_eq!(entry(&g, "dev_lib").get(KEY_PATH), Some("moved"));
  assert!(!entry(&g, "dev_lib").enabled() && entry(&g, "consumer").enabled());
  assert_eq!(unlink_addon(&g.ctx, "dev_lib", &old, true).unwrap_err().code, ERR_LINK_CHANGED);
  assert_eq!(addon_local::relocate_link(&g.ctx, "dev_lib", &old, &new).unwrap_err().code, ERR_LINK_CHANGED);
  assert_eq!(list_text(&g), after);
}

#[tokio::test]
async fn verify_files_against_the_archive_and_the_list() {
  let g = game("k7_verify");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let version_url = format!("{}files/my_lib/1.1.0.json", INDEX_PREFIX);
  let merge_url = format!("{}files/my_lib/1.1.0.merge.json", INDEX_PREFIX);
  let delta = delta_of(merge_delta::ENGINE_ALGO);
  http.set(&version_url, Some(&version_json_with(&delta, merge_delta::ENGINE_ALGO)));
  http.set(&merge_url, Some(&delta));
  install(&g, &http, &c, "my_addon", None, false).await.unwrap();
  let dir = g.ctx.paths.addons_dir.join("my_addon");
  let lib = g.ctx.paths.addons_dir.join("my_lib");

  // Intact: compared byte by byte with the archive of the cache
  let reports = addon_verify::verify_addons(&http, &g.ctx, Some(&c), None).await.unwrap();
  let mine = reports.iter().find(|r| r.id == "my_addon").unwrap();
  assert_eq!((mine.mode, mine.checked), (VerifyMode::Full, 2));
  assert!(mine.missing.is_empty() && mine.modified.is_empty() && mine.extra.is_empty() && mine.can_reinstall);
  assert!(reports.iter().all(|r| r.id != "gw_npc" && r.id != "my_local"), "official and player folders are not checked");

  // A changed byte (same size), a missing file, a file the package does not have
  let script = dir.join("gamedata/scripts/my_addon_main.script");
  let mut bytes = std::fs::read(&script).unwrap();
  bytes[0] ^= 1;
  std::fs::write(&script, &bytes).unwrap();
  std::fs::remove_file(dir.join("addon.ltx")).unwrap();
  write(&dir.join("gamedata/extra.ltx"), b"x");
  let ids = ["my_addon".to_string()];
  let r = &addon_verify::verify_addons(&http, &g.ctx, Some(&c), Some(&ids)).await.unwrap()[0];
  assert_eq!(r.mode, VerifyMode::Full);
  assert_eq!(r.modified, ["gamedata/scripts/my_addon_main.script"]);
  assert_eq!(r.missing, ["addon.ltx"]);
  assert_eq!(r.extra, ["gamedata/extra.ltx"]);

  // The archive is gone from the cache: the list of the marker (sizes only)
  std::fs::remove_dir_all(g.ctx.cache_dir.join("my_addon")).unwrap();
  let r = &addon_verify::verify_addons(&http, &g.ctx, Some(&c), Some(&ids)).await.unwrap()[0];
  assert_eq!((r.mode, r.archive_missing), (VerifyMode::Quick, true));
  assert_eq!(r.missing, ["addon.ltx"]);
  assert!(r.modified.is_empty(), "the same size: not seen by the quick check");
  // A damaged archive is deleted (the next install downloads it again)
  let archive = archive_path(&g.ctx, "my_lib", "1.1.0", "my_lib-1.1.0.zip");
  std::fs::write(&archive, b"damaged").unwrap();
  let r = &addon_verify::verify_addons(&http, &g.ctx, Some(&c), Some(&["my_lib".to_string()])).await.unwrap()[0];
  assert!(r.archive_damaged && !archive.exists());

  // The delta of the catalog is written again; offline it is left as it is
  let delta_file = merge_delta::delta_path(&lib);
  std::fs::remove_file(&delta_file).unwrap();
  let r = &addon_verify::verify_addons(&http, &g.ctx, Some(&c), Some(&["my_lib".to_string()])).await.unwrap()[0];
  assert!(r.delta.as_ref().is_some_and(|d| d.written && !d.skipped));
  assert_eq!(std::fs::read(&delta_file).unwrap(), delta);
  http.broken.lock().unwrap().push(version_url.clone());
  let r = &addon_verify::verify_addons(&http, &g.ctx, Some(&c), Some(&["my_lib".to_string()])).await.unwrap()[0];
  assert!(r.delta.as_ref().is_some_and(|d| d.skipped));
  assert!(delta_file.is_file());

  assert_eq!(addon_verify::verify_addons(&http, &g.ctx, Some(&c), Some(&["nope".to_string()])).await.unwrap_err().code, ERR_NOT_INSTALLED);
}

#[test]
fn the_index_never_goes_back() {
  let dir = std::env::temp_dir().join(format!("gw_k7_revisions_{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  let file = dir.join(REVISIONS_FILE);
  let mut index = cat::parse_index(&std::fs::read(fixture_root().join("index/index.json")).unwrap()).unwrap();
  let url = "https://example.org/index.json";
  let at = |index: &mut cat::CatalogIndex, t: &str| {
    index.generated_at = t.to_string();
    index.clone()
  };
  assert!(check_revision(&file, url, &at(&mut index, "2026-11-05T10:00:00Z"), false).unwrap());
  assert!(!check_revision(&file, url, &at(&mut index, "2026-11-05T10:00:00Z"), false).unwrap());
  assert_eq!(check_revision(&file, url, &at(&mut index, "2026-11-05T09:59:59Z"), false).unwrap_err().code, ERR_CATALOG_ROLLBACK);
  assert_eq!(check_revision(&file, url, &at(&mut index, ""), false).unwrap_err().code, ERR_CATALOG_ROLLBACK);
  // The stale copy offline is shown, and does not lower the time remembered
  assert!(!check_revision(&file, url, &at(&mut index, "2026-11-01T00:00:00Z"), true).unwrap());
  assert_eq!(check_revision(&file, url, &at(&mut index, "2026-11-04T00:00:00Z"), false).unwrap_err().code, ERR_CATALOG_ROLLBACK);
  assert!(check_revision(&file, url, &at(&mut index, "2026-11-06T00:00:00Z"), false).unwrap());
  // Another source has its own time
  assert!(check_revision(&file, "https://other.example/index.json", &at(&mut index, "2026-01-01T00:00:00Z"), false).unwrap());
  // A time far ahead of this clock (a publisher's clock gone wrong) is accepted but never remembered: the honest
  // index after it still goes in
  assert!(!check_revision(&file, url, &at(&mut index, "2999-01-01T00:00:00Z"), false).unwrap());
  assert!(check_revision(&file, url, &at(&mut index, "2026-11-06T00:00:01Z"), false).unwrap());
  // A time kept beyond the horizon (the clock of this computer went back since) does not lock the source out
  let mut kept: HashMap<String, AcceptedRevision> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
  kept.insert(url.to_string(), AcceptedRevision { generated_at: "2999-01-01T00:00:00Z".into(), source: String::new() });
  std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
  assert!(check_revision(&file, url, &at(&mut index, "2026-11-06T00:00:02Z"), false).unwrap());
  assert_eq!(check_revision(&file, url, &at(&mut index, "2026-11-06T00:00:01Z"), false).unwrap_err().code, ERR_CATALOG_ROLLBACK);
  let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_rolled_back_index_is_refused_and_dropped_from_the_cache() {
  let g = game("k7_rollback");
  let http = FakeHttp::default();
  let url = cat::OFFICIAL_INDEX_URL;
  load_catalog_checked(&http, &g.ctx, url, true, false).await.unwrap();
  let text = std::fs::read_to_string(fixture_root().join("index/index.json")).unwrap();
  let older = text.replace("2026-11-05T10:00:00Z", "2026-10-01T10:00:00Z");
  assert_ne!(older, text);
  http.set(url, Some(older.as_bytes()));
  assert_eq!(load_catalog_checked(&http, &g.ctx, url, true, false).await.unwrap_err().code, ERR_CATALOG_ROLLBACK);
  assert_eq!(*http.forgotten.lock().unwrap(), [url.to_string()]);
  // The same older copy served stale offline is taken (and the remembered time stays)
  let stale = FakeHttp { stale: true, ..Default::default() };
  stale.set(url, Some(older.as_bytes()));
  assert!(load_catalog_checked(&stale, &g.ctx, url, true, false).await.unwrap().stale);
  assert_eq!(load_catalog_checked(&http, &g.ctx, url, true, false).await.unwrap_err().code, ERR_CATALOG_ROLLBACK);
}

#[tokio::test]
async fn images_of_the_card_come_through_the_backend() {
  let g = game("k7_media");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let addon = c.index.find("my_addon").unwrap();
  let url = |path: &str| format!("https://raw.githubusercontent.com/Global-War-Addons/my_addon/{}/catalog/{}", addon.rev, path);
  let webp = include_bytes!("testdata/catalog/icon.webp");
  http.set(&url("icon.webp"), Some(webp));
  assert!(addon_media::load_media(&http, &g.ctx, &c, "my_addon", "icon.webp", Some(&addon.rev), true).await.unwrap().is_none());
  assert_eq!(http.count("catalog/icon.webp"), 0, "disk probes never download");
  let data = addon_media::addon_media(&http, &g.ctx, &c, "my_addon", "icon.webp").await.unwrap();
  assert!(data.starts_with("data:image/webp;base64,"));
  // From the cache the second time
  addon_media::addon_media(&http, &g.ctx, &c, "my_addon", "icon.webp").await.unwrap();
  assert_eq!(http.count("catalog/icon.webp"), 1);
  let mut changed = c.clone();
  let next = changed.index.addons.iter_mut().find(|a| a.id == "my_addon").unwrap();
  next.rev = "f".repeat(40);
  assert!(addon_media::load_media(&http, &g.ctx, &changed, "my_addon", "icon.webp", Some(&addon.rev), false).await.is_err());
  assert_eq!(addon_media::load_media(&http, &g.ctx, &changed, "my_addon", "icon.webp", None, true).await.unwrap(), Some(data));
  assert_eq!(http.count("catalog/icon.webp"), 1, "same content across revisions");
  let cache = addon_media::media_cache_path(&g.ctx, c.source_id(), addon, "icon.webp");
  std::fs::write(&cache, b"RIFF....WEBPcorrupt").unwrap();
  assert!(addon_media::load_media(&http, &g.ctx, &c, "my_addon", "icon.webp", None, true).await.unwrap().is_none());
  http.set(&url("icon.webp"), Some(b"RIFF....WEBPwrong"));
  assert!(addon_media::addon_media(&http, &g.ctx, &c, "my_addon", "icon.webp").await.is_err());
  assert!(!cache.exists());
  // Only the images of its card; only images; within the size
  assert_eq!(addon_media::addon_media(&http, &g.ctx, &c, "my_addon", "description.md").await.unwrap_err().code, ERR_NOT_IN_CATALOG);
  http.set(&url("screenshots/01.webp"), Some(b"<svg onload=alert(1)>"));
  assert_eq!(addon_media::addon_media(&http, &g.ctx, &c, "my_addon", "screenshots/01.webp").await.unwrap_err().code, ERR_CATALOG_UNAVAILABLE);
  let mut big = b"\xff\xd8\xff".to_vec();
  big.resize(addon_media::MAX_SCREENSHOT_BYTES as usize + 1, 0);
  http.set(&url("screenshots/02.jpg"), Some(&big));
  assert!(addon_media::addon_media(&http, &g.ctx, &c, "my_addon", "screenshots/02.jpg").await.is_err());
  assert_eq!(addon_media::addon_media(&http, &g.ctx, &c, "nope", "icon.webp").await.unwrap_err().code, ERR_NOT_IN_CATALOG);
}

#[tokio::test]
async fn conflicts_of_the_enabled_addons() {
  let g = game("k7_conflicts");
  let addons = &g.ctx.paths.addons_dir;
  write(&addons.join("my_local/gamedata/textures/t.dds"), b"local");
  write(&addons.join("my_local/gamedata/configs/x.ltx"), b"[a]\n");
  write(&addons.join("second/addon.ltx"), &manifest("second", "1.0.0", ""));
  write(&addons.join("second/gamedata/textures/t.dds"), b"second");
  write(&addons.join("second/gamedata/configs/x.ltx"), b"[b]\n");
  // A location pack: mounted only as the active pack, no conflict of the common content
  write(&addons.join("pack/addon.ltx"), b"[addon]\nid = pack\nversion = 1.0.0\ntype = location\n");
  write(&addons.join("pack/gamedata/spawns/all.spawn"), b"spawn");
  write(&addons.join("pack/gamedata/textures/t.dds"), b"pack");
  set_order(&g.ctx, None, &[]).unwrap();
  set_enabled(&g.ctx, "second", true, &[]).unwrap();
  set_enabled(&g.ctx, "pack", true, &[]).unwrap();

  // No gw_merge (00-roadmap.md §5а decision 63 п.4: it ships with the game, the launcher has no ports of the rules):
  // nothing is decided, the view says why
  let view = addon_conflicts::conflicts_of(&g.ctx, &[], false, None, None).await;
  assert!(view.unavailable && view.unavailable_reason == crate::service::merge_plan::REASON_NO_TOOL, "{:?}", view.unavailable_reason);
  assert_eq!((view.total, view.by_order, view.mergeable, view.files.len(), view.predicted), (0, 0, 0, 0, false));

  // A tool, but no base (no loose configs\system.ltx, no addons_base_files.txt of a first start): no plan either
  let fake = g.root.join("gw_merge_fake");
  write(&fake, b"");
  let game_data = g.root.join("gamedata");
  let view = addon_conflicts::conflicts_of(&g.ctx, &[], true, Some(fake), Some(game_data.clone())).await;
  assert!(view.unavailable && view.unavailable_reason == crate::service::merge_plan::REASON_NO_BASE && !view.predicted);
  assert_eq!(view.total, 0);

  // The real gw_merge over a loose base (GW_MERGE_TOOL; skipped without it): the conflicts the engine sees
  let Some(tool) = std::env::var_os("GW_MERGE_TOOL").map(PathBuf::from).filter(|p| p.is_file()) else {
    eprintln!("GW_MERGE_TOOL is not set: the part of the real gw_merge skipped");
    let _ = std::fs::remove_dir_all(&g.root);
    return;
  };
  write(&game_data.join("configs/system.ltx"), b"");
  write(&game_data.join("configs/x.ltx"), b"[base]\n");
  let view = addon_conflicts::conflicts_of(&g.ctx, &[], false, Some(tool.clone()), Some(game_data.clone())).await;
  assert!(!view.unavailable, "{}", view.unavailable_detail);
  assert_eq!((view.total, view.by_order, view.mergeable, view.predicted), (2, 1, 1, false));
  let t = view.files.iter().find(|f| f.conflict.file.to_ascii_lowercase().ends_with("t.dds")).unwrap();
  assert_eq!(t.conflict.addons.len(), 2);
  assert!(!t.conflict.addons.contains(&"pack".to_string()));
  let x = view.files.iter().find(|f| f.mergeable).unwrap();
  assert_eq!(x.merge.as_ref().unwrap().status, "engine");

  // A rule of the player: no conflict "by the order" left to warn of
  let lines = vec![("file:textures\\t.dds".to_string(), "my_local".to_string())];
  let view = addon_conflicts::conflicts_of(&g.ctx, &lines, false, Some(tool.clone()), Some(game_data.clone())).await;
  assert_eq!(view.by_order, 0);
  // Switched off: no conflict
  set_enabled(&g.ctx, "second", false, &[]).unwrap();
  assert_eq!(addon_conflicts::conflicts_of(&g.ctx, &[], false, Some(tool), Some(game_data)).await.total, 0);
  let _ = std::fs::remove_dir_all(&g.root);
}

#[tokio::test]
async fn a_delta_of_another_algo_is_written_again_once() {
  let mut g = game("k7_delta_algo");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let version_url = format!("{}files/my_lib/1.1.0.json", INDEX_PREFIX);
  let merge_url = format!("{}files/my_lib/1.1.0.merge.json", INDEX_PREFIX);
  let delta_file = merge_delta::delta_path(&g.ctx.paths.addons_dir.join("my_lib"));
  // The catalog has only the delta of an older parser: it is installed as it is
  let old = delta_of("gw-merge/1");
  http.set(&version_url, Some(&version_json_with(&old, "gw-merge/1")));
  http.set(&merge_url, Some(&old));
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  assert_eq!(merge_delta::installed_delta_algo(&g.ctx.paths.addons_dir.join("my_lib")).as_deref(), Some("gw-merge/1"));

  // Looked for once: no recomputed file, the delta stays, the attempt is recorded — not fetched again
  let before = http.count("1.1.0.merge.gw-merge-2.json");
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(http.count("1.1.0.merge.gw-merge-2.json"), before + 1);
  assert_eq!(std::fs::read(&delta_file).unwrap(), old);
  assert!(g.ctx.catalog_cache_dir.join(addon_verify::DELTA_ALGO_FILE).is_file());
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(http.count("1.1.0.merge.gw-merge-2.json"), before + 1, "no loop");

  // The engine applies another algo now and the catalog has its delta: written
  g.ctx.engine_algo = "gw-merge/3".into();
  let recomputed = delta_of("gw-merge/3");
  http.set(&format!("{}files/my_lib/1.1.0.merge.gw-merge-3.json", INDEX_PREFIX), Some(&recomputed));
  assert_eq!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await, ["my_lib"]);
  assert_eq!(std::fs::read(&delta_file).unwrap(), recomputed);
  let requests = http.count("files/my_lib/");
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(http.count("files/my_lib/"), requests, "the delta is of the engine's algo now");

  // Offline: left as it is, not recorded, and not tried again in this run
  g.ctx.engine_algo = "gw-merge/4".into();
  http.broken.lock().unwrap().push(version_url.clone());
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(std::fs::read(&delta_file).unwrap(), recomputed);
  let requests = http.count(&version_url);
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(http.count(&version_url), requests);
  let records = std::fs::read_to_string(g.ctx.catalog_cache_dir.join(addon_verify::DELTA_ALGO_FILE)).unwrap();
  assert!(records.contains("gw-merge/3") && !records.contains("gw-merge/4"), "{}", records);
}

#[tokio::test]
async fn a_404_of_a_version_not_in_latest_keeps_the_delta() {
  let g = game("k7_delta_404");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let version_url = format!("{}files/my_lib/1.1.0.json", INDEX_PREFIX);
  let merge_url = format!("{}files/my_lib/1.1.0.merge.json", INDEX_PREFIX);
  let delta = delta_of(merge_delta::ENGINE_ALGO);
  http.set(&version_url, Some(&version_json_with(&delta, merge_delta::ENGINE_ALGO)));
  http.set(&merge_url, Some(&delta));
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let lib = scan(&g.ctx).find("my_lib").cloned().unwrap();
  let delta_file = merge_delta::delta_path(&lib.dir);
  assert!(delta_file.is_file());

  // The version left `latest` and its <ver>.json answers 404: the delta stays
  http.set(&version_url, None);
  let mut older = c.clone();
  older.index.addons.iter_mut().find(|a| a.id == "my_lib").unwrap().latest.retain(|v| v.v != "1.1.0");
  let check = addon_verify::rewrite_delta(&http, &g.ctx, &older, &lib).await.unwrap();
  assert!(check.skipped && !check.removed);
  assert!(delta_file.is_file());

  // In `latest` without a delta (merge_files = 0): the catalog says there is none — removed, as before
  assert!(c.index.find("my_lib").unwrap().latest.iter().any(|v| v.v == "1.1.0" && v.merge_files == 0));
  let check = addon_verify::rewrite_delta(&http, &g.ctx, &c, &lib).await.unwrap();
  assert!(check.removed && !check.skipped && !delta_file.exists());
}

/// Review 2026-11-06 B1, B2: the prediction of a merge (`gw_merge plan --merge`, the code of the engine) takes what the
/// engine takes (addon_merge.cpp `PlanContentMerge`) — only the `atom:` rules whose winner takes part (the base, a side,
/// an applied patch), and the compatibility patches whose targets all replace the file (else `not_a_side`, skipped).
/// Needs a real `gw_merge`: `GW_MERGE_TOOL=<path to gw_merge.exe>`; without it the test does nothing.
#[tokio::test]
async fn the_prediction_passes_what_the_engine_merges() {
  let Some(tool) = std::env::var_os("GW_MERGE_TOOL").map(PathBuf::from).filter(|p| p.is_file()) else {
    eprintln!("GW_MERGE_TOOL is not set: skipped");
    return;
  };
  let g = game("k7_predict_rules");
  let addons = &g.ctx.paths.addons_dir;
  let game_data = g.root.join("gamedata");
  let file = "configs/test_merge/probe.ltx";
  write(&game_data.join(file), b"[s]\nk1 = 0\nk2 = 0\n");
  // configs\system.ltx: a loose base (merge_plan::plan_base), the merges can be predicted
  write(&game_data.join("configs/system.ltx"), b"");
  for id in ["side_a", "side_b"] {
    write(&addons.join(id).join("addon.ltx"), &manifest(id, "1.0.0", ""));
    write(&addons.join(id).join("gamedata").join(file), format!("[s]\nk1 = {}\nk2 = 0\n", id).as_bytes());
  }
  // An enabled addon that does not replace the file
  write(&addons.join("other").join("addon.ltx"), &manifest("other", "1.0.0", ""));
  write(&addons.join("other/gamedata/textures/o.dds"), b"other");
  set_order(&g.ctx, None, &[]).unwrap();
  for id in ["side_a", "side_b", "other"] {
    set_enabled(&g.ctx, id, true, &[]).unwrap();
  }
  let predict = |lines: Vec<(String, String)>| {
    let (ctx, tool, game_data) = (g.ctx.clone(), tool.clone(), game_data.clone());
    async move {
      let view = addon_conflicts::conflicts_of(&ctx, &lines, true, Some(tool), Some(game_data)).await;
      assert!(!view.unavailable, "{}", view.unavailable_detail);
      let f = view.files.into_iter().find(|f| f.conflict.file.to_ascii_lowercase().ends_with("probe.ltx")).unwrap();
      f.merge.unwrap()
    }
  };
  let rule = |winner: &str| -> Vec<(String, String)> {
    let label = "[s] k1";
    crate::service::addons_ltx::atom_rule_edits(r"configs\test_merge\probe.ltx", label, winner)
      .unwrap()
      .into_iter()
      .filter(|e| !e.value.is_empty())
      .map(|e| (e.key, e.value))
      .collect()
  };
  let k1 = |m: &addon_conflicts::MergeForecast| m.conflicts.iter().find(|c| c.atom.contains("k1")).cloned().unwrap();

  // No rule: the top side by the order, unresolved
  let none = predict(Vec::new()).await;
  assert_eq!(none.status, "predicted", "{:?}", none);
  let c = k1(&none);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str(), c.unresolved), ("side_b", "order", true));
  // A rule whose winner takes part: decided by the player
  let c = k1(&predict(rule("side_a")).await);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str(), c.unresolved), ("side_a", "player", false));
  // B1: a winner that does not replace the file — the engine drops the rule; gw_merge would take the base
  let dropped = predict(rule("other")).await;
  let c = k1(&dropped);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str(), c.unresolved), ("side_b", "order", true));
  assert_eq!(c.player_winner.as_deref(), Some("other"), "the rule is shown, it does not hold");
  assert_eq!(dropped.unresolved, 1);

  // B2: a compatibility patch of the two sides decides the atom
  write(&addons.join("patch_ab/addon.ltx"), &manifest("patch_ab", "1.0.0", "patches = side_a, side_b\n"));
  write(&addons.join("patch_ab/merge/gamedata").join(file), b"[s]\nk1 = patched\n");
  set_enabled(&g.ctx, "patch_ab", true, &[]).unwrap();
  let patched = predict(Vec::new()).await;
  let c = k1(&patched);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str(), c.unresolved), ("patch_ab", "patch", false), "{:?}", patched);
  // A rule naming the patch takes part too
  let c = k1(&predict(rule("patch_ab")).await);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str()), ("patch_ab", "player"));
  // A stale patch (another file of a target than its targets.ltx says): the conflict it decides stays unresolved
  write(&addons.join("patch_ab/merge/targets.ltx"), b"[configs\\test_merge\\probe.ltx]\nside_a =0000000000000000000000000000000000000000000000000000000000000000\n");
  let stale = predict(Vec::new()).await;
  let c = k1(&stale);
  assert!(c.patch_stale && c.unresolved && stale.unresolved >= 1, "{:?}", stale);
  std::fs::remove_file(addons.join("patch_ab/merge/targets.ltx")).unwrap();
  // B4: a patch of a target that does not replace the file is skipped (not_a_side): the order decides again
  write(&addons.join("patch_ab/addon.ltx"), &manifest("patch_ab", "1.0.0", "patches = side_a, side_b, other\n"));
  let c = k1(&predict(Vec::new()).await);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str()), ("side_b", "order"));

  // B2: two patches of one file made for different addons (patch_ab: k1 of side_a + side_b, patch_bc: k2 of side_b +
  // side_c) — each one decides the conflict of its own targets (gw_merge --patch-targets)
  write(&addons.join("patch_ab/addon.ltx"), &manifest("patch_ab", "1.0.0", "patches = side_a, side_b\n"));
  write(&addons.join("side_b/gamedata").join(file), b"[s]\nk1 = side_b\nk2 = side_b\n");
  write(&addons.join("side_c/addon.ltx"), &manifest("side_c", "1.0.0", ""));
  write(&addons.join("side_c/gamedata").join(file), b"[s]\nk1 = 0\nk2 = side_c\n");
  write(&addons.join("patch_bc/addon.ltx"), &manifest("patch_bc", "1.0.0", "patches = side_b, side_c\n"));
  write(&addons.join("patch_bc/merge/gamedata").join(file), b"[s]\nk2 = patched\n");
  for id in ["side_c", "patch_bc"] {
    set_enabled(&g.ctx, id, true, &[]).unwrap();
  }
  let two = predict(Vec::new()).await;
  assert_eq!(two.status, "predicted", "{:?}", two);
  let c = k1(&two);
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str(), c.unresolved), ("patch_ab", "patch", false), "{:?}", two);
  let c = two.conflicts.iter().find(|c| c.atom.contains("k2")).cloned().unwrap();
  assert_eq!((c.winner.as_str(), c.resolved_by.as_str(), c.unresolved), ("patch_bc", "patch", false), "{:?}", two);
  assert_eq!(two.unresolved, 0, "{:?}", two);
  let _ = std::fs::remove_dir_all(&g.root);
}

/// Review 2026-11-06 B18 (15 §7.3 п.5): the deltas are written again for the `algo` the engine wrote into the report
/// of its last start; without a report (or without `merge_summary.algo`) nothing is done — the launcher's constant is
/// only the fallback of the install.
#[tokio::test]
async fn deltas_are_rewritten_only_for_the_algo_the_engine_reported() {
  let mut g = game("k7_delta_reported");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let version_url = format!("{}files/my_lib/1.1.0.json", INDEX_PREFIX);
  let merge_url = format!("{}files/my_lib/1.1.0.merge.json", INDEX_PREFIX);
  let delta_file = merge_delta::delta_path(&g.ctx.paths.addons_dir.join("my_lib"));
  let old = delta_of("gw-merge/1");
  http.set(&version_url, Some(&version_json_with(&old, "gw-merge/1")));
  http.set(&merge_url, Some(&old));
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let recomputed = delta_of("gw-merge/3");
  http.set(&format!("{}files/my_lib/1.1.0.merge.gw-merge-3.json", INDEX_PREFIX), Some(&recomputed));
  // The game of the context: fsgame.ltx with $logs$, no report yet
  write(&g.root.join("fsgame.ltx"), b"$app_data_root$ = true| false| $fs_root$| appdata\\\n$logs$ = true| false| $app_data_root$| logs\\\n");
  g.ctx.layout = Some(crate::service::addon_slots::GameLayout {
    game_root: g.root.clone(),
    fsgame: g.root.join("fsgame.ltx"),
    user_ltx: None,
    cmd_params: String::new(),
    lang: "ru".into(),
  });
  g.ctx.engine_algo = "gw-merge/3".into();
  let requests = http.count("files/my_lib/");
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(http.count("files/my_lib/"), requests, "no report: nothing is fetched");
  assert_eq!(std::fs::read(&delta_file).unwrap(), old);
  // A report without the algo (an engine before M9): the same
  let report = g.root.join("appdata").join("logs").join(crate::service::merge_report::REPORT_NAME);
  write(&report, b"{\"format\": 1, \"merge_summary\": {\"files\": 0}}");
  assert!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await.is_empty());
  assert_eq!(http.count("files/my_lib/"), requests);
  // The engine reported its algo: written again
  write(&report, b"{\"format\": 1, \"merge_summary\": {\"algo\": \"gw-merge/3\"}}");
  assert_eq!(addon_verify::refresh_stale_deltas(&http, &g.ctx, &c).await, ["my_lib"]);
  assert_eq!(std::fs::read(&delta_file).unwrap(), recomputed);
  let _ = std::fs::remove_dir_all(&g.root);
}
