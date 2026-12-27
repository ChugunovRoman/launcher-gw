//! Tests of stage K10 (11-catalog-distribution.md §7, §12 "K10"): a second catalog made from the fixture of the official
//! one (another organization, another `source.id`, as a catalog made from the template `index` is), the official one
//! beside it, one id in both. The game folder and the fake network of `addon_install_tests`.

use super::*;
use crate::configs::AppConfig::AddonSource;
use crate::service::addon_media;
use crate::service::addon_sources::{self as sources, SourceRef};

const OTHER_ORG: &str = "Other-Org";
const OTHER_ID: &str = "other-org";
const OTHER_URL: &str = "https://raw.githubusercontent.com/Other-Org/index/main/index.json";

/// The fixture index as a third-party catalog of `Other-Org` would publish it; `edit` changes it further.
fn other_index(edit: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
  let text = std::fs::read_to_string(fixture_root().join("index/index.json")).unwrap().replace("Global-War-Addons", OTHER_ORG);
  let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
  v["source"]["id"] = OTHER_ID.into();
  v["source"]["name"] = serde_json::json!({ "": "Other catalog", "ru": "Другой каталог" });
  v["templates"]["index"] = "https://raw.githubusercontent.com/Other-Org/index/main/{path}".into();
  edit(&mut v);
  serde_json::to_vec(&v).unwrap()
}

/// `other` served at [`OTHER_URL`], its files (history, files/, assets) — the fixture's under the addresses of
/// `Other-Org`.
fn serve_other(http: &FakeHttp, other: &[u8]) {
  http.set(OTHER_URL, Some(other));
  http.set(&cat::stats_url(OTHER_URL), None);
  let mut aliases = http.aliases.lock().unwrap();
  aliases.push(("https://raw.githubusercontent.com/Other-Org/index/main/".into(), INDEX_PREFIX.into()));
  aliases.push(("https://github.com/Other-Org/".into(), ASSET_PREFIX.into()));
}

fn refs(other: bool) -> Vec<SourceRef> {
  let mut out = vec![SourceRef { id: cat::OFFICIAL_SOURCE_ID.into(), url: cat::OFFICIAL_INDEX_URL.into(), official: true }];
  if other {
    out.push(SourceRef { id: OTHER_ID.into(), url: OTHER_URL.into(), official: false });
  }
  out
}

async fn both(http: &FakeHttp, g: &Game) -> sources::LoadedSources {
  let loaded = sources::load_sources(http, &g.ctx, &refs(true), false).await;
  assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
  loaded
}

fn req(id: &str, source: Option<&str>, version: Option<&str>, switch: bool) -> PlanRequest {
  PlanRequest {
    id: id.into(),
    version: version.map(str::to_string),
    pin: false,
    source: source.map(str::to_string),
    switch_source: switch,
  }
}

async fn run(http: &FakeHttp, g: &Game, set: &CatalogSet, r: &PlanRequest) -> AResult<InstallReport> {
  let plan = plan_install(http, &g.ctx, set, &scan(&g.ctx), r).await?;
  execute_plan(http, &g.ctx, set, &plan, &noop()).await
}

fn marker_of(g: &Game, id: &str) -> Marker {
  read_marker(&g.ctx.paths.addons_dir.join(id)).unwrap()
}

#[tokio::test]
async fn a_second_catalog_beside_the_official_one() {
  let g = game("k10_side_by_side");
  let http = FakeHttp::default();
  // The third-party one lists an official id (gw_*) and one of first_party_addons: neither is shown (§7.4)
  let official_sha = load(&http).await.index.find("rival").unwrap().latest[0].assets[0].sha256.clone();
  let mut official = std::fs::read_to_string(fixture_root().join("index/index.json")).unwrap();
  official = official.replacen("\"revoked_sha256\":[]", &format!("\"revoked_sha256\":[\"{}\"]", official_sha), 1);
  http.set(cat::OFFICIAL_INDEX_URL, Some(official.as_bytes()));
  serve_other(
    &http,
    &other_index(|v| {
      let addons = v["addons"].as_array_mut().unwrap();
      addons[0]["id"] = "gw_fake".into();
      addons[1]["id"] = "gw_npc".into();
    }),
  );
  let loaded = both(&http, &g).await;
  let ids: Vec<(&str, &str)> = loaded
    .set
    .catalogs
    .iter()
    .flat_map(|c| c.index.addons.iter().map(move |a| (c.source_id(), a.id.as_str())))
    .collect();
  assert_eq!(
    ids,
    [
      (cat::OFFICIAL_SOURCE_ID, "big_pack"),
      (cat::OFFICIAL_SOURCE_ID, "my_addon"),
      (cat::OFFICIAL_SOURCE_ID, "my_lib"),
      (cat::OFFICIAL_SOURCE_ID, "rival"),
      (OTHER_ID, "my_lib"),
      (OTHER_ID, "rival"),
    ]
  );
  // The official revoked_sha256 holds for the third-party one too
  let other = loaded.set.get(OTHER_ID).unwrap();
  assert!(other.index.is_revoked_sha(&official_sha) && !other.official);

  // The view: every id of every source with its source; the official name of the third-party one
  let view = overview(&g.ctx, &loaded.set, &HashMap::new(), "ru");
  let mine: Vec<(String, String, bool)> = view.available.iter().filter(|a| a.id == "my_lib").map(|a| (a.source.clone(), a.source_name.clone(), a.official)).collect();
  assert_eq!(
    mine,
    [
      (cat::OFFICIAL_SOURCE_ID.to_string(), "Официальный каталог GlobalWar".to_string(), true),
      (OTHER_ID.to_string(), "Другой каталог".to_string(), false),
    ]
  );
  assert_eq!(view.catalogs.len(), 2);
  assert_eq!(view.catalog.as_ref().unwrap().source_id, cat::OFFICIAL_SOURCE_ID);

  // The state of the sources for the tab: the official one first, then the configured ones (a disabled one too)
  let configured = vec![
    AddonSource { id: OTHER_ID.into(), url: OTHER_URL.into(), enabled: true, order: 0, added_at: "t".into(), name_cache: Default::default() },
    AddonSource { id: "off".into(), url: "https://example.org/index.json".into(), enabled: false, order: 1, added_at: "t".into(), name_cache: Default::default() },
  ];
  let revisions = g.ctx.catalog_cache_dir.join(REVISIONS_FILE);
  let views = sources::source_views(cat::OFFICIAL_INDEX_URL, &configured, &loaded, &revisions, "en");
  let summary: Vec<(&str, bool, bool, usize, bool)> = views.iter().map(|v| (v.id.as_str(), v.official, v.loaded, v.addons, v.protected_at.is_some())).collect();
  assert_eq!(summary, [(cat::OFFICIAL_SOURCE_ID, true, true, 4, true), (OTHER_ID, false, true, 2, true), ("off", false, false, 0, false)]);
  assert_eq!(views[1].name, "Other catalog");
}

#[tokio::test]
async fn one_id_in_two_sources() {
  let g = game("k10_same_id");
  let http = FakeHttp::default();
  // my_lib of the other catalog: only 1.0.0 (its history taken off) — so an update of it is told from one of the
  // official my_lib (1.1.0)
  serve_other(
    &http,
    &other_index(|v| {
      let lib = v["addons"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == "my_lib").unwrap();
      let history: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(fixture_root().join("index").join(lib["history"].as_str().unwrap())).unwrap()).unwrap();
      let mut old = history.into_iter().find(|h| h["v"] == "1.0.0").unwrap();
      old.as_object_mut().unwrap().remove("notes");
      lib["latest"] = serde_json::json!([old]);
      lib["history"] = "".into();
    }),
  );
  let loaded = both(&http, &g).await;
  let set = &loaded.set;

  // Not asked for a source: the official one wins (§7.3)
  let plan = plan_install(&http, &g.ctx, set, &scan(&g.ctx), &req("my_lib", None, None, false)).await.unwrap();
  assert_eq!((plan.steps[0].source.as_str(), plan.steps[0].version.as_str()), (cat::OFFICIAL_SOURCE_ID, "1.1.0"));
  assert!(!plan.warnings.iter().any(|w| w.code() == "thirdPartySource"));

  // From the other one, asked for: the marker and the list name it, trust = local (§7.4, §8.6)
  let plan = plan_install(&http, &g.ctx, set, &scan(&g.ctx), &req("my_lib", Some(OTHER_ID), None, false)).await.unwrap();
  assert_eq!((plan.steps[0].source.as_str(), plan.steps[0].version.as_str()), (OTHER_ID, "1.0.0"));
  assert!(plan.warnings.iter().any(|w| w.code() == "thirdPartySource"));
  execute_plan(&http, &g.ctx, set, &plan, &noop()).await.unwrap();
  let m = marker_of(&g, "my_lib");
  assert_eq!((m.catalog.as_str(), m.catalog_url.as_str(), m.repo.as_str()), (OTHER_ID, OTHER_URL, "Other-Org/my_lib"));
  assert!(http.count("https://github.com/Other-Org/my_lib/releases/download/v1.0.0/") > 0, "the asset by the templates of its source");
  assert_eq!(entry(&g, "my_lib").get(KEY_CATALOG), Some(OTHER_ID));
  assert_eq!(entry(&g, "my_lib").get(KEY_TRUST), Some(TRUST_LOCAL));

  // Updates only from its own source: the official 1.1.0 is not offered
  let view = overview(&g.ctx, set, &HashMap::new(), "en");
  let lib = view.installed.iter().find(|a| a.id == "my_lib").unwrap();
  assert_eq!((lib.update.as_deref(), lib.catalog.as_deref()), (None, Some(OTHER_ID)));
  let here: Vec<(&str, bool)> = view.available.iter().filter(|a| a.id == "my_lib").map(|a| (a.source.as_str(), a.installed_here)).collect();
  assert_eq!(here, [(cat::OFFICIAL_SOURCE_ID, false), (OTHER_ID, true)]);
  let plan = plan_install(&http, &g.ctx, set, &scan(&g.ctx), &req("my_lib", None, None, false)).await.unwrap();
  assert!(plan.steps.is_empty(), "the newest of its source already");
  // An official addon that needs my_lib >= 1.1: the installed one is updated from its source only, which has none
  let e = plan_install(&http, &g.ctx, set, &scan(&g.ctx), &req("my_addon", None, Some("1.1.0"), false)).await.unwrap_err();
  assert_eq!(e.code, ERR_NO_COMPATIBLE_VERSION, "{}", e);

  // The official one asked for: refused without "Change the source"; never two folders of one id
  let e = plan_install(&http, &g.ctx, set, &scan(&g.ctx), &req("my_lib", Some(cat::OFFICIAL_SOURCE_ID), None, false)).await.unwrap_err();
  assert_eq!(e.code, ERR_OTHER_SOURCE);
  let report = run(&http, &g, set, &req("my_lib", Some(cat::OFFICIAL_SOURCE_ID), None, true)).await.unwrap();
  assert_eq!(report.done.len(), 1);
  let m = marker_of(&g, "my_lib");
  assert_eq!((m.catalog.as_str(), m.version.as_str()), (cat::OFFICIAL_SOURCE_ID, "1.1.0"));
  assert_eq!(entry(&g, "my_lib").get(KEY_TRUST), Some(TRUST_INDEX));
  let folders: Vec<String> = addon_folders(&g.ctx.paths.addons_dir).iter().map(|d| d.file_name().unwrap().to_string_lossy().into_owned()).collect();
  assert_eq!(folders.iter().filter(|f| f.as_str() == "my_lib").count(), 1);

  // The same version, switched back: a reinstall from the other source
  run(&http, &g, set, &req("my_lib", Some(OTHER_ID), Some("1.0.0"), true)).await.unwrap();
  assert_eq!(marker_of(&g, "my_lib").catalog, OTHER_ID);

  // Its source switched off or removed: no update from anywhere, the view says why
  let only_official = sources::load_sources(&http, &g.ctx, &refs(false), false).await;
  let e = plan_install(&http, &g.ctx, &only_official.set, &scan(&g.ctx), &req("my_lib", None, None, false)).await.unwrap_err();
  assert_eq!(e.code, ERR_SOURCE_UNAVAILABLE);
  let mut view = overview(&g.ctx, &only_official.set, &HashMap::new(), "en");
  let off = AddonSource { id: OTHER_ID.into(), url: OTHER_URL.into(), enabled: false, order: 0, added_at: String::new(), name_cache: Default::default() };
  sources::mark_source_states(&mut view.installed, &[off], &only_official);
  assert_eq!(view.installed.iter().find(|a| a.id == "my_lib").unwrap().source_state.as_deref(), Some("disabled"));
  sources::mark_source_states(&mut view.installed, &[], &only_official);
  assert_eq!(view.installed.iter().find(|a| a.id == "my_lib").unwrap().source_state.as_deref(), Some("removed"));
}

#[tokio::test]
async fn dependencies_come_from_the_source_of_the_addon_first() {
  let g = game("k10_dependencies");
  let http = FakeHttp::default();
  serve_other(&http, &other_index(|_| {}));
  let loaded = both(&http, &g).await;
  // my_addon of the other source: its my_lib from there too
  let plan = plan_install(&http, &g.ctx, &loaded.set, &scan(&g.ctx), &req("my_addon", Some(OTHER_ID), Some("1.1.0"), false)).await.unwrap();
  let steps: Vec<(&str, &str)> = plan.steps.iter().map(|s| (s.id.as_str(), s.source.as_str())).collect();
  assert_eq!(steps, [("my_lib", OTHER_ID), ("my_addon", OTHER_ID)]);

  // The other source without my_lib: from the official one then
  let g = game("k10_dependencies_official");
  let http = FakeHttp::default();
  serve_other(&http, &other_index(|v| v["addons"].as_array_mut().unwrap().retain(|a| a["id"] != "my_lib")));
  let loaded = both(&http, &g).await;
  let report = run(&http, &g, &loaded.set, &req("my_addon", Some(OTHER_ID), Some("1.1.0"), false)).await.unwrap();
  assert_eq!(report.done.len(), 2);
  assert_eq!(marker_of(&g, "my_lib").catalog, cat::OFFICIAL_SOURCE_ID);
  assert_eq!(marker_of(&g, "my_addon").catalog, OTHER_ID);
}

#[tokio::test]
async fn revocations_of_a_third_party_source_stay_with_its_addons() {
  let g = game("k10_revocations");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let sha = marker_of(&g, "my_lib").assets[0].sha256.clone();
  // The other catalog "revokes" the official my_lib: it is not its addon, nothing happens
  serve_other(&http, &other_index(|v| v["revoked_sha256"] = serde_json::json!([sha.clone()])));
  let loaded = both(&http, &g).await;
  let other = loaded.set.get(OTHER_ID).unwrap();
  assert!(apply_revocations(&g.ctx, other, &[], &[]).unwrap().is_empty());
  assert_eq!(entry(&g, "my_lib").get(KEY_ENABLED), Some("true"));
  // The official list goes for every addon
  assert_eq!(apply_revocations(&g.ctx, other, std::slice::from_ref(&sha), &[]).unwrap(), ["my_lib"]);
}

#[tokio::test]
async fn the_card_and_the_images_come_from_the_source() {
  let g = game("k10_card");
  let http = FakeHttp::default();
  serve_other(&http, &other_index(|_| {}));
  let loaded = both(&http, &g).await;
  let other = loaded.set.get(OTHER_ID).unwrap();
  let card = addon_details(&http, &g.ctx, other, "my_lib", "en").await.unwrap();
  assert_eq!((card.source_id.as_str(), card.repo_url.as_str()), (OTHER_ID, "https://github.com/Other-Org/my_lib"));
  assert!(!card.versions.is_empty() && card.history_error.is_none());
  let addon = other.index.find("my_lib").unwrap();
  let icon = format!("https://raw.githubusercontent.com/Other-Org/my_lib/{}/catalog/icon.webp", addon.rev);
  http.set(&icon, Some(include_bytes!("testdata/catalog/icon.webp")));
  let data = addon_media::addon_media(&http, &g.ctx, other, "my_lib", "icon.webp").await.unwrap();
  assert!(data.starts_with("data:image/webp;base64,"));
  assert!(g.ctx.catalog_cache_dir.join(OTHER_ID).join("catalog").join(".icons").is_dir(), "kept under its own source");
}

#[tokio::test]
async fn a_new_source_is_checked_before_it_is_added() {
  let http = FakeHttp::default();
  let official = cat::OFFICIAL_INDEX_URL;
  // An organization: HEAD does not answer here, main does
  serve_other(&http, &other_index(|_| {}));
  let probe = sources::probe_source(&http, "Other-Org", &[], official, &[], true).await.unwrap();
  assert_eq!((probe.url.as_str(), probe.index.source.id.as_str()), (OTHER_URL, OTHER_ID));
  assert!(http.count("https://raw.githubusercontent.com/Other-Org/index/HEAD/index.json") > 0);
  let added = sources::new_source(&[], &probe);
  assert_eq!((added.id.as_str(), added.url.as_str(), added.enabled, added.order), (OTHER_ID, OTHER_URL, true, 0));
  assert_eq!(added.name_cache.get("ru").map(String::as_str), Some("Другой каталог"));
  // Taken already: by the id or by the address
  assert_eq!(sources::probe_source(&http, OTHER_URL, std::slice::from_ref(&added), official, &[], true).await.unwrap_err().code, sources::ERR_SOURCE_EXISTS);
  // The official one, by its address or by its id
  assert_eq!(sources::probe_source(&http, official, &[], official, &[], true).await.unwrap_err().code, sources::ERR_SOURCE_RESERVED);
  http.set(OTHER_URL, Some(&other_index(|v| v["source"]["id"] = cat::OFFICIAL_SOURCE_ID.into())));
  assert_eq!(sources::probe_source(&http, OTHER_URL, &[], official, &[], true).await.unwrap_err().code, sources::ERR_SOURCE_RESERVED);
  // Plain HTTP in its templates, a schema newer than this launcher: refused
  http.set(OTHER_URL, Some(&other_index(|v| v["templates"]["asset"] = "http://example.org/{repo}/{tag}/{name}".into())));
  assert_eq!(sources::probe_source(&http, OTHER_URL, &[], official, &[], true).await.unwrap_err().code, cat::ERR_BAD_INDEX);
  http.set(OTHER_URL, Some(&other_index(|v| v["schema"] = 2.into())));
  assert_eq!(sources::probe_source(&http, OTHER_URL, &[], official, &[], true).await.unwrap_err().code, cat::ERR_SCHEMA);
  // Nothing answers
  assert_eq!(sources::probe_source(&http, "Nobody-Here", &[], official, &[], true).await.unwrap_err().code, ERR_CATALOG_UNAVAILABLE);
  assert_eq!(sources::probe_source(&http, "http://example.org/index.json", &[], official, &[], true).await.unwrap_err().code, sources::ERR_SOURCE_INPUT);
}

#[tokio::test]
async fn a_source_that_changed_its_id_and_the_reset_of_the_protection() {
  let g = game("k10_protection");
  let http = FakeHttp::default();
  serve_other(&http, &other_index(|v| v["generated_at"] = "2026-11-05T12:00:00Z".into()));
  both(&http, &g).await;
  let revisions = g.ctx.catalog_cache_dir.join(REVISIONS_FILE);
  assert_eq!(accepted_revision(&revisions, OTHER_URL).as_deref(), Some("2026-11-05T12:00:00Z"));
  // Rebuilt older: refused (per address), the official one still loads
  serve_other(&http, &other_index(|v| v["generated_at"] = "2026-11-01T00:00:00Z".into()));
  let loaded = sources::load_sources(&http, &g.ctx, &refs(true), false).await;
  assert_eq!(loaded.error_of(OTHER_ID).unwrap().code, ERR_CATALOG_ROLLBACK);
  assert!(loaded.set.official().is_some() && loaded.set.get(OTHER_ID).is_none());
  // "Reset the protection": taken again
  assert!(forget_revision(&revisions, OTHER_URL).unwrap());
  assert!(!forget_revision(&revisions, OTHER_URL).unwrap());
  let loaded = sources::load_sources(&http, &g.ctx, &refs(true), false).await;
  assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
  // The index now calls itself otherwise: not shown (the markers name the old id)
  serve_other(&http, &other_index(|v| {
    v["source"]["id"] = "renamed".into();
    v["generated_at"] = "2026-11-06T00:00:00Z".into();
  }));
  let loaded = sources::load_sources(&http, &g.ctx, &refs(true), false).await;
  assert_eq!(loaded.error_of(OTHER_ID).unwrap().code, sources::ERR_SOURCE_MISMATCH);
}

#[tokio::test]
async fn a_source_of_the_config_cannot_pass_for_the_official_one() {
  let g = game("k10_config_spoof");
  let http = FakeHttp::default();
  // An edited config: a third-party entry with the official id (its index says so too), and a second entry of one id
  serve_other(&http, &other_index(|v| v["source"]["id"] = cat::OFFICIAL_SOURCE_ID.into()));
  let spoof = SourceRef { id: cat::OFFICIAL_SOURCE_ID.into(), url: OTHER_URL.into(), official: false };
  let loaded = sources::load_sources(&http, &g.ctx, &[spoof], false).await;
  assert!(loaded.set.catalogs.is_empty());
  assert_eq!(loaded.error_of(cat::OFFICIAL_SOURCE_ID).unwrap().code, sources::ERR_SOURCE_INPUT);
  assert_eq!(http.count(OTHER_URL), 0, "not even read");

  serve_other(&http, &other_index(|_| {}));
  let twice = [refs(true), vec![SourceRef { id: OTHER_ID.into(), url: "https://example.org/index.json".into(), official: false }]].concat();
  let loaded = sources::load_sources(&http, &g.ctx, &twice, false).await;
  assert_eq!(loaded.set.catalogs.len(), 2);
  assert_eq!(loaded.error_of(OTHER_ID).unwrap().code, sources::ERR_SOURCE_EXISTS);

  // The official one did not load: the revoked list of the only third-party one does not set the trust of the list
  let other_only = sources::load_sources(&http, &g.ctx, &refs(true)[1..], false).await;
  assert_eq!(other_only.set.catalogs.len(), 1);
  let mut set = other_only.set.clone();
  set.catalogs[0].index.revoked_sha256 = vec!["0".repeat(64)];
  assert!(set.trust_revoked().is_empty());
}

#[test]
fn a_compatibility_patch_loads_after_its_targets() {
  // `[addon] patches` (15 §6.1): the engine loads a patch after all its targets (CheckPatchTargets, ResolveDependencies)
  let g = game("k10_patch_order");
  let dir = g.ctx.paths.addons_dir.join("patch_my_local");
  // A library ranks before a ui addon (§8.5): only `patches` puts it below its target
  std::fs::create_dir_all(&dir).unwrap();
  std::fs::write(dir.join("addon.ltx"), b"[addon]\nid = patch_my_local\nversion = 1.0.0\ntype = library\npatches = my_local\n").unwrap();
  let none: Vec<String> = Vec::new();
  let order = set_order(&g.ctx, None, &none).unwrap();
  let pos = |id: &str| order.iter().position(|o| o == id).unwrap();
  assert!(pos("patch_my_local") > pos("my_local"), "{:?}", order);
  // A manual order with the patch above its target is refused, as one above a dependency
  let mut wrong: Vec<String> = order.iter().filter(|o| *o != "patch_my_local").cloned().collect();
  let at = wrong.iter().position(|o| o == "my_local").unwrap();
  wrong.insert(at, "patch_my_local".into());
  assert_eq!(set_order(&g.ctx, Some(&wrong), &none).unwrap_err().code, ERR_ORDER);
  let view = overview(&g.ctx, None::<&LoadedCatalog>, &HashMap::new(), "en");
  assert_eq!(view.installed.iter().find(|a| a.id == "patch_my_local").unwrap().before, ["my_local"]);
}

/// The same index of `Other-Org` at another address (the source removed and added again elsewhere, decision 61/1).
const MOVED_URL: &str = "https://example.org/other/index.json";
const OTHER_HEAD_URL: &str = "https://raw.githubusercontent.com/Other-Org/index/HEAD/index.json";

fn other_at(url: &str) -> Vec<SourceRef> {
  let mut out = refs(false);
  out.push(SourceRef { id: OTHER_ID.into(), url: url.into(), official: false });
  out
}

async fn loaded_at(http: &FakeHttp, g: &Game, url: &str) -> sources::LoadedSources {
  let loaded = sources::load_sources(http, &g.ctx, &other_at(url), false).await;
  assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
  loaded
}

fn installed_view<'a>(view: &'a AddonsOverview, id: &str) -> &'a InstalledView {
  view.installed.iter().find(|a| a.id == id).unwrap()
}

/// `other` served at [`OTHER_URL`], at [`MOVED_URL`] and at [`OTHER_HEAD_URL`].
fn serve_everywhere(http: &FakeHttp, other: &[u8]) {
  serve_other(http, other);
  for url in [MOVED_URL, OTHER_HEAD_URL] {
    http.set(url, Some(other));
    http.set(&cat::stats_url(url), None);
  }
}

#[tokio::test]
async fn a_source_at_another_address_does_not_take_over_its_addons() {
  let g = game("k10_moved");
  let http = FakeHttp::default();
  serve_everywhere(&http, &other_index(|_| {}));

  // my_lib 1.0.0 from Other-Org (main)
  let at_main = loaded_at(&http, &g, OTHER_URL).await;
  run(&http, &g, &at_main.set, &req("my_lib", Some(OTHER_ID), Some("1.0.0"), false)).await.unwrap();
  assert_eq!(marker_of(&g, "my_lib").catalog_url, OTHER_URL);

  // The same organization on another branch (HEAD): the same source, the update is offered
  let at_head = loaded_at(&http, &g, OTHER_HEAD_URL).await;
  let view = overview(&g.ctx, &at_head.set, &HashMap::new(), "en");
  let lib = installed_view(&view, "my_lib");
  assert_eq!((lib.update.as_deref(), lib.source_state.as_deref()), (Some("1.1.0"), None));

  // The same id at another address: "the source changed its address" — no update, no status from there
  let moved = loaded_at(&http, &g, MOVED_URL).await;
  let mut view = overview(&g.ctx, &moved.set, &HashMap::new(), "en");
  let configured = [AddonSource { id: OTHER_ID.into(), url: MOVED_URL.into(), enabled: true, order: 0, added_at: String::new(), name_cache: Default::default() }];
  sources::mark_source_states(&mut view.installed, &configured, &moved);
  let lib = installed_view(&view, "my_lib");
  assert_eq!((lib.update.as_deref(), lib.source_state.as_deref(), lib.catalog.as_deref()), (None, Some("moved"), Some(OTHER_ID)));
  assert_ne!(lib.name, "my_lib", "named from the catalog of its id still");
  let here: Vec<(&str, bool)> = view.available.iter().filter(|a| a.id == "my_lib").map(|a| (a.source.as_str(), a.installed_here)).collect();
  assert_eq!(here, [(cat::OFFICIAL_SOURCE_ID, false), (OTHER_ID, false)]);

  // Update, rollback, the source asked for by its id: refused without "Change the source"
  for r in [req("my_lib", None, None, false), req("my_lib", None, Some("1.0.0"), false), req("my_lib", Some(OTHER_ID), None, false)] {
    let e = plan_install(&http, &g.ctx, &moved.set, &scan(&g.ctx), &r).await.unwrap_err();
    assert_eq!(e.code, ERR_SOURCE_MOVED, "{:?}: {}", r.version, e);
  }
  // A dependency installed from the old address is not updated from the new one
  let e = plan_install(&http, &g.ctx, &moved.set, &scan(&g.ctx), &req("my_addon", Some(OTHER_ID), Some("1.1.0"), false)).await.unwrap_err();
  assert_eq!(e.code, ERR_MISSING_DEPENDENCY);
  assert!(e.detail.contains(ERR_SOURCE_MOVED), "{}", e.detail);
  // Its revocations do not reach the addon either (not its own any more)
  let sha = marker_of(&g, "my_lib").assets[0].sha256.clone();
  let mut revoking = moved.set.get(OTHER_ID).unwrap().clone();
  revoking.index.revoked_sha256.push(sha);
  assert!(apply_revocations(&g.ctx, &revoking, &[], &[]).unwrap().is_empty());

  // "Change the source": from the new address, bound to it now
  run(&http, &g, &moved.set, &req("my_lib", Some(OTHER_ID), None, true)).await.unwrap();
  let m = marker_of(&g, "my_lib");
  assert_eq!((m.catalog.as_str(), m.catalog_url.as_str(), m.version.as_str()), (OTHER_ID, MOVED_URL, "1.1.0"));
  let view = overview(&g.ctx, &moved.set, &HashMap::new(), "en");
  assert_eq!(installed_view(&view, "my_lib").source_state, None);
}

#[tokio::test]
async fn an_old_marker_without_the_address_is_bound_at_the_next_operation() {
  let g = game("k10_old_marker");
  let http = FakeHttp::default();
  serve_everywhere(&http, &other_index(|_| {}));
  let at_main = loaded_at(&http, &g, OTHER_URL).await;
  run(&http, &g, &at_main.set, &req("my_lib", Some(OTHER_ID), Some("1.0.0"), false)).await.unwrap();
  // As a launcher before decision 61 wrote it (an unknown key of a newer build stays)
  let path = g.ctx.paths.addons_dir.join("my_lib").join(MARKER_FILE);
  let mut raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
  raw.as_object_mut().unwrap().remove("catalog_url");
  raw["future_key"] = "kept".into();
  std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();

  // Without the address: the source of its id, wherever it is (no regression)
  let moved = loaded_at(&http, &g, MOVED_URL).await;
  let view = overview(&g.ctx, &moved.set, &HashMap::new(), "en");
  assert_eq!(installed_view(&view, "my_lib").update.as_deref(), Some("1.1.0"));

  // The next operation writes the address of the source it is loaded from now; nothing more to write after that
  assert_eq!(remember_catalog_urls(&g.ctx, &at_main.set), ["my_lib"]);
  assert!(remember_catalog_urls(&g.ctx, &at_main.set).is_empty());
  let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
  assert_eq!((raw["catalog_url"].as_str(), raw["future_key"].as_str()), (Some(OTHER_URL), Some("kept")));
  let view = overview(&g.ctx, &moved.set, &HashMap::new(), "en");
  assert_eq!(installed_view(&view, "my_lib").source_state.as_deref(), Some("moved"));

  // Its source not loaded: nothing written; an official marker of the same age gets the official address
  install(&g, &http, &load(&http).await, "my_addon", Some("1.0.0"), false).await.unwrap();
  let path = g.ctx.paths.addons_dir.join("my_addon").join(MARKER_FILE);
  let mut raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
  raw["catalog_url"] = "".into();
  std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
  assert!(remember_catalog_urls(&g.ctx, at_main.set.get(OTHER_ID)).is_empty());
  assert_eq!(remember_catalog_urls(&g.ctx, &at_main.set), ["my_addon"]);
  assert_eq!(marker_of(&g, "my_addon").catalog_url, cat::OFFICIAL_INDEX_URL);
}

#[tokio::test]
async fn a_source_is_added_in_two_steps() {
  let http = FakeHttp::default();
  let official = cat::OFFICIAL_INDEX_URL;
  let now = chrono::DateTime::parse_from_rfc3339("2026-11-06T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
  serve_other(&http, &other_index(|v| v["generated_at"] = "2026-11-05T12:00:00Z".into()));

  // Step 1: the check — the name in the language of the launcher, the id, the address that answered, the count
  let probe = sources::probe_source(&http, "Other-Org", &[], official, &[], true).await.unwrap();
  let check = sources::check_of(&probe, "ru", now);
  assert_eq!((check.id.as_str(), check.name.as_str(), check.url.as_str()), (OTHER_ID, "Другой каталог", OTHER_URL));
  assert_eq!((check.addons, check.generated_at.as_str(), check.checked_at.as_str()), (4, "2026-11-05T12:00:00Z", "2026-11-06T12:00:00Z"));
  assert!(check.warnings.is_empty(), "{:?}", check.warnings);
  assert_eq!(sources::check_of(&probe, "en", now).name, "Other catalog");

  // Step 2: the same index — taken; a newer one (rebuilt meanwhile) too
  let checked = sources::CheckedSource { id: check.id.clone(), url: check.url.clone(), generated_at: check.generated_at.clone(), checked_at: check.checked_at.clone() };
  let again = sources::probe_source(&http, &check.url, &[], official, &[], false).await.unwrap();
  sources::confirm_checked(&checked, &again, now + chrono::Duration::minutes(5)).unwrap();
  let mut newer = again.clone();
  newer.index.generated_at = "2026-11-06T11:00:00Z".into();
  sources::confirm_checked(&checked, &newer, now).unwrap();
  // Changed between the steps: an older index, another id, another address, a check too old or from the future
  let mut older = again.clone();
  older.index.generated_at = "2026-11-01T00:00:00Z".into();
  let mut renamed = again.clone();
  renamed.index.source.id = "renamed".into();
  let mut elsewhere = again.clone();
  elsewhere.url = MOVED_URL.into();
  for (n, (probe, at)) in [
    (&older, now),
    (&renamed, now),
    (&elsewhere, now),
    (&again, now + chrono::Duration::seconds(sources::CHECK_VALID_SECS + 1)),
    (&again, now - chrono::Duration::minutes(5)),
  ]
  .into_iter()
  .enumerate()
  {
    assert_eq!(sources::confirm_checked(&checked, probe, at).unwrap_err().code, sources::ERR_SOURCE_CHANGED, "case {}", n);
  }
  let undated = sources::CheckedSource { checked_at: "yesterday".into(), ..checked.clone() };
  assert_eq!(sources::confirm_checked(&undated, &again, now).unwrap_err().code, sources::ERR_SOURCE_CHANGED);

  // The same organization on another branch is the source the player has already
  let added = sources::new_source(&[], &probe);
  http.set(OTHER_HEAD_URL, Some(&other_index(|_| {})));
  let e = sources::probe_source(&http, "Other-Org", std::slice::from_ref(&added), official, &[], true).await.unwrap_err();
  assert_eq!(e.code, sources::ERR_SOURCE_EXISTS);

  // The remarks: a saved copy, official ids it lists (not counted), no name, a time far ahead
  let stale = FakeHttp { stale: true, ..Default::default() };
  serve_other(
    &stale,
    &other_index(|v| {
      v["addons"].as_array_mut().unwrap()[0]["id"] = "gw_fake".into();
      v["source"]["name"] = serde_json::json!({});
      v["generated_at"] = "2027-01-01T00:00:00Z".into();
    }),
  );
  let first_party = vec!["my_lib".to_string()];
  let probe = sources::probe_source(&stale, OTHER_URL, &[], official, &first_party, true).await.unwrap();
  let check = sources::check_of(&probe, "ru", now);
  let codes: Vec<&str> = check.warnings.iter().map(|w| w.code).collect();
  assert_eq!(codes, ["stale", "hidden", "noName", "future"]);
  assert_eq!(check.addons, 2);
  assert!(check.warnings[1].detail.contains("gw_fake") && check.warnings[1].detail.contains("my_lib"));
  // No addons, no time of the index
  let mut bare = probe.clone();
  bare.stale = false;
  bare.hidden.clear();
  bare.index.addons.clear();
  bare.index.generated_at = String::new();
  bare.index.source.name = [("ru".to_string(), "Каталог".to_string())].into_iter().collect();
  let codes: Vec<&str> = sources::check_of(&bare, "ru", now).warnings.iter().map(|w| w.code).collect();
  assert_eq!(codes, ["empty", "noDate"]);
}

#[test]
fn broken_entries_of_the_config_are_shown() {
  let broken = vec![serde_json::json!({ "id": 5 }), serde_json::json!("x".repeat(1000))];
  let views = sources::broken_views(&broken);
  assert_eq!(views.len(), 2);
  assert_eq!((views[0].index, views[0].raw.as_str()), (0, r#"{"id":5}"#));
  assert!(!views[0].error.is_empty() && !views[1].error.is_empty());
  assert_eq!(views[1].raw.chars().count(), sources::MAX_BROKEN_SHOWN + 1);
}
