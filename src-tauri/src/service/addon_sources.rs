//! Third-party catalogs of addons (plans/addons_api_support/11-catalog-distribution.md §7, stage K10): what a source is
//! (a GitHub organization by its name, or the HTTPS address of an `index.json`), the check before one is added, the
//! order the sources are loaded and combined in (§7.3: the official one first, then the order of the player), the
//! state of every source for the tab "Sources".
//!
//! The list of sources is global (`AppConfig.addon_sources`, §7.2); the official one is built in, never stored and
//! never removed. The id of a source is `source.id` of its index (`global-war-addons` is the official one's). What an
//! index may contain is checked by `addon_catalog::parse_index` (HTTPS templates, sha256 of every asset, the size, the
//! schema); a third-party index loses the ids of the official addons (`drop_spoofed`, §7.4), and the `revoked_sha256`
//! of the official source applies to it too.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::addon_catalog::{self as cat, CatalogIndex};
use super::addon_install::{self as inst, AResult, AddonError, AddonsContext, CatalogHttp, CatalogSet, InstalledView, LoadedCatalog};
use crate::configs::AppConfig::AddonSource;

/// The input is neither an organization name nor an `https://` address.
pub const ERR_SOURCE_INPUT: &str = "ADDONS_ERR_SOURCE_INPUT";
/// A source with this id or address is there already.
pub const ERR_SOURCE_EXISTS: &str = "ADDONS_ERR_SOURCE_EXISTS";
/// The index calls itself `global-war-addons` (the official source) or is the official address.
pub const ERR_SOURCE_RESERVED: &str = "ADDONS_ERR_SOURCE_RESERVED";
/// The index of a source calls itself by another id than when it was added: its addons are not shown (the markers of
/// the installed ones name the old id).
pub const ERR_SOURCE_MISMATCH: &str = "ADDONS_ERR_SOURCE_MISMATCH";
/// The official source cannot be removed, switched off or moved.
pub const ERR_SOURCE_OFFICIAL: &str = "ADDONS_ERR_SOURCE_OFFICIAL";
/// No source of this id.
pub const ERR_SOURCE_NOT_FOUND: &str = "ADDONS_ERR_SOURCE_NOT_FOUND";

/// The repo of the index of a GitHub organization and its file (§7.1: "the repo `index`, the file in its root").
const ORG_INDEX: &str = "https://raw.githubusercontent.com/{org}/index/{ref}/index.json";
/// `HEAD` — the default branch (raw accepts it: checked 2026-11-06); `main`, `master` — when it does not answer.
const ORG_REFS: [&str; 3] = ["HEAD", "main", "master"];
const MAX_URL_LEN: usize = 2048;

/// A GitHub login of an organization: letters, digits, single hyphens inside, up to 39 characters.
fn is_org_name(text: &str) -> bool {
  (1..=39).contains(&text.len())
    && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    && !text.starts_with('-')
    && !text.ends_with('-')
    && !text.contains("--")
}

/// The addresses of `index.json` the input of the player names (§7.1), in the order to try: an organization
/// (`Some-Org`, `github.com/Some-Org`, `https://github.com/Some-Org`) — its repo `index` on `HEAD`, `main`, `master`;
/// an `https://` address — itself. Plain HTTP and anything else — [`ERR_SOURCE_INPUT`].
pub fn candidate_urls(input: &str) -> AResult<Vec<String>> {
  let text = input.trim();
  if text.is_empty() || text.len() > MAX_URL_LEN || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
    return Err(AddonError::new(ERR_SOURCE_INPUT, text.to_string()));
  }
  let org = text
    .strip_prefix("https://")
    .unwrap_or(text)
    .strip_prefix("github.com/")
    .map(|rest| rest.trim_end_matches('/'))
    .unwrap_or(text);
  if is_org_name(org) {
    return Ok(ORG_REFS.iter().map(|r| ORG_INDEX.replace("{org}", org).replace("{ref}", r)).collect());
  }
  let lower = text.to_ascii_lowercase();
  if lower.starts_with("https://") && !text.contains('@') {
    // Parsed and written back as the client will see it: a host is required, no user part, an international host
    // in punycode (`xn--...`: a look-alike letter of another script is visible in the tab "Sources")
    if let Ok(url) = url::Url::parse(text) {
      if url.scheme() == "https" && url.host_str().is_some_and(|h| !h.is_empty()) && url.username().is_empty() && url.password().is_none() {
        return Ok(vec![url.to_string()]);
      }
    }
  }
  Err(AddonError::new(ERR_SOURCE_INPUT, text.to_string()))
}

/// An address as the client reads it (`url::Url`: the scheme and the host in lower case, an international host in
/// punycode, no default port, `.`/`..` of the path resolved); `None` — not an address.
fn normalized(url: &str) -> Option<String> {
  url::Url::parse(url.trim()).ok().map(|u| u.to_string())
}

/// The organization (in lower case: GitHub logins ignore the case) of an address of the index of a GitHub organization
/// as [`candidate_urls`] makes it: `https://raw.githubusercontent.com/<org>/index/<HEAD|main|master>/index.json`.
fn org_index_of(url: &str) -> Option<String> {
  let u = url::Url::parse(url.trim()).ok()?;
  if u.scheme() != "https" || u.host_str() != Some("raw.githubusercontent.com") || u.query().is_some() || u.port().is_some() {
    return None;
  }
  let parts: Vec<&str> = u.path_segments()?.collect();
  match parts.as_slice() {
    [org, "index", r, "index.json"] if is_org_name(org) && ORG_REFS.contains(r) => Some(org.to_ascii_lowercase()),
    _ => None,
  }
}

/// The address an addon was installed from (`catalog_url` of its marker) is the source of that id now (decision 61/1):
/// the same address after normalization, or the index of the same GitHub organization on another of `HEAD`, `main`,
/// `master` (the order of [`candidate_urls`] may land on another branch when the source is added again). A marker
/// without the address (installed before it was written) counts as the same: no regression for the old installs, the
/// address is written at the next successful operation (`addon_install::remember_catalog_urls`). Any other address —
/// the source "changed its address": its updates, rollback and repair need "Change the source".
pub fn same_source_url(marker_url: &str, current: &str) -> bool {
  let marker_url = marker_url.trim();
  if marker_url.is_empty() || marker_url == current.trim() {
    return true;
  }
  if let (Some(a), Some(b)) = (normalized(marker_url), normalized(current)) {
    if a == b {
      return true;
    }
  }
  matches!((org_index_of(marker_url), org_index_of(current)), (Some(a), Some(b)) if a == b)
}

/// A third-party source as stored may be loaded (the config is a file the player or another build may have edited):
/// its id is one an index may have (the schema) and not the official one's, its address is `https://`. Anything else
/// would let a source pass for the official one (the markers of its addons would name `global-war-addons`, which
/// `trust_of` takes for the official catalog) or be read over plain HTTP.
pub fn is_usable(source: &AddonSource) -> bool {
  cat::is_valid_source_id(&source.id) && source.id != cat::OFFICIAL_SOURCE_ID && cat::is_allowed_url(&source.url, false)
}

/// What a check of a new source found.
#[derive(Debug, Clone)]
pub struct Probe {
  pub url: String,
  /// The ids of the official addons the index lists: not shown (§7.4, `drop_spoofed`); `index` is without them.
  pub hidden: Vec<String>,
  pub index: CatalogIndex,
  /// The source did not answer: a saved copy (up to 7 days old) was read.
  pub stale: bool,
  pub fetched_at: Option<String>,
}

/// The check before a source is added (§7.1, §7.4): the first candidate address that answers must be an index this
/// launcher reads (`parse_index`: the schema, the size, HTTPS templates and mirrors, a sha256 for every asset,
/// `source.id`), not the official one, and not a source the player has already. An address that answers with a broken
/// index stops the search (it is the source, and it is broken). `first_party` — the official ids of the install (they
/// are taken off the index, [`Probe::hidden`]); `force` — read the index now, not the cached copy (the second step of
/// the add re-reads the copy the first step has just fetched).
pub async fn probe_source(http: &dyn CatalogHttp, input: &str, existing: &[AddonSource], official_url: &str, first_party: &[String], force: bool) -> AResult<Probe> {
  let mut last: Option<AddonError> = None;
  for url in candidate_urls(input)? {
    if url == official_url || url == cat::OFFICIAL_INDEX_URL {
      return Err(AddonError::new(ERR_SOURCE_RESERVED, url));
    }
    let fetched = match http.get_cached(&url, force, cat::MAX_INDEX_BYTES as u64).await {
      Ok(f) => f,
      Err(e) => {
        log::info!("addons: source {}: {:#}", url, e);
        last = Some(AddonError::new(inst::ERR_CATALOG_UNAVAILABLE, format!("{}: {:#}", url, e)));
        continue;
      }
    };
    let mut index = cat::parse_index(&fetched.bytes)?;
    let id = index.source.id.clone();
    if id == cat::OFFICIAL_SOURCE_ID {
      return Err(AddonError::new(ERR_SOURCE_RESERVED, format!("{}: source.id '{}'", url, id)));
    }
    if let Some(s) = taken_by(existing, &id, &url) {
      return Err(AddonError::new(ERR_SOURCE_EXISTS, format!("{} ({})", s.id, s.url)));
    }
    let hidden = index.drop_spoofed(first_party);
    return Ok(Probe { url, hidden, index, stale: fetched.stale, fetched_at: fetched.fetched_at });
  }
  Err(last.unwrap_or_else(|| AddonError::new(ERR_SOURCE_INPUT, input.trim().to_string())))
}

/// The source of the player that has this id or this address already (the same organization on another branch too).
pub fn taken_by<'a>(existing: &'a [AddonSource], id: &str, url: &str) -> Option<&'a AddonSource> {
  existing.iter().find(|s| s.id == id || (!s.url.trim().is_empty() && same_source_url(&s.url, url)))
}

/// The source has changed between the check and "Add" (decision 61/3): another address or id, an older index, or
/// the check is too old — check it again.
pub const ERR_SOURCE_CHANGED: &str = "ADDONS_ERR_SOURCE_CHANGED";
/// How long the result of a check may be added without checking again: the player reads it and ticks "I understand";
/// a check left open for longer may describe another index than the one that would be added.
pub const CHECK_VALID_SECS: i64 = 30 * 60;

/// A remark of a check (decision 61/3): `code` — `app.addons.sources.checkWarnings.<code>` of the view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceWarning {
  pub code: &'static str,
  pub detail: String,
}

/// What the player sees before a source is added (the first step, `addons_check_source`); "Add" sends back `id`,
/// `url`, `generated_at`, `checked_at`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCheck {
  pub id: String,
  /// `source.name` in the language of the launcher; `""` — the index has none (the view shows the id).
  pub name: String,
  /// The address of `index.json` that answered (for an organization — the branch it was found on).
  pub url: String,
  pub homepage: String,
  /// The addons it would show (the official ids it lists are not counted, [`Probe::hidden`]).
  pub addons: usize,
  pub generated_at: String,
  /// When this check was made (UTC, `YYYY-MM-DDTHH:MM:SSZ`).
  pub checked_at: String,
  pub warnings: Vec<SourceWarning>,
}

/// The result of a check as the view shows it, its remarks: a saved copy read (the source did not answer now), the
/// official ids it lists (not shown), no addons, no name, no time of the index (no protection against a rollback until
/// one comes) or a time far ahead of this computer's clock.
pub fn check_of(probe: &Probe, lang: &str, now: chrono::DateTime<chrono::Utc>) -> SourceCheck {
  let index = &probe.index;
  let mut warnings = Vec::new();
  if probe.stale {
    warnings.push(SourceWarning { code: "stale", detail: probe.fetched_at.clone().unwrap_or_default() });
  }
  if !probe.hidden.is_empty() {
    warnings.push(SourceWarning { code: "hidden", detail: probe.hidden.join(", ") });
  }
  if index.addons.is_empty() {
    warnings.push(SourceWarning { code: "empty", detail: String::new() });
  }
  if name_in(&index.source.name, lang).trim().is_empty() {
    warnings.push(SourceWarning { code: "noName", detail: String::new() });
  }
  match parse_time(&index.generated_at) {
    None => warnings.push(SourceWarning { code: "noDate", detail: index.generated_at.clone() }),
    Some(t) if t > now + chrono::Duration::hours(24) => warnings.push(SourceWarning { code: "future", detail: index.generated_at.clone() }),
    Some(_) => {}
  }
  SourceCheck {
    id: index.source.id.clone(),
    name: name_in(&index.source.name, lang),
    url: probe.url.clone(),
    homepage: Some(index.source.homepage.clone()).filter(|h| h.starts_with("https://")).unwrap_or_default(),
    addons: index.addons.len(),
    generated_at: index.generated_at.clone(),
    checked_at: now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    warnings,
  }
}

fn parse_time(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
  chrono::DateTime::parse_from_rfc3339(text.trim()).ok().map(|t| t.with_timezone(&chrono::Utc))
}

/// What the player saw and confirmed (the second step, "Add").
#[derive(Debug, Clone, Default)]
pub struct CheckedSource {
  pub id: String,
  pub url: String,
  pub generated_at: String,
  pub checked_at: String,
}

/// "Add" takes the source the player saw (decision 61/3): the index read again must be at the same address and call
/// itself the same id, must not be older than the one checked (a newer one — the catalog was rebuilt meanwhile — is
/// taken), and the check must be at most [`CHECK_VALID_SECS`] old (not from the future either). Otherwise
/// [`ERR_SOURCE_CHANGED`]: the view checks again and shows the new result.
pub fn confirm_checked(checked: &CheckedSource, probe: &Probe, now: chrono::DateTime<chrono::Utc>) -> AResult<()> {
  let changed = |why: String| Err(AddonError::new(ERR_SOURCE_CHANGED, why));
  if probe.url != checked.url {
    return changed(format!("the address is {} now, was {}", probe.url, checked.url));
  }
  if probe.index.source.id != checked.id {
    return changed(format!("{}: source.id '{}', was '{}'", probe.url, probe.index.source.id, checked.id));
  }
  let Some(at) = parse_time(&checked.checked_at) else {
    return changed(format!("no time of the check: '{}'", checked.checked_at));
  };
  let age = now.signed_duration_since(at).num_seconds();
  if !(-60..=CHECK_VALID_SECS).contains(&age) {
    return changed(format!("checked at {}, {} s ago", checked.checked_at, age));
  }
  if let (Some(was), Some(now_at)) = (parse_time(&checked.generated_at), parse_time(&probe.index.generated_at)) {
    if now_at < was {
      return changed(format!("the index is of {} now, was {}", probe.index.generated_at, checked.generated_at));
    }
  } else if checked.generated_at != probe.index.generated_at {
    return changed(format!("generated_at '{}', was '{}'", probe.index.generated_at, checked.generated_at));
  }
  Ok(())
}

/// The entry of a checked source, placed after the others.
pub fn new_source(existing: &[AddonSource], probe: &Probe) -> AddonSource {
  AddonSource {
    id: probe.index.source.id.clone(),
    url: probe.url.clone(),
    enabled: true,
    order: existing.iter().map(|s| s.order.saturating_add(1)).max().unwrap_or(0),
    added_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    name_cache: names_to_keep(&probe.index.source.name),
  }
}

/// `source.name` as kept in the config (`name_cache`): an index may be up to 20 MB, the config must not grow with it —
/// at most 16 languages, a name up to 128 characters.
pub fn names_to_keep(names: &BTreeMap<String, String>) -> BTreeMap<String, String> {
  names
    .iter()
    .filter(|(lang, _)| lang.len() <= 16)
    .take(16)
    .map(|(lang, name)| (lang.clone(), name.chars().take(128).collect()))
    .collect()
}

/// The third-party sources in the order of the player (`order`, then as stored).
pub fn ordered(configured: &[AddonSource]) -> Vec<AddonSource> {
  let mut list: Vec<(usize, AddonSource)> = configured.iter().cloned().enumerate().collect();
  list.sort_by_key(|(i, s)| (s.order, *i));
  list.into_iter().map(|(_, s)| s).collect()
}

/// Puts the third-party sources into the order of `ids` (the ids it does not name keep their place after them) and
/// numbers them again. The official id is ignored (it is always first).
pub fn reorder(configured: &mut [AddonSource], ids: &[String]) {
  let mut list = ordered(configured);
  list.sort_by_key(|s| ids.iter().position(|i| *i == s.id).unwrap_or(usize::MAX));
  for (n, s) in list.iter_mut().enumerate() {
    s.order = n as u32;
  }
  for (slot, s) in configured.iter_mut().zip(list) {
    *slot = s;
  }
}

/// A source to load: `(id, url, official)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRef {
  pub id: String,
  pub url: String,
  pub official: bool,
}

/// The enabled sources in the order of §7.3: the official one, then the third-party ones.
pub fn enabled_refs(official_url: &str, configured: &[AddonSource]) -> Vec<SourceRef> {
  std::iter::once(SourceRef { id: cat::OFFICIAL_SOURCE_ID.to_string(), url: official_url.to_string(), official: true })
    .chain(ordered(configured).into_iter().filter(|s| s.enabled).map(|s| SourceRef { id: s.id, url: s.url, official: false }))
    .collect()
}

/// The sources as loaded: the catalogs that loaded, in their order, and the error of every one that did not.
#[derive(Debug, Clone, Default)]
pub struct LoadedSources {
  pub set: CatalogSet,
  /// `(source id, error)`.
  pub errors: Vec<(String, AddonError)>,
  /// `revoked_sha256` and `revoked_ids` of the official source that apply now: of its index loaded now, else the last
  /// ones accepted ([`OFFICIAL_REVOKED_FILE`]) — the official one did not load (no network to it, a rollback refused),
  /// the lists still hold for every source (§7.4, E2).
  pub official_revoked: OfficialRevoked,
}

/// The revoked lists of the official source: archives (`revoked_sha256`, lower case) and ids (`revoked_ids`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialRevoked {
  #[serde(default)]
  pub sha256: Vec<String>,
  #[serde(default)]
  pub ids: Vec<String>,
}

impl OfficialRevoked {
  fn of(index: &cat::CatalogIndex) -> Self {
    OfficialRevoked {
      sha256: index.revoked_sha256.iter().map(|s| s.to_ascii_lowercase()).collect(),
      ids: index.revoked_ids.clone(),
    }
  }

  fn add(&mut self, other: &OfficialRevoked) {
    for sha in &other.sha256 {
      if !self.sha256.iter().any(|r| r.eq_ignore_ascii_case(sha)) {
        self.sha256.push(sha.to_ascii_lowercase());
      }
    }
    for id in &other.ids {
      if !self.ids.contains(id) {
        self.ids.push(id.clone());
      }
    }
  }

  pub fn is_empty(&self) -> bool {
    self.sha256.is_empty() && self.ids.is_empty()
  }
}

/// The revoked lists of the last official index accepted fresh from the network (the catalog cache, next to
/// `index_revisions.json`): what applies while the official source does not load (E2).
pub const OFFICIAL_REVOKED_FILE: &str = "official_revoked.json";

/// The lists of [`OFFICIAL_REVOKED_FILE`] (none, or it does not read: empty); entries that are no sha256 or no id go.
pub fn read_official_revoked(cache_dir: &std::path::Path) -> OfficialRevoked {
  let raw: OfficialRevoked = std::fs::read(cache_dir.join(OFFICIAL_REVOKED_FILE))
    .ok()
    .and_then(|b| serde_json::from_slice(&b).ok())
    .unwrap_or_default();
  OfficialRevoked {
    sha256: raw
      .sha256
      .into_iter()
      .map(|s| s.trim().to_ascii_lowercase())
      .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
      .collect(),
    ids: raw.ids.into_iter().filter(|id| cat::is_valid_id(id)).collect(),
  }
}

/// Keeps `lists` as [`OFFICIAL_REVOKED_FILE`] (a failure is logged: the lists loaded now still apply).
fn write_official_revoked(cache_dir: &std::path::Path, lists: &OfficialRevoked) {
  if read_official_revoked(cache_dir) == *lists {
    return;
  }
  let result = serde_json::to_vec_pretty(lists)
    .map_err(anyhow::Error::from)
    .and_then(|bytes| {
      std::fs::create_dir_all(cache_dir)?;
      crate::configs::atomic_write_bytes(cache_dir.join(OFFICIAL_REVOKED_FILE), &bytes)
    });
  if let Err(e) = result {
    log::warn!("addons: the revoked lists of the official catalog are not kept: {:#}", e);
  }
}

/// E2: the lists of the official source that apply — the ones of its index loaded now when it came from the network
/// (kept for later), else the kept ones together with what a stale copy says. `official` — the official catalog when
/// it loaded.
pub fn effective_official_revoked(cache_dir: &std::path::Path, official: Option<&inst::LoadedCatalog>) -> OfficialRevoked {
  match official {
    Some(c) if !c.stale => {
      let lists = OfficialRevoked::of(&c.index);
      // A local test catalog of `GW_CATALOG_INDEX_URL` stands in for the official one only while it is set: its lists
      // must not replace the kept lists of the real official catalog
      if !inst::local_dev_catalog(&c.url) {
        write_official_revoked(cache_dir, &lists);
      }
      lists
    }
    other => {
      let mut lists = read_official_revoked(cache_dir);
      if let Some(c) = other {
        lists.add(&OfficialRevoked::of(&c.index));
      }
      if other.is_none() && !lists.is_empty() {
        log::info!(
          "addons: the official catalog did not load, its last known revoked lists apply ({} sha256, {} ids)",
          lists.sha256.len(),
          lists.ids.len()
        );
      }
      lists
    }
  }
}

impl LoadedSources {
  pub fn error_of(&self, id: &str) -> Option<&AddonError> {
    self.errors.iter().find(|(s, _)| s == id).map(|(_, e)| e)
  }
}

/// Loads `refs` (each with the protection against a rollback of its own index, `load_catalog_checked`): a source that
/// fails is skipped with its error, the others still load. A third-party index whose `source.id` is not the id it was
/// added with is refused ([`ERR_SOURCE_MISMATCH`]); the `revoked_sha256` of the official source is added to every
/// third-party one (§7.4: a known malicious package is installed from nowhere).
pub async fn load_sources(http: &dyn CatalogHttp, ctx: &AddonsContext, refs: &[SourceRef], force: bool) -> LoadedSources {
  let mut out = LoadedSources::default();
  for r in refs {
    if !r.official {
      // An entry of the config no index could have produced, or a second source of one id: never loaded
      let stored = AddonSource { id: r.id.clone(), url: r.url.clone(), enabled: true, order: 0, added_at: String::new(), name_cache: BTreeMap::new() };
      let code = if !is_usable(&stored) {
        Some(ERR_SOURCE_INPUT)
      } else if out.set.catalogs.iter().any(|c| c.source_id() == r.id) || out.errors.iter().any(|(id, _)| *id == r.id) {
        Some(ERR_SOURCE_EXISTS)
      } else {
        None
      };
      if let Some(code) = code {
        log::warn!("addons: source '{}' ({}) of the config is not loaded: {}", r.id, r.url, code);
        out.errors.push((r.id.clone(), AddonError::new(code, format!("{} ({})", r.id, r.url))));
        continue;
      }
    }
    match inst::load_catalog_checked(http, ctx, &r.url, r.official, force).await {
      Ok(c) if !r.official && c.source_id() != r.id => {
        log::warn!("addons: source '{}' ({}) now calls itself '{}', not shown", r.id, r.url, c.source_id());
        out.errors.push((r.id.clone(), AddonError::new(ERR_SOURCE_MISMATCH, format!("{}: source.id '{}'", r.url, c.source_id()))));
      }
      Ok(c) => out.set.catalogs.push(c),
      Err(e) => {
        log::info!("addons: source '{}' did not load: {}", r.id, e);
        out.errors.push((r.id.clone(), e));
      }
    }
  }
  // Only when the official source was asked for (a call for one third-party source keeps the kept list as it is)
  let official_revoked = if refs.iter().any(|r| r.official) {
    effective_official_revoked(&ctx.catalog_cache_dir, out.set.catalogs.iter().find(|c| c.official))
  } else {
    read_official_revoked(&ctx.catalog_cache_dir)
  };
  for c in out.set.catalogs.iter_mut().filter(|c| !c.official) {
    for sha in &official_revoked.sha256 {
      if !c.index.revoked_sha256.iter().any(|r| r.eq_ignore_ascii_case(sha)) {
        c.index.revoked_sha256.push(sha.clone());
      }
    }
    for id in &official_revoked.ids {
      if !c.index.revoked_ids.contains(id) {
        c.index.revoked_ids.push(id.clone());
      }
    }
  }
  out.official_revoked = official_revoked;
  out
}

/// `name_cache` of the loaded third-party sources brought up to date; `true` — something changed (save the config).
pub fn refresh_name_cache(configured: &mut [AddonSource], set: &CatalogSet) -> bool {
  let mut changed = false;
  for s in configured.iter_mut() {
    if let Some(c) = set.catalogs.iter().find(|c| !c.official && c.source_id() == s.id && c.url == s.url) {
      let names = names_to_keep(&c.index.source.name);
      if !names.is_empty() && names != s.name_cache {
        s.name_cache = names;
        changed = true;
      }
    }
  }
  changed
}

/// A source for the tab "Sources" (§9): the official one first, then the third-party ones in their order.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceView {
  pub id: String,
  /// `source.name` in the language of the launcher (the cached one when it did not load); `""` — none (the view shows
  /// its own name of the official catalog, or the id).
  pub name: String,
  pub url: String,
  pub homepage: String,
  pub official: bool,
  pub enabled: bool,
  pub added_at: String,
  /// Loaded now (its addons are in the catalog).
  pub loaded: bool,
  pub addons: usize,
  pub generated_at: Option<String>,
  /// When its index was fetched or revalidated last.
  pub fetched_at: Option<String>,
  /// Unreachable: a copy up to 7 days old is shown (§7.2).
  pub stale: bool,
  pub error: Option<AddonError>,
  /// The newest `generated_at` accepted from it (the protection against a rollback, decision 59/2); `None` — none yet.
  pub protected_at: Option<String>,
}

fn name_in(map: &BTreeMap<String, String>, lang: &str) -> String {
  cat::pick_lang(map, lang, "ru").unwrap_or_default().to_string()
}

fn view_of(id: &str, url: &str, official: bool, enabled: bool, added_at: &str, cached: &BTreeMap<String, String>, loaded: &LoadedSources, revisions: &Path, lang: &str) -> SourceView {
  let catalog: Option<&LoadedCatalog> = loaded.set.catalogs.iter().find(|c| c.official == official && c.url == url && (official || c.source_id() == id));
  SourceView {
    id: id.to_string(),
    name: catalog.map(|c| name_in(&c.index.source.name, lang)).filter(|n| !n.is_empty()).unwrap_or_else(|| name_in(cached, lang)),
    url: url.to_string(),
    homepage: catalog.map(|c| c.index.source.homepage.clone()).filter(|h| h.starts_with("https://")).unwrap_or_default(),
    official,
    enabled,
    added_at: added_at.to_string(),
    loaded: catalog.is_some(),
    addons: catalog.map(|c| c.index.addons.len()).unwrap_or(0),
    generated_at: catalog.map(|c| c.index.generated_at.clone()).filter(|g| !g.is_empty()),
    fetched_at: catalog.and_then(|c| c.fetched_at.clone()),
    stale: catalog.is_some_and(|c| c.stale),
    error: if enabled { loaded.error_of(id).cloned() } else { None },
    protected_at: inst::accepted_revision(revisions, url),
  }
}

/// Every source with its state, the official one first.
pub fn source_views(official_url: &str, configured: &[AddonSource], loaded: &LoadedSources, revisions: &Path, lang: &str) -> Vec<SourceView> {
  let none = BTreeMap::new();
  std::iter::once(view_of(cat::OFFICIAL_SOURCE_ID, official_url, true, true, "", &none, loaded, revisions, lang))
    .chain(
      ordered(configured)
        .iter()
        .map(|s| view_of(&s.id, &s.url, false, s.enabled, &s.added_at, &s.name_cache, loaded, revisions, lang)),
    )
    .collect()
}

/// `source_state` of the installed addons of a catalog whose source is not loaded now (§7.3: "source removed", no
/// updates; switched off — the same, reversible).
pub fn mark_source_states(installed: &mut [InstalledView], configured: &[AddonSource], loaded: &LoadedSources) {
  for a in installed.iter_mut().filter(|a| a.source.as_deref() == Some(inst::SOURCE_INDEX)) {
    let Some(source) = a.catalog.clone() else { continue };
    if loaded.set.catalogs.iter().any(|c| c.source_id() == source) {
      continue;
    }
    a.source_state = Some(
      if source == cat::OFFICIAL_SOURCE_ID {
        "unavailable"
      } else {
        match configured.iter().find(|s| s.id == source) {
          None => "removed",
          Some(s) if !s.enabled => "disabled",
          Some(_) => "unavailable",
        }
      }
      .to_string(),
    );
  }
}

/// An entry of the config's `addon_sources` this build cannot read (decision 61/2), kept raw in
/// `addon_sources_broken`: the tab "Sources" shows it with its error and can remove it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokenSourceView {
  /// Its place in `addon_sources_broken` (`addons_remove_broken_source`).
  pub index: usize,
  /// The entry as JSON, cut to [`MAX_BROKEN_SHOWN`] characters.
  pub raw: String,
  pub error: String,
}

/// How much of a broken entry the tab shows (the whole entry stays in the config).
pub const MAX_BROKEN_SHOWN: usize = 300;

pub fn broken_views(broken: &[serde_json::Value]) -> Vec<BrokenSourceView> {
  broken
    .iter()
    .enumerate()
    .map(|(index, value)| {
      let text = value.to_string();
      let mut raw: String = text.chars().take(MAX_BROKEN_SHOWN).collect();
      if raw.len() < text.len() {
        raw.push('…');
      }
      let error = serde_json::from_value::<AddonSource>(value.clone()).err().map(|e| e.to_string()).unwrap_or_default();
      BrokenSourceView { index, raw, error }
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn source(id: &str, order: u32, enabled: bool) -> AddonSource {
    AddonSource {
      id: id.into(),
      url: format!("https://example.org/{}/index.json", id),
      enabled,
      order,
      added_at: String::new(),
      name_cache: BTreeMap::new(),
    }
  }

  #[test]
  fn what_the_player_may_type() {
    let org = candidate_urls(" Some-Org ").unwrap();
    assert_eq!(
      org,
      [
        "https://raw.githubusercontent.com/Some-Org/index/HEAD/index.json",
        "https://raw.githubusercontent.com/Some-Org/index/main/index.json",
        "https://raw.githubusercontent.com/Some-Org/index/master/index.json",
      ]
    );
    assert_eq!(candidate_urls("https://github.com/Some-Org/").unwrap(), org);
    assert_eq!(candidate_urls("github.com/Some-Org").unwrap(), org);
    assert_eq!(candidate_urls("https://gitlab.com/a/b/-/raw/main/index.json").unwrap(), ["https://gitlab.com/a/b/-/raw/main/index.json"]);
    for bad in ["", "http://example.org/index.json", "-org", "a--b", "ftp://x/index.json", "https://", "my org", "https://user@evil/x.json", "file:///c:/index.json"] {
      assert_eq!(candidate_urls(bad).unwrap_err().code, ERR_SOURCE_INPUT, "{}", bad);
    }
  }

  #[test]
  fn an_address_is_kept_as_the_client_reads_it() {
    // The host in lower case, an international one in punycode (a look-alike letter is visible)
    assert_eq!(candidate_urls("HTTPS://Example.ORG/x/index.json").unwrap(), ["https://example.org/x/index.json"]);
    let idn = candidate_urls("https://\u{0435}xample.org/index.json").unwrap();
    assert!(idn[0].starts_with("https://xn--"), "{:?}", idn);
    for bad in ["https://:443/index.json", "https://[::1/index.json"] {
      assert_eq!(candidate_urls(bad).unwrap_err().code, ERR_SOURCE_INPUT, "{}", bad);
    }
  }

  #[test]
  fn a_stored_source_that_is_not_loaded() {
    assert!(is_usable(&source("other-org", 0, true)));
    let mut official = source(cat::OFFICIAL_SOURCE_ID, 0, true);
    assert!(!is_usable(&official), "the id of the official one");
    official.id = "Bad_Id".into();
    assert!(!is_usable(&official), "not an id of the schema");
    let mut plain = source("plain", 0, true);
    plain.url = "http://example.org/index.json".into();
    assert!(!is_usable(&plain), "plain HTTP");
  }

  #[test]
  fn the_address_an_addon_was_installed_from() {
    let main = "https://raw.githubusercontent.com/Some-Org/index/main/index.json";
    // An old marker without it; the same address; the same after normalization
    assert!(same_source_url("", main));
    assert!(same_source_url(main, main));
    assert!(same_source_url("HTTPS://Example.ORG:443/a/../x/index.json", "https://example.org/x/index.json"));
    // The same organization on HEAD / main / master, its name in another case
    assert!(same_source_url("https://raw.githubusercontent.com/some-org/index/HEAD/index.json", main));
    assert!(same_source_url(main, "https://raw.githubusercontent.com/Some-Org/index/master/index.json"));
    // Anything else is another source
    for other in [
      "https://raw.githubusercontent.com/Other-Org/index/main/index.json",
      "https://raw.githubusercontent.com/Some-Org/index/dev/index.json",
      "https://raw.githubusercontent.com/Some-Org/catalog/main/index.json",
      "https://example.org/Some-Org/index.json",
      "https://raw.githubusercontent.com/Some-Org/index/main/index.json?x=1",
      "http://raw.githubusercontent.com/Some-Org/index/main/index.json",
      // No prefix, encoding or traversal tricks: another organization, or not the exact path of an organization
      "https://raw.githubusercontent.com/Some-Org-evil/index/main/index.json",
      "https://raw.githubusercontent.com/Some-Org%2Findex/main/index.json",
      "https://raw.githubusercontent.com/Some%2DOrg/index/main/index.json",
      "https://raw.githubusercontent.com/Some-Org/index/main/../../../Evil/index/main/index.json",
      "https://raw.githubusercontent.com/Some-Org/index/main/index.json/",
      "https://raw.githubusercontent.com.evil.org/Some-Org/index/main/index.json",
      "https://raw.githubusercontent.com:8443/Some-Org/index/main/index.json",
    ] {
      assert!(!same_source_url(other, main), "{}", other);
      assert!(!same_source_url(main, other), "{}", other);
    }
    let taken = [source("some-org", 0, true)];
    let mut by_url = taken.clone();
    by_url[0].url = main.into();
    assert!(taken_by(&taken, "some-org", "https://x.org/index.json").is_some());
    assert!(taken_by(&by_url, "new-id", "https://raw.githubusercontent.com/Some-Org/index/HEAD/index.json").is_some());
    assert!(taken_by(&by_url, "new-id", "https://x.org/index.json").is_none());
  }

  #[test]
  fn the_names_kept_in_the_config_are_capped() {
    let mut names: BTreeMap<String, String> = (0..40).map(|i| (format!("l{:02}", i), "n".repeat(1000))).collect();
    names.insert("x".repeat(100), "long key".into());
    let kept = names_to_keep(&names);
    assert_eq!(kept.len(), 16);
    assert!(kept.values().all(|n| n.chars().count() == 128) && kept.keys().all(|k| k.len() <= 16));
  }

  #[test]
  fn the_order_of_the_sources() {
    let mut list = vec![source("b", 1, true), source("a", 0, true), source("c", 2, false)];
    let refs = enabled_refs("https://official/index.json", &list);
    let ids: Vec<&str> = refs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [cat::OFFICIAL_SOURCE_ID, "a", "b"]);
    assert!(refs[0].official && !refs[1].official);
    reorder(&mut list, &["c".into(), "b".into(), cat::OFFICIAL_SOURCE_ID.into()]);
    let ids: Vec<(String, u32)> = ordered(&list).into_iter().map(|s| (s.id, s.order)).collect();
    assert_eq!(ids, [("c".to_string(), 0), ("b".to_string(), 1), ("a".to_string(), 2)]);
  }
}
