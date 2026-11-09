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
use std::collections::BTreeMap;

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

fn is_sha256(text: &str) -> bool {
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
  let head: Head = serde_json::from_slice(bytes).map_err(|e| CatalogError::new(ERR_BAD_INDEX, e.to_string()))?;
  if head.schema > CATALOG_SCHEMA {
    return Err(CatalogError::new(ERR_SCHEMA, format!("schema {} (this launcher reads {})", head.schema, CATALOG_SCHEMA)));
  }
  let mut index: CatalogIndex = serde_json::from_slice(bytes).map_err(|e| CatalogError::new(ERR_BAD_INDEX, e.to_string()))?;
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
  Ok(
    versions
      .into_iter()
      .filter(|v| SemVer::parse(&v.v).is_some() && !v.assets.is_empty() && v.assets.iter().all(|a| is_sha256(&a.sha256)))
      .collect(),
  )
}

pub fn parse_version_files(bytes: &[u8]) -> Option<VersionFiles> {
  serde_json::from_slice(strip_bom(bytes)).ok()
}

impl CatalogIndex {
  pub fn find(&self, id: &str) -> Option<&CatalogAddon> {
    self.addons.iter().find(|a| a.id == id)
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

/// The compatibility of a version with the install (11 §6, the table).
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
}

impl Compat {
  /// May be installed and loaded.
  pub fn installable(self) -> bool {
    matches!(self, Compat::Compatible | Compat::Unknown | Compat::EngineUnknown)
  }

  fn rank(self) -> u8 {
    match self {
      Compat::Compatible => 0,
      Compat::EngineUnknown => 1,
      Compat::Unknown => 2,
      Compat::NeedsAddonUpdate => 3,
      Compat::NeedsNewerGame => 4,
    }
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

/// A version: the worse of `[addon] api_min` and `[plugin] api_min` (decision 00 §5а №57.4: the engine checks both by
/// the rule of the major). A version without either is `Unknown`.
pub fn version_compat(version: &CatalogVersion, engine: Option<ApiVersion>) -> Compat {
  let addon = api_compat(&version.api, engine);
  if version.plugin_api.trim().is_empty() {
    return addon;
  }
  let plugin = api_compat(&version.plugin_api, engine);
  match (addon, plugin) {
    (Compat::Unknown, p) => p,
    (a, Compat::Unknown) => a,
    (a, p) => {
      if a.rank() >= p.rank() {
        a
      } else {
        p
      }
    }
  }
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

/// What may be offered: not yanked, a pre-release only with the beta on, installable here, the conditions of a
/// dependent hold. The newest one wins.
pub fn select_version<'a>(
  versions: impl IntoIterator<Item = &'a CatalogVersion>,
  engine: Option<ApiVersion>,
  allow_beta: bool,
  wanted: Option<&Dependency>,
) -> Option<&'a CatalogVersion> {
  versions
    .into_iter()
    .filter(|v| !v.yanked && (allow_beta || !v.pre))
    .filter(|v| version_compat(v, engine).installable())
    .filter(|v| wanted.is_none_or(|d| d.accepts(&v.v)))
    .max_by(|a, b| cmp_versions(&a.v, &b.v))
}

/// `latest` keeps only the newest stable version of every API major (§4.3): when such a version newer than `chosen`
/// is passed over (its `api_min` is newer than the engine within the engine's major, or a dependent's condition
/// rejects it), an older version of the same major — only in the history — may fit better than `chosen`.
pub fn latest_may_hide(
  latest: &[CatalogVersion],
  chosen: Option<&CatalogVersion>,
  engine: Option<ApiVersion>,
  allow_beta: bool,
  wanted: Option<&Dependency>,
) -> bool {
  latest.iter().any(|v| {
    if v.yanked || (v.pre && !allow_beta) || chosen.is_some_and(|c| cmp_versions(&v.v, &c.v) != std::cmp::Ordering::Greater) {
      return false;
    }
    let fits = version_compat(v, engine).installable() && wanted.is_none_or(|d| d.accepts(&v.v));
    if fits {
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
mod tests {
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
    assert_eq!(files.files[0], PackageFile { path: "addon.ltx".into(), size: 121 });
    assert_eq!(files.replaces, None);
    let with = br#"{"schema":1,"files":[],"replaces":{"game":"v1.4.0","count":12,"texts":3,"files":["gamedata/textures/a.dds"],"truncated":true}}"#;
    let r = parse_version_files(with).unwrap().replaces.unwrap();
    assert_eq!((r.game.as_str(), r.count, r.texts, r.files.len(), r.truncated), ("v1.4.0", 12, 3, 1, true));
  }

  #[test]
  fn refuses_what_it_cannot_trust() {
    let text = String::from_utf8(fixture("index/index.json")).unwrap();
    let newer = text.replacen("\"schema\":1", "\"schema\":2", 1);
    assert_eq!(parse_index(newer.as_bytes()).unwrap_err().code, ERR_SCHEMA);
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
      select_version(&my_addon.latest, parse_api(api), false, dep.as_ref()).map(|v| v.v.clone())
    };
    assert_eq!(pick("0.1.0", None).as_deref(), Some("1.1.0"));
    assert_eq!(pick("0.2.0", None).as_deref(), Some("2.0.0"));
    assert_eq!(pick("0.3.0", None), None);
    assert_eq!(pick("", None).as_deref(), Some("2.0.0"));
    assert_eq!(pick("0.2.0", Some("my_addon <2")), None);
  }

  #[test]
  fn reads_the_api_of_the_header() {
    let header = "/* Plugin API version. */\n#define GWP_API_VERSION_MAJOR 0u\n#define GWP_API_VERSION_MINOR 1u\n#define GWP_API_VERSION_PATCH 0u\n#define GWP_MAKE_VERSION(a) x\n";
    assert_eq!(parse_gwp_api_header(header).as_deref(), Some("0.1.0"));
    assert_eq!(parse_gwp_api_header("#define GWP_API_VERSION_MAJOR 1\n"), None);
    let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../xray-16/src/xrAddonHost/include/gwp/gwp_api.h");
    if let Ok(text) = std::fs::read_to_string(real) {
      assert!(parse_gwp_api_header(&text).is_some());
    }
  }
}
