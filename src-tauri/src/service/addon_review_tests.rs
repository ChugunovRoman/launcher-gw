//! Regression tests of the review of 2026-11-06 (plans/addons_api_support/reviews/2026-11-06-review.md, §2): the
//! launcher side of A2, A5, E1–E10 and G7. The game folder and the fake network of `addon_install_tests`.

use std::io::Write as _;

use super::*;
use crate::service::addon_local::{self, LocalKind, LocalRequest};
use crate::service::addon_sources::{self as sources, SourceRef};

fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
  let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
  for (name, bytes) in entries {
    zip.start_file(*name, opts).unwrap();
    zip.write_all(bytes).unwrap();
  }
  zip.finish().unwrap();
}

/// `path` with the unpacked size of every entry in the headers (local and central) set to `size`: the deflate stream
/// and the CRC stay — the archive "declares" `size` and unpacks to the real bytes (a zip bomb, E1).
fn lie_about_sizes(path: &Path, size: u32) {
  let mut bytes = std::fs::read(path).unwrap();
  let mut i = 0;
  while i + 4 <= bytes.len() {
    match &bytes[i..i + 4] {
      b"PK\x03\x04" => bytes[i + 22..i + 26].copy_from_slice(&size.to_le_bytes()),
      b"PK\x01\x02" => bytes[i + 24..i + 28].copy_from_slice(&size.to_le_bytes()),
      _ => {}
    }
    i += 1;
  }
  std::fs::write(path, bytes).unwrap();
}

fn manifest(id: &str, version: &str) -> Vec<u8> {
  format!("[addon]\nid = {id}\nversion = {version}\ntype = ui\n").into_bytes()
}

/// The newest version of `id` in the loaded catalog.
fn newest<'a>(c: &'a mut LoadedCatalog, id: &str) -> &'a mut CatalogVersion {
  let addon = c.index.addons.iter_mut().find(|a| a.id == id).unwrap();
  addon.latest.iter_mut().max_by(|a, b| cat::cmp_versions(&a.v, &b.v)).unwrap()
}

#[tokio::test]
async fn e1_a_package_of_the_catalog_unpacks_no_more_than_it_declares() {
  let g = game("review_e1");
  let http = FakeHttp::default();
  let mut c = load(&http).await;
  let v = newest(&mut c, "my_lib").v.clone();
  let bomb = g.root.join("bomb.zip");
  make_zip(&bomb, &[("addon.ltx", &manifest("my_lib", &v)), ("gamedata/bomb.bin", &vec![0u8; 4 * 1024 * 1024])]);
  lie_about_sizes(&bomb, 64);
  let body = std::fs::read(&bomb).unwrap();
  let entry = newest(&mut c, "my_lib");
  let asset = &mut entry.assets[0];
  asset.sha256 = sha(&body);
  asset.size = body.len() as u64;
  let url = format!("{}my_lib/releases/download/{}/{}", ASSET_PREFIX, entry.tag, asset.name);
  http.set(&url, Some(&body));
  // The headers fit the index (128 bytes declared): only the cap of the bytes written stops it
  let declared = check_package(std::slice::from_ref(&bomb), entry.size).unwrap();
  assert_eq!(declared, [128]);
  let e = install(&g, &http, &c, "my_lib", None, false).await.unwrap_err();
  assert_eq!(e.code, ERR_PACKAGE, "{}", e);
  assert!(!g.ctx.paths.addons_dir.join("my_lib").exists());
  assert!(!g.ctx.paths.addons_dir.join(STAGING_DIR).exists());
}

#[test]
fn e6_names_windows_cannot_create_fail_the_package() {
  let g = game("review_e6");
  for name in ["gamedata/file.ltx:ads", "gamedata/CON", "gamedata/con.txt", "gamedata/trail.", "gamedata/CON .txt", "gamedata/COM0.txt"] {
    let zip = g.root.join("names.zip");
    make_zip(&zip, &[("addon.ltx", b"x"), (name, b"y")]);
    let e = check_package(&[zip], 0).unwrap_err();
    assert!(e.contains("bad name"), "{}: {}", name, e);
  }
}

#[test]
fn e5_g7_e8_a_reserved_id_and_a_link_over_the_launchers_install() {
  let g = game("review_g7");
  // E5: `core` names the base in the rules — never an addon
  let core = g.root.join("core.zip");
  make_zip(&core, &[("addon.ltx", &manifest("core", "1.0.0"))]);
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Zip, &core).unwrap_err().code, ERR_RESERVED_ID);
  // E8: planning a zip leaves the staging folder of the game alone
  assert!(!g.ctx.paths.addons_dir.join(STAGING_DIR).exists());

  // A copy of the launcher (marker `zip`) in addons\zip_mod
  let z = g.root.join("zip_mod.zip");
  make_zip(&z, &[("addon.ltx", &manifest("zip_mod", "1.0.0"))]);
  let req = LocalRequest { kind: LocalKind::Zip, path: z, replace: false, expected_id: None };
  addon_local::install_local(&g.ctx, None, &req, &noop()).unwrap();
  // G7: the folder of development of that id replaces it, when the player says so
  let dev = g.root.join("work").join("zip_mod");
  write(&dev.join("addon.ltx"), &manifest("zip_mod", "1.1.0"));
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Link, &dev).unwrap();
  assert_eq!(plan.replaces.as_ref().map(|r| r.source.as_str()), Some("zip"));
  let ask = |replace| LocalRequest { kind: LocalKind::Link, path: dev.clone(), replace, expected_id: Some("zip_mod".into()) };
  assert_eq!(addon_local::install_local(&g.ctx, None, &ask(false), &noop()).unwrap_err().code, ERR_LOCAL_EXISTS);
  addon_local::install_local(&g.ctx, None, &ask(true), &noop()).unwrap();
  assert!(!g.ctx.paths.addons_dir.join("zip_mod").exists());
  assert!(!g.ctx.paths.addons_dir.join(TRASH_DIR).exists());
  let e = entry(&g, "zip_mod");
  let rel = Path::new("work").join("zip_mod").to_string_lossy().into_owned();
  assert_eq!((e.get(KEY_PATH), e.get(KEY_TRUST), e.enabled()), (Some(rel.as_str()), Some(TRUST_LOCAL), true));
  // Another folder with the id that is no install of the launcher: its own error, never replaced
  let twin = g.root.join("work").join("twin");
  write(&twin.join("addon.ltx"), &manifest("zip_mod", "1.2.0"));
  assert_eq!(addon_local::plan_local(&g.ctx, None, LocalKind::Link, &twin).unwrap_err().code, ERR_ID_TAKEN);
}

#[test]
fn g7_a_folder_inside_addons_under_another_name_replaces_the_launchers_install() {
  let g = game("review_g7_inside");
  let z = g.root.join("zip_mod.zip");
  make_zip(&z, &[("addon.ltx", &manifest("zip_mod", "1.0.0"))]);
  let req = LocalRequest { kind: LocalKind::Zip, path: z, replace: false, expected_id: None };
  addon_local::install_local(&g.ctx, None, &req, &noop()).unwrap();
  // The folder of development sits in addons\ itself, under a name that is not its id
  let dev = g.ctx.paths.addons_dir.join("zip_mod_dev");
  write(&dev.join("addon.ltx"), &manifest("zip_mod", "1.1.0"));
  let plan = addon_local::plan_local(&g.ctx, None, LocalKind::Link, &dev).unwrap();
  assert_eq!(plan.replaces.as_ref().map(|r| r.source.as_str()), Some("zip"));
  let ask = LocalRequest { kind: LocalKind::Link, path: dev.clone(), replace: true, expected_id: Some("zip_mod".into()) };
  addon_local::install_local(&g.ctx, None, &ask, &noop()).unwrap();
  assert!(!g.ctx.paths.addons_dir.join("zip_mod").exists());
  // The section points to that folder: without `path` the engine would look for the retired addons\zip_mod
  let e = entry(&g, "zip_mod");
  let rel = Path::new("addons").join("zip_mod_dev").to_string_lossy().into_owned();
  assert_eq!((e.get(KEY_PATH), e.enabled()), (Some(rel.as_str()), true));
  let found = scan(&g.ctx);
  let a = found.find("zip_mod").unwrap();
  assert!(a.manifest_error.is_none(), "{:?}", a.manifest_error);
  assert_eq!(a.version(), Some("1.1.0"));
}

#[tokio::test]
async fn e9_the_old_folder_of_a_done_swap_never_comes_back() {
  let g = game("review_e9");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_addon", None, false).await.unwrap();
  let addons = &g.ctx.paths.addons_dir;
  let trash = addons.join(TRASH_DIR);
  // A swap that was done, its old folder not deleted (marked), then the player deleted the new folder by hand
  write(&trash.join("my_lib-old").join("addon.ltx"), &manifest("my_lib", "1.0.0"));
  write(&trash.join("my_lib-old.done"), b"");
  std::fs::remove_dir_all(addons.join("my_lib")).unwrap();
  // An old folder of an addon removed since (the list no longer names it)
  write(&trash.join("gone_mod-old").join("addon.ltx"), &manifest("gone_mod", "1.0.0"));
  assert!(recover_interrupted(&g.ctx).is_empty());
  assert!(!addons.join("my_lib").exists() && !addons.join("gone_mod").exists());
  assert!(!trash.exists());
  // An interrupted swap (no mark) still comes back
  std::fs::rename(addons.join("my_addon"), {
    std::fs::create_dir_all(&trash).unwrap();
    trash.join("my_addon-old")
  })
  .unwrap();
  assert_eq!(recover_interrupted(&g.ctx), ["my_addon"]);
}

#[tokio::test]
async fn e10_an_index_that_does_not_parse_is_fetched_again() {
  let http = FakeHttp::default();
  http.set(cat::OFFICIAL_INDEX_URL, Some(b"{ broken"));
  let e = load_catalog(&http, cat::OFFICIAL_INDEX_URL, true, false, &[]).await.unwrap_err();
  assert_eq!(e.code, cat::ERR_BAD_INDEX);
  assert_eq!(*http.forgotten.lock().unwrap(), [cat::OFFICIAL_INDEX_URL]);
  assert_eq!(http.count("index.json"), 2, "fetched again without the cache");
}

#[tokio::test]
async fn e2_the_official_revoked_list_holds_while_the_official_source_does_not_load() {
  let g = game("review_e2");
  let http = FakeHttp::default();
  let other_url = "https://example.org/index.json";
  let text = std::fs::read_to_string(fixture_root().join("index/index.json")).unwrap();
  let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
  v["source"]["id"] = "other".into();
  http.set(other_url, Some(serde_json::to_vec(&v).unwrap().as_slice()));
  http.set(&cat::stats_url(other_url), None);
  let refs = [
    SourceRef { id: cat::OFFICIAL_SOURCE_ID.into(), url: cat::OFFICIAL_INDEX_URL.into(), official: true },
    SourceRef { id: "other".into(), url: other_url.into(), official: false },
  ];
  let loaded = sources::load_sources(&http, &g.ctx, &refs, false).await;
  assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
  // The official one revoked the archive of my_addon; then it cannot be reached
  let c = load(&http).await;
  let addon = c.index.addons.iter().find(|a| a.id == "my_addon").unwrap();
  let sha = addon.latest.iter().find(|v| v.v == "1.1.0").unwrap().assets[0].sha256.clone();
  let kept = serde_json::json!({ "sha256": [sha.clone()], "ids": ["rival"] });
  std::fs::write(g.ctx.catalog_cache_dir.join(sources::OFFICIAL_REVOKED_FILE), serde_json::to_vec(&kept).unwrap()).unwrap();
  http.set(cat::OFFICIAL_INDEX_URL, None);
  let loaded = sources::load_sources(&http, &g.ctx, &refs, false).await;
  assert!(loaded.error_of(cat::OFFICIAL_SOURCE_ID).is_some());
  assert_eq!((loaded.official_revoked.sha256.clone(), loaded.official_revoked.ids.clone()), (vec![sha.clone()], vec!["rival".to_string()]));
  let other = loaded.set.get("other").unwrap();
  assert!(other.index.is_revoked_sha(&sha) && other.index.is_revoked_id("rival"));
  // An id revoked by the official moderators is never installed, whatever its archive
  let rival = PlanRequest { id: "rival".into(), source: Some("other".into()), ..Default::default() };
  assert_eq!(plan_install(&http, &g.ctx, &loaded.set, &scan(&g.ctx), &rival).await.unwrap_err().code, ERR_REVOKED);
  let req = PlanRequest { id: "my_addon".into(), version: Some("1.1.0".into()), source: Some("other".into()), ..Default::default() };
  let e = plan_install(&http, &g.ctx, &loaded.set, &scan(&g.ctx), &req).await.unwrap_err();
  assert_eq!(e.code, ERR_REVOKED);
  // Online again: the list of the official index loaded now replaces the kept one
  http.overrides.lock().unwrap().remove(cat::OFFICIAL_INDEX_URL);
  let loaded = sources::load_sources(&http, &g.ctx, &refs, false).await;
  assert!(loaded.errors.is_empty() && loaded.official_revoked.is_empty());
  assert!(sources::read_official_revoked(&g.ctx.catalog_cache_dir).is_empty());
}

#[tokio::test]
async fn e3_the_install_runs_the_plan_the_player_saw() {
  let g = game("review_e3");
  let http = FakeHttp::default();
  let mut c = load(&http).await;
  let req = PlanRequest { id: "my_addon".into(), ..Default::default() };
  let plan = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &req).await.unwrap();
  let shown: Vec<String> = plan.steps.iter().map(|s| s.fingerprint.clone()).collect();
  assert!(shown.iter().all(|f| f.len() == 64));
  assert!(check_confirmed(&plan, Some(&shown)).is_ok());
  assert!(check_confirmed(&plan, None).is_ok());
  // The source rebuilt its index: the dependency now asks for other capabilities
  newest(&mut c, "my_lib").caps.push("ffi".into());
  let again = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &req).await.unwrap();
  let e = check_confirmed(&again, Some(&shown)).unwrap_err();
  assert_eq!(e.code, ERR_PLAN_CHANGED);
  assert!(e.to_string().contains("my_lib"), "{}", e);
  // A step done already by an earlier entry of "update all" is no change: the rest is still the plan shown
  let fewer = InstallPlan { steps: plan.steps[..1].to_vec(), ..plan.clone() };
  assert!(check_confirmed(&fewer, Some(&shown)).is_ok());
}

#[test]
fn a2_a5_a_damaged_list_and_a_path_not_utf8() {
  let g = game("review_a2");
  // A2: the file is there without a section — not a list, but no silent first creation either
  std::fs::write(&g.ctx.paths.addons_ltx, b"; cut short\r\n").unwrap();
  let inst = scan(&g.ctx);
  assert!(inst.list_exists && inst.list_damaged && !inst.list.is_list && inst.list_error.is_none());
  // A5: a `path` in cp1251 — the engine fails the addon, the launcher shows why
  std::fs::write(&g.ctx.paths.addons_ltx, b"[addons]\nformat = 1\n[addon.my_local]\npath = addons\\\xCC\xEE\xE4\n").unwrap();
  let inst = scan(&g.ctx);
  assert!(!inst.list_damaged);
  let a = inst.find("my_local").unwrap();
  assert_eq!(a.manifest_error.as_deref(), Some(addons_ltx::PATH_NOT_UTF8));
}

#[tokio::test]
async fn revoked_ids_switch_off_an_installed_addon_whatever_its_archive() {
  let g = game("review_ids");
  let http = FakeHttp::default();
  let mut c = load(&http).await;
  install(&g, &http, &c, "rival", None, false).await.unwrap();
  assert!(apply_revocations(&g.ctx, &c, &[], &[]).unwrap().is_empty());
  // The index of the source revokes the id (`revoked_ids`): the installed addon goes off
  let mut text = std::fs::read_to_string(fixture_root().join("index/index.json")).unwrap();
  text = text.replacen("\"revoked_sha256\":[]", "\"revoked_ids\":[\"rival\",\"Not An Id\"],\"revoked_sha256\":[]", 1);
  let index = cat::parse_index_with(text.as_bytes(), false).unwrap();
  assert_eq!(index.revoked_ids, ["rival"]);
  c.index = index;
  assert_eq!(apply_revocations(&g.ctx, &c, &[], &[]).unwrap(), ["rival"]);
  assert!(!entry(&g, "rival").enabled());
}
