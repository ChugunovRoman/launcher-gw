//! Tests of `addon_install`: the whole cycle on a temporary game folder, the catalog of `testdata/catalog` (made by
//! the real index builder, `regen.py`) behind a fake HTTP layer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;

use super::*;
use crate::service::addon_catalog as cat;

const INDEX_PREFIX: &str = "https://raw.githubusercontent.com/Global-War-Addons/index/HEAD/";
const ASSET_PREFIX: &str = "https://github.com/Global-War-Addons/";

fn fixture_root() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("src/service/testdata/catalog")
}

/// Serves `testdata/catalog` at the addresses of its templates; `overrides` replace (Some) or hide (None) a URL.
#[derive(Default)]
struct FakeHttp {
  overrides: StdMutex<HashMap<String, Option<Vec<u8>>>>,
  requests: StdMutex<Vec<String>>,
  /// `max_bytes` of every download.
  download_caps: StdMutex<Vec<u64>>,
  offline: bool,
  stale: bool,
  /// `get` of these URLs fails (the network, not a 404).
  broken: StdMutex<Vec<String>>,
  /// The URLs `forget_cached` dropped.
  forgotten: StdMutex<Vec<String>>,
  /// `(prefix, served as)`: a second source (K10) served from the same files under its own addresses.
  aliases: StdMutex<Vec<(String, String)>>,
}

impl FakeHttp {
  fn set(&self, url: &str, body: Option<&[u8]>) {
    self.overrides.lock().unwrap().insert(url.to_string(), body.map(<[u8]>::to_vec));
  }

  fn count(&self, needle: &str) -> usize {
    self.requests.lock().unwrap().iter().filter(|u| u.contains(needle)).count()
  }

  fn body(&self, url: &str) -> Option<Vec<u8>> {
    self.requests.lock().unwrap().push(url.to_string());
    if let Some(o) = self.overrides.lock().unwrap().get(url) {
      return o.clone();
    }
    let aliased = self.aliases.lock().unwrap().iter().find_map(|(from, to)| url.strip_prefix(from.as_str()).map(|rest| format!("{}{}", to, rest)));
    let url = aliased.as_deref().unwrap_or(url);
    let path = if let Some(rest) = url.strip_prefix(INDEX_PREFIX) {
      fixture_root().join("index").join(rest)
    } else if let Some(rest) = url.strip_prefix(ASSET_PREFIX) {
      // <repo>/releases/download/<tag>/<name>
      let parts: Vec<&str> = rest.split('/').collect();
      if parts.len() != 5 {
        return None;
      }
      fixture_root().join("assets").join(parts[0]).join(parts[3]).join(parts[4])
    } else {
      return None;
    };
    std::fs::read(path).ok()
  }
}

#[async_trait]
impl CatalogHttp for FakeHttp {
  async fn get_cached(&self, url: &str, _force: bool, max_bytes: u64) -> Result<Fetched> {
    if self.offline {
      anyhow::bail!("offline");
    }
    let bytes = self.body(url).ok_or_else(|| anyhow::anyhow!("404 {}", url))?;
    anyhow::ensure!(bytes.len() as u64 <= max_bytes, "{}: over {} bytes", url, max_bytes);
    Ok(Fetched { bytes, stale: self.stale, fetched_at: Some("2026-11-05T10:00:00Z".into()) })
  }

  async fn get(&self, url: &str, max_bytes: u64) -> Result<Option<Vec<u8>>> {
    if self.broken.lock().unwrap().iter().any(|b| b == url) {
      anyhow::bail!("{}: connection reset", url);
    }
    let body = self.body(url);
    anyhow::ensure!(body.as_ref().is_none_or(|b| b.len() as u64 <= max_bytes), "{}: over {} bytes", url, max_bytes);
    Ok(body)
  }

  async fn download(&self, url: &str, dest: &Path, max_bytes: u64, progress: &(dyn Fn(u64, u64) + Send + Sync)) -> Result<()> {
    self.download_caps.lock().unwrap().push(max_bytes);
    let bytes = self.body(url).ok_or_else(|| anyhow::anyhow!("404 {}", url))?;
    anyhow::ensure!(bytes.len() as u64 <= max_bytes, "{}: over {} bytes", url, max_bytes);
    std::fs::write(dest, &bytes)?;
    progress(bytes.len() as u64, bytes.len() as u64);
    Ok(())
  }

  async fn forget_cached(&self, url: &str) {
    self.forgotten.lock().unwrap().push(url.to_string());
  }
}

struct Game {
  root: PathBuf,
  ctx: AddonsContext,
}

impl Drop for Game {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.root);
  }
}

fn write(path: &Path, text: &[u8]) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

fn plugin_path(addon_dir: &Path, name: &str) -> PathBuf {
  let (os, arch, ext) = plugin_platform();
  addon_dir.join("bin").join(os).join(arch).join(format!("{}{}", name, ext))
}

fn sha(bytes: &[u8]) -> String {
  crate::utils::hash::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(bytes))
}

/// The marker `source = game` the release writes into an official folder (11 §8.2, "Pack").
fn game_marker(dir: &Path, id: &str) {
  let marker = format!(r#"{{"schema":1,"id":"{}","source":"game","version":"0.1.0"}}"#, id);
  write(&dir.join(MARKER_FILE), marker.as_bytes());
}

/// `first_party_plugins` of a manifest: the library of `id` in the folder `id` for this platform.
fn shipped_plugin(id: &str, body: &[u8]) -> crate::handlers::dto::FirstPartyPlugin {
  let (os, arch, ext) = plugin_platform();
  crate::handlers::dto::FirstPartyPlugin {
    id: id.to_string(),
    os: os.to_string(),
    arch: arch.to_string(),
    path: format!("addons/{id}/bin/{os}/{arch}/{id}{ext}"),
    sha256: sha(body),
  }
}

/// A game folder with the official gw_npc (plugin not required) and gw_eoc (required) — markers `source = game`,
/// the hashes of their libraries in the manifest of the release — and a local `my_local` (ui).
fn game(name: &str) -> Game {
  let root = std::env::temp_dir().join(format!("gw_addon_install_{}_{}", name, std::process::id()));
  let _ = std::fs::remove_dir_all(&root);
  let addons = root.join("addons");
  for (id, required) in [("gw_npc", "false"), ("gw_eoc", "true")] {
    let manifest = format!("[addon]\nid = {id}\nversion = 0.1.0\ntype = library\n[plugin]\nname = {id}\napi_min = 0.1.0\nrequired = {required}\n");
    write(&addons.join(id).join("addon.ltx"), manifest.as_bytes());
    write(&plugin_path(&addons.join(id), id), format!("dll of {}", id).as_bytes());
    game_marker(&addons.join(id), id);
  }
  let shipped = [shipped_plugin("gw_npc", b"dll of gw_npc"), shipped_plugin("gw_eoc", b"dll of gw_eoc")];
  write(&addons.join("my_local").join("addon.ltx"), b"[addon]\nid = my_local\nversion = 1.0.0\ntype = ui\n");
  std::fs::create_dir_all(root.join("appdata")).unwrap();
  let ctx = AddonsContext {
    paths: AddonPaths {
      game_root: root.clone(),
      addons_dir: addons,
      addons_ltx: root.join("appdata").join("addons.ltx"),
      addons_data: root.join("appdata").join("addons"),
    },
    layout: None,
    engine_api: cat::parse_api("0.1.0"),
    // The release every version of the fixture is made for (`games` of testdata/catalog)
    game_release: Some(cat::GameRelease { tag: "Global-War-Dev".into(), ..Default::default() }),
    first_party: Some(vec!["gw_npc".into(), "gw_eoc".into()]),
    dev_first_party: Vec::new(),
    first_party_plugins: first_party_plugin_hashes([Some(&shipped[..])]),
    engine_algo: merge_delta::ENGINE_ALGO.to_string(),
    allow_beta: false,
    cache_dir: root.join("launcher").join("addons-cache"),
    catalog_cache_dir: root.join("launcher").join("catalog-cache"),
    cache_limit_bytes: u64::MAX,
  };
  Game { root, ctx }
}

async fn load(http: &FakeHttp) -> LoadedCatalog {
  load_catalog(http, cat::OFFICIAL_INDEX_URL, true, false, &[]).await.unwrap()
}

fn noop() -> impl Fn(ProgressEvent) + Send + Sync {
  |_| {}
}

async fn install(g: &Game, http: &FakeHttp, c: &LoadedCatalog, id: &str, version: Option<&str>, pin: bool) -> AResult<InstallReport> {
  let req = PlanRequest { id: id.into(), version: version.map(str::to_string), pin, ..Default::default() };
  let plan = plan_install(http, &g.ctx, c, &scan(&g.ctx), &req).await?;
  execute_plan(http, &g.ctx, c, &plan, &noop()).await
}

fn list_text(g: &Game) -> String {
  String::from_utf8(std::fs::read(&g.ctx.paths.addons_ltx).unwrap()).unwrap()
}

fn list_ids(g: &Game) -> Vec<String> {
  addons_ltx::read_list(list_text(g).as_bytes()).entries.into_iter().map(|e| e.id).collect()
}

fn entry(g: &Game, id: &str) -> addons_ltx::ListEntry {
  addons_ltx::read_list(list_text(g).as_bytes()).find(id).cloned().unwrap_or_else(|| panic!("no [addon.{}]", id))
}

fn installed_version(g: &Game, id: &str) -> Option<String> {
  addon_slots::read_manifest_info(&g.ctx.paths.addons_dir.join(id)).ok().map(|m| m.version)
}

#[tokio::test]
async fn install_with_dependency_makes_the_first_list() {
  let g = game("first");
  let http = FakeHttp::default();
  let mut c = load(&http).await;
  assert_eq!(http.count("stats.json"), 0);
  c.stats = load_stats(&http, &c.url, false).await;
  assert!(c.stats.as_ref().is_some_and(|s| s.of("my_addon") == Some((9, 5))));

  let plan = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &PlanRequest { id: "my_addon".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  let steps: Vec<(&str, &str, StepAction, bool)> = plan.steps.iter().map(|s| (s.id.as_str(), s.version.as_str(), s.action, s.dependency)).collect();
  assert_eq!(steps, [("my_lib", "1.1.0", StepAction::Install, true), ("my_addon", "1.1.0", StepAction::Install, false)]);
  assert!(plan.download_size > 0);
  assert_eq!(http.count("history/"), 0, "latest is enough");

  let report = execute_plan(&http, &g.ctx, &c, &plan, &noop()).await.unwrap();
  assert_eq!(report.done.len(), 2);
  assert_eq!(installed_version(&g, "my_addon").as_deref(), Some("1.1.0"));
  assert_eq!(installed_version(&g, "my_lib").as_deref(), Some("1.1.0"));
  assert!(!g.ctx.paths.addons_dir.join(STAGING_DIR).exists());
  assert!(!g.ctx.paths.addons_dir.join(TRASH_DIR).exists());

  let marker = read_marker(&g.ctx.paths.addons_dir.join("my_addon")).unwrap();
  assert_eq!((marker.source.as_str(), marker.catalog.as_str(), marker.version.as_str(), marker.pinned), ("index", cat::OFFICIAL_SOURCE_ID, "1.1.0", false));
  assert_eq!(marker.repo, "Global-War-Addons/my_addon");
  assert_eq!(marker.assets[0].name, "my_addon-1.1.0.zip");
  assert_eq!(marker.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["addon.ltx", "gamedata/scripts/my_addon_main.script"]);

  // The list: made from every folder (the engine loaded them all), official ones on top, deps before, by type
  assert_eq!(list_ids(&g), ["gw_eoc", "gw_npc", "my_lib", "my_addon", "my_local"]);
  let npc = entry(&g, "gw_npc");
  assert_eq!(npc.get(KEY_TRUST), Some(TRUST_FIRST_PARTY));
  assert_eq!(npc.get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_npc")));
  assert_eq!(npc.get(KEY_PLUGIN_CONSENT), None);
  let lib = entry(&g, "my_lib");
  assert_eq!((lib.get(KEY_TRUST), lib.get(KEY_CATALOG), lib.enabled()), (Some(TRUST_INDEX), Some(cat::OFFICIAL_SOURCE_ID), true));
  assert_eq!(lib.get(KEY_PLUGIN_SHA256), None);
  let local = entry(&g, "my_local");
  assert_eq!((local.get(KEY_TRUST), local.get(KEY_CATALOG), local.enabled()), (Some(TRUST_LOCAL), None, true));
  assert!(list_text(&g).starts_with("[addons]"));

  // Nothing left to do
  let again = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &PlanRequest { id: "my_addon".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  assert!(again.steps.is_empty());

  let view = overview(&g.ctx, Some(&c), &HashMap::new(), "ru");
  let mine = view.installed.iter().find(|a| a.id == "my_addon").unwrap();
  assert_eq!((mine.name.as_str(), mine.trust.as_str(), mine.update.clone()), ("My addon RU", TRUST_INDEX, None));
  let card = view.available.iter().find(|a| a.id == "my_addon").unwrap();
  assert_eq!((card.recommended.as_deref(), card.installed_version.as_deref(), card.stars), (Some("1.1.0"), Some("1.1.0"), Some(5)));
  assert_eq!(card.versions[0].compat, Compat::NeedsNewerGame);
  assert_eq!(card.versions[0].games, "Global-War-Dev");
  // `[addon] game` of the installed: an official addon is of its release; a local one without the key gets a mark,
  // it is not failed (the engine does not read the key)
  let compat_of = |id: &str| view.installed.iter().find(|a| a.id == id).unwrap().compat;
  assert_eq!(compat_of("gw_npc"), Compat::Compatible);
  assert_eq!(compat_of("my_local"), Compat::NoGame);
  assert!(!launch_warning(&view).failed.contains(&"my_local".to_string()));
}

#[tokio::test]
async fn keeps_an_existing_list_byte_for_byte() {
  let g = game("keep");
  let original = "; mine\r\n[addons]\r\nformat = 1\r\n\r\n[addon.gw_npc]\r\ntrust = first_party ; official\r\n\r\n[slots]\r\nhud = core\r\n\r\n[conflicts]\r\npair:a = b\r\n";
  write(&g.ctx.paths.addons_ltx, original.as_bytes());
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let text = list_text(&g);
  assert!(text.starts_with("; mine\r\n[addons]\r\nformat = 1\r\n\r\n[addon.gw_npc]\r\ntrust = first_party ; official\r\n"), "{}", text);
  assert!(text.contains(&format!("plugin_sha256 = {}\r\n", sha(b"dll of gw_npc"))));
  assert!(text.contains("[slots]\r\nhud = core\r\n\r\n[conflicts]\r\npair:a = b\r\n"));
  assert!(!text.replace("\r\n", "").contains('\n'), "CRLF kept: {}", text);
  // A list existed: folders of the player it does not name stay off and unlisted (§8.7); an official one (a patch
  // brought it after the list was made) is added on top, enabled — else the engine leaves it off (R13)
  assert_eq!(list_ids(&g), ["gw_npc", "gw_eoc", "my_lib"]);
  let inst = scan(&g.ctx);
  assert!(!inst.find("my_local").unwrap().enabled);
  let eoc = entry(&g, "gw_eoc");
  assert_eq!((eoc.enabled(), eoc.get(KEY_TRUST)), (true, Some(TRUST_FIRST_PARTY)));
  assert_eq!(eoc.get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_eoc")));
}

#[test]
fn official_addons_follow_the_game_only_when_the_release_names_them() {
  let mut g = game("official");
  let original = "[addons]\nformat = 1\n\n[addon.gw_npc]\nenabled = true\n\n[addon.my_local]\nenabled = true\n";
  write(&g.ctx.paths.addons_ltx, original.as_bytes());
  // first_party_addons unknown (an older release): nothing is official, nothing is touched — not even a section that
  // says first_party (the prefix gw_ is no proof)
  let known = g.ctx.first_party.take();
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(list_text(&g), original);
  let says = original.replace("[addon.gw_npc]\nenabled = true\n", "[addon.gw_npc]\nenabled = true\ntrust = first_party\n");
  write(&g.ctx.paths.addons_ltx, says.as_bytes());
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(list_text(&g), says);
  assert_eq!(trust_of(&g.ctx, scan(&g.ctx).find("gw_npc").unwrap(), &[]), TRUST_LOCAL);
  // Known: trust and the hash of the manifest written, the missing official addon added above the player's ones
  write(&g.ctx.paths.addons_ltx, original.as_bytes());
  g.ctx.first_party = known;
  assert!(refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(list_ids(&g), ["gw_npc", "gw_eoc", "my_local"]);
  assert_eq!(entry(&g, "gw_npc").get(KEY_TRUST), Some(TRUST_FIRST_PARTY));
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_npc")));
  assert!(entry(&g, "gw_eoc").enabled());
}

#[test]
fn first_party_needs_the_marker_of_the_game() {
  let g = game("fp_marker");
  let none: Vec<String> = Vec::new();
  let npc_dir = g.ctx.paths.addons_dir.join("gw_npc");
  let trust = |g: &Game| trust_of(&g.ctx, scan(&g.ctx).find("gw_npc").unwrap(), &none);
  assert_eq!(trust(&g), TRUST_FIRST_PARTY);
  // No marker: a folder of the player with an official id is local
  std::fs::remove_file(npc_dir.join(MARKER_FILE)).unwrap();
  assert_eq!(trust(&g), TRUST_LOCAL);
  // A marker of another id, of the catalog, or a marker of the game of an id the release does not name: local
  write(&npc_dir.join(MARKER_FILE), br#"{"schema":1,"id":"gw_eoc","source":"game","version":"0.1.0"}"#);
  assert_eq!(trust(&g), TRUST_LOCAL);
  write(&npc_dir.join(MARKER_FILE), br#"{"schema":1,"id":"gw_npc","source":"zip","version":"0.1.0"}"#);
  assert_eq!(trust(&g), TRUST_LOCAL);
  let dir = g.ctx.paths.addons_dir.join("gw_other");
  write(&dir.join("addon.ltx"), b"[addon]\nid = gw_other\nversion = 1.0.0\ntype = ui\n");
  game_marker(&dir, "gw_other");
  assert_eq!(trust_of(&g.ctx, scan(&g.ctx).find("gw_other").unwrap(), &none), TRUST_LOCAL);

  // A list that says first_party of a folder that is not: the launcher's own trust, the hash goes
  game_marker(&npc_dir, "gw_npc");
  set_order(&g.ctx, None, &none).unwrap();
  assert_eq!(entry(&g, "gw_npc").get(KEY_TRUST), Some(TRUST_FIRST_PARTY));
  std::fs::remove_file(npc_dir.join(MARKER_FILE)).unwrap();
  assert!(refresh_first_party_hashes(&g.ctx).unwrap());
  let npc = entry(&g, "gw_npc");
  assert_eq!((npc.get(KEY_TRUST), npc.get(KEY_PLUGIN_SHA256)), (Some(TRUST_LOCAL), None));
}

#[test]
fn plugin_sha256_of_official_addons_comes_from_the_manifest() {
  let mut g = game("fp_hash");
  let none: Vec<String> = Vec::new();
  // The file on disk differs from the manifest (a broken or replaced DLL): the manifest wins, the engine refuses it
  write(&plugin_path(&g.ctx.paths.addons_dir.join("gw_npc"), "gw_npc"), b"replaced dll");
  set_order(&g.ctx, None, &none).unwrap();
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_npc")));
  // A patch replaced it: the hash of the patch
  let patch = [shipped_plugin("gw_npc", b"patched dll")];
  let release = [shipped_plugin("gw_npc", b"dll of gw_npc"), shipped_plugin("gw_eoc", b"dll of gw_eoc")];
  g.ctx.first_party_plugins = first_party_plugin_hashes([Some(&release[..]), Some(&patch[..])]);
  assert!(refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"patched dll")));
  assert_eq!(entry(&g, "gw_eoc").get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_eoc")));
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  // Not known (an older patch after it): no plugin_sha256 at all — the engine loads it unchecked, no guess
  g.ctx.first_party_plugins = first_party_plugin_hashes([Some(&release[..]), None]);
  assert!(refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256), None);
  assert_eq!(entry(&g, "gw_eoc").get(KEY_PLUGIN_SHA256), None);
  assert_eq!(entry(&g, "gw_npc").get(KEY_TRUST), Some(TRUST_FIRST_PARTY));
  // No library on disk: no line either
  g.ctx.first_party_plugins = first_party_plugin_hashes([Some(&release[..])]);
  std::fs::remove_file(plugin_path(&g.ctx.paths.addons_dir.join("gw_eoc"), "gw_eoc")).unwrap();
  assert!(refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(entry(&g, "gw_eoc").get(KEY_PLUGIN_SHA256), None);
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_npc")));
}

#[test]
fn first_party_plugin_hashes_follow_the_chain() {
  use crate::handlers::dto::{FirstPartyPlugin, ReleaseManifest};
  use crate::service::index::ReleaseIndexEntry;
  let plugin = |path: &str, sha: &str| FirstPartyPlugin {
    id: "gw_npc".into(),
    os: "windows".into(),
    arch: "x64".into(),
    path: path.into(),
    sha256: sha.into(),
  };
  let (a, b, c) = ("a".repeat(64), "B".repeat(64), "c".repeat(64));
  let dll = "addons/gw_npc/bin/windows/x64/gw_npc.dll";
  let key = "gw_npc/bin/windows/x64/gw_npc.dll";
  let release = vec![plugin(dll, &a), plugin("addons/gw_eoc/bin/windows/x64/gw_eoc.dll", &a)];
  // A later source replaces; upper case is lowered; a bad hash or a path out of addons/ is dropped
  let map = first_party_plugin_hashes([Some(&release[..]), Some(&[plugin(dll, &b)][..])]);
  assert_eq!(map.get(key), Some(&"b".repeat(64)));
  assert_eq!(map.len(), 2);
  let map = first_party_plugin_hashes([Some(&release[..]), Some(&[plugin(dll, "xyz"), plugin("bin/x.dll", &c), plugin("addons/../x.dll", &c)][..])]);
  assert_eq!((map.get(key), map.len()), (None, 1));
  // Not known in the middle: what came before is forgotten, what comes after is known
  let map = first_party_plugin_hashes([Some(&release[..]), None, Some(&[plugin(dll, &c)][..])]);
  assert_eq!((map.get(key), map.len()), (Some(&c), 1));

  // An install: the manifest of its release, its installed patches in the order of the chain of the index
  let entry: ReleaseIndexEntry = serde_json::from_str(&format!(
    r#"{{"name":"GW","path":"gw","tag":"v1","manifest":"m",
        "patches":[{{"tag":"p1","first_party_plugins":[{{"id":"gw_npc","os":"windows","arch":"x64","path":"{dll}","sha256":"{b}"}}]}},
                   {{"tag":"p2","first_party_plugins":[]}},
                   {{"tag":"p3"}}]}}"#
  ))
  .unwrap();
  let manifest = ReleaseManifest { first_party_plugins: Some(release.clone()), ..Default::default() };
  let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
  let of = |installed: &[String], entry: Option<&ReleaseIndexEntry>| installed_first_party_plugins(Some(&manifest), installed, entry).get(key).cloned();
  assert_eq!(of(&[], None), Some(a.clone()), "no patches: the manifest is enough offline");
  assert_eq!(of(&tags(&["p2", "p1"]), Some(&entry)), Some("b".repeat(64)), "the chain order, not the order given");
  assert_eq!(of(&tags(&["p1", "p3"]), Some(&entry)), None, "p3 of an older index: not known");
  assert_eq!(of(&tags(&["p1"]), None), None, "a patch and no index: not known");
  assert_eq!(of(&tags(&["p9"]), Some(&entry)), None, "a patch the index does not have");
  assert!(installed_first_party_plugins(None, &[], None).is_empty(), "an older manifest");
  // The ids: the manifest of the release and the index
  let manifest = ReleaseManifest { first_party_addons: vec!["gw_npc".into()], ..Default::default() };
  let entry: ReleaseIndexEntry =
    serde_json::from_str(r#"{"name":"GW","path":"gw","tag":"v1","manifest":"m","first_party_addons":["gw_eoc","gw_npc"]}"#).unwrap();
  assert_eq!(first_party_ids(Some(&manifest), Some(&entry), &[]), ["gw_npc", "gw_eoc"]);
  assert_eq!(first_party_ids(Some(&manifest), None, &[]), ["gw_npc"]);
  // A newer patch over a release older than first_party_addons: its own ids are not the whole list — not known
  let old_release: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"v1","manifest":"m","patches":[{"tag":"p1","first_party_addons":["gw_npc"]}]}"#,
  )
  .unwrap();
  assert!(first_party_ids(Some(&ReleaseManifest::default()), Some(&old_release), &[]).is_empty());
  assert!(first_party_ids(None, Some(&old_release), &[]).is_empty());
}

#[tokio::test]
async fn a_folder_of_the_player_is_never_replaced_or_deleted() {
  let g = game("player_folder");
  let http = FakeHttp::default();
  let c = load(&http).await;
  // addons\my_lib holds another addon (its own id), addons\big_pack has no addon.ltx: the install refuses both
  let other = g.ctx.paths.addons_dir.join("my_lib");
  write(&other.join("addon.ltx"), b"[addon]\nid = other_mod\nversion = 1.0.0\ntype = ui\n");
  assert_eq!(install(&g, &http, &c, "my_lib", None, false).await.unwrap_err().code, ERR_LOCAL_EXISTS);
  assert!(other.join("addon.ltx").is_file());
  let notes = g.ctx.paths.addons_dir.join("big_pack").join("notes.txt");
  write(&notes, b"mine");
  assert_eq!(install(&g, &http, &c, "big_pack", None, false).await.unwrap_err().code, ERR_LOCAL_EXISTS);
  assert!(notes.is_file());

  // Remove of a folder without the marker: the files stay, the addon goes off
  let none: Vec<String> = Vec::new();
  let w = remove_addon(&g.ctx, "my_local", &RemoveOptions::default(), &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "folderKept"));
  assert!(g.ctx.paths.addons_dir.join("my_local").join("addon.ltx").is_file());
  assert!(!scan(&g.ctx).find("my_local").unwrap().enabled);
}

/// A copy of a folder with every file (the marker too), as an author copies an installed addon.
fn copy_tree(from: &Path, to: &Path) {
  for entry in std::fs::read_dir(from).unwrap().flatten() {
    let target = to.join(entry.file_name());
    if entry.path().is_dir() {
      copy_tree(&entry.path(), &target);
    } else {
      write(&target, &std::fs::read(entry.path()).unwrap());
    }
  }
}

#[tokio::test]
async fn remove_deletes_only_the_folder_the_launcher_installed() {
  let none: Vec<String> = Vec::new();
  // A normal install: the marker names its folder, "Remove" deletes it
  let g = game("remove_own");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let home = g.ctx.paths.addons_dir.join("my_lib");
  assert_eq!(read_marker(&home).unwrap().location, home.to_string_lossy());
  let w = remove_addon(&g.ctx, "my_lib", &RemoveOptions::default(), &none).unwrap();
  assert!(!w.iter().any(|w| w.code() == "folderKept"), "{:?}", w);
  assert!(!home.exists());
  assert!(addons_ltx::read_list(list_text(&g).as_bytes()).find("my_lib").is_none());

  // An older marker without `location` in addons\<id>: removed as before
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let mut m = read_marker(&home).unwrap();
  m.location.clear();
  write(&home.join(MARKER_FILE), &serde_json::to_vec_pretty(&m).unwrap());
  remove_addon(&g.ctx, "my_lib", &RemoveOptions::default(), &none).unwrap();
  assert!(!home.exists());
}

#[tokio::test]
async fn remove_keeps_a_copied_folder_linked_by_path() {
  let none: Vec<String> = Vec::new();
  let g = game("remove_copy");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  // The author copies the installed folder (its marker goes with it) to addons\my_lib_dev and links it by `path`
  let home = g.ctx.paths.addons_dir.join("my_lib");
  let dev = g.ctx.paths.addons_dir.join("my_lib_dev");
  copy_tree(&home, &dev);
  write(&dev.join("work.txt"), b"the author's work");
  let text = std::fs::read(&g.ctx.paths.addons_ltx).unwrap();
  let text = upsert(Some(&text), "my_lib", &[(KEY_PATH, Path::new("addons").join("my_lib_dev").to_string_lossy().into_owned())]);
  std::fs::write(&g.ctx.paths.addons_ltx, text).unwrap();
  let a = scan(&g.ctx).find("my_lib").cloned().unwrap();
  assert!(same_path(&a.dir, &dev) && a.in_addons_dir && a.marker.is_some());
  assert!(!launcher_owns_folder(&g.ctx, &a));

  let w = remove_addon(&g.ctx, "my_lib", &RemoveOptions::default(), &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "folderKept"), "{:?}", w);
  assert!(dev.join("work.txt").is_file() && dev.join("addon.ltx").is_file());
  assert!(addons_ltx::read_list(list_text(&g).as_bytes()).find("my_lib").is_none());
  // The folder it did not point at is not touched either
  assert!(home.join("addon.ltx").is_file());
}

#[tokio::test]
async fn remove_keeps_a_folder_whose_marker_names_another_place() {
  let none: Vec<String> = Vec::new();
  let g = game("remove_moved");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  // addons\my_lib copied from the addons of another game folder: the marker names that folder, not this one
  let home = g.ctx.paths.addons_dir.join("my_lib");
  let mut m = read_marker(&home).unwrap();
  m.location = g.root.join("other_game").join("addons").join("my_lib").to_string_lossy().into_owned();
  write(&home.join(MARKER_FILE), &serde_json::to_vec_pretty(&m).unwrap());
  let w = remove_addon(&g.ctx, "my_lib", &RemoveOptions::default(), &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "folderKept"), "{:?}", w);
  assert!(home.join("addon.ltx").is_file());
  assert!(!scan(&g.ctx).find("my_lib").unwrap().enabled);
}

#[tokio::test]
async fn the_version_of_a_manifest_names_no_path() {
  let g = game("trash_name");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  // The player's text in addon.ltx of an installed addon: it must not lead the trash out of addons\.trash
  let victim = g.root.join("victim-removed");
  write(&victim.join("keep.txt"), b"keep");
  let manifest = g.ctx.paths.addons_dir.join("my_lib").join("addon.ltx");
  write(&manifest, b"[addon]\nid = my_lib\nversion = ../../../victim\ntype = library\n");
  let none: Vec<String> = Vec::new();
  remove_addon(&g.ctx, "my_lib", &RemoveOptions::default(), &none).unwrap();
  assert!(victim.join("keep.txt").is_file());
  assert!(!g.ctx.paths.addons_dir.join("my_lib").exists());
}

#[tokio::test]
async fn an_interrupted_operation_is_put_right() {
  let g = game("recover");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_addon", None, false).await.unwrap();
  let addons = &g.ctx.paths.addons_dir;
  // Power lost between the two renames of a swap, and in a removal before the list was written
  std::fs::create_dir_all(addons.join(TRASH_DIR)).unwrap();
  std::fs::rename(addons.join("my_lib"), addons.join(TRASH_DIR).join("my_lib-old")).unwrap();
  std::fs::rename(addons.join("my_addon"), addons.join(TRASH_DIR).join("my_addon-removed")).unwrap();
  write(&addons.join(STAGING_DIR).join("my_lib-1.1.0").join("addon.ltx"), b"half");
  // A removal that wrote the list: done
  write(&addons.join(TRASH_DIR).join("gone_mod-removed").join("addon.ltx"), b"[addon]\nid = gone_mod\n");
  let mut restored = recover_interrupted(&g.ctx);
  restored.sort();
  assert_eq!(restored, ["my_addon", "my_lib"]);
  assert_eq!(installed_version(&g, "my_lib").as_deref(), Some("1.1.0"));
  assert_eq!(installed_version(&g, "my_addon").as_deref(), Some("1.1.0"));
  assert!(!addons.join(STAGING_DIR).exists());
  assert!(!addons.join(TRASH_DIR).exists());
  assert!(!addons.join("gone_mod").exists());
}

#[test]
fn a_folder_named_otherwise_gets_its_path() {
  let g = game("path");
  write(&g.ctx.paths.addons_dir.join("MyMod-main").join("addon.ltx"), b"[addon]\nid = my_mod\nversion = 1.0.0\ntype = ui\n");
  let none: Vec<String> = Vec::new();
  set_enabled(&g.ctx, "my_mod", true, &none).unwrap();
  let expected = Path::new("addons").join("MyMod-main").to_string_lossy().into_owned();
  assert_eq!(entry(&g, "my_mod").get(KEY_PATH), Some(expected.as_str()));
  let inst = scan(&g.ctx);
  let mine = inst.find("my_mod").unwrap();
  assert!(mine.enabled && mine.manifest.is_some(), "{:?}", mine.manifest_error);
  assert_eq!(entry(&g, "my_local").get(KEY_PATH), None);
}

#[test]
fn a_package_is_checked_before_it_is_unpacked() {
  use std::io::Write;
  let g = game("package");
  let make = |name: &str, entries: &[(&str, usize)]| {
    let path = g.root.join(name);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (entry, size) in entries {
      zip.start_file(*entry, zip::write::SimpleFileOptions::default()).unwrap();
      zip.write_all(&vec![b'x'; *size]).unwrap();
    }
    zip.finish().unwrap();
    path
  };
  let fine = make("fine.zip", &[("addon.ltx", 10), ("gamedata/a.ltx", 10)]);
  assert!(check_package(std::slice::from_ref(&fine), 20).is_ok());
  // The same file in two letter cases (also across the parts of a version)
  let case = make("case.zip", &[("gamedata/A.ltx", 10)]);
  assert!(check_package(&[fine.clone(), case], 30).unwrap_err().contains("twice"));
  // More than the index says (a zip bomb)
  let big = make("big.zip", &[("gamedata/big.bin", 5 * 1024 * 1024)]);
  assert!(check_package(&[big], 1024).unwrap_err().contains("unpack to"));
  // A path out of the folder
  let evil = make("evil.zip", &[("../evil.txt", 1)]);
  assert!(check_package(&[evil], 0).unwrap_err().contains("unsafe path"));
}

#[tokio::test]
async fn an_older_version_hidden_by_latest_comes_from_the_history() {
  let http = FakeHttp::default();
  let c = load(&http).await;
  let base = c.index.find("my_addon").unwrap().latest[0].clone();
  let version = |v: &str, api: &str| {
    let mut x = base.clone();
    x.v = v.into();
    x.api = api.into();
    x.plugin_api = String::new();
    x
  };
  let latest = vec![version("1.6.0", "0.1.3"), version("1.0.0", "")];
  let engine = cat::parse_api("0.1.0");
  let dev = cat::GameRelease { tag: "Global-War-Dev".into(), ..Default::default() };
  let chosen = cat::select_version(&latest, engine, Some(&dev), false, None);
  assert_eq!(chosen.map(|v| v.v.as_str()), Some("1.0.0"));
  // 1.6.0 needs 0.1.3 of the same major: 1.5.0 of the history may fit
  assert!(cat::latest_may_hide(&latest, chosen, engine, Some(&dev), false, None));
  // Another major: nothing of it fits either
  let other = vec![version("2.0.0", "0.2.0"), version("1.0.0", "")];
  let chosen = cat::select_version(&other, engine, Some(&dev), false, None);
  assert!(!cat::latest_may_hide(&other, chosen, engine, Some(&dev), false, None));
  // Made for another release of the game: `latest` has the newest for this release too (grouped by the major and
  // `games`), the history is not needed
  let mut alpha = version("1.6.0", "0.1.0");
  alpha.games = "0.4-Alpha".into();
  let for_alpha = vec![alpha, version("1.0.0", "")];
  let chosen = cat::select_version(&for_alpha, engine, Some(&dev), false, None);
  assert_eq!(chosen.map(|v| v.v.as_str()), Some("1.0.0"));
  assert!(!cat::latest_may_hide(&for_alpha, chosen, engine, Some(&dev), false, None));
  // History paths: only history/<id>.<hash8>.json of the addon
  assert!(cat::is_history_path("my_addon", "history/my_addon.0123abcd.json"));
  for bad in ["history/other.0123abcd.json", "history/my_addon.json", "/Users/x/my_addon.0123abcd.json", "history/my_addon.0123abcd.json/../x"] {
    assert!(!cat::is_history_path("my_addon", bad), "{}", bad);
  }
  assert!(cat::is_valid_source_id("official") && !cat::is_valid_source_id("C:\\x") && !cat::is_valid_source_id(""));
}

#[tokio::test]
async fn rollback_pins_update_unpins_and_the_cache_is_reused() {
  let g = game("rollback");
  let http = FakeHttp::default();
  let c = load(&http).await;
  // 1.0.0 of my_addon is only in the history
  let report = install(&g, &http, &c, "my_addon", Some("1.0.0"), true).await.unwrap();
  assert_eq!(http.count("history/my_addon."), 1);
  assert_eq!(report.done.iter().map(|s| (s.id.as_str(), s.version.as_str())).collect::<Vec<_>>(), [("my_lib", "1.1.0"), ("my_addon", "1.0.0")]);
  assert!(read_marker(&g.ctx.paths.addons_dir.join("my_addon")).unwrap().pinned);
  let view = overview(&g.ctx, Some(&c), &HashMap::new(), "en");
  assert_eq!(view.installed.iter().find(|a| a.id == "my_addon").unwrap().update, None, "pinned: no update offered");
  let order = list_ids(&g);

  // Update: the newest compatible, unpinned, the place in the list kept
  let plan = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &PlanRequest { id: "my_addon".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  assert_eq!(plan.steps.len(), 1);
  assert_eq!((plan.steps[0].action, plan.steps[0].from_version.as_deref()), (StepAction::Update, Some("1.0.0")));
  execute_plan(&http, &g.ctx, &c, &plan, &noop()).await.unwrap();
  assert_eq!(installed_version(&g, "my_addon").as_deref(), Some("1.1.0"));
  assert!(!read_marker(&g.ctx.paths.addons_dir.join("my_addon")).unwrap().pinned);
  assert_eq!(list_ids(&g), order);
  assert!(!g.ctx.paths.addons_dir.join(TRASH_DIR).exists());

  // Back to 1.0.0: the archive comes from the cache, the history from the catalog cache
  let report = install(&g, &http, &c, "my_addon", Some("1.0.0"), true).await.unwrap();
  assert_eq!(report.done[0].action, StepAction::Downgrade);
  assert_eq!(http.count("my_addon-1.0.0.zip"), 1);
  assert_eq!(http.count("history/my_addon."), 1);
  assert_eq!(installed_version(&g, "my_addon").as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn compatibility_decides_the_version() {
  let mut g = game("compat");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let plan_of = |g: &Game, version: Option<&str>| {
    let req = PlanRequest { id: "my_addon".into(), version: version.map(str::to_string), pin: false, ..Default::default() };
    let ctx = g.ctx.clone();
    let inst = scan(&ctx);
    let c = c.clone();
    let http = &http;
    async move { plan_install(http, &ctx, &c, &inst, &req).await }
  };
  assert_eq!(plan_of(&g, Some("2.0.0")).await.unwrap_err().code, ERR_INCOMPATIBLE);
  // 0.2.0: my_addon 2.0.0 fits, but its dependency my_lib has nothing for 0.2 (the history is read too)
  g.ctx.engine_api = cat::parse_api("0.2.0");
  let e = plan_of(&g, None).await.unwrap_err();
  assert_eq!(e.code, ERR_NO_COMPATIBLE_VERSION);
  assert!(e.detail.starts_with("my_lib"), "{}", e.detail);
  g.ctx.engine_api = cat::parse_api("0.3.0");
  assert_eq!(plan_of(&g, None).await.unwrap_err().code, ERR_NO_COMPATIBLE_VERSION);
  g.ctx.engine_api = None;
  let plan = plan_of(&g, None).await.unwrap();
  assert_eq!(plan.steps.last().unwrap().version, "2.0.0");
  assert!(plan.warnings.iter().any(|w| w.code() == "engineApiUnknown"));
  // The release of the game (`[addon] game`): another one — nothing to install; not known — installed, grey
  g.ctx.engine_api = cat::parse_api("0.1.0");
  g.ctx.game_release = Some(cat::GameRelease { tag: "0.4-Alpha".into(), ..Default::default() });
  let e = plan_of(&g, None).await.unwrap_err();
  assert_eq!(e.code, ERR_NO_COMPATIBLE_VERSION);
  assert!(e.detail.contains("game 0.4-Alpha"), "{}", e.detail);
  assert_eq!(plan_of(&g, Some("1.1.0")).await.unwrap_err().code, ERR_INCOMPATIBLE);
  g.ctx.game_release = None;
  let plan = plan_of(&g, None).await.unwrap();
  assert_eq!(plan.steps.last().unwrap().version, "1.1.0");
  assert_eq!(plan.steps.last().unwrap().compat, Some(Compat::GameUnknown));
  assert!(plan.warnings.iter().any(|w| w.code() == "gameUnknown"));
}

#[tokio::test]
async fn multi_part_package_and_unknown_compatibility() {
  let g = game("parts");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let report = install(&g, &http, &c, "big_pack", None, false).await.unwrap();
  assert!(report.warnings.iter().any(|w| w.id == "app.addons.warnings.compatUnknown"));
  for i in 0..4 {
    let p = g.ctx.paths.addons_dir.join("big_pack").join("gamedata").join("textures").join(format!("big_{}.dds", i));
    assert_eq!(std::fs::read(&p).unwrap(), vec![i as u8; 3000]);
  }
  assert_eq!(read_marker(&g.ctx.paths.addons_dir.join("big_pack")).unwrap().assets.len(), 3);
  assert_eq!(http.count(".part"), 3);
}

#[tokio::test]
async fn a_bad_archive_leaves_the_installed_version() {
  let g = game("checksum");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_addon", Some("1.0.0"), false).await.unwrap();
  // my_lib 1.1.0 was installed with it; corrupt my_addon 1.1.0
  let url = format!("{}my_addon/releases/download/v1.1.0/my_addon-1.1.0.zip", ASSET_PREFIX);
  http.set(&url, Some(b"not the archive of the index"));
  let e = install(&g, &http, &c, "my_addon", None, false).await.unwrap_err();
  assert_eq!(e.code, ERR_CHECKSUM);
  assert_eq!(http.count("my_addon-1.1.0.zip"), 2, "one clean retry, even if the only source stays corrupt");
  assert_eq!(installed_version(&g, "my_addon").as_deref(), Some("1.0.0"));
  assert!(!g.ctx.paths.addons_dir.join(STAGING_DIR).exists());
  assert!(!g.ctx.cache_dir.join("my_addon").join("1.1.0").join("my_addon-1.1.0.zip").exists());
}

#[tokio::test]
async fn conflicts_local_folders_and_revocations() {
  let g = game("conflicts");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_addon", None, false).await.unwrap();
  // rival conflicts with my_addon
  assert_eq!(install(&g, &http, &c, "rival", None, false).await.unwrap_err().code, ERR_CONFLICT);
  // A folder of the player with the id of the catalog: never overwritten
  assert_eq!(install(&g, &http, &c, "my_local", None, false).await.unwrap_err().code, ERR_NOT_IN_CATALOG);
  write(&g.ctx.paths.addons_dir.join("big_pack").join("addon.ltx"), b"[addon]\nid = big_pack\nversion = 0.0.1\ntype = content\n");
  assert_eq!(install(&g, &http, &c, "big_pack", None, false).await.unwrap_err().code, ERR_LOCAL_EXISTS);
  std::fs::remove_dir_all(g.ctx.paths.addons_dir.join("big_pack")).unwrap();

  // The index revokes the archive of my_lib 1.1.0: it does not install, and the installed one goes off
  let sha_lib = c.index.find("my_lib").unwrap().latest[0].assets[0].sha256.clone();
  let mut revoked = c.clone();
  revoked.index.revoked_sha256.push(sha_lib);
  let req = PlanRequest { id: "my_lib".into(), version: Some("1.1.0".into()), pin: false, ..Default::default() };
  assert_eq!(plan_install(&http, &g.ctx, &revoked, &scan(&g.ctx), &req).await.unwrap_err().code, ERR_REVOKED);
  assert_eq!(apply_revocations(&g.ctx, &revoked, &[], &[]).unwrap(), ["my_lib"]);
  assert!(!entry(&g, "my_lib").enabled());
  assert_eq!(trust_of(&g.ctx, scan(&g.ctx).find("my_lib").unwrap(), &revoked.index.revoked_sha256), TRUST_LOCAL);
}

#[tokio::test]
async fn remove_disable_enable() {
  let g = game("remove");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_addon", None, false).await.unwrap();
  let none: Vec<String> = Vec::new();

  assert_eq!(set_enabled(&g.ctx, "gw_eoc", false, &none).unwrap_err().code, ERR_REQUIRED);
  assert!(set_enabled(&g.ctx, "gw_npc", false, &none).unwrap().is_empty());
  assert!(!entry(&g, "gw_npc").enabled());
  assert_eq!(remove_addon(&g.ctx, "gw_npc", &RemoveOptions::default(), &none).unwrap_err().code, ERR_FIRST_PARTY);

  let w = set_enabled(&g.ctx, "my_lib", false, &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "dependentsEnabled" && w.detail == "my_addon"));
  // The dependency is off: "install" of the newest my_addon switches it on again
  let plan = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &PlanRequest { id: "my_addon".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  assert_eq!(plan.steps.iter().map(|s| (s.id.as_str(), s.action)).collect::<Vec<_>>(), [("my_lib", StepAction::Enable)]);
  execute_plan(&http, &g.ctx, &c, &plan, &noop()).await.unwrap();
  assert!(entry(&g, "my_lib").enabled());

  assert_eq!(remove_addon(&g.ctx, "my_lib", &RemoveOptions::default(), &none).unwrap_err(), AddonError::new(ERR_HAS_DEPENDENTS, "my_addon"));
  let opts = RemoveOptions { disable_dependents: true, remove_settings: false };
  let w = remove_addon(&g.ctx, "my_lib", &opts, &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "dependentDisabled" && w.addon == "my_addon"));
  assert!(!g.ctx.paths.addons_dir.join("my_lib").exists());
  assert!(!list_ids(&g).contains(&"my_lib".to_string()));
  assert!(!entry(&g, "my_addon").enabled());
  let w = set_enabled(&g.ctx, "my_addon", true, &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "missingDependencies"));

  write(&g.ctx.paths.addons_data.join("my_addon").join("settings.ltx"), b"x = 1\n");
  let w = remove_addon(&g.ctx, "my_addon", &RemoveOptions { disable_dependents: false, remove_settings: true }, &none).unwrap();
  assert!(w.iter().any(|w| w.code() == "savesMayBreak"));
  assert!(!g.ctx.paths.addons_data.join("my_addon").exists());
  assert!(!g.ctx.paths.addons_dir.join(TRASH_DIR).exists());
  assert_eq!(remove_addon(&g.ctx, "my_addon", &RemoveOptions::default(), &none).unwrap_err().code, ERR_NOT_INSTALLED);
}

#[tokio::test]
async fn order_rules() {
  let g = game("order");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_addon", None, false).await.unwrap();
  let none: Vec<String> = Vec::new();
  let above = ["gw_eoc", "gw_npc", "my_addon", "my_lib", "my_local"].map(String::from);
  assert_eq!(set_order(&g.ctx, Some(&above), &none).unwrap_err().code, ERR_ORDER);
  let top = ["my_local", "gw_eoc"].map(String::from);
  assert_eq!(set_order(&g.ctx, Some(&top), &none).unwrap_err().code, ERR_ORDER);
  let fine = ["gw_npc", "gw_eoc", "my_local", "my_lib", "my_addon"].map(String::from);
  assert_eq!(set_order(&g.ctx, Some(&fine), &none).unwrap(), fine);
  assert_eq!(list_ids(&g), fine);
  assert_eq!(set_order(&g.ctx, None, &none).unwrap(), ["gw_npc", "gw_eoc", "my_lib", "my_addon", "my_local"]);

  let item = |id: &str, t: &str, before: &[&str], fp: bool| OrderItem {
    id: id.into(),
    type_name: t.into(),
    before: before.iter().map(|s| s.to_string()).collect(),
    first_party: fp,
  };
  let items = vec![item("gw_npc", "library", &[], true), item("a", "content", &[], false), item("b", "ui", &[], false)];
  assert_eq!(insert_position(&items, &item("lib", "library", &[], false)), 1);
  assert_eq!(insert_position(&items, &item("c", "content", &[], false)), 2);
  assert_eq!(insert_position(&items, &item("loc", "localization", &[], false)), 3);
  assert_eq!(insert_position(&items, &item("lib2", "library", &["b"], false)), 3);
  assert_eq!(insert_position(&items, &item("gw_x", "library", &[], true)), 1);
  let needs = vec![item("gw_npc", "library", &[], true), item("x", "content", &["newlib"], false)];
  assert_eq!(insert_position(&needs, &item("newlib", "ui", &[], false)), 1);
  // A cycle keeps the order of the list
  let cycle = vec![item("p", "content", &["q"], false), item("q", "content", &["p"], false)];
  assert_eq!(auto_order(&cycle), ["p", "q"]);
}

/// `<ver>.json` with a reference to `delta` of `algo`.
fn version_json_with(delta: &[u8], algo: &str) -> Vec<u8> {
  format!(
    r#"{{"schema":1,"id":"my_lib","version":"1.1.0","tag":"v1.1.0","files":[{{"path":"addon.ltx","size":1}}],"merge":{{"file":"1.1.0.merge.json","algo":"{}","sha256":"{}","size":{}}}}}"#,
    algo,
    sha(delta),
    delta.len()
  )
  .into_bytes()
}

fn delta_of(algo: &str) -> Vec<u8> {
  format!(r#"{{"format":1,"algo":"{}","game":"v1.3.0","guessed":false,"files":{{"configs\\a.ltx":{{"kind":"ltx","addon_sha256":"cc","not_in_ancestor":true}}}}}}"#, algo).into_bytes()
}

#[tokio::test]
async fn delta_of_the_catalog_goes_to_the_addon() {
  let g = game("delta");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let version_url = format!("{}files/my_lib/1.1.0.json", INDEX_PREFIX);
  let merge_url = format!("{}files/my_lib/1.1.0.merge.json", INDEX_PREFIX);
  let recomputed_url = format!("{}files/my_lib/1.1.0.merge.gw-merge-2.json", INDEX_PREFIX);
  let delta_file = g.ctx.paths.addons_dir.join("my_lib").join(".gw_merge").join("delta.json");

  // The algo of the engine: the published delta, byte for byte; no recomputed one asked
  let delta = delta_of(merge_delta::ENGINE_ALGO);
  http.set(&version_url, Some(&version_json_with(&delta, merge_delta::ENGINE_ALGO)));
  http.set(&merge_url, Some(&delta));
  let report = install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  assert!(report.warnings.is_empty(), "{:?}", report.warnings);
  assert_eq!(std::fs::read(&delta_file).unwrap(), delta);
  assert_eq!(http.count("merge.gw-merge-2"), 0);
  assert_eq!(read_marker(&g.ctx.paths.addons_dir.join("my_lib")).unwrap().files, [PackageFile { path: "addon.ltx".into(), size: 1 }]);

  // An older algo: the recomputed delta of the engine's algo is taken
  let old = delta_of("gw-merge/1");
  let recomputed = delta_of(merge_delta::ENGINE_ALGO).iter().chain(b" ").copied().collect::<Vec<u8>>();
  http.set(&version_url, Some(&version_json_with(&old, "gw-merge/1")));
  http.set(&merge_url, Some(&old));
  http.set(&recomputed_url, Some(&recomputed));
  install(&g, &http, &c, "my_lib", Some("1.1.0"), false).await.unwrap();
  assert_eq!(std::fs::read(&delta_file).unwrap(), recomputed);

  // The delta file is missing: installed without a delta, with a warning
  http.set(&merge_url, None);
  http.set(&recomputed_url, None);
  let report = install(&g, &http, &c, "my_lib", Some("1.1.0"), false).await.unwrap();
  assert!(report.warnings.iter().any(|w| w.id == "app.merge.deltaWarnings.missingFile"), "{:?}", report.warnings);
  assert!(!delta_file.exists());
  assert_eq!(installed_version(&g, "my_lib").as_deref(), Some("1.1.0"));
}

#[tokio::test]
async fn plugin_consent_of_a_local_addon() {
  let g = game("consent");
  let dir = g.ctx.paths.addons_dir.join("dev_tool");
  write(&dir.join("addon.ltx"), b"[addon]\nid = dev_tool\nversion = 1.0.0\ntype = script\n[plugin]\nname = dev_tool\n");
  write(&plugin_path(&dir, "dev_tool"), b"dll v1");
  let none: Vec<String> = Vec::new();
  assert_eq!(record_plugin_consent(&g.ctx, "my_local", true, &none).unwrap_err().code, ERR_NO_PLUGIN);

  let hash = record_plugin_consent(&g.ctx, "dev_tool", true, &none).unwrap();
  assert_eq!(hash, Some(sha(b"dll v1")));
  let e = entry(&g, "dev_tool");
  assert_eq!((e.get(KEY_TRUST), e.get(KEY_PLUGIN_CONSENT), e.get(KEY_PLUGIN_SHA256)), (Some(TRUST_LOCAL), hash.as_deref(), hash.as_deref()));
  let state = |g: &Game| {
    let inst = scan(&g.ctx);
    plugin_state(inst.find("dev_tool").unwrap(), TRUST_LOCAL, &inst).unwrap()
  };
  assert!(state(&g).needs_consent && state(&g).consent_ok);
  // The library changed: the consent no longer holds (the engine refuses it); enabling warns
  write(&plugin_path(&dir, "dev_tool"), b"dll v2");
  assert!(!state(&g).consent_ok);
  assert!(set_enabled(&g.ctx, "dev_tool", true, &none).unwrap().iter().any(|w| w.code() == "pluginNeedsConsent"));
  assert_eq!(record_plugin_consent(&g.ctx, "dev_tool", false, &none).unwrap(), None);
  let e = entry(&g, "dev_tool");
  assert_eq!((e.get(KEY_PLUGIN_CONSENT), e.get(KEY_PLUGIN_SHA256)), (None, None));

  // An official DLL replaced on disk: the hash stays the one of the manifest (never the file's)
  write(&plugin_path(&g.ctx.paths.addons_dir.join("gw_npc"), "gw_npc"), b"patched dll");
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256).map(str::to_string), Some(sha(b"dll of gw_npc")));
}

#[tokio::test]
async fn catalog_can_be_displayed_without_a_statistics_request() {
  let http = FakeHttp::default();
  let g = game("without_stats");
  let c = load(&http).await;
  let view = overview(&g.ctx, &c, &HashMap::new(), "en");
  assert!(!view.available.is_empty());
  assert!(view.available.iter().all(|a| a.stars.is_none() && a.downloads.is_none()));
  assert_eq!(http.count("stats.json"), 0);
  let url = cat::stats_url(&c.url);
  for body in [None, Some(b"not json".as_slice()), Some(br#"{"schema":999}"#.as_slice())] {
    http.set(&url, body);
    assert!(load_stats(&http, &c.url, false).await.is_none());
  }
  assert_eq!(http.count("stats.json"), 3);
  assert_eq!(http.count("index.json"), 1);
}

#[tokio::test]
async fn catalog_offline_and_stale() {
  let http = FakeHttp { offline: true, ..Default::default() };
  let e = load_catalog(&http, cat::OFFICIAL_INDEX_URL, true, false, &[]).await.unwrap_err();
  assert_eq!(e.code, ERR_CATALOG_UNAVAILABLE);
  let http = FakeHttp { stale: true, ..Default::default() };
  let c = load_catalog(&http, cat::OFFICIAL_INDEX_URL, true, false, &[]).await.unwrap();
  assert!(c.stale && c.fetched_at.is_some());
  // A third-party source loses the official ids
  let mut text = std::fs::read_to_string(fixture_root().join("index/index.json")).unwrap();
  text = text.replace("\"id\":\"rival\"", "\"id\":\"gw_rival\"");
  let http = FakeHttp::default();
  http.set("https://example.org/index.json", Some(text.as_bytes()));
  let c = load_catalog(&http, "https://example.org/index.json", false, false, &["my_lib".to_string()]).await.unwrap();
  let ids: Vec<&str> = c.index.addons.iter().map(|a| a.id.as_str()).collect();
  assert_eq!(ids, ["big_pack", "my_addon"]);
}

/// A compatibility patch the launcher made (no `[addon] game`, marker `source = local`) is of this install: no mark of
/// the release; the same folder without the launcher's marker gets `noGame`.
#[test]
fn a_patch_of_the_launcher_has_no_release_mark() {
  use crate::service::merge_patch;
  let g = game("own_patch");
  let manifest = merge_patch::manifest_text("patch_mix", "1.0.0", "Patch", &["my_local".to_string(), "gw_npc".to_string()]);
  for id in ["patch_mix", "patch_copy"] {
    write(&g.ctx.paths.addons_dir.join(id).join("addon.ltx"), manifest.replace("patch_mix", id).as_bytes());
  }
  let marker = format!(r#"{{"schema":1,"id":"patch_mix","source":"{}","version":"1.0.0"}}"#, crate::service::addon_local::SOURCE_LOCAL);
  write(&g.ctx.paths.addons_dir.join("patch_mix").join(MARKER_FILE), marker.as_bytes());
  let view = overview(&g.ctx, None::<&LoadedCatalog>, &HashMap::new(), "en");
  let compat_of = |id: &str| view.installed.iter().find(|a| a.id == id).unwrap().compat;
  assert_eq!(compat_of("patch_mix"), Compat::Unknown);
  assert_eq!(compat_of("patch_copy"), Compat::NoGame);
}

/// `[addon] game`: the release of an install is its entry of the index of releases, the patches by `base_patch`.
#[test]
fn the_release_of_an_install() {
  use crate::service::index::ReleaseIndexEntry;
  // The patches of the index out of order: p3 on p2, p1 first, p2 on p1
  let entry: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"Global-War-Dev","manifest":"m",
        "patches":[{"tag":"p3","base_patch":"p2"},{"tag":"p1","base_patch":null},{"tag":"p2","base_patch":"p1"}]}"#,
  )
  .unwrap();
  let release = game_release_of(&entry, &["p2".to_string()]);
  assert_eq!(release.tag, "Global-War-Dev");
  assert!(release.has_patch_or_later("p1") && release.has_patch_or_later("p2") && !release.has_patch_or_later("p3"));
  assert!(game_release_of(&entry, &["P3".into()]).has_patch_or_later("P1"));
  // An installed patch the index does not have: no condition holds by it
  let outside = game_release_of(&entry, &["p9".to_string()]);
  assert!(!outside.has_patch_or_later("p1") && !outside.has_patch_or_later("p9"));
}

#[test]
fn patch_cycles_and_missing_bases_do_not_imply_other_patches() {
  use crate::service::index::ReleaseIndexEntry;
  let based: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"v1","manifest":"m","patches":[{"tag":"a","base_patch":"v1"},{"tag":"b","base_patch":"a"},
        {"tag":"x","base_patch":"Y"},{"tag":"y","base_patch":"x"},{"tag":"z","base_patch":"y"}]}"#,
  )
  .unwrap();
  let release = game_release_of(&based, &["x".into(), "z".into(), "b".into()]);
  assert!(release.has_patch_or_later("x") && release.has_patch_or_later("z"));
  assert!(!release.has_patch_or_later("y"));
  assert!(release.has_patch_or_later("a"));
  assert!(!release.has_patch_or_later("v1"), "the release itself is not a patch");
  assert!(!game_release_of(&based, &["y".into()]).has_patch_or_later("a"));
}

#[test]
fn a_self_referencing_patch_is_a_separate_root_even_when_published_later() {
  use crate::service::index::ReleaseIndexEntry;
  let own: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"Global-War-Dev","manifest":"m","patches":[
        {"tag":"0.5.5-patch3","base_patch":"0.5.5-PATCH3","published_at":"2026-03-01T00:00:00Z"},
        {"tag":"0.5.5-patch2","base_patch":"0.5.5-patch1","published_at":"2026-02-01T00:00:00Z"},
        {"tag":"0.5.5-patch1","base_patch":null,"published_at":"2026-01-01T00:00:00Z"}]}"#,
  )
  .unwrap();
  let only3 = game_release_of(&own, &["0.5.5-patch3".into()]);
  assert!(only3.has_patch_or_later("0.5.5-patch3") && !only3.has_patch_or_later("0.5.5-patch2"));
  let on3 = game_release_of(&own, &["0.5.5-patch1".into(), "0.5.5-patch2".into(), "0.5.5-patch3".into()]);
  assert!(on3.has_patch_or_later("0.5.5-patch3") && on3.has_patch_or_later("0.5.5-patch1"));
  let on2 = game_release_of(&own, &["0.5.5-patch2".to_string()]);
  assert!(!on2.has_patch_or_later("0.5.5-patch3") && on2.has_patch_or_later("0.5.5-patch2"));
}

#[test]
fn patch_requirements_do_not_cross_roots_or_sibling_branches() {
  use crate::service::index::ReleaseIndexEntry;
  let roots: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"v1","manifest":"m","patches":[{"tag":"r1","base_patch":null},{"tag":"a","base_patch":"r1"},
        {"tag":"r2","base_patch":null},{"tag":"b","base_patch":" R2 "},{"tag":"c","base_patch":"r2"},{"tag":"d","base_patch":"C"}]}"#,
  )
  .unwrap();
  let on_b = game_release_of(&roots, &["B".into()]);
  assert!(on_b.has_patch_or_later("r2") && on_b.has_patch_or_later("b"));
  assert!(!on_b.has_patch_or_later("a") && !on_b.has_patch_or_later("r1"));
  assert!(!on_b.has_patch_or_later("c"));
  assert_eq!(cat::games_compat("v1 >= a", Some(&on_b)), Some(Compat::OtherGame));
  assert!(!game_release_of(&roots, &["a".into()]).has_patch_or_later("b"));
  let both = game_release_of(&roots, &["d".into(), "a".into(), "unknown".into()]);
  assert!(both.has_patch_or_later("R1") && both.has_patch_or_later("r2") && both.has_patch_or_later("c"));
  assert!(!both.has_patch_or_later("b") && !both.has_patch_or_later("unknown"));
}

#[test]
fn engine_api_of_an_install() {
  use crate::service::index::ReleaseIndexEntry;
  use crate::utils::engine::EngineDirState;
  let entry: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"v1","manifest":"m","engine":{"version":"1.0.0","api_version":"0.1.0"},
        "first_party_addons":["gw_npc"],
        "patches":[{"tag":"p1","engine":{"version":"1.1.0","api_version":"0.2.0"},"first_party_addons":["gw_release","gw_npc"]}]}"#,
  )
  .unwrap();
  let mut state = EngineDirState::new("1.1.0", "release", None);
  assert_eq!(engine_api_of(Some(&state), None, Some(&entry)), (Some("0.2.0".into()), EngineApiSource::Index));
  assert_eq!(engine_api_of(None, Some("1.0.0"), Some(&entry)), (Some("0.1.0".into()), EngineApiSource::Index));
  state.api_version = Some("0.3.0".into());
  assert_eq!(engine_api_of(Some(&state), None, Some(&entry)), (Some("0.3.0".into()), EngineApiSource::EngineState));
  assert_eq!(engine_api_of(None, Some("9.9.9"), Some(&entry)), (None, EngineApiSource::Unknown));
  assert_eq!(engine_api_of(None, Some("1.0.0"), None), (None, EngineApiSource::Unknown));
  assert_eq!(first_party_ids(None, Some(&entry), &[]), ["gw_npc"]);
  assert_eq!(first_party_ids(None, Some(&entry), &["p1".into()]), ["gw_npc", "gw_release"]);
  // An old index without the fields still reads
  let old: ReleaseIndexEntry = serde_json::from_str(r#"{"name":"GW","path":"gw","tag":"v1","manifest":"m","engine":{"version":"1.0.0"}}"#).unwrap();
  assert!(first_party_ids(None, Some(&old), &[]).is_empty());
  assert_eq!(engine_api_of(None, Some("1.0.0"), Some(&old)).1, EngineApiSource::Unknown);
  let json = serde_json::to_string(&old).unwrap();
  assert!(!json.contains("api_version") && !json.contains("first_party_addons") && !json.contains("first_party_plugins"), "{}", json);
  assert!(old.first_party_plugins.is_none() && old.patches.is_empty());
}

#[test]
fn prune_keeps_the_newest() {
  let root = std::env::temp_dir().join(format!("gw_addon_prune_{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&root);
  write(&root.join("a").join("1.0.0").join("a.zip"), &[0u8; 100]);
  std::thread::sleep(std::time::Duration::from_millis(30));
  write(&root.join("b").join("1.0.0").join("b.zip"), &[0u8; 100]);
  prune_cache(&root, 150, &[]);
  assert!(!root.join("a").exists());
  assert!(root.join("b").join("1.0.0").join("b.zip").exists());
  let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn net_downloads_stop_over_the_size_of_the_index() {
  use std::collections::HashMap;
  let mut routes = HashMap::new();
  routes.insert("/ok.zip".to_string(), (vec![1u8; 1000], true));
  routes.insert("/big.zip".to_string(), (vec![2u8; 5000], true));
  routes.insert("/big_stream.zip".to_string(), (vec![3u8; 5000], false));
  routes.insert("/history.json".to_string(), (vec![b' '; 3000], true));
  let base = crate::utils::http_cache::test_server::serve(routes);
  let dir = std::env::temp_dir().join(format!("gw_addon_net_{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap();
  let progress = |_: u64, _: u64| {};

  let dest = dir.join("ok.zip");
  NetHttp.download(&format!("{}/ok.zip", base), &dest, 1000 + DOWNLOAD_SLACK_BYTES, &progress).await.unwrap();
  assert_eq!(std::fs::read(&dest).unwrap().len(), 1000);
  // By Content-Length, and while the chunks come (no length): stopped, no retry, `.part` gone
  for name in ["big.zip", "big_stream.zip"] {
    let dest = dir.join(name);
    let started = std::time::Instant::now();
    let e = NetHttp.download(&format!("{}/{}", base, name), &dest, 1000, &progress).await.unwrap_err();
    assert!(format!("{:#}", e).contains("1000"), "{:#}", e);
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "retried");
    assert!(!dest.exists() && !part_path(&dest).exists(), "{}", name);
  }
  // A file of the catalog: capped too, 404 is None
  assert!(NetHttp.get(&format!("{}/history.json", base), 2000).await.is_err());
  assert_eq!(NetHttp.get(&format!("{}/history.json", base), 3000).await.unwrap().map(|b| b.len()), Some(3000));
  assert_eq!(NetHttp.get(&format!("{}/missing.json", base), 3000).await.unwrap(), None);
  let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn addon_resume_rejects_misaligned_ranges_and_accepts_a_full_restart() {
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let url = format!("http://{}/pack.zip", listener.local_addr().unwrap());
  let task = tokio::spawn(async move {
    let mut requests = Vec::new();
    for response in [
      "206 Partial Content\r\nContent-Range: bytes 2-5/6\r\nContent-Length: 4\r\nConnection: close\r\n\r\ncdef",
      "200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef",
    ] {
      let (mut socket, _) = listener.accept().await.unwrap();
      let mut headers = Vec::new();
      while !headers.ends_with(b"\r\n\r\n") {
        headers.push(socket.read_u8().await.unwrap());
      }
      requests.push(String::from_utf8(headers).unwrap().to_ascii_lowercase());
      socket.write_all(format!("HTTP/1.1 {}", response).as_bytes()).await.unwrap();
    }
    requests
  });
  let dir = std::env::temp_dir().join(format!("gw_addon_resume_{}", uuid::Uuid::new_v4()));
  std::fs::create_dir(&dir).unwrap();
  scopeguard::defer! { let _ = std::fs::remove_dir_all(&dir); };
  let dest = dir.join("pack.zip");
  std::fs::write(part_path(&dest), b"abc").unwrap();
  NetHttp.download(&url, &dest, 6 + DOWNLOAD_SLACK_BYTES, &|_, _| {}).await.unwrap();
  assert_eq!(std::fs::read(&dest).unwrap(), b"abcdef");
  let requests = task.await.unwrap();
  assert!(requests[0].contains("range: bytes=3-"));
  assert!(!requests[1].contains("range:"));
  assert!(requests.iter().all(|h| h.contains("accept-encoding: identity")));
  assert!(!part_path(&dest).exists());
}

#[tokio::test]
async fn complete_addon_part_is_verified_before_another_request() {
  let g = game("finished_part");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let addon = c.index.find("my_lib").unwrap();
  let version = addon.latest.iter().find(|v| v.v == "1.1.0").unwrap();
  let asset = &version.assets[0];
  let path = archive_path(&g.ctx, "my_lib", &version.v, &asset.name);
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  let url = cat::asset_urls(&c.index, addon, version, asset).into_iter().next().unwrap();
  std::fs::write(part_path(&path), http.body(&url).unwrap()).unwrap();
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  assert!(http.download_caps.lock().unwrap().is_empty());
  assert!(path.exists() && !part_path(&path).exists());
}

#[tokio::test]
async fn downloads_are_capped_by_the_asset_size() {
  let g = game("caps");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  let entry = c.index.find("my_lib").unwrap();
  let size = entry.latest.iter().find(|v| v.v == "1.1.0").unwrap().assets[0].size;
  assert_eq!(*http.download_caps.lock().unwrap(), [size + DOWNLOAD_SLACK_BYTES]);
}

#[tokio::test]
async fn update_and_recommended_count_the_history_and_skip_revoked() {
  let g = game("recommended");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", Some("1.0.0"), false).await.unwrap();
  let none = HashMap::new();
  let lib_of = |view: &AddonsOverview| {
    let installed = view.installed.iter().find(|a| a.id == "my_lib").unwrap().update.clone();
    let card = view.available.iter().find(|a| a.id == "my_lib").unwrap().recommended.clone();
    (installed, card)
  };
  assert_eq!(lib_of(&overview(&g.ctx, Some(&c), &none, "en")), (Some("1.1.0".into()), Some("1.1.0".into())));
  assert!(!needs_history(&c.index, c.index.find("my_lib").unwrap(), g.ctx.engine_api, g.ctx.game_release.as_ref(), false));

  // 1.1.0 revoked: no update to it; the history has 1.0.0 (installed already)
  let mut revoked = c.clone();
  let sha = revoked.index.find("my_lib").unwrap().latest[0].assets[0].sha256.clone();
  revoked.index.revoked_sha256.push(sha);
  let lib = revoked.index.find("my_lib").unwrap();
  assert!(needs_history(&revoked.index, lib, g.ctx.engine_api, g.ctx.game_release.as_ref(), false));
  assert_eq!(lib_of(&overview(&g.ctx, Some(&revoked), &none, "en")), (None, None));
  let history = load_history(&http, &g.ctx, &revoked, "my_lib").await.unwrap();
  let histories: HashMap<String, Vec<CatalogVersion>> = [(history_key(cat::OFFICIAL_SOURCE_ID, "my_lib"), history)].into_iter().collect();
  assert_eq!(lib_of(&overview(&g.ctx, Some(&revoked), &histories, "en")), (None, Some("1.0.0".into())));
  // The planner takes the same: nothing to do instead of ADDONS_ERR_REVOKED
  let plan = plan_install(&http, &g.ctx, &revoked, &scan(&g.ctx), &PlanRequest { id: "my_lib".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  assert!(plan.steps.is_empty());

  // Blocked or revoked addon: nothing offered
  for status in ["blocked", "revoked"] {
    let mut blocked = c.clone();
    blocked.index.addons.iter_mut().find(|a| a.id == "my_lib").unwrap().status = status.to_string();
    assert_eq!(lib_of(&overview(&g.ctx, Some(&blocked), &histories, "en")), (None, None), "{}", status);
  }
}

#[tokio::test]
async fn a_game_that_does_not_tell_its_official_addons_keeps_its_list() {
  let mut g = game("too_old");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let none: Vec<String> = Vec::new();
  assert_eq!(first_party_gap(&g.ctx), None);
  // A plan made while it was known, then the release turns out older than first_party_addons
  let plan = plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &PlanRequest { id: "my_lib".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  g.ctx.first_party = None;
  assert!(first_party_gap(&g.ctx).is_some());
  assert!(overview(&g.ctx, Some(&c), &HashMap::new(), "ru").game_too_old.is_some());

  // No list is created: every operation that would write it is refused before it changes anything
  let req = PlanRequest { id: "my_lib".into(), version: None, pin: false, ..Default::default() };
  assert_eq!(plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &req).await.unwrap_err().code, ERR_GAME_TOO_OLD);
  assert_eq!(execute_plan(&http, &g.ctx, &c, &plan, &noop()).await.unwrap_err().code, ERR_GAME_TOO_OLD);
  assert!(!g.ctx.paths.addons_dir.join("my_lib").exists(), "nothing downloaded or unpacked");
  assert_eq!(set_enabled(&g.ctx, "my_local", false, &none).unwrap_err().code, ERR_GAME_TOO_OLD);
  assert_eq!(set_order(&g.ctx, None, &none).unwrap_err().code, ERR_GAME_TOO_OLD);
  assert_eq!(record_plugin_consent(&g.ctx, "gw_npc", true, &none).unwrap_err().code, ERR_GAME_TOO_OLD);
  assert_eq!(remove_addon(&g.ctx, "my_local", &RemoveOptions::default(), &none).unwrap_err().code, ERR_GAME_TOO_OLD);
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  assert!(apply_revocations(&g.ctx, &c, &none, &none).unwrap().is_empty());
  assert!(!g.ctx.paths.addons_ltx.exists(), "gw_* would become local");

  // A list made before (by hand, or by an older launcher) is not touched either
  let original = "[addons]\nformat = 1\n\n[addon.gw_eoc]\nenabled = true\n\n[addon.my_local]\nenabled = true\n";
  write(&g.ctx.paths.addons_ltx, original.as_bytes());
  assert_eq!(set_enabled(&g.ctx, "my_local", false, &none).unwrap_err().code, ERR_GAME_TOO_OLD);
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(list_text(&g), original);
  std::fs::remove_file(&g.ctx.paths.addons_ltx).unwrap();

  // first_party_addons known, but the release is older than the marker source = game: no official folder has it
  g.ctx.first_party = Some(vec!["gw_npc".into(), "gw_eoc".into()]);
  for id in ["gw_npc", "gw_eoc"] {
    std::fs::remove_file(g.ctx.paths.addons_dir.join(id).join(MARKER_FILE)).unwrap();
  }
  assert!(first_party_gap(&g.ctx).unwrap().contains("gw_eoc"));
  assert_eq!(set_order(&g.ctx, None, &none).unwrap_err().code, ERR_GAME_TOO_OLD);
  assert!(!g.ctx.paths.addons_ltx.exists());
  // One official folder without the marker among marked ones is a folder of the player: the list is written, it is local
  game_marker(&g.ctx.paths.addons_dir.join("gw_eoc"), "gw_eoc");
  assert_eq!(first_party_gap(&g.ctx), None);
  set_order(&g.ctx, None, &none).unwrap();
  assert_eq!(entry(&g, "gw_npc").get(KEY_TRUST), Some(TRUST_LOCAL));
  assert_eq!(entry(&g, "gw_eoc").get(KEY_TRUST), Some(TRUST_FIRST_PARTY));
}

#[test]
fn the_variable_of_a_developer_names_ids() {
  assert_eq!(parse_first_party_env(" gw_npc, gw_eoc;gw_release  gw_npc "), vec!["gw_npc", "gw_eoc", "gw_release"]);
  assert_eq!(parse_first_party_env("gw_npc,,bad?id,../x"), vec!["gw_npc"]);
  assert!(parse_first_party_env("  ").is_empty());
}

#[tokio::test]
async fn the_game_folder_of_a_developer_with_gw_first_party_addons() {
  // The game folder of a developer: no markers source = game, no first_party_addons, no hashes in a manifest
  let mut g = game("dev_first_party");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let none: Vec<String> = Vec::new();
  g.ctx.first_party = None;
  g.ctx.first_party_plugins = HashMap::new();
  for id in ["gw_npc", "gw_eoc"] {
    std::fs::remove_file(g.ctx.paths.addons_dir.join(id).join(MARKER_FILE)).unwrap();
  }
  // Without the variable nothing changes: the guard
  assert!(first_party_gap(&g.ctx).is_some());
  assert_eq!(set_order(&g.ctx, None, &none).unwrap_err().code, ERR_GAME_TOO_OLD);

  // With it the ids are official without the marker: the list is written, catalog operations go
  g.ctx.dev_first_party = vec!["gw_npc".into(), "gw_eoc".into()];
  assert_eq!(first_party_gap(&g.ctx), None);
  assert!(overview(&g.ctx, Some(&c), &HashMap::new(), "ru").game_too_old.is_none());
  plan_install(&http, &g.ctx, &c, &scan(&g.ctx), &PlanRequest { id: "my_lib".into(), version: None, pin: false, ..Default::default() }).await.unwrap();
  set_order(&g.ctx, None, &none).unwrap();
  for id in ["gw_npc", "gw_eoc"] {
    let e = entry(&g, id);
    assert_eq!(e.get(KEY_TRUST), Some(TRUST_FIRST_PARTY), "{}", id);
    // The hash of the file on disk is never taken: no manifest hash — no plugin_sha256
    assert_eq!(e.get(KEY_PLUGIN_SHA256), None, "{}", id);
  }
  assert_eq!(entry(&g, "my_local").get(KEY_TRUST), Some(TRUST_LOCAL));
  // The consent of an official addon writes neither the consent nor the hash of the file
  record_plugin_consent(&g.ctx, "gw_npc", true, &none).unwrap();
  assert!(!refresh_first_party_hashes(&g.ctx).unwrap());
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_SHA256), None);
  assert_eq!(entry(&g, "gw_npc").get(KEY_PLUGIN_CONSENT), None);

  // A folder of a named id that a catalog put there (its marker) stays the launcher's
  let marker = r#"{"schema":1,"id":"gw_npc","source":"index","catalog":"global-war-addons","version":"0.1.0"}"#;
  write(&g.ctx.paths.addons_dir.join("gw_npc").join(MARKER_FILE), marker.as_bytes());
  let npc = scan(&g.ctx).find("gw_npc").cloned().unwrap();
  assert_eq!(trust_of(&g.ctx, &npc, &[]), TRUST_INDEX);
  // Only in the game's addons\: a folder linked from elsewhere is not official by the variable
  let eoc = scan(&g.ctx).find("gw_eoc").cloned().unwrap();
  assert_eq!(trust_of(&g.ctx, &eoc, &[]), TRUST_FIRST_PARTY);
  let linked = InstalledAddon { in_addons_dir: false, ..eoc };
  assert_eq!(trust_of(&g.ctx, &linked, &[]), TRUST_LOCAL);
}

#[tokio::test]
async fn the_card_has_the_description_of_the_language_and_every_version() {
  let g = game("card");
  let http = FakeHttp::default();
  let c = load(&http).await;
  let addon = c.index.find("my_addon").unwrap().clone();
  let url = |file: &str| format!("https://raw.githubusercontent.com/Global-War-Addons/my_addon/{}/catalog/{}", addon.rev, file);
  http.set(&url("description.ru.md"), Some("\u{feff}# Описание".as_bytes()));
  http.set(&url("description.md"), Some(b"# Description"));

  let card = addon_details(&http, &g.ctx, &c, "my_addon", "ru").await.unwrap();
  assert_eq!(card.description.as_deref(), Some("# Описание"));
  assert_eq!(card.name, "My addon RU");
  // Every version, the newest first, with the changelog of the history; 2.0.0 needs a newer game
  let versions: Vec<(&str, &str, Compat)> = card.versions.iter().map(|v| (v.v.as_str(), v.notes.as_str(), v.compat)).collect();
  assert_eq!(
    versions,
    [
      ("2.0.0", "Changes of v2.0.0", Compat::NeedsNewerGame),
      ("1.1.0", "Changes of v1.1.0", Compat::Compatible),
      ("1.0.0", "Changes of v1.0.0", Compat::Compatible)
    ]
  );
  assert_eq!(card.recommended.as_deref(), Some("1.1.0"));
  // The images are paths of catalog/: the view gets them through the backend (addons_get_media)
  assert_eq!(card.screenshots, ["screenshots/01.webp", "screenshots/02.jpg"]);
  assert_eq!(card.icon.as_deref(), Some("icon.webp"));
  assert_eq!(card.repo_url, "https://github.com/Global-War-Addons/my_addon");
  assert_eq!(card.issues_url, "https://github.com/Global-War-Addons/my_addon/issues");
  assert!(card.history_error.is_none() && card.description_error.is_none());

  // The description and the history come from the catalog cache the second time; another language — its own file
  addon_details(&http, &g.ctx, &c, "my_addon", "ru").await.unwrap();
  assert_eq!(http.count("description.ru.md"), 1);
  assert_eq!(http.count("history/my_addon"), 1);
  let en = addon_details(&http, &g.ctx, &c, "my_addon", "en").await.unwrap();
  assert_eq!((en.description.as_deref(), en.name.as_str()), (Some("# Description"), "My addon"));

  // No description file online: the card still opens, with the reason
  let lib = addon_details(&http, &g.ctx, &c, "my_lib", "ru").await.unwrap();
  assert_eq!(lib.description_error.map(|e| e.code), Some(ERR_CATALOG_UNAVAILABLE));
  assert!(!lib.versions.is_empty());
  assert_eq!(addon_details(&http, &g.ctx, &c, "nope", "ru").await.unwrap_err().code, ERR_NOT_IN_CATALOG);

  // A path out of catalog/ is never fetched
  assert!(cat::is_catalog_path("screenshots/01.webp") && !cat::is_catalog_path("../x.webp") && !cat::is_catalog_path("a//b"));
  assert!(!cat::is_catalog_path("/abs.webp") && !cat::is_catalog_path("a\\b.webp") && !cat::is_catalog_path("x?y=1"));
  assert!(!cat::is_catalog_path("a/.../b.webp") && !cat::is_catalog_path("a/b.") && !cat::is_catalog_path("./a.webp"));
}

#[test]
fn replaces_version_takes_the_requested_one_first() {
  // No request: as before — the recommended, else the newest
  assert_eq!(replaces_version_of(None, Some("1.1.0"), Some("2.0.0")).as_deref(), Some("1.1.0"));
  assert_eq!(replaces_version_of(None, None, Some("2.0.0")).as_deref(), Some("2.0.0"));
  assert_eq!(replaces_version_of(None, None, None), None);
  // A version picked in the history wins
  assert_eq!(replaces_version_of(Some(" 1.0.0 "), Some("1.1.0"), Some("2.0.0")).as_deref(), Some("1.0.0"));
  // An empty or bad text is ignored
  assert_eq!(replaces_version_of(Some(""), Some("1.1.0"), None).as_deref(), Some("1.1.0"));
  assert_eq!(replaces_version_of(Some("../x"), Some("1.1.0"), None).as_deref(), Some("1.1.0"));
}

#[tokio::test]
async fn the_card_reads_the_replaced_files_of_the_version_asked_for() {
  let g = game("card_version");
  let http = FakeHttp::default();
  let c = load(&http).await;
  addon_details(&http, &g.ctx, &c, "my_addon", "ru").await.unwrap();
  assert_eq!(http.count("files/my_addon/1.0.0.json"), 0);
  // The old call reads the recommended one (1.1.0); with a version — that one
  addon_details_of(&http, &g.ctx, &c, "my_addon", "ru", Some("1.0.0")).await.unwrap();
  assert_eq!(http.count("files/my_addon/1.0.0.json"), 1);
}

#[tokio::test]
async fn the_tiles_have_the_first_screenshot_as_the_cover() {
  let http = FakeHttp::default();
  let c = load(&http).await;
  let addon = c.index.find("my_addon").unwrap();
  assert_eq!(cover_of(addon).as_deref(), Some("screenshots/01.webp"));
  let mut old = addon.clone();
  old.screenshots.insert(0, "screenshots/old.PNG".into());
  assert_eq!(media_path(&old, &old.screenshots[0]), None);
  assert_eq!(cover_of(&old).as_deref(), Some("screenshots/01.webp"));
}

#[test]
fn the_light_list_is_the_scan_without_the_catalog() {
  let g = game("light");
  let light = list_installed_light(&g.ctx);
  let scanned = scan(&g.ctx);
  let ids: Vec<&str> = light.iter().map(|a| a.id.as_str()).collect();
  let expected: Vec<&str> = scanned.addons.iter().map(|a| a.id.as_str()).collect();
  assert_eq!(ids, expected);
  for a in &light {
    assert!(!a.name.is_empty());
    assert!(a.icon.is_none());
  }
}

#[tokio::test]
async fn the_launch_warning_names_the_addons_with_problems() {
  use crate::service::merge_report::ReportAddon;
  let g = game("warning");
  let http = FakeHttp::default();
  let c = load(&http).await;
  install(&g, &http, &c, "my_lib", None, false).await.unwrap();
  // A local addon with a plugin, listed (enabled) without the consent of the player
  let dir = g.ctx.paths.addons_dir.join("dev_tool");
  write(&dir.join("addon.ltx"), b"[addon]\nid = dev_tool\nversion = 1.0.0\ntype = script\n[plugin]\nname = dev_tool\n");
  write(&plugin_path(&dir, "dev_tool"), b"dll v1");
  let none: Vec<String> = Vec::new();
  set_enabled(&g.ctx, "dev_tool", true, &none).unwrap();

  let mut view = overview(&g.ctx, Some(&c), &HashMap::new(), "ru");
  assert!(view.list_is_list && view.game_too_old.is_none());
  let report = |id: &str, version: &str, state: &str| ReportAddon {
    id: id.into(),
    version: version.into(),
    addon_type: "ui".into(),
    state: state.into(),
    reason: "why".into(),
  };
  // my_local failed at the last start; my_lib failed in an older version (updated since): not counted
  attach_report(&mut view, &[report("my_local", "1.0.0", "failed"), report("my_lib", "1.0.0", "failed"), report("gw_npc", "0.1.0", "active")]);
  let local = view.installed.iter().find(|a| a.id == "my_local").unwrap();
  assert_eq!((local.report_state.as_deref(), local.report_reason.as_deref()), (Some("failed"), Some("why")));
  assert!(view.installed.iter().find(|a| a.id == "my_lib").unwrap().report_state.is_none());
  let npc = view.installed.iter().find(|a| a.id == "gw_npc").unwrap();
  assert!(!npc.required && npc.before.is_empty());
  assert!(view.installed.iter().find(|a| a.id == "gw_eoc").unwrap().required);

  let w = launch_warning(&view);
  assert_eq!(w.failed, ["my_local"]);
  assert_eq!(w.needs_consent, ["dev_tool"]);
  assert!(w.revoked.is_empty());
  // Revoked by the catalog: switched off, still named
  if let Some(a) = view.installed.iter_mut().find(|a| a.id == "my_lib") {
    a.catalog_status = Some("revoked".into());
    a.enabled = false;
  }
  assert_eq!(launch_warning(&view).revoked, ["my_lib"]);
}

/// Stage K7: installs from a file or a folder, "Verify files", the conflicts of files, the rollback of the index, the
/// images of the catalog.
#[path = "addon_k7_tests.rs"]
mod k7;

/// Stage K10: third-party sources — two catalogs side by side, one id in both, the check of a new source.
#[path = "addon_k10_tests.rs"]
mod k10;

/// The review of 2026-11-06 (§2): the launcher side of A2, A5, E1–E10, G7.
#[path = "addon_review_tests.rs"]
mod review;

#[test]
fn legacy_dev_requires_the_installed_complete_migration() {
  let mut entry: crate::service::index::ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"Dev","path":"Global-War-Dev","tag":"Global-War-Dev","manifest":"m",
    "patches":[{"tag":"2026.12.31-Dev.111241519","base_patch":"0.5.5-patch5","first_party_addons":["gw_npc","gw_release","gw_eoc","gwd_intro_disabled"]},
    {"tag":"future","first_party_addons":["future"]}]}"#,
  ).unwrap();
  let tags = [entry.patches[0].tag.clone()];
  assert!(first_party_ids(None, Some(&entry), &[]).is_empty());
  assert_eq!(first_party_ids(None, Some(&entry), &tags).len(), 4);
  entry.patches[0].first_party_addons.pop();
  assert!(first_party_ids(None, Some(&entry), &tags).is_empty());
}
