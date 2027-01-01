//! The catalog of addons as the launcher reads it (plans/addons_api_support/11-catalog-distribution.md §4.3–4.4, §6,
//! §7, stage K5): `index.json` and `stats.json` of a source, the immutable `history/<id>.<hash8>.json` and
//! `files/<id>/<ver>.json`, the compatibility by the major of the Addons API, the choice of a version and the
//! `depends`/`conflicts` syntax of the engine. Pure code: no disk, no network (`service::addon_install` fetches).
//!
//! The format is what `catalog/validator/gwcat/index_build.py` writes (`catalog/validator/schemas/*.schema.json`); the
//! fixture of the tests is made by that builder (`testdata/catalog/regen.py`). As for the index of the game
//! (`service::index`): a newer `schema` — "update the launcher"; fields added later come with `serde(default)`, unknown
//! fields are ignored.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

/// `schema` of `index.json` / `stats.json` / `files/<id>/<ver>.json` this launcher reads.
pub const CATALOG_SCHEMA: u32 = 1;
/// The official source (11 §7.2): built in, never removed; its `source.id` is reserved.
pub const OFFICIAL_SOURCE_ID: &str = "global-war-addons";
pub const OFFICIAL_INDEX_URL: &str = "https://raw.githubusercontent.com/Global-War-Addons/index/HEAD/index.json";
/// A local catalog for tests of the whole cycle without GitHub (e.g. `http://127.0.0.1:8000/index.json` of
/// `python -m http.server` over the output of `gw_catalog.py build-index`): the URL of its `index.json`, read in
/// place of the official one. Not a setting of players.
pub const INDEX_URL_ENV: &str = "GW_CATALOG_INDEX_URL";
/// 11 §7.4: a bigger index marks the source as broken.
pub const MAX_INDEX_BYTES: usize = 20 * 1024 * 1024;
/// The official addons (11 R13, §7.4): `gw_*` is reserved for them in every catalog.
pub const FIRST_PARTY_PREFIX: &str = "gw_";

// ---------------------------------------------------------------------------------------------------------------------
// The files of a source

/// `index.json`, schema 1 (11 §4.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogIndex {
  pub schema: u32,
  #[serde(default)]
  pub generated_at: String,
  pub source: SourceInfo,
  pub templates: Templates,
  #[serde(default)]
  pub mirrors: Vec<String>,
  #[serde(default)]
  pub revoked_sha256: Vec<String>,
  /// The ids the moderators of the source revoked (present only when not empty): an installed addon of such an id is
  /// revoked whatever the sha256 of its package; never installed again.
  #[serde(default)]
  pub revoked_ids: Vec<String>,
  #[serde(default)]
  pub addons: Vec<CatalogAddon>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceInfo {
  pub id: String,
  /// Language -> text; `""` — without a language (§3.3).
  #[serde(default)]
  pub name: BTreeMap<String, String>,
  #[serde(default)]
  pub homepage: String,
}

/// Address templates of the source: `{repo}`, `{tag}`, `{name}`, `{rev}`, `{path}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Templates {
  pub asset: String,
  pub catalog: String,
  pub index: String,
  pub repo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogAddon {
  pub id: String,
  pub repo: String,
  #[serde(rename = "type")]
  pub type_name: String,
  /// `listed` | `blocked` | `revoked`.
  pub status: String,
  #[serde(default)]
  pub name: BTreeMap<String, String>,
  #[serde(default)]
  pub summary: BTreeMap<String, String>,
  #[serde(default)]
  pub tags: Vec<String>,
  #[serde(default)]
  pub authors: Vec<String>,
  #[serde(default)]
  pub maintainers: Vec<String>,
  #[serde(default)]
  pub license: String,
  #[serde(default)]
  pub permission: Option<String>,
  #[serde(default)]
  pub links: Links,
  #[serde(default)]
  pub rev: String,
  #[serde(default)]
  pub icon: String,
  /// Digest of the encoded icon. Older and third-party catalogs can omit it.
  #[serde(default)]
  pub icon_sha256: String,
  #[serde(default)]
  pub screenshots: Vec<String>,
  #[serde(default)]
  pub description: BTreeMap<String, String>,
  /// `history/<id>.<hash8>.json`.
  #[serde(default)]
  pub history: String,
  /// The last stable version of every API major + the last pre-release when it is newer (§4.3).
  #[serde(default)]
  pub latest: Vec<CatalogVersion>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Links {
  #[serde(default)]
  pub homepage: String,
  #[serde(default)]
  pub source: String,
  #[serde(default)]
  pub donate: String,
}

/// One version: an entry of `latest` or of `history` (history adds `notes`, `yanked`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogVersion {
  pub v: String,
  pub tag: String,
  #[serde(default)]
  pub date: String,
  #[serde(default)]
  pub pre: bool,
  /// `[addon] api_min`; empty — not set (§6).
  #[serde(default)]
  pub api: String,
  /// `[plugin] api_min`; empty — not set or no plugin.
  #[serde(default)]
  pub plugin_api: String,
  #[serde(default)]
  pub depends: String,
  #[serde(default)]
  pub conflicts: String,
  #[serde(default)]
  pub load_after: String,
  #[serde(default)]
  pub patches: String,
  #[serde(default)]
  pub caps: Vec<String>,
  #[serde(default)]
  pub save_compat: u64,
  #[serde(default)]
  pub breaks_saves: bool,
  /// The unpacked size of the package.
  #[serde(default)]
  pub size: u64,
  pub assets: Vec<CatalogAsset>,
  /// The game release the delta was made for (15 §7.2), `""` — none.
  #[serde(default)]
  pub game: String,
  /// `[addon] game`: the releases of the game the version is made for, as the validator normalizes it (items through
  /// `, `, plans/addon_game_compat/plan.md §3); `""` — not set: not installed from the catalog ([`Compat::NoGame`]).
  #[serde(default)]
  pub games: String,
  #[serde(default)]
  pub merge_files: u64,
  #[serde(default)]
  pub notes: String,
  #[serde(default)]
  pub yanked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogAsset {
  pub name: String,
  #[serde(default)]
  pub kind: String,
  pub size: u64,
  pub sha256: String,
}

/// `stats.json` (§4.4): `[downloads, stars]` by id.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogStats {
  pub schema: u32,
  #[serde(default)]
  pub generated_at: String,
  #[serde(default)]
  pub stats: BTreeMap<String, Vec<u64>>,
}

impl CatalogStats {
  /// (downloads, stars).
  pub fn of(&self, id: &str) -> Option<(u64, u64)> {
    let v = self.stats.get(id)?;
    Some((*v.first()?, *v.get(1)?))
  }
}

/// `files/<id>/<ver>.json`: the files of the package (the marker keeps them, §8.2); the `merge` reference is read by
/// `merge_delta::merge_reference` from the same bytes.
#[derive(Debug, Clone, Deserialize)]
pub struct VersionFiles {
  #[serde(default)]
  pub files: Vec<PackageFile>,
  /// The files of the base the package replaces (14-addon-resource-scoping.md A6, `$defs/replaces` of
  /// `version-file.schema.json`); `None` — not known (no snapshot of the base at the check, an older validator).
  #[serde(default)]
  pub replaces: Option<Replaces>,
}

/// `replaces` of `files/<id>/<ver>.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaces {
  /// The tag of the game whose base snapshot was used.
  #[serde(default)]
  pub game: String,
  /// All the files of the base replaced (0 — none).
  #[serde(default)]
  pub count: u64,
  /// Of them `.ltx` / `.xml` / `.script` (not `mod_*`): merged with the base by the engine, not replaced whole.
  #[serde(default)]
  pub texts: u64,
  /// Paths of the package (`gamedata/...`, `slots/<slot>/gamedata/...`), sorted, the first 200.
  #[serde(default)]
  pub files: Vec<String>,
  /// `count` > the length of `files`.
  #[serde(default)]
  pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageFile {
  pub path: String,
  pub size: u64,
}

/// Why a file of a source is not taken: the code is localized by the frontend (`ADDONS_ERR_*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
  pub code: &'static str,
  pub detail: String,
}

impl CatalogError {
  pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
    Self { code, detail: detail.into() }
  }
}

impl std::fmt::Display for CatalogError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}: {}", self.code, self.detail)
  }
}

pub const ERR_SCHEMA: &str = "ADDONS_ERR_CATALOG_SCHEMA";
pub const ERR_BAD_INDEX: &str = "ADDONS_ERR_CATALOG_BAD";

fn strip_bom(bytes: &[u8]) -> &[u8] {
  bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

pub(crate) fn is_sha256(text: &str) -> bool {
  text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_valid_id(id: &str) -> bool {
  super::addon_slots::is_valid_addon_id(id)
}

/// The names of the service repos of a catalog (11 R7, `gwcat/indexcfg.py` `SERVICE_IDS`) and `core` — the name the
/// rules of `addons.ltx` (`file:`/`atom:`) and the slots give the base (`addons_ltx::CORE_WINNER`, the engine's
/// `kCoreWinner`): never the id of an addon. An addon `core` could not be chosen as a winner (E5).
pub const SERVICE_IDS: [&str; 4] = ["index", "template", "sdk", super::addons_ltx::CORE_WINNER];

/// [`SERVICE_IDS`].
pub fn is_service_id(id: &str) -> bool {
  SERVICE_IDS.contains(&id)
}

/// `index.json` of a source, checked by the rules of 11 §7.4 (size, HTTPS templates, a sha256 for every asset): a
/// broken index is an error (the source shows no addons). An addon entry that cannot be used (a bad id, a version
/// without assets) is left out with a warning in the log, the others stay.
#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_index(bytes: &[u8]) -> Result<CatalogIndex, CatalogError> {
  parse_index_with(bytes, false)
}

/// An address the catalog may use: `https://`; with `allow_local` (a local test catalog, [`INDEX_URL_ENV`]) also
/// `http://` of the loopback (`127.0.0.1`, `localhost`, `[::1]`, any port) — never another plain-HTTP host.
pub fn is_allowed_url(url: &str, allow_local: bool) -> bool {
  if url.starts_with("https://") {
    return true;
  }
  if !allow_local {
    return false;
  }
  let Some(rest) = url.strip_prefix("http://") else { return false };
  let host_port = rest.split(['/', '?', '#']).next().unwrap_or_default();
  // `[::1]:8000`, `127.0.0.1:8000`, `localhost`: the host without the port
  let host = if let Some(v6) = host_port.strip_prefix('[') {
    v6.split(']').next().map(|h| format!("[{}]", h)).unwrap_or_default()
  } else {
    host_port.split(':').next().unwrap_or_default().to_ascii_lowercase()
  };
  let port_ok = match host_port.get(host.len()..) {
    None | Some("") => true,
    Some(p) => p.strip_prefix(':').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
  };
  // No user part (`http://127.0.0.1@evil.example/`): `@` never comes before the path here
  !host_port.contains('@') && port_ok && matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

/// [`parse_index`]; `allow_local` — the templates and mirrors may also be `http://` of the loopback
/// ([`is_allowed_url`]): a whole local cycle with the test catalog of [`INDEX_URL_ENV`], never for another index.
pub fn parse_index_with(bytes: &[u8], allow_local: bool) -> Result<CatalogIndex, CatalogError> {
  if bytes.len() > MAX_INDEX_BYTES {
    return Err(CatalogError::new(ERR_BAD_INDEX, format!("index.json is {} bytes, the limit is {}", bytes.len(), MAX_INDEX_BYTES)));
  }
  let bytes = strip_bom(bytes);
  #[derive(Deserialize)]
  struct Head {
    schema: u32,
  }
  // Read a usable index once. Only inspect the header separately when a future
  // schema has changed the required fields and the full parse failed.
  let parsed = serde_json::from_slice::<CatalogIndex>(bytes);
  let schema = match &parsed {
    Ok(index) => Some(index.schema),
    Err(_) => serde_json::from_slice::<Head>(bytes).ok().map(|head| head.schema),
  };
  if let Some(newer) = schema.filter(|s| *s > CATALOG_SCHEMA) {
    return Err(CatalogError::new(ERR_SCHEMA, format!("schema {} (this launcher reads {})", newer, CATALOG_SCHEMA)));
  }
  let mut index = parsed.map_err(|e| CatalogError::new(ERR_BAD_INDEX, e.to_string()))?;
  let t = &index.templates;
  for (name, value) in [("asset", &t.asset), ("catalog", &t.catalog), ("index", &t.index), ("repo", &t.repo)] {
    if !is_allowed_url(value, allow_local) {
      return Err(CatalogError::new(ERR_BAD_INDEX, format!("templates.{} is not https://", name)));
    }
  }
  if let Some(m) = index.mirrors.iter().find(|m| !is_allowed_url(m, allow_local)) {
    return Err(CatalogError::new(ERR_BAD_INDEX, format!("mirror {} is not https://", m)));
  }
  // The id names a folder of the catalog cache (`<catalog-cache>\<source id>\history\...`): the pattern of the schema
  if !is_valid_source_id(&index.source.id) {
    return Err(CatalogError::new(ERR_BAD_INDEX, format!("source.id '{}' is not [a-z0-9-]{{1,64}}", index.source.id)));
  }
  for addon in &index.addons {
    for version in &addon.latest {
      if let Some(a) = version.assets.iter().find(|a| !is_sha256(&a.sha256)) {
        return Err(CatalogError::new(ERR_BAD_INDEX, format!("{} {}: asset {} has no sha256", addon.id, version.v, a.name)));
      }
    }
  }
  for sha in index.revoked_sha256.iter_mut() {
    sha.make_ascii_lowercase();
  }
  let source = index.source.id.clone();
  index.revoked_ids.retain(|id| {
    let ok = is_valid_id(id);
    if !ok {
      log::warn!("catalog '{}': revoked_ids '{}' is not an addon id, ignored", source, id);
    }
    ok
  });
  index.addons.retain(|a| {
    let ok = is_valid_id(&a.id) && !is_service_id(&a.id) && a.latest.iter().all(|v| SemVer::parse(&v.v).is_some() && !v.assets.is_empty());
    if !ok {
      log::warn!("catalog '{}': addon entry '{}' is not usable, left out", index.source.id, a.id);
    }
    ok
  });
  // `games` the launcher cannot read (a third-party catalog, another validator): its broken items fit no release
  for addon in &index.addons {
    for version in &addon.latest {
      warn_bad_games(&source, &addon.id, version);
    }
  }
  // `history` becomes a path of the catalog cache and a URL: only `history/<id>.<hash8>.json` of its own id
  let source = index.source.id.clone();
  for addon in index.addons.iter_mut() {
    if !addon.history.is_empty() && !is_history_path(&addon.id, &addon.history) {
      log::warn!("catalog '{}': {}: history '{}' is not history/<id>.<hash8>.json, ignored", source, addon.id, addon.history);
      addon.history.clear();
    }
  }
  Ok(index)
}

/// `source.id` of the schema: `^[a-z0-9-]{1,64}$`.
pub fn is_valid_source_id(id: &str) -> bool {
  (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `history/<id>.<8 hex digits>.json` of the addon `id`.
pub fn is_history_path(id: &str, path: &str) -> bool {
  let Some(hash8) = path
    .strip_prefix("history/")
    .and_then(|rest| rest.strip_prefix(id))
    .and_then(|rest| rest.strip_prefix('.'))
    .and_then(|rest| rest.strip_suffix(".json"))
  else {
    return false;
  };
  hash8.len() == 8 && hash8.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn parse_stats(bytes: &[u8]) -> Option<CatalogStats> {
  let stats: CatalogStats = serde_json::from_slice(strip_bom(bytes)).ok()?;
  (stats.schema <= CATALOG_SCHEMA).then_some(stats)
}

/// `history/<id>.<hash8>.json`: the name carries the first 8 hex digits of the sha256 of the file, so a damaged copy
/// is caught.
pub fn parse_history(name: &str, bytes: &[u8]) -> Result<Vec<CatalogVersion>, CatalogError> {
  let hash8 = name.rsplit('.').nth(1).unwrap_or_default();
  if hash8.len() != 8 || !hash8.bytes().all(|b| b.is_ascii_hexdigit()) {
    return Err(CatalogError::new(ERR_BAD_INDEX, format!("{}: the name has no hash8", name)));
  }
  let actual = crate::utils::hash::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(bytes));
  if !actual.starts_with(&hash8.to_ascii_lowercase()) {
    return Err(CatalogError::new(ERR_BAD_INDEX, format!("{}: sha256 {} does not match its name", name, actual)));
  }
  let versions: Vec<CatalogVersion> = serde_json::from_slice(strip_bom(bytes)).map_err(|e| CatalogError::new(ERR_BAD_INDEX, format!("{}: {}", name, e)))?;
  let versions: Vec<CatalogVersion> = versions
    .into_iter()
    .filter(|v| SemVer::parse(&v.v).is_some() && !v.assets.is_empty() && v.assets.iter().all(|a| is_sha256(&a.sha256)))
    .collect();
  for v in &versions {
    warn_bad_games(name, "", v);
  }
  Ok(versions)
}

/// Logs `games` of a version that is not of the grammar of [`parse_games`] (once, when the file is read).
fn warn_bad_games(file: &str, id: &str, version: &CatalogVersion) {
  if version.games.trim().is_empty() {
    return;
  }
  if let Err(e) = parse_games(&version.games) {
    log::warn!("catalog '{}': {} {}: games '{}': {} (a broken item fits no release)", file, id, version.v, version.games, e);
  }
}

pub fn parse_version_files(bytes: &[u8]) -> Option<VersionFiles> {
  serde_json::from_slice(strip_bom(bytes)).ok()
}

impl CatalogIndex {
  pub fn find(&self, id: &str) -> Option<&CatalogAddon> {
    // The builder orders entries by id. Keep support for unsorted third-party indexes.
    self.addons.binary_search_by(|a| a.id.as_str().cmp(id)).ok()
      .map(|n| &self.addons[n]).or_else(|| self.addons.iter().find(|a| a.id == id))
  }

  pub fn is_revoked_sha(&self, sha: &str) -> bool {
    self.revoked_sha256.iter().any(|r| r.eq_ignore_ascii_case(sha))
  }

  /// `id` is in `revoked_ids`.
  pub fn is_revoked_id(&self, id: &str) -> bool {
    self.revoked_ids.iter().any(|r| r == id)
  }

  /// 11 §7.4: the ids of the official addons (`first_party_addons` of the game, the prefix `gw_`) are never taken
  /// from a third-party source. Removed entries: their ids (the caller logs them).
  pub fn drop_spoofed(&mut self, first_party: &[String]) -> Vec<String> {
    let mut dropped = Vec::new();
    self.addons.retain(|a| {
      let spoof = a.id.starts_with(FIRST_PARTY_PREFIX) || first_party.iter().any(|f| *f == a.id);
      if spoof {
        dropped.push(a.id.clone());
      }
      !spoof
    });
    dropped
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Addresses (templates of the source, 11 §4.3)

fn fill(template: &str, vars: &[(&str, &str)]) -> String {
  let mut out = template.to_string();
  for (key, value) in vars {
    out = out.replace(&format!("{{{}}}", key), value);
  }
  out
}

/// The addresses of an asset: the main template, then the mirrors (the sha256 is the same, §4.3 `mirrors`).
pub fn asset_urls(index: &CatalogIndex, addon: &CatalogAddon, version: &CatalogVersion, asset: &CatalogAsset) -> Vec<String> {
  let vars = [("repo", addon.repo.as_str()), ("tag", version.tag.as_str()), ("name", asset.name.as_str())];
  std::iter::once(&index.templates.asset)
    .chain(index.mirrors.iter())
    .map(|t| fill(t, &vars))
    .collect()
}

/// A file of the index repo (`history/...`, `files/...`).
pub fn index_file_url(index: &CatalogIndex, path: &str) -> String {
  fill(&index.templates.index, &[("path", path)])
}

/// A file of `catalog/` of the repo of an addon at `rev` (icon, screenshots, descriptions; the card of K6).
pub fn catalog_file_url(index: &CatalogIndex, addon: &CatalogAddon, path: &str) -> String {
  fill(&index.templates.catalog, &[("repo", addon.repo.as_str()), ("rev", addon.rev.as_str()), ("path", path)])
}

/// The page of the repo of an addon (`templates.repo`).
pub fn repo_url(index: &CatalogIndex, addon: &CatalogAddon) -> String {
  fill(&index.templates.repo, &[("repo", addon.repo.as_str())])
}

/// A path of a file of `catalog/` the index may name (`icon`, `screenshots`, `description`): relative, `/`-separated,
/// no empty, `.` or `..` part, plain characters only — it becomes a URL and a path of the catalog cache.
pub fn is_catalog_path(path: &str) -> bool {
  !path.is_empty()
    && path.len() <= 200
    // A part ending in '.' (`...`, `a.`) is another name on Windows (the trailing dots go): no such part
    && path.split('/').all(|part| !part.is_empty() && !part.ends_with('.'))
    && path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'))
}

/// `rev` of an addon: the sha of a commit (7 to 64 hex digits).
pub fn is_valid_rev(rev: &str) -> bool {
  (7..=64).contains(&rev.len()) && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `stats.json` beside `index.json` (§7.1: both at one base address).
pub fn stats_url(index_url: &str) -> String {
  match index_url.rsplit_once('/') {
    Some((base, _)) => format!("{}/stats.json", base),
    None => "stats.json".to_string(),
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Languages (11 §3.3)

/// `<field>_<L>`, then no suffix, then the fallback locale, then any (by the code, for a stable choice).
pub fn pick_lang<'a>(map: &'a BTreeMap<String, String>, lang: &str, fallback: &str) -> Option<&'a str> {
  [lang, "", fallback]
    .iter()
    .find_map(|l| map.get(*l).filter(|v| !v.is_empty()))
    .or_else(|| map.values().find(|v| !v.is_empty()))
    .map(String::as_str)
}

// ---------------------------------------------------------------------------------------------------------------------
// Versions of addons and of the Addons API

/// `MAJOR.MINOR.PATCH` of an addon (`[addon] version`, the engine's `ParseAddonVersion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SemVer(pub u32, pub u32, pub u32);

impl SemVer {
  pub fn parse(text: &str) -> Option<Self> {
    let (v, pos) = read_version(text.as_bytes(), 0, 3)?;
    (pos == text.len()).then_some(v)
  }
}

impl std::fmt::Display for SemVer {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}.{}.{}", self.0, self.1, self.2)
  }
}

/// The engine's `ReadAddonVersion`: `min_parts..3` numbers of up to 9 digits, the missing ones are 0.
fn read_version(text: &[u8], mut pos: usize, min_parts: usize) -> Option<(SemVer, usize)> {
  let mut parts = [0u32; 3];
  let mut count = 0;
  while count < 3 {
    let start = pos;
    let mut value: u32 = 0;
    while pos < text.len() && text[pos].is_ascii_digit() {
      if pos - start >= 9 {
        return None;
      }
      value = value * 10 + u32::from(text[pos] - b'0');
      pos += 1;
    }
    if pos == start {
      return None;
    }
    parts[count] = value;
    count += 1;
    if count == 3 || pos >= text.len() || text[pos] != b'.' {
      break;
    }
    pos += 1;
  }
  (count >= min_parts).then_some((SemVer(parts[0], parts[1], parts[2]), pos))
}

/// Compares two version strings of addons; a broken one is the lowest.
pub fn cmp_versions(a: &str, b: &str) -> Ordering {
  SemVer::parse(a).cmp(&SemVer::parse(b))
}

/// The version of the Addons API (`GWP_API_VERSION_*` of `gwp_api.h`, `[addon] api_min`).
pub type ApiVersion = SemVer;

/// `api_min` / `api_version`: `MAJOR.MINOR.PATCH`; the engine also takes `1`, `1.2` (with a warning), so do we.
/// `None` — empty or broken; `0.0.0` is "not set" (11 §6) — see [`api_is_set`]. The range of the engine's
/// `ParseVersion` (`GWP_MAKE_VERSION`: 10 bits of MAJOR and MINOR, 12 of PATCH): a part over it is broken (A4).
pub fn parse_api(text: &str) -> Option<ApiVersion> {
  // The blanks of the engine's ini reader (`Trim`: ' ', TAB, CR, LF) only: a no-break space or a form feed around the
  // value is text there, and the manifest is refused (`api_version.json` of the shared test vectors)
  let text = text.trim_matches([' ', '\t', '\r', '\n']);
  let (v, pos) = read_version(text.as_bytes(), 0, 1)?;
  (pos == text.len() && v.0 <= API_MAX_MAJOR && v.1 <= API_MAX_MINOR && v.2 <= API_MAX_PATCH).then_some(v)
}

/// The largest parts of a version of the Addons API (`GWP_MAKE_VERSION` of `gwp_api.h`).
pub const API_MAX_MAJOR: u32 = 0x3FF;
pub const API_MAX_MINOR: u32 = 0x3FF;
pub const API_MAX_PATCH: u32 = 0xFFF;

pub fn api_is_set(v: Option<ApiVersion>) -> bool {
  v.is_some_and(|v| v != SemVer(0, 0, 0))
}

/// The "major" of 11 §6: the first number for `1.x.y` and higher, the pair `0.x` before 1.0.
pub fn api_major(v: ApiVersion) -> (u32, u32) {
  if v.0 >= 1 { (v.0, 0) } else { (0, v.1) }
}

/// The compatibility of a version with the install (11 §6, the table; the releases of the game,
/// plans/addon_game_compat/plan.md §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Compat {
  /// The same major, `api_min` not newer than the engine.
  Compatible,
  /// `api_min` is not set (or `0.0.0`): loads, grey mark.
  Unknown,
  /// The API version of the install is not known (a local engine build): no filter, the engine decides.
  EngineUnknown,
  /// `api_min` newer than the engine (the same major, or a newer major): "needs a newer game".
  NeedsNewerGame,
  /// Made for an older major (breaking changes since): "needs an update of the addon".
  NeedsAddonUpdate,
  /// `[addon] game` names releases, none of them is the release of the install: not installed here (not broken — the
  /// engine does not read the field, an installed one still loads).
  OtherGame,
  /// `[addon] game` is not set: the release it is made for is not known, not installed from the catalog.
  NoGame,
  /// `[addon] game` is set, the release of the install is not known (no entry in the index of releases): installed,
  /// grey mark.
  GameUnknown,
}

impl Compat {
  /// May be installed and loaded.
  pub fn installable(self) -> bool {
    matches!(self, Compat::Compatible | Compat::Unknown | Compat::EngineUnknown | Compat::GameUnknown)
  }

  /// The higher, the worse: the worse of two results is kept.
  fn rank(self) -> u8 {
    match self {
      Compat::Compatible => 0,
      Compat::Unknown => 1,
      Compat::GameUnknown => 2,
      Compat::EngineUnknown => 3,
      Compat::NeedsAddonUpdate => 4,
      Compat::NeedsNewerGame => 5,
      Compat::OtherGame => 6,
      Compat::NoGame => 7,
    }
  }

  fn worse(self, other: Compat) -> Compat {
    if self.rank() >= other.rank() { self } else { other }
  }
}

/// One `api_min` against the engine (the engine's `CheckAddonApi`).
pub fn api_compat(api_min: &str, engine: Option<ApiVersion>) -> Compat {
  let wanted = parse_api(api_min);
  if !api_is_set(wanted) {
    return Compat::Unknown;
  }
  let wanted = wanted.expect("set");
  let Some(engine) = engine else {
    return Compat::EngineUnknown;
  };
  if api_major(wanted) == api_major(engine) {
    if wanted <= engine { Compat::Compatible } else { Compat::NeedsNewerGame }
  } else if wanted > engine {
    Compat::NeedsNewerGame
  } else {
    Compat::NeedsAddonUpdate
  }
}

/// The Addons API of a version: the worse of `[addon] api_min` and `[plugin] api_min` (decision 00 §5а №57.4: the
/// engine checks both by the rule of the major). A version without either is `Unknown`.
pub fn version_api_compat(version: &CatalogVersion, engine: Option<ApiVersion>) -> Compat {
  let addon = api_compat(&version.api, engine);
  if version.plugin_api.trim().is_empty() {
    return addon;
  }
  let plugin = api_compat(&version.plugin_api, engine);
  match (addon, plugin) {
    (Compat::Unknown, p) => p,
    (a, Compat::Unknown) => a,
    (a, p) => a.worse(p),
  }
}

/// A version: the releases of the game first (`games`, [`games_compat`]) — not for this install, it is the answer;
/// then the Addons API ([`version_api_compat`]). `game` — the release of the install, `None` — not known.
pub fn version_compat(version: &CatalogVersion, engine: Option<ApiVersion>, game: Option<&GameRelease>) -> Compat {
  let api = version_api_compat(version, engine);
  match games_compat(&version.games, game) {
    None => api,
    // Grey, as `Unknown`: an API result that says more wins
    Some(Compat::GameUnknown) => Compat::GameUnknown.worse(api),
    Some(blocked) => blocked,
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The releases of the game: `[addon] game` / `games` (plans/addon_game_compat/plan.md §3)

/// At most so many items in `[addon] game` (the validator's `GAMES_MAX_ITEMS`).
pub const GAMES_MAX_ITEMS: usize = 32;
/// At most so many characters in one item (the validator's `GAMES_MAX_ITEM_CHARS`).
pub const GAMES_MAX_ITEM_CHARS: usize = 100;

/// The release tag and the patch requirements satisfied by this installation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameRelease {
  pub tag: String,
  /// Lowercase tags of installed patches known to this release and their `base_patch` ancestors.
  pub(crate) covered_patches: HashSet<String>,
}

impl GameRelease {
  /// `>= patch`: the patch is in the chain of the release, and it or a later one of the chain is installed.
  pub fn has_patch_or_later(&self, patch: &str) -> bool {
    self.covered_patches.contains(&patch.to_ascii_lowercase())
  }
}

/// One item of `[addon] game`: `mask [>= patch_tag]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameItem {
  /// Matched with the tag of the release, case-insensitively; `*` — any characters.
  pub mask: String,
  /// `>= patch_tag`: the patch or a later one of the chain is installed.
  pub min_patch: Option<String>,
}

impl GameItem {
  pub fn matches(&self, release: &GameRelease) -> bool {
    mask_matches(&self.mask, &release.tag) && self.min_patch.as_deref().is_none_or(|p| release.has_patch_or_later(p))
  }
}

impl std::fmt::Display for GameItem {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match &self.min_patch {
      Some(p) => write!(f, "{} >= {}", self.mask, p),
      None => write!(f, "{}", self.mask),
    }
  }
}

/// The characters of a release or patch tag: `A-Z a-z 0-9 . _ ( ) + -`.
fn is_tag_char(c: char) -> bool {
  c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '(' | ')' | '+' | '-')
}

/// A mask of `[addon] game` against a tag: `*` — any number of any characters, the rest equal ignoring the case.
pub fn mask_matches(mask: &str, tag: &str) -> bool {
  let (m, t) = (mask.as_bytes(), tag.as_bytes());
  let (mut mi, mut ti) = (0, 0);
  // The last `*` seen and the place of the tag it was tried at
  let mut star: Option<(usize, usize)> = None;
  while ti < t.len() {
    if mi < m.len() && m[mi] == b'*' {
      star = Some((mi, ti));
      mi += 1;
    } else if mi < m.len() && m[mi].eq_ignore_ascii_case(&t[ti]) {
      mi += 1;
      ti += 1;
    } else if let Some((smi, sti)) = star {
      // The `*` takes one more character
      mi = smi + 1;
      ti = sti + 1;
      star = Some((smi, sti + 1));
    } else {
      return false;
    }
  }
  m[mi..].iter().all(|b| *b == b'*')
}

/// One item of `[addon] game` (blanks around it and around `>=` dropped); `Err` — why it is broken.
pub fn parse_game_item(raw: &str) -> Result<GameItem, String> {
  let item = trim_blank(raw);
  if item.is_empty() {
    return Err("empty item (a stray comma)".to_string());
  }
  let chars = item.chars().count();
  if chars > GAMES_MAX_ITEM_CHARS {
    let head: String = item.chars().take(20).collect();
    return Err(format!("item '{}...' is {} characters, at most {}", head, chars, GAMES_MAX_ITEM_CHARS));
  }
  let parts: Vec<&str> = item.split(">=").collect();
  if parts.len() > 2 {
    return Err(format!("item '{}': more than one '>='", item));
  }
  let mask = trim_blank(parts[0]);
  if mask.is_empty() {
    return Err(format!("item '{}': no release mask before '>='", item));
  }
  if !mask.chars().all(|c| is_tag_char(c) || c == '*') {
    return Err(format!("item '{}': the mask '{}' has a character that is not allowed (A-Z a-z 0-9 . _ ( ) + - *, no spaces)", item, mask));
  }
  let min_patch = match parts.get(1).map(|p| trim_blank(p)) {
    None => None,
    Some("") => return Err(format!("item '{}': '>=' without a patch tag", item)),
    Some(patch) if !patch.chars().all(is_tag_char) => {
      return Err(format!("item '{}': the patch tag '{}' has a character that is not allowed (A-Z a-z 0-9 . _ ( ) + -, no * and no spaces)", item, patch));
    }
    Some(patch) => Some(patch.to_string()),
  };
  Ok(GameItem { mask: mask.to_string(), min_patch })
}

/// `[addon] game` by the grammar of the validator (`gwcat/ltx.py` `parse_games`): `item { , item }`, every item
/// valid, at most [`GAMES_MAX_ITEMS`]; duplicates (ignoring the case) dropped. Only the empty string is an empty list
/// (not set); a value of blanks alone is an empty item, as the validator says (`game = " "`).
pub fn parse_games(value: &str) -> Result<Vec<GameItem>, String> {
  if value.is_empty() {
    return Ok(Vec::new());
  }
  let raw: Vec<&str> = value.split(',').collect();
  if raw.len() > GAMES_MAX_ITEMS {
    return Err(format!("{} items, at most {}", raw.len(), GAMES_MAX_ITEMS));
  }
  let mut items: Vec<GameItem> = Vec::new();
  for r in raw {
    let item = parse_game_item(r)?;
    let same = |o: &GameItem| {
      o.mask.eq_ignore_ascii_case(&item.mask)
        && match (&o.min_patch, &item.min_patch) {
          (None, None) => true,
          (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
          _ => false,
        }
    };
    if !items.iter().any(same) {
      items.push(item);
    }
  }
  Ok(items)
}

/// [`parse_games`] written back as the validator normalizes it (items through `, `, `mask >= patch`).
pub fn games_text(items: &[GameItem]) -> String {
  items.iter().map(GameItem::to_string).collect::<Vec<_>>().join(", ")
}

/// `games` of a version against the release of the install: `None` — it fits; [`Compat::NoGame`] — not set;
/// [`Compat::GameUnknown`] — set, the release is not known; [`Compat::OtherGame`] — no item fits. Lenient, as a
/// third-party index may be: a broken item fits nothing, the others still count (the reader of the index logs it).
pub fn games_compat(games: &str, release: Option<&GameRelease>) -> Option<Compat> {
  if trim_blank(games).is_empty() {
    return Some(Compat::NoGame);
  }
  let Some(release) = release else {
    return Some(Compat::GameUnknown);
  };
  let fits = games.split(',').filter_map(|raw| parse_game_item(raw).ok()).any(|item| item.matches(release));
  (!fits).then_some(Compat::OtherGame)
}

// ---------------------------------------------------------------------------------------------------------------------
// depends / conflicts (the engine's ParseDepends), load_after

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum VersionOp {
  Less,
  LessEqual,
  Equal,
  GreaterEqual,
  Greater,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Condition {
  pub op: VersionOp,
  pub version: SemVer,
}

impl Condition {
  pub fn holds(&self, version: SemVer) -> bool {
    let c = version.cmp(&self.version);
    match self.op {
      VersionOp::Less => c == Ordering::Less,
      VersionOp::LessEqual => c != Ordering::Greater,
      VersionOp::Equal => c == Ordering::Equal,
      VersionOp::GreaterEqual => c != Ordering::Less,
      VersionOp::Greater => c == Ordering::Greater,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dependency {
  pub id: String,
  pub conditions: Vec<Condition>,
  /// The entry as written (`my_lib >=1.2`).
  pub text: String,
}

impl Dependency {
  /// Every condition holds for `version` (a broken version string never matches a condition).
  pub fn accepts(&self, version: &str) -> bool {
    if self.conditions.is_empty() {
      return true;
    }
    match SemVer::parse(version) {
      Some(v) => self.conditions.iter().all(|c| c.holds(v)),
      None => false,
    }
  }
}

const VERSION_OPS: [(&str, VersionOp); 6] = [
  (">=", VersionOp::GreaterEqual),
  ("<=", VersionOp::LessEqual),
  ("==", VersionOp::Equal),
  (">", VersionOp::Greater),
  ("<", VersionOp::Less),
  ("=", VersionOp::Equal),
];

fn trim_blank(text: &str) -> &str {
  text.trim_matches([' ', '\t', '\r', '\n'])
}

/// `a, b>=1.2.0, c >=1.0 <2.0` — the syntax of `depends` and `conflicts`; `Err` with the message of the engine.
pub fn parse_depends(value: &str) -> Result<Vec<Dependency>, String> {
  let mut out = Vec::new();
  for raw in value.split(',') {
    let entry = trim_blank(raw);
    if entry.is_empty() {
      continue;
    }
    let bytes = entry.as_bytes();
    let mut pos = bytes.iter().position(|b| !(b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')).unwrap_or(bytes.len());
    let id = &entry[..pos];
    if !is_valid_id(id) {
      return Err(format!("'{}': expected an addon id (a-z 0-9 _ , up to 64 chars) first", entry));
    }
    let mut conditions = Vec::new();
    loop {
      while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
        pos += 1;
      }
      if pos >= bytes.len() {
        break;
      }
      let Some((sym, op)) = VERSION_OPS.iter().find(|(sym, _)| entry[pos..].starts_with(sym)) else {
        return Err(format!("'{}': expected a version condition such as >=1.2.0 after the id", entry));
      };
      pos += sym.len();
      while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
        pos += 1;
      }
      let Some((version, next)) = read_version(bytes, pos, 1) else {
        return Err(format!("'{}': expected a version (MAJOR[.MINOR[.PATCH]], numbers) after the operator", entry));
      };
      conditions.push(Condition { op: *op, version });
      pos = next;
    }
    out.push(Dependency {
      id: id.to_string(),
      conditions,
      text: entry.to_string(),
    });
  }
  Ok(out)
}

/// `load_after`, `patches`: ids through commas (the bad items are skipped, as the engine warns and skips them).
pub fn parse_id_list(value: &str) -> Vec<String> {
  value
    .split(',')
    .map(trim_blank)
    .filter(|id| is_valid_id(id))
    .map(str::to_string)
    .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The choice of a version (11 §8.3 step 1)

/// What may be offered: not yanked, a pre-release only with the beta on, installable here (the release of the game
/// `game` and the Addons API `engine`), the conditions of a dependent hold. The newest one wins.
pub fn select_version<'a>(
  versions: impl IntoIterator<Item = &'a CatalogVersion>,
  engine: Option<ApiVersion>,
  game: Option<&GameRelease>,
  allow_beta: bool,
  wanted: Option<&Dependency>,
) -> Option<&'a CatalogVersion> {
  versions
    .into_iter()
    .filter(|v| !v.yanked && (allow_beta || !v.pre))
    .filter(|v| version_compat(v, engine, game).installable())
    .filter(|v| wanted.is_none_or(|d| d.accepts(&v.v)))
    .max_by(|a, b| cmp_versions(&a.v, &b.v))
}

/// `latest` keeps only the newest stable version of every API major (§4.3): when such a version newer than `chosen`
/// is passed over (its `api_min` is newer than the engine within the engine's major, or a dependent's condition
/// rejects it), an older version of the same major — only in the history — may fit better than `chosen`. A version
/// passed over for its `games` (another release, or none named) hides nothing: the validator groups `latest` by the
/// major and `games` together, so the newest version for this release has its own entry there.
pub fn latest_may_hide(
  latest: &[CatalogVersion],
  chosen: Option<&CatalogVersion>,
  engine: Option<ApiVersion>,
  game: Option<&GameRelease>,
  allow_beta: bool,
  wanted: Option<&Dependency>,
) -> bool {
  latest.iter().any(|v| {
    if v.yanked || (v.pre && !allow_beta) || chosen.is_some_and(|c| cmp_versions(&v.v, &c.v) != std::cmp::Ordering::Greater) {
      return false;
    }
    let fits = version_compat(v, engine, game).installable() && wanted.is_none_or(|d| d.accepts(&v.v));
    if fits {
      return false;
    }
    if games_compat(&v.games, game).is_some_and(|c| !c.installable()) {
      return false;
    }
    let api = parse_api(&v.api);
    // Another major: every older version of it is just as incompatible
    match (engine, api_is_set(api)) {
      (Some(engine), true) => api_major(api.expect("set")) == api_major(engine),
      _ => true,
    }
  })
}

/// The rank of a type in the load order (11 §8.5 step 3).
pub fn type_rank(type_name: &str) -> u8 {
  match type_name {
    "library" => 0,
    "content" => 1,
    "location" => 2,
    "script" => 3,
    "graphics" | "audio" => 4,
    "ui" => 5,
    "localization" => 6,
    "total_conversion" => 7,
    _ => 3,
  }
}

/// The text of `gwp_api.h`: `GWP_API_VERSION_MAJOR/MINOR/PATCH` -> `M.m.p` (K1, 11 §6 "Откуда лаунчер знает версию
/// API установки"). `None` — not all three are there.
pub fn parse_gwp_api_header(text: &str) -> Option<String> {
  let mut parts: [Option<u32>; 3] = [None; 3];
  for line in text.lines() {
    let mut words = line.split_whitespace();
    if words.next() != Some("#define") {
      continue;
    }
    let (Some(name), Some(value)) = (words.next(), words.next()) else { continue };
    let slot = match name {
      "GWP_API_VERSION_MAJOR" => 0,
      "GWP_API_VERSION_MINOR" => 1,
      "GWP_API_VERSION_PATCH" => 2,
      _ => continue,
    };
    let digits = value.trim_end_matches(['u', 'U', 'l', 'L']);
    parts[slot] = digits.parse().ok();
  }
  Some(format!("{}.{}.{}", parts[0]?, parts[1]?, parts[2]?))
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;

  pub(crate) fn fixture(path: &str) -> Vec<u8> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/service/testdata/catalog");
    std::fs::read(root.join(path)).unwrap_or_else(|e| panic!("{}: {}", path, e))
  }

  #[test]
  fn reads_the_index_of_the_builder() {
    let index = parse_index(&fixture("index/index.json")).unwrap();
    assert_eq!(index.schema, 1);
    assert_eq!(index.source.id, OFFICIAL_SOURCE_ID);
    let ids: Vec<&str> = index.addons.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["big_pack", "my_addon", "my_lib", "rival"]);
    let my_addon = index.find("my_addon").unwrap();
    let latest: Vec<&str> = my_addon.latest.iter().map(|v| v.v.as_str()).collect();
    assert_eq!(latest, ["2.0.0", "1.1.0"]);
    assert_eq!(my_addon.latest[0].api, "0.2.0");
    assert_eq!(my_addon.type_name, "content");
    assert_eq!(my_addon.latest[0].games, "Global-War-Dev");
    assert_eq!(pick_lang(&my_addon.name, "ru", "ru"), Some("My addon RU"));
    assert_eq!(pick_lang(&my_addon.name, "en", "ru"), Some("My addon"));
    let big = index.find("big_pack").unwrap();
    assert_eq!(big.latest[0].api, "");
    assert_eq!(big.latest[0].assets.len(), 3);
    assert!(big.latest[0].assets[0].name.ends_with(".part1.zip"));
    // Addresses by the templates
    let v = &my_addon.latest[1];
    assert_eq!(
      asset_urls(&index, my_addon, v, &v.assets[0]),
      ["https://github.com/Global-War-Addons/my_addon/releases/download/v1.1.0/my_addon-1.1.0.zip"]
    );
    assert_eq!(
      index_file_url(&index, &my_addon.history),
      format!("https://raw.githubusercontent.com/Global-War-Addons/index/HEAD/{}", my_addon.history)
    );
    assert_eq!(stats_url(OFFICIAL_INDEX_URL), "https://raw.githubusercontent.com/Global-War-Addons/index/HEAD/stats.json");

    let stats = parse_stats(&fixture("index/stats.json")).unwrap();
    assert_eq!(stats.of("my_addon"), Some((9, 5)));

    let history = parse_history(&my_addon.history, &fixture(&format!("index/{}", my_addon.history))).unwrap();
    let all: Vec<&str> = history.iter().map(|v| v.v.as_str()).collect();
    assert_eq!(all, ["2.0.0", "1.1.0", "1.0.0"]);
    assert_eq!(history[2].notes, "Changes of v1.0.0");
    let bad = parse_history("history/my_addon.00000000.json", &fixture(&format!("index/{}", my_addon.history)));
    assert_eq!(bad.unwrap_err().code, ERR_BAD_INDEX);

    let files = parse_version_files(&fixture("index/files/my_addon/1.0.0.json")).unwrap();
    assert_eq!(files.files[0], PackageFile { path: "addon.ltx".into(), size: 143 });
    assert_eq!(files.replaces, None);
    let with = br#"{"schema":1,"files":[],"replaces":{"game":"v1.4.0","count":12,"texts":3,"files":["gamedata/textures/a.dds"],"truncated":true}}"#;
    let r = parse_version_files(with).unwrap().replaces.unwrap();
    assert_eq!((r.game.as_str(), r.count, r.texts, r.files.len(), r.truncated), ("v1.4.0", 12, 3, 1, true));
  }

  #[test]
  fn large_catalog_lookup_and_unordered_third_party_fallback() {
    let mut index = parse_index(&fixture("index/index.json")).unwrap();
    let mut card = index.addons.remove(0);
    card.history.clear();
    index.addons = (0..10_000).map(|i| {
      card.id = format!("addon_{i:05}");
      card.clone()
    }).collect();
    let bytes = serde_json::to_vec(&index).unwrap();
    drop(index);
    let mut loaded = parse_index(&bytes).unwrap();
    assert_eq!(loaded.addons.len(), 10_000);
    for id in ["addon_00000", "addon_05000", "addon_09999"] {
      assert_eq!(loaded.find(id).unwrap().id, id);
    }
    loaded.addons.reverse();
    assert_eq!(loaded.find("addon_00000").unwrap().id, "addon_00000");
    assert!(loaded.find("missing").is_none());
  }

  #[test]
  fn refuses_what_it_cannot_trust() {
    let text = String::from_utf8(fixture("index/index.json")).unwrap();
    let newer = text.replacen("\"schema\":1", "\"schema\":2", 1);
    assert_eq!(parse_index(newer.as_bytes()).unwrap_err().code, ERR_SCHEMA);
    assert_eq!(parse_index(br#"{"schema":2,"new_format":[]}"#).unwrap_err().code, ERR_SCHEMA);
    assert_eq!(parse_index(br#"{"schema":1,"new_format":[]}"#).unwrap_err().code, ERR_BAD_INDEX);
    let http = text.replace("https://github.com/{repo}/releases", "http://github.com/{repo}/releases");
    assert_eq!(parse_index(http.as_bytes()).unwrap_err().code, ERR_BAD_INDEX);
    let sha = text.replacen("\"sha256\":\"", "\"sha256\":\"zz", 1);
    assert_eq!(parse_index(sha.as_bytes()).unwrap_err().code, ERR_BAD_INDEX);
    // A local test catalog (GW_CATALOG_INDEX_URL): http:// of the loopback only, and only when asked for
    let local = text.replace("https://github.com/{repo}/releases", "http://127.0.0.1:8000/{repo}/releases");
    assert_eq!(parse_index(local.as_bytes()).unwrap_err().code, ERR_BAD_INDEX);
    assert!(parse_index_with(local.as_bytes(), true).is_ok());
    assert_eq!(parse_index_with(http.as_bytes(), true).unwrap_err().code, ERR_BAD_INDEX);
    for (url, ok) in [
      ("https://example.org/x", true),
      ("http://127.0.0.1/x", true),
      ("http://localhost:8000/index.json", true),
      ("http://[::1]:80/a", true),
      ("http://127.0.0.1.evil.example/x", false),
      ("http://127.0.0.1@evil.example/x", false),
      ("http://localhost:80x/", false),
      ("http://example.org/x", false),
      ("ftp://127.0.0.1/x", false),
    ] {
      assert_eq!(is_allowed_url(url, true), ok, "{}", url);
      assert_eq!(is_allowed_url(url, false), url.starts_with("https://"), "{}", url);
    }
    let mut index = parse_index(text.as_bytes()).unwrap();
    index.addons[0].id = "gw_fake".into();
    assert_eq!(index.drop_spoofed(&["rival".to_string()]), ["gw_fake", "rival"]);
  }

  #[test]
  fn compatibility_by_the_major() {
    let e = parse_api("0.1.0");
    assert_eq!(api_compat("0.1.0", e), Compat::Compatible);
    assert_eq!(api_compat("0.1.5", e), Compat::NeedsNewerGame);
    assert_eq!(api_compat("0.2.0", e), Compat::NeedsNewerGame);
    assert_eq!(api_compat("", e), Compat::Unknown);
    assert_eq!(api_compat("0.0.0", e), Compat::Unknown);
    assert_eq!(api_compat("0.1.0", None), Compat::EngineUnknown);
    let e = parse_api("0.2.3");
    assert_eq!(api_compat("0.1.0", e), Compat::NeedsAddonUpdate);
    assert_eq!(api_compat("0.2.1", e), Compat::Compatible);
    let e = parse_api("1.4.0");
    assert_eq!(api_compat("1.0.0", e), Compat::Compatible);
    assert_eq!(api_compat("1", e), Compat::Compatible);
    assert_eq!(api_compat("0.9.0", e), Compat::NeedsAddonUpdate);
    assert_eq!(api_compat("2.0.0", e), Compat::NeedsNewerGame);
    assert_eq!(api_major(SemVer(0, 3, 1)), (0, 3));
    assert_eq!(api_major(SemVer(2, 3, 1)), (2, 0));
  }

  #[test]
  fn depends_like_engine() {
    let deps = parse_depends("gw_npc, my_lib >=1.2 <2, x==1.0.0,").unwrap();
    assert_eq!(deps.len(), 3);
    assert_eq!(deps[1].id, "my_lib");
    assert!(deps[1].accepts("1.5.0"));
    assert!(!deps[1].accepts("2.0.0"));
    assert!(!deps[1].accepts("1.1.9"));
    assert!(deps[0].accepts("anything"));
    assert!(deps[2].accepts("1.0.0"));
    assert!(parse_depends("My_lib").is_err());
    assert!(parse_depends("a ~1.0").is_err());
    assert!(parse_depends("a >=").is_err());
    assert_eq!(parse_id_list(" a, B, c_1 ,"), ["a", "c_1"]);
  }

  #[test]
  fn chooses_the_newest_compatible() {
    let index = parse_index(&fixture("index/index.json")).unwrap();
    let my_addon = index.find("my_addon").unwrap();
    let pick = |api: &str, dep: Option<&str>| {
      let dep = dep.map(|d| parse_depends(d).unwrap().remove(0));
      let dev = release("Global-War-Dev", &[], &[]);
      select_version(&my_addon.latest, parse_api(api), Some(&dev), false, dep.as_ref()).map(|v| v.v.clone())
    };
    assert_eq!(pick("0.1.0", None).as_deref(), Some("1.1.0"));
    assert_eq!(pick("0.2.0", None).as_deref(), Some("2.0.0"));
    assert_eq!(pick("0.3.0", None), None);
    assert_eq!(pick("", None).as_deref(), Some("2.0.0"));
    assert_eq!(pick("0.2.0", Some("my_addon <2")), None);
  }

  pub(crate) fn release(tag: &str, chain: &[&str], installed: &[&str]) -> GameRelease {
    let mut base = None;
    let mut patches = Vec::new();
    for &patch in chain {
      patches.push(serde_json::json!({"tag": patch, "base_patch": base}));
      base = Some(patch);
    }
    let entry = serde_json::from_value(serde_json::json!({"name":"GW", "path":"gw", "tag":tag, "manifest":"m", "patches":patches})).unwrap();
    crate::service::addon_install::game_release_of(&entry, &installed.iter().map(|s| s.to_string()).collect::<Vec<_>>())
  }

  fn version(v: &str, api: &str, games: &str) -> CatalogVersion {
    serde_json::from_value(serde_json::json!({"v": v, "tag": format!("v{}", v), "api": api, "games": games, "assets": []})).unwrap()
  }

  /// The grammar of `[addon] game` is the validator's (`gwcat/ltx.py` `parse_games`): the same examples.
  #[test]
  fn parses_games_like_the_validator() {
    let text = |v: &str| parse_games(v).map(|items| games_text(&items));
    assert_eq!(text("0.4-Alpha").as_deref(), Ok("0.4-Alpha"));
    assert_eq!(text("0.5*-Beta,Global-War-Dev").as_deref(), Ok("0.5*-Beta, Global-War-Dev"));
    assert_eq!(text(" Global-War-Dev>=0.5.5-patch3 ").as_deref(), Ok("Global-War-Dev >= 0.5.5-patch3"));
    assert_eq!(text("Call-of-Pripyat-1.6.02-(OpenXRay), a+b_c").as_deref(), Ok("Call-of-Pripyat-1.6.02-(OpenXRay), a+b_c"));
    // Duplicates ignoring the case go, the first spelling stays
    assert_eq!(text("0.4-Alpha, 0.4-alpha, 0.4-ALPHA >= p1, 0.4-alpha>=P1").as_deref(), Ok("0.4-Alpha, 0.4-ALPHA >= p1"));
    assert_eq!(parse_games("").unwrap(), Vec::new());
    assert!(parse_games("  ").unwrap_err().contains("empty item"));
    let item = &parse_games("Dev >= p2").unwrap()[0];
    assert_eq!((item.mask.as_str(), item.min_patch.as_deref()), ("Dev", Some("p2")));
    for bad in ["a,,b", "a,", ">= p1", "a >=", "a >= p*", "a b", "a >= b >= c", "Альфа", "a;b", "a >= p 1"] {
      assert!(parse_games(bad).is_err(), "{}", bad);
    }
    let many = vec!["a"; GAMES_MAX_ITEMS + 1].join(",");
    assert!(parse_games(&many).is_err());
    assert!(parse_games(&vec!["a"; GAMES_MAX_ITEMS].join(",")).is_ok());
    assert!(parse_games(&"a".repeat(GAMES_MAX_ITEM_CHARS + 1)).is_err());
    assert!(parse_games(&"a".repeat(GAMES_MAX_ITEM_CHARS)).is_ok());
  }

  #[test]
  fn masks_of_releases() {
    for (mask, tag, fits) in [
      ("0.5*-Beta", "0.5.2-Beta", true),
      ("0.5*-Beta", "0.5-Beta", true),
      ("0.5*-beta", "0.5.2-BETA", true),
      ("0.5*-Beta", "0.4-Beta", false),
      ("0.5*-Beta", "0.5.2-Beta2", false),
      ("Global-War-Dev", "global-war-dev", true),
      ("Global-War-Dev", "Global-War-Dev2", false),
      ("*", "anything", true),
      ("a*b*c", "aXXbYc", true),
      ("a*b", "ab", true),
      ("a*b", "abc", false),
      ("*-Beta", "0.5-Beta", true),
      ("0.5.*", "0.5.", true),
    ] {
      assert_eq!(mask_matches(mask, tag), fits, "{} ~ {}", mask, tag);
    }
  }

  #[test]
  fn the_patch_or_a_later_one() {
    // The chain p1 <- p2 <- p3, p2 installed
    let r = release("Global-War-Dev", &["p1", "p2", "p3"], &["p2"]);
    assert!(r.has_patch_or_later("p1"));
    assert!(r.has_patch_or_later("P2"));
    assert!(!r.has_patch_or_later("p3"));
    assert!(!r.has_patch_or_later("p9"), "a patch not in the chain");
    let fits = |games: &str| games_compat(games, Some(&r)).is_none();
    assert!(fits("Global-War-Dev >= p1"));
    assert!(!fits("Global-War-Dev >= p3"));
    assert!(!fits("Global-War-Dev >= unknown"));
    assert!(!fits("0.4-Alpha >= p1"));
    assert!(fits("0.4-Alpha >= p1, Global-War-Dev >= p2"));
    let bare = release("Global-War-Dev", &["p1"], &[]);
    assert!(!bare.has_patch_or_later("p1"));
  }

  #[test]
  fn compatibility_by_the_release() {
    let dev = release("Global-War-Dev", &[], &[]);
    let e = parse_api("0.1.0");
    let c = |api: &str, games: &str, engine: Option<ApiVersion>, game: Option<&GameRelease>| version_compat(&version("1.0.0", api, games), engine, game);
    assert_eq!(c("0.1.0", "Global-War-Dev", e, Some(&dev)), Compat::Compatible);
    assert_eq!(c("", "global-war-*", e, Some(&dev)), Compat::Unknown);
    // No `games`: not installed, whatever the install and the API
    assert_eq!(c("0.1.0", "", e, Some(&dev)), Compat::NoGame);
    assert_eq!(c("0.1.0", "", e, None), Compat::NoGame);
    assert_eq!(c("0.9.0", "", e, Some(&dev)), Compat::NoGame);
    // Another release: the first answer, before the API
    assert_eq!(c("0.1.0", "0.4-Alpha", e, Some(&dev)), Compat::OtherGame);
    assert_eq!(c("0.2.0", "0.4-Alpha", e, Some(&dev)), Compat::OtherGame);
    // The release of the install is not known: grey, unless the API says more
    assert_eq!(c("0.1.0", "0.4-Alpha", e, None), Compat::GameUnknown);
    assert_eq!(c("", "0.4-Alpha", e, None), Compat::GameUnknown);
    assert_eq!(c("0.2.0", "0.4-Alpha", e, None), Compat::NeedsNewerGame);
    assert_eq!(c("0.1.0", "0.4-Alpha", None, None), Compat::EngineUnknown);
    // A broken item fits nothing, the others still count
    assert_eq!(c("0.1.0", "bad mask!, Global-War-Dev", e, Some(&dev)), Compat::Compatible);
    assert_eq!(c("0.1.0", "bad mask!", e, Some(&dev)), Compat::OtherGame);
    assert!(Compat::GameUnknown.installable());
    assert!(!Compat::OtherGame.installable() && !Compat::NoGame.installable());
    let names: Vec<String> = [Compat::OtherGame, Compat::NoGame, Compat::GameUnknown].iter().map(|c| serde_json::to_string(c).unwrap()).collect();
    assert_eq!(names, ["\"otherGame\"", "\"noGame\"", "\"gameUnknown\""]);
  }

  #[test]
  fn chooses_by_the_release_of_the_game() {
    let e = parse_api("0.1.0");
    let versions = [version("3.0.0", "0.1.0", "0.4-Alpha"), version("2.0.0", "0.1.0", ""), version("1.0.0", "0.1.0", "Global-War-Dev")];
    let pick = |game: Option<&GameRelease>| select_version(&versions, e, game, false, None).map(|v| v.v.clone());
    assert_eq!(pick(Some(&release("Global-War-Dev", &[], &[]))).as_deref(), Some("1.0.0"));
    assert_eq!(pick(Some(&release("0.4-alpha", &[], &[]))).as_deref(), Some("3.0.0"));
    assert_eq!(pick(Some(&release("0.5-Beta", &[], &[]))), None);
    // Not known: every version with `games` may go (grey), never one without
    assert_eq!(pick(None).as_deref(), Some("3.0.0"));
    assert!(select_version(&versions[1..2], e, None, false, None).is_none());
  }

  #[test]
  fn a_version_of_another_release_hides_nothing() {
    let e = parse_api("0.1.0");
    let dev = release("Global-War-Dev", &[], &[]);
    // `latest` is grouped by (the major, `games`): the newest for dev has its own entry, 2.0.0 for 0.4-Alpha hides none
    let latest = [version("2.0.0", "0.1.0", "0.4-Alpha"), version("1.5.0", "0.1.0", "Global-War-Dev")];
    let chosen = select_version(&latest, e, Some(&dev), false, None);
    assert_eq!(chosen.map(|v| v.v.as_str()), Some("1.5.0"));
    assert!(!latest_may_hide(&latest, chosen, e, Some(&dev), false, None));
    let alpha_only = [version("2.0.0", "0.1.0", "0.4-Alpha")];
    assert!(!latest_may_hide(&alpha_only, None, e, Some(&dev), false, None));
    // No `games` (an older index): no history to load for it
    let unset = [version("2.0.0", "0.1.0", "")];
    assert!(!latest_may_hide(&unset, None, e, Some(&dev), false, None));
    // Fits: nothing hidden
    let fits = [version("2.0.0", "0.1.0", "Global-War-Dev")];
    let chosen = select_version(&fits, e, Some(&dev), false, None);
    assert!(!latest_may_hide(&fits, chosen, e, Some(&dev), false, None));
    // The same release, `api_min` newer within the engine's major: an older one of the history may fit
    let newer_minor = [version("3.0.0", "0.1.5", "Global-War-Dev")];
    assert!(latest_may_hide(&newer_minor, None, e, Some(&dev), false, None));
    // Another API major for this release: its older versions are of that major too
    let newer_major = [version("3.0.0", "0.2.0", "Global-War-Dev")];
    assert!(!latest_may_hide(&newer_major, None, e, Some(&dev), false, None));
  }

  #[test]
  fn reads_the_api_of_the_header() {
    let header = "/* Plugin API version. */\n#define GWP_API_VERSION_MAJOR 0u\n#define GWP_API_VERSION_MINOR 1u\n#define GWP_API_VERSION_PATCH 0u\n#define GWP_MAKE_VERSION(a) x\n";
    assert_eq!(parse_gwp_api_header(header).as_deref(), Some("0.1.0"));
    assert_eq!(parse_gwp_api_header("#define GWP_API_VERSION_MAJOR 1\n"), None);
    let sibling = |rel: &str| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    // A checkout may normalize line endings on its own (a Windows one: CRLF): the content is what is compared
    let lf = |rel: &str| {
      std::fs::read(sibling(rel))
        .ok()
        .map(|bytes| bytes.into_iter().filter(|b| *b != b'\r').collect::<Vec<u8>>())
    };
    let engine = lf("xray-16/src/xrAddonHost/include/gwp/gwp_api.h");
    let shipped = lf("GlobalWar/addons/sdk/include/gwp/gwp_api.h");
    if let Some(text) = &engine {
      assert!(parse_gwp_api_header(&String::from_utf8_lossy(text)).is_some());
    }
    if let Some(text) = &shipped {
      assert!(
        parse_gwp_api_header(&String::from_utf8_lossy(text)).is_some(),
        "the SDK copy shipped with the game names its Plugin API version"
      );
    }
    // The addons folder ships a copy of the engine's Plugin API headers: it must not lag behind the engine
    // (`GlobalWar/addons/ci/sync-sdk.ps1`).
    if let (Some(engine_text), Some(shipped_text)) = (engine, shipped) {
      assert!(
        engine_text == shipped_text,
        "GlobalWar/addons/sdk/include/gwp/gwp_api.h differs from xray-16: run addons/ci/sync-sdk.ps1"
      );
      let hpp = |rel: &str| lf(rel);
      if let (Some(engine_hpp), Some(shipped_hpp)) = (
        hpp("xray-16/src/xrAddonHost/include/gwp/gwp.hpp"),
        hpp("GlobalWar/addons/sdk/include/gwp/gwp.hpp"),
      ) {
        assert!(
          engine_hpp == shipped_hpp,
          "GlobalWar/addons/sdk/include/gwp/gwp.hpp differs from xray-16: run addons/ci/sync-sdk.ps1"
        );
      }
    }
  }
}
