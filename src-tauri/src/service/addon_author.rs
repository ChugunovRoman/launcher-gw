//! The author mode of the catalog, the local check (plans/addons_api_support/11-catalog-distribution.md §9 "Режим
//! автора", R18, stage K8): the working folder of an addon (`addon.ltx`, `gamedata/` ...) and, when there is one, the
//! card of its repo (`catalog/`) are checked before they are packed and published.
//!
//! The rules are a Rust port of the catalog validator (`catalog/validator/gwcat`): `manifest.py` (addon.ltx),
//! `package.py` (`_check_name`, `check_layout`), `catalog_meta.py` + `images.py` (catalog/), `limits.py`. The codes of
//! the findings are the codes of the validator, so the report of the CI and of the launcher read the same. Not ported:
//! the Lua scanner (`[capabilities]`), the references between addons, the base replacements and the delta — they
//! need the snapshot of the base; the CI of the index (and `release.yml` of the repo) checks them after the upload.
//!
//! Packing — `addon_author_pack`, the GitHub release — `addon_author_publish`, the commands —
//! `handlers/addon_author.rs`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use serde::Serialize;

use super::addon_catalog as cat;

// ---------------------------------------------------------------------------------------------------------------------
// Limits (catalog/validator/gwcat/limits.py)

pub const KIB: u64 = 1024;
pub const MIB: u64 = 1024 * KIB;
pub const GIB: u64 = 1024 * MIB;
/// A release asset of GitHub is "under 2 GiB" (11 §3.4, R9).
pub const PART_MAX_BYTES: u64 = 2 * GIB - 1;
pub const MANIFEST_MAX_BYTES: u64 = 64 * KIB;
pub const ICON_SIDE: u32 = 256;
pub const ICON_MAX_BYTES: u64 = 256 * KIB;
pub const ICON_NAME: &str = "icon.webp";
pub const LEGACY_ICON_NAME: &str = "icon.png";
pub const SCREENSHOTS_MAX: usize = 10;
pub const SCREENSHOT_MAX_SIDE: u32 = 1920;
pub const SCREENSHOT_MAX_BYTES: u64 = MIB;
pub const DESCRIPTION_MAX_BYTES: u64 = 64 * KIB;
pub const NAME_MAX_CHARS: usize = 80;
pub const SUMMARY_MAX_CHARS: usize = 200;
pub const TAGS_MAX: usize = 10;
pub const AUTHORS_MAX_CHARS: usize = 300;
/// A path of the package longer than this may not fit MAX_PATH inside the game folder (a warning).
const LONG_PATH_CHARS: usize = 200;

/// `[addon] type` (manifest.py `TYPES`).
pub const TYPES: [&str; 9] = ["content", "graphics", "audio", "script", "ui", "localization", "library", "location", "total_conversion"];
const KNOWN_ADDON_KEYS: [&str; 10] = ["id", "version", "type", "depends", "conflicts", "load_after", "patches", "game_version", "api_min", "game"];
const KNOWN_SECTIONS: [&str; 8] = ["addon", "plugin", "lua", "private", "location", "slots_declare", "capabilities", "overrides"];
const KNOWN_CAPS: [&str; 3] = ["ffi", "fs_write", "os_exec"];
/// Executables, libraries and OS scripts (package.py `EXEC_EXT`).
const EXEC_EXT: [&str; 12] = [".exe", ".dll", ".bat", ".cmd", ".ps1", ".sh", ".vbs", ".so", ".dylib", ".com", ".scr", ".msi"];
const TOP_DOCS: [&str; 6] = ["readme", "license", "licence", "changelog", "copying", "authors"];
const DEFAULT_LICENSE: &str = "CC-BY-NC-4.0";
/// Names of the service repos of a catalog (gwcat/indexcfg.py `SERVICE_IDS`): never an addon id.
use super::addon_catalog::SERVICE_IDS;
/// `catalog/index/reserved_ids.ltx` of the community catalog (`[reserved]`, `[prefixes]`): its CI refuses these ids;
/// the official addons take them (11 R13, §7.4), so here they are a warning.
const RESERVED_IDS: [&str; 7] = ["gw_eoc", "gw_npc", "gw_release", "gw_native", "addons", "global_war", "globalwar"];

/// Things of a repo checkout that never go into the package: the author may keep the working folder and the repo of
/// the addon in one folder (11 §3.1), the package is the folder without them. `.gw_merge/` is written by the launcher
/// (15 §2.3), `pack` of the validator leaves it out as well. `.gw_addon.json` is the marker of the launcher
/// (`addon_install::MARKER_FILE`): a folder the launcher installed or made (a patch of the conflict editor) has one, the
/// launcher keeps it there (the editor saves the patch again only with it), so the package goes without it — the
/// launcher of the player writes its own on install (review G2). `.git` as a file is the gitdir pointer of a git
/// worktree or a submodule checkout. `.vscode`, `.idea` (an editor opened on the folder by the workshop),
/// `desktop.ini`, `Thumbs.db` (written by Windows Explorer) are never a part of an addon either. Compared in lower case.
pub const EXCLUDED_DIRS: [&str; 6] = [".git", ".github", "catalog", ".gw_merge", ".vscode", ".idea"];
/// `bump.sh` — the release helper of the author (catalog/template/bump.sh): an OS script, never a part of the package.
/// `AGENTS.md` — the development guide of the addon (agents and people) next to addon.ltx: a document of the repo, not
/// a file of the addon.
pub const EXCLUDED_FILES: [&str; 9] =
  [".gitignore", ".gitattributes", ".gitmodules", crate::service::addon_install::MARKER_FILE, ".git", "desktop.ini", "thumbs.db", "bump.sh", "agents.md"];

// ---------------------------------------------------------------------------------------------------------------------
// Findings

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
  Error,
  Warning,
  Note,
}

/// One finding of the check: the code of the validator (the frontend localizes `app.addonAuthor.codes.<code>`), the
/// details in English (shown as they are), the file it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
  pub level: Level,
  pub code: String,
  pub message: String,
  pub path: String,
}

#[derive(Debug, Default, Clone)]
pub struct Findings(pub Vec<Finding>);

impl Findings {
  fn add(&mut self, level: Level, code: &str, message: impl Into<String>, path: impl Into<String>) {
    self.0.push(Finding { level, code: code.to_string(), message: message.into(), path: path.into() });
  }
  pub fn error(&mut self, code: &str, message: impl Into<String>, path: impl Into<String>) {
    self.add(Level::Error, code, message, path);
  }
  pub fn warning(&mut self, code: &str, message: impl Into<String>, path: impl Into<String>) {
    self.add(Level::Warning, code, message, path);
  }
  pub fn note(&mut self, code: &str, message: impl Into<String>, path: impl Into<String>) {
    self.add(Level::Note, code, message, path);
  }
  pub fn errors(&self) -> usize {
    self.0.iter().filter(|f| f.level == Level::Error).count()
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The strict LTX of addon.ltx and catalog.ltx (gwcat/ltx.py `parse`, the engine's ParseSimpleIni)

#[derive(Debug, Default, Clone)]
pub struct Ltx {
  /// (section name in lower case, [(key, value)]) in file order; a repeated section is merged.
  sections: Vec<(String, Vec<(String, String)>)>,
}

fn trim_ltx(text: &str) -> &str {
  text.trim_matches([' ', '\t', '\r', '\n'])
}

/// Where a comment starts. `url_safe` (catalog.ltx, not read by the engine): `//` opens a comment only at the start of
/// the line or after a blank, so `https://...` survives; the engine (addon.ltx) cuts at every `//`.
fn comment_at(line: &str, url_safe: bool) -> Option<usize> {
  let semicolon = line.find(';');
  let mut slashes = line.find("//");
  if url_safe {
    while let Some(pos) = slashes {
      if pos == 0 || matches!(line.as_bytes()[pos - 1], b' ' | b'\t') {
        break;
      }
      slashes = line[pos + 2..].find("//").map(|p| p + pos + 2);
    }
  }
  match (semicolon, slashes) {
    (Some(a), Some(b)) => Some(a.min(b)),
    (a, b) => a.or(b),
  }
}

impl Ltx {
  pub fn parse(text: &str, url_safe: bool) -> Result<Ltx, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut ini = Ltx::default();
    let mut current: Option<usize> = None;
    for (index, raw) in text.split('\n').enumerate() {
      let line_no = index + 1;
      let line = match comment_at(raw, url_safe) {
        Some(cut) => &raw[..cut],
        None => raw,
      };
      let line = trim_ltx(line);
      if line.is_empty() {
        continue;
      }
      if let Some(rest) = line.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
          return Err(format!("section header without ']' (line {})", line_no));
        };
        if !trim_ltx(&rest[close + 1..]).is_empty() {
          return Err(format!("unexpected text after section header (inheritance is not supported) (line {})", line_no));
        }
        let name = trim_ltx(&rest[..close]).to_lowercase();
        if name.is_empty() {
          return Err(format!("empty section name (line {})", line_no));
        }
        current = Some(match ini.sections.iter().position(|(n, _)| *n == name) {
          Some(i) => i,
          None => {
            ini.sections.push((name, Vec::new()));
            ini.sections.len() - 1
          }
        });
        continue;
      }
      if line.starts_with('#') {
        return Err(format!("directives such as #include are not supported (line {})", line_no));
      }
      let Some(section) = current else {
        return Err(format!("value outside of any section (line {})", line_no));
      };
      let (key, mut value) = match line.find('=') {
        Some(eq) => (trim_ltx(&line[..eq]), trim_ltx(&line[eq + 1..])),
        None => (line, ""),
      };
      if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        value = &value[1..value.len() - 1];
      }
      if key.is_empty() {
        return Err(format!("empty key (line {})", line_no));
      }
      ini.sections[section].1.push((key.to_string(), value.to_string()));
    }
    Ok(ini)
  }

  fn lines(&self, section: &str) -> Option<&Vec<(String, String)>> {
    let section = section.to_lowercase();
    self.sections.iter().find(|(n, _)| *n == section).map(|(_, l)| l)
  }

  pub fn has_section(&self, section: &str) -> bool {
    self.lines(section).is_some()
  }

  pub fn names(&self) -> impl Iterator<Item = &str> {
    self.sections.iter().map(|(n, _)| n.as_str())
  }

  /// The first non-empty value of `key` (any case); `None` when absent or empty — as SimpleIni::get.
  pub fn get(&self, section: &str, key: &str) -> Option<&str> {
    self.lines(section)?.iter().find(|(k, v)| k.eq_ignore_ascii_case(key) && !v.is_empty()).map(|(_, v)| v.as_str())
  }

  pub fn has_key(&self, section: &str, key: &str) -> bool {
    self.lines(section).is_some_and(|l| l.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)))
  }

  pub fn items(&self, section: &str) -> Vec<(&str, &str)> {
    self.lines(section).map(|l| l.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()).unwrap_or_default()
  }

  fn get_bool(&self, section: &str, key: &str) -> bool {
    self.get(section, key).is_some_and(|v| matches!(v.to_lowercase().as_str(), "true" | "on" | "yes" | "1"))
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Versions (gwcat/ltx.py `read_version`, `parse_version`, `parse_api_version`)

fn read_version(text: &[u8], mut pos: usize, min_parts: usize) -> Option<([u32; 3], usize)> {
  let mut parts = [0u32; 3];
  let mut count = 0;
  while count < 3 {
    let start = pos;
    while pos < text.len() && text[pos].is_ascii_digit() {
      pos += 1;
    }
    let digits = pos - start;
    if digits == 0 || digits > 9 {
      return None;
    }
    parts[count] = std::str::from_utf8(&text[start..pos]).ok()?.parse().ok()?;
    count += 1;
    if count == 3 || pos >= text.len() || text[pos] != b'.' {
      break;
    }
    pos += 1;
  }
  (count >= min_parts).then_some((parts, pos))
}

/// `[addon] version`: exactly MAJOR.MINOR.PATCH (the engine's ParseAddonVersion).
pub fn parse_version(text: &str) -> Option<[u32; 3]> {
  let (v, pos) = read_version(text.as_bytes(), 0, 3)?;
  (pos == text.len()).then_some(v)
}

/// `api_min`: MAJOR.MINOR.PATCH within GWP_MAKE_VERSION (MAJOR, MINOR <= 1023, PATCH <= 4095).
pub fn parse_api_version(text: &str) -> Option<[u32; 3]> {
  parse_version(text).filter(|v| v[0] <= 0x3FF && v[1] <= 0x3FF && v[2] <= 0xFFF)
}

pub fn version_str(v: [u32; 3]) -> String {
  format!("{}.{}.{}", v[0], v[1], v[2])
}

/// The tag of a release of a version (11 §3.4): `v<MAJOR.MINOR.PATCH>`.
pub fn tag_of(version: &str) -> String {
  format!("v{}", version)
}

fn is_id(text: &str) -> bool {
  cat::is_valid_id(text)
}

/// A free comma list (tags, authors, maintainers): trimmed, empty items dropped.
fn split_list(value: Option<&str>) -> Vec<String> {
  value.unwrap_or("").split(',').map(trim_ltx).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// load_after / patches: (ids, bad items).
fn parse_id_list(value: Option<&str>) -> (Vec<String>, Vec<String>) {
  let (mut ids, mut bad) = (Vec::new(), Vec::new());
  for item in value.unwrap_or("").split(',').map(trim_ltx).filter(|s| !s.is_empty()) {
    if is_id(item) {
      if !ids.iter().any(|i| i == item) {
        ids.push(item.to_string());
      }
    } else {
      bad.push(item.to_string());
    }
  }
  (ids, bad)
}

// ---------------------------------------------------------------------------------------------------------------------
// addon.ltx (gwcat/manifest.py `check_manifest`)

/// A slot folder of `[slot.<id>] files` (posix, without a trailing '/').
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotFiles {
  pub slot: String,
  pub files: String,
}

/// What the author mode needs of addon.ltx.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSummary {
  pub id: String,
  /// Empty when the version is missing or not MAJOR.MINOR.PATCH (an error then).
  pub version: String,
  pub type_name: String,
  pub api_min: String,
  pub depends: String,
  pub has_plugin: bool,
  pub lua_entry: String,
  pub caps: Vec<String>,
  #[serde(skip)]
  pub slots: Vec<SlotFiles>,
  #[serde(skip)]
  pub patches: bool,
  /// `[lua]` / `[plugin]` (empty — content only): the code that needs `api_min` (decision 63).
  #[serde(skip)]
  pub code_sections: String,
  /// `[addon] api_min` is written but not a version (`manifest_bad_api_min` said it).
  #[serde(skip)]
  pub api_min_bad: bool,
}

/// `[lua]` / `[plugin]` / `[lua] and [plugin]` when the manifest declares code, "" — content only (the validator's
/// `has_code_sections`, catalog/validator/gwcat/manifest.py).
fn code_sections(ini: &Ltx) -> String {
  ["lua", "plugin"].iter().filter(|s| ini.has_section(s)).map(|s| format!("[{}]", s)).collect::<Vec<_>>().join(" and ")
}

pub fn check_manifest(data: &[u8], f: &mut Findings, expect_id: Option<&str>) -> Option<ManifestSummary> {
  const PATH: &str = "addon.ltx";
  if data.len() as u64 > MANIFEST_MAX_BYTES {
    f.error("manifest_too_large", format!("{} bytes, at most {}", data.len(), MANIFEST_MAX_BYTES), PATH);
    return None;
  }
  if data.starts_with(b"\xEF\xBB\xBF") {
    f.warning("manifest_bom", "addon.ltx starts with a BOM: the engine takes it, write UTF-8 without BOM", PATH);
  }
  let text = match std::str::from_utf8(data) {
    Ok(t) => t,
    Err(e) => {
      f.error("manifest_syntax", format!("manifest syntax error: addon.ltx is not UTF-8 ({})", e), PATH);
      return None;
    }
  };
  let ini = match Ltx::parse(text, false) {
    Ok(ini) => ini,
    Err(e) => {
      f.error("manifest_syntax", format!("manifest syntax error: {}", e), PATH);
      return None;
    }
  };
  let Some(id) = ini.get("addon", "id") else {
    f.error("manifest_no_id", "manifest has no [addon] id", PATH);
    return None;
  };
  if !is_id(id) {
    f.error("manifest_bad_id", format!("invalid [addon] id '{}' (allowed: a-z 0-9 _ , up to 64 chars)", id), PATH);
    return None;
  }
  let mut m = ManifestSummary { id: id.to_string(), ..Default::default() };
  if let Some(expect) = expect_id.filter(|e| *e != id) {
    f.error("manifest_id_mismatch", format!("[addon] id = {}, the repo is {} (id = repo name, 11 R7)", id, expect), PATH);
  }
  if SERVICE_IDS.contains(&id) {
    f.error("manifest_reserved_id", format!("id '{}' is reserved (a service repo of the catalog)", id), PATH);
  } else if RESERVED_IDS.contains(&id) || id.starts_with(cat::FIRST_PARTY_PREFIX) {
    f.warning(
      "manifest_reserved_id",
      format!("id '{}' is reserved for the official addons: the CI of the community catalog refuses it", id),
      PATH,
    );
  }

  match ini.get("addon", "version") {
    None => f.error("manifest_no_version", "[addon] version is required by the catalog (MAJOR.MINOR.PATCH)", PATH),
    Some(v) => match parse_version(v) {
      None => f.error("manifest_bad_version", format!("[addon] version '{}' is not MAJOR.MINOR.PATCH (numbers)", v), PATH),
      Some(parsed) if version_str(parsed) != v => f.error(
        "manifest_bad_version",
        format!("[addon] version '{}': write it without leading zeros ({})", v, version_str(parsed)),
        PATH,
      ),
      Some(_) => m.version = v.to_string(),
    },
  }

  match ini.get("addon", "type") {
    None => f.error("manifest_no_type", format!("manifest has no [addon] type (allowed: {})", TYPES.join(", ")), PATH),
    Some(t) if !TYPES.contains(&t.to_lowercase().as_str()) => {
      f.error("manifest_unknown_type", format!("unknown [addon] type '{}' (known: {})", t, TYPES.join(", ")), PATH)
    }
    Some(t) => {
      if t != t.to_lowercase() {
        f.warning("manifest_type_case", format!("write [addon] type in lower case: {}", t.to_lowercase()), PATH);
      }
      m.type_name = t.to_lowercase();
      if m.type_name == "total_conversion" {
        f.warning("manifest_total_conversion", "type total_conversion is reserved for v2+ (00 section 2.1)", PATH);
      }
    }
  }

  match cat::parse_depends(ini.get("addon", "depends").unwrap_or("")) {
    Ok(deps) => {
      if deps.iter().any(|d| d.id == m.id) {
        f.error("manifest_self_depends", "[addon] depends names the addon itself", PATH);
      }
      m.depends = deps.iter().map(|d| d.text.clone()).collect::<Vec<_>>().join(", ");
    }
    Err(e) => f.error("manifest_bad_depends", format!("invalid [addon] depends: {}", e), PATH),
  }
  if let Err(e) = cat::parse_depends(ini.get("addon", "conflicts").unwrap_or("")) {
    f.error("manifest_bad_conflicts", format!("invalid [addon] conflicts (the syntax of depends): {}", e), PATH);
  }
  for key in ["load_after", "patches"] {
    let (ids, bad) = parse_id_list(ini.get("addon", key));
    for item in bad {
      f.error(&format!("manifest_bad_{}", key), format!("[addon] {} '{}' is not an addon id", key, item), PATH);
    }
    if ids.iter().any(|i| *i == m.id) {
      f.error(&format!("manifest_self_{}", key), format!("[addon] {} names the addon itself", key), PATH);
    }
    if key == "patches" {
      m.patches = ids.iter().any(|i| *i != m.id);
    }
  }
  if ini.has_key("addon", "game_version") && ini.get("addon", "game_version").is_none() {
    f.warning("manifest_empty_game_version", "[addon] game_version is empty: not set", PATH);
  }

  // api_min is needed only by the code (decision 63, as the validator): [lua] / [plugin] here, the scripts of a package
  // of content in check_layout; a package of content only gets no warning
  m.code_sections = code_sections(&ini);
  let code = m.code_sections.clone();
  match ini.get("addon", "api_min") {
    None if !code.is_empty() => f.warning(
      "manifest_no_api_min",
      format!("[addon] api_min is not set: the addon has {}, write the Addons API version it is made for (11 section 6)", code),
      PATH,
    ),
    None => {}
    Some(api) => match parse_api_version(api) {
      None => {
        m.api_min_bad = true;
        f.error(
          "manifest_bad_api_min",
          format!("[addon] api_min '{}' is not MAJOR.MINOR.PATCH (MAJOR, MINOR <= 1023, PATCH <= 4095)", api),
          PATH,
        )
      }
      Some([0, 0, 0]) if !code.is_empty() => f.warning(
        "manifest_no_api_min",
        format!("[addon] api_min = {} is the same as not set: the addon has {}, write the Addons API version it is made for (11 section 6)", api, code),
        PATH,
      ),
      Some([0, 0, 0]) => {}
      Some(_) => m.api_min = api.to_string(),
    },
  }
  // [addon] game (plans/addon_game_compat/plan.md, as the validator): the releases of the game the addon is made for;
  // the launcher does not install an addon of the catalog without it
  match ini.get("addon", "game") {
    None => {
      if ini.has_key("addon", "game") {
        f.warning("manifest_empty_game", "[addon] game is empty: not set", PATH);
      }
      f.warning(
        "manifest_no_game",
        "[addon] game is not set: the launcher does not install an addon without [addon] game, write the game releases it is made for (game = Global-War-Dev)",
        PATH,
      );
    }
    Some(games) => {
      if let Err(e) = cat::parse_games(games) {
        f.error("manifest_bad_game", format!("invalid [addon] game: {}", e), PATH);
      }
    }
  }
  for (key, _) in ini.items("addon") {
    if !KNOWN_ADDON_KEYS.contains(&key.to_lowercase().as_str()) {
      f.warning("manifest_unknown_key", format!("[addon] {} is not a key the engine reads", key), PATH);
    }
  }

  if ini.has_section("plugin") {
    m.has_plugin = true;
    match ini.get("plugin", "name") {
      None => f.error("manifest_plugin_no_name", "[plugin] section has no name", PATH),
      Some(n) if !is_id(n) => f.error("manifest_plugin_bad_name", format!("invalid [plugin] name '{}'", n), PATH),
      Some(_) => {}
    }
    if let Some(papi) = ini.get("plugin", "api_min").filter(|p| parse_api_version(p).is_none()) {
      f.error("manifest_plugin_bad_api_min", format!("invalid [plugin] api_min '{}' (expected MAJOR.MINOR.PATCH)", papi), PATH);
    }
    if ini.get_bool("plugin", "required") {
      f.error(
        "manifest_plugin_required",
        "[plugin] required = true: plugins of catalog addons are not loaded in v1 (11 R4), the addon would fail",
        PATH,
      );
    } else {
      f.warning("manifest_plugin_v1", "[plugin]: plugins of catalog addons are not loaded in v1 (11 R4); the addon must work without it", PATH);
    }
  }

  if ini.has_section("lua") {
    let entry = ini.get("lua", "entry").unwrap_or("");
    let valid = !entry.is_empty()
      && entry.len() <= 64
      && !entry.as_bytes()[0].is_ascii_digit()
      && entry.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !valid {
      f.error(
        "manifest_bad_lua_entry",
        format!("[lua] entry '{}' is not a Lua module name (A-Z a-z 0-9 _, not a digit first, up to 64 chars)", entry),
        PATH,
      );
    } else {
      m.lua_entry = entry.to_string();
      if entry != m.id && !entry.starts_with(&format!("{}_", m.id)) {
        f.warning("manifest_lua_entry_prefix", format!("[lua] entry '{}' does not start with '{}_'", entry, m.id), PATH);
      }
    }
  }

  for (key, value) in ini.items("capabilities") {
    let k = key.to_lowercase();
    if !KNOWN_CAPS.contains(&k.as_str()) {
      f.warning("manifest_unknown_capability", format!("[capabilities] {} is not known (known: {})", key, KNOWN_CAPS.join(", ")), PATH);
    } else if value.is_empty() || matches!(value.to_lowercase().as_str(), "true" | "1" | "yes" | "on") {
      if !m.caps.contains(&k) {
        m.caps.push(k);
      }
    }
  }
  m.caps.sort();

  if m.type_name == "location" {
    match ini.get("location", "save_compat") {
      None => f.warning("manifest_no_save_compat", "[location] save_compat is not set: the engine uses 1", PATH),
      Some(sc) => {
        let ok = !sc.is_empty() && sc.bytes().all(|b| b.is_ascii_digit()) && sc.parse::<u64>().is_ok_and(|n| n > 0 && n <= u32::MAX as u64);
        if !ok {
          f.error("manifest_bad_save_compat", format!("[location] save_compat '{}' is not an integer from 1 to 4294967295", sc), PATH);
        }
      }
    }
  }

  for name in ini.names() {
    let Some(slot) = name.strip_prefix("slot.") else { continue };
    let valid_slot = slot.split('.').count() >= 2
      && slot.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
    if !valid_slot {
      f.error("manifest_bad_slot", format!("[{}]: '{}' is not a slot id (a-z 0-9 _ parts through dots)", name, slot), PATH);
      continue;
    }
    let files = ini.get(name, "files").map(str::to_string).unwrap_or_else(|| format!("slots\\{}\\", slot)).replace('/', "\\");
    let parts: Vec<&str> = files.split('\\').filter(|p| !p.is_empty()).collect();
    if files.starts_with('\\') || files.contains(':') || parts.iter().any(|p| *p == "." || *p == "..") || parts.is_empty() {
      f.error("manifest_bad_slot_files", format!("[{}] files '{}': no drive, no leading '\\', no '..'", name, files), PATH);
      continue;
    }
    m.slots.push(SlotFiles { slot: slot.to_string(), files: parts.join("/") });
  }
  for name in ini.names() {
    if !KNOWN_SECTIONS.contains(&name) && !name.starts_with("slot.") {
      f.warning("manifest_unknown_section", format!("[{}] is not a section the engine reads", name), PATH);
    }
  }
  Some(m)
}

// ---------------------------------------------------------------------------------------------------------------------
// The files of the package (package.py `_check_name`, `folder_files`, `check_layout`)

/// A path inside the package (posix). `false` — unusable (an error was added).
pub fn check_name(name: &str, f: &mut Findings) -> bool {
  if name.contains('\\') {
    f.error("package_backslash", "a zip entry with '\\' in its name", name);
    return false;
  }
  let b = name.as_bytes();
  if name.starts_with('/') || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
    f.error("package_absolute_path", "an absolute path", name);
    return false;
  }
  for part in name.trim_end_matches('/').split('/') {
    if part.is_empty() || part == "." || part == ".." {
      f.error("package_bad_path", "empty, '.' or '..' component", name);
      return false;
    }
    // The rule of the installer (unpack.rs): Unicode control characters, COM0 / LPT0, the superscript digits,
    // CONIN$ / CONOUT$, "CON .txt" — a package it refuses must not pass here (package_paths.json of the test vectors)
    if !super::unpack::is_portable_name(part) {
      f.error(
        "package_windows_name",
        "not a valid Windows file name (characters <>:\"|?*, control characters, a trailing dot / space, a device name)",
        name,
      );
      return false;
    }
  }
  if name.chars().count() > LONG_PATH_CHARS {
    f.warning("package_long_path", format!("the path is {} characters: may exceed MAX_PATH inside the game folder", name.chars().count()), name);
  }
  true
}

/// The files of the package in a working folder: posix path -> size. The repo things (`EXCLUDED_DIRS`, `EXCLUDED_FILES`
/// at the root) and the masks of every packing of the launcher (`utils::exclude`, at any depth — the `.git` of a submodule
/// of a level pack, `Thumbs.db`, dev artifacts) are left out and listed in `excluded`; symbolic links and bad names are
/// errors.
#[derive(Debug, Default, Clone)]
pub struct FolderFiles {
  pub files: BTreeMap<String, u64>,
  pub excluded: Vec<String>,
}

pub fn folder_files(root: &Path, f: &mut Findings) -> FolderFiles {
  let mut out = FolderFiles::default();
  // `.git` of a submodule deep inside the folder, caches, dev artifacts: never a part of the package either
  let masks = crate::utils::exclude::default_set();
  let mut walker = walkdir::WalkDir::new(root).follow_links(false).sort_by_file_name().into_iter();
  while let Some(entry) = walker.next() {
    let entry = match entry {
      Ok(e) => e,
      Err(e) => {
        f.error("package_unreadable", e.to_string(), e.path().map(|p| p.display().to_string()).unwrap_or_default());
        continue;
      }
    };
    if entry.depth() == 0 {
      continue;
    }
    let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
    let rel = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    let file_type = entry.file_type();
    let repo_thing = entry.depth() == 1
      && if file_type.is_dir() { EXCLUDED_DIRS.contains(&rel.to_lowercase().as_str()) } else { EXCLUDED_FILES.contains(&rel.to_lowercase().as_str()) };
    if repo_thing || masks.is_match(&rel) {
      out.excluded.push(if file_type.is_dir() { format!("{}/", rel) } else { rel });
      if file_type.is_dir() {
        walker.skip_current_dir();
      }
      continue;
    }
    if file_type.is_symlink() || (file_type.is_dir() && is_linked_dir(entry.path())) {
      f.error("package_symlink", "a symbolic link", rel);
      if file_type.is_dir() {
        walker.skip_current_dir();
      }
      continue;
    }
    if file_type.is_dir() {
      continue;
    }
    if !check_name(&rel, f) {
      continue;
    }
    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
    out.files.insert(rel, size);
  }
  out
}

/// A junction is not a symlink for walkdir on Windows, but packing would follow it. `read_link` answers for symbolic
/// links and junctions (mount points) only — not for the reparse points of cloud folders (OneDrive), which are plain
/// folders for the package.
fn is_linked_dir(path: &Path) -> bool {
  std::fs::read_link(path).is_ok()
}

fn is_top_doc(name: &str) -> bool {
  let low = name.to_lowercase();
  TOP_DOCS.iter().any(|d| {
    low == *d || (low.starts_with(d) && matches!(low.as_bytes()[d.len()], b'.' | b'_' | b'-'))
  })
}

/// The layout of 11 §3.4 / 09 §2.1 over the files of the whole package (all parts).
pub fn check_layout(files: &BTreeMap<String, u64>, manifest: Option<&ManifestSummary>, f: &mut Findings) {
  let mut lower: HashMap<String, &str> = HashMap::new();
  for name in files.keys() {
    if let Some(other) = lower.insert(name.to_lowercase(), name) {
      f.error("package_case_collision", format!("'{}' and '{}' are one file on Windows", other, name), "package");
    }
  }
  if !files.contains_key("addon.ltx") {
    let nested = files.keys().filter_map(|n| n.split_once('/')).map(|(top, _)| top).find(|top| files.contains_key(&format!("{}/addon.ltx", top)));
    match nested {
      Some(top) => f.error(
        "package_nested",
        format!("addon.ltx is in '{}/': the root of the zip must be the root of the addon folder (addon.ltx, gamedata/ ...)", top),
        "package",
      ),
      None => f.error("package_no_manifest", "no addon.ltx at the root of the package", "package"),
    }
  }
  let slot_tops: HashSet<String> = manifest.map(|m| m.slots.iter().map(|s| s.files.split('/').next().unwrap_or("").to_lowercase()).collect()).unwrap_or_default();
  let patches = manifest.is_some_and(|m| m.patches);
  let addon_id = manifest.map(|m| m.id.as_str()).unwrap_or("");
  let mut warned: HashSet<String> = HashSet::new();
  for name in files.keys() {
    let (top, rest) = name.split_once('/').unwrap_or((name.as_str(), ""));
    let low = top.to_lowercase();
    let lname = name.to_lowercase();
    if lname.ends_with(".png") {
      f.error("package_png", "PNG files are not allowed in addon packages", name.as_str());
    }
    if EXEC_EXT.iter().any(|e| lname.ends_with(e)) {
      f.error("package_executable", "executables, libraries and OS scripts are not allowed (11 section 3.4)", name.as_str());
    }
    if rest.is_empty() {
      if low == "addon.ltx" {
        continue;
      }
      if low.ends_with(".db") {
        f.error("package_db_v1", "<id>.db is not accepted in v1: only folders (00 section 5a decision 4)", name.as_str());
      } else if !is_top_doc(top) {
        f.error("package_unknown_file", "a file at the root: only addon.ltx, README*, LICENSE*, CHANGELOG*", name.as_str());
      }
      continue;
    }
    if warned.contains(&low) {
      continue;
    }
    let folder = format!("{}/", top);
    match low.as_str() {
      "bin" => {
        f.error("package_bin", "bin/ is not allowed: plugin builds come only from the CI of sdk (v2)", folder);
        warned.insert(low);
      }
      "catalog" => {
        f.error("package_catalog", "catalog/ belongs to the repo, not to the package", folder);
        warned.insert(low);
      }
      ".gw_merge" => {
        f.warning("package_gw_merge", ".gw_merge/ is written by the launcher from the catalog (15 section 2.3)", folder);
        warned.insert(low);
      }
      "merge" if !patches => {
        f.warning("package_merge_unused", "merge/ is read only for a compatibility patch ([addon] patches)", folder);
        warned.insert(low);
      }
      "gamedata" => {
        // gamedata/<kind>/addons/<id>/...: the namespace of an addon (09 section 1)
        let parts: Vec<String> = rest.to_lowercase().split('/').map(str::to_string).collect();
        if parts.len() > 3 && parts[1] == "addons" && parts[2] != addon_id {
          f.error("package_foreign_namespace", format!("a path in the namespace of another addon '{}' (09 section 3)", parts[2]), name.as_str());
        }
      }
      // slots/ is the default folder of [slot.*] files: the validator allows it always (package.py `allowed_dirs`)
      "merge" | "slots" => {}
      other if slot_tops.contains(other) => {}
      _ => {
        f.error(
          "package_unknown_folder",
          format!("folder '{}' is not used by the engine (allowed: gamedata/, merge/ of a patch, the folders of [slot.*] files)", top),
          folder,
        );
        warned.insert(low);
      }
    }
  }
  if let Some(m) = manifest {
    for s in &m.slots {
      let prefix = format!("{}/gamedata/", s.files.to_lowercase().trim_end_matches('/'));
      if !files.keys().any(|n| n.to_lowercase().starts_with(&prefix)) {
        f.warning("package_slot_empty", format!("[slot.{}] files = {}: no gamedata/ in it", s.slot, s.files), s.files.clone());
      }
    }
    if !m.lua_entry.is_empty() {
      let want = format!("gamedata/scripts/{}.script", m.lua_entry.to_lowercase());
      if !files.keys().any(|n| n.to_lowercase() == want) {
        f.error("lua_entry_missing", format!("[lua] entry = {}: no {} in the package", m.lua_entry, want), "addon.ltx");
      }
    }
    // A manifest of content without api_min whose package has scripts: they run against the Addons API too
    // (decision 63; the validator's api_min_needed_for_scripts)
    if m.api_min.is_empty() && m.code_sections.is_empty() && !m.api_min_bad {
      let scripts: Vec<&String> = files.keys().filter(|n| {
        let low = n.to_lowercase();
        low.ends_with(".script") || low.ends_with(".lua")
      }).collect();
      if !scripts.is_empty() {
        let shown: Vec<&str> = scripts.iter().take(3).map(|s| s.as_str()).collect();
        let more = if scripts.len() > 3 { format!(" (+{} more)", scripts.len() - 3) } else { String::new() };
        f.warning(
          "manifest_no_api_min",
          format!("[addon] api_min is not set, the package has scripts ({}{}): write the Addons API version they are made for (11 section 6)", shown.join(", "), more),
          "addon.ltx",
        );
      }
    }
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// catalog/ of the repo (gwcat/catalog_meta.py, images.py)

/// Width and height of a PNG / JPEG / WebP from its header: (format, w, h).
pub fn image_info(data: &[u8]) -> Option<(&'static str, u32, u32)> {
  let be16 = |i: usize| u16::from_be_bytes([data[i], data[i + 1]]) as u32;
  if data.len() >= 24 && data.starts_with(b"\x89PNG\r\n\x1a\n") && &data[12..16] == b"IHDR" {
    let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    return Some(("png", w, h));
  }
  if data.starts_with(b"\xFF\xD8\xFF") {
    let mut i = 2;
    while i + 4 <= data.len() {
      if data[i] != 0xFF {
        i += 1;
        continue;
      }
      let marker = data[i + 1];
      if marker == 0xFF {
        i += 1;
        continue;
      }
      if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
        i += 2;
        continue;
      }
      let length = be16(i + 2) as usize;
      if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
        if i + 9 <= data.len() {
          return Some(("jpeg", be16(i + 7), be16(i + 5)));
        }
        return None;
      }
      i += 2 + length;
    }
    return None;
  }
  if data.len() >= 20 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
    let riff_end = u32::from_le_bytes(data[4..8].try_into().ok()?) as u64 + 8;
    let size = u32::from_le_bytes(data[16..20].try_into().ok()?) as u64;
    if 20 + size + size % 2 > riff_end || riff_end > data.len() as u64 {
      return None;
    }
    let le16 = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]) as u32;
    let le24 = |i: usize| data[i] as u32 | (data[i + 1] as u32) << 8 | (data[i + 2] as u32) << 16;
    match &data[12..16] {
      b"VP8 " if size >= 10 && data[23..26] == [0x9D, 0x01, 0x2A] => return Some(("webp", le16(26) & 0x3FFF, le16(28) & 0x3FFF)),
      b"VP8L" if size >= 5 && data[20] == 0x2F => {
        let b = &data[21..25];
        let w = 1 + (((b[1] as u32 & 0x3F) << 8) | b[0] as u32);
        let h = 1 + (((b[3] as u32 & 0x0F) << 10) | (b[2] as u32) << 2 | ((b[1] as u32 & 0xC0) >> 6));
        return Some(("webp", w, h));
      }
      b"VP8X" if size == 10 => return Some(("webp", 1 + le24(24), 1 + le24(27))),
      _ => return None,
    }
  }
  None
}

pub fn validate_catalog_icon(icon: &[u8]) -> Result<(), (&'static str, String)> {
  if icon.len() as u64 > ICON_MAX_BYTES {
    return Err(("catalog_icon_bytes", format!("{} is over {} bytes", ICON_NAME, ICON_MAX_BYTES)));
  }
  match image_info(icon) {
    Some(("webp", w, h)) if (w, h) == (ICON_SIDE, ICON_SIDE) => Ok(()),
    Some(("webp", w, h)) => Err(("catalog_icon_size", format!("{} is {}x{}, must be {}x{}", ICON_NAME, w, h, ICON_SIDE, ICON_SIDE))),
    _ => Err(("catalog_icon_format", format!("{} is not a WebP image", ICON_NAME))),
  }
}

fn is_lang(text: &str) -> bool {
  (2..=3).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_lowercase())
}

fn is_github_login(text: &str) -> bool {
  let b = text.as_bytes();
  !b.is_empty()
    && b.len() <= 39
    && b[0].is_ascii_alphanumeric()
    && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    && !text.contains("--")
    && !text.ends_with('-')
}

fn is_license(text: &str) -> bool {
  !text.is_empty() && text.len() <= 100 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-() ".contains(&b))
}

/// `description.md` / `description.<lang>.md` -> Some(lang) ("" without a language).
fn description_lang(name: &str) -> Option<&str> {
  let rest = name.strip_prefix("description")?.strip_suffix(".md")?;
  if rest.is_empty() {
    return Some("");
  }
  rest.strip_prefix('.').filter(|l| is_lang(l))
}

/// What the card would show (for the summary of the view).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardSummary {
  /// `name` / `name_<lang>`: lang ("" — no language) -> text.
  pub name: BTreeMap<String, String>,
  pub summary: BTreeMap<String, String>,
  pub tags: Vec<String>,
  pub license: String,
  pub maintainers: Vec<String>,
  pub descriptions: Vec<String>,
  pub icon: bool,
  pub screenshots: usize,
}

fn localized(ini: &Ltx, field: &str, max_chars: usize, f: &mut Findings) -> BTreeMap<String, String> {
  const PATH: &str = "catalog/catalog.ltx";
  let mut out = BTreeMap::new();
  for (key, value) in ini.items("catalog") {
    let k = key.to_lowercase();
    let lang = if k == field {
      String::new()
    } else if let Some(lang) = k.strip_prefix(&format!("{}_", field)) {
      if !is_lang(lang) {
        f.error("catalog_bad_lang", format!("{}: '{}' is not a language code (2-3 letters a-z)", key, lang), PATH);
        continue;
      }
      lang.to_string()
    } else {
      continue;
    };
    if value.is_empty() {
      continue;
    }
    if out.contains_key(&lang) {
      f.error("catalog_duplicate_key", format!("{} is given twice", key), PATH);
      continue;
    }
    let chars = value.chars().count();
    if chars > max_chars {
      f.error("catalog_too_long", format!("{} is {} characters, at most {}", key, chars, max_chars), PATH);
    }
    out.insert(lang, value.to_string());
  }
  out
}

fn link(ini: &Ltx, key: &str, f: &mut Findings) {
  let Some(value) = ini.get("catalog", key) else { return };
  if value.starts_with("https://") {
    return;
  }
  if value.starts_with("http://") {
    f.warning("catalog_http_link", format!("{} is not https: {}", key, value), "catalog/catalog.ltx");
  } else {
    f.error("catalog_bad_link", format!("{} must be an http(s) address: {}", key, value), "catalog/catalog.ltx");
  }
}

/// `catalog/` of the repo of the addon (11 §3.1–3.3). The tags are not checked against `tags.ltx` of the index (the
/// launcher does not have it): a note says so.
pub fn check_catalog(catalog_dir: &Path, f: &mut Findings) -> Option<CardSummary> {
  const PATH: &str = "catalog/catalog.ltx";
  let data = match std::fs::read(catalog_dir.join("catalog.ltx")) {
    Ok(d) => d,
    Err(_) => {
      f.error("catalog_missing", "no catalog/catalog.ltx in the repo", PATH);
      return None;
    }
  };
  if data.len() as u64 > MANIFEST_MAX_BYTES {
    f.error("catalog_too_large", format!("catalog.ltx is {} bytes, at most {}", data.len(), MANIFEST_MAX_BYTES), PATH);
    return None;
  }
  if data.starts_with(b"\xEF\xBB\xBF") {
    f.warning("catalog_bom", "catalog.ltx starts with a BOM (write UTF-8 without BOM)", PATH);
  }
  let ini = match std::str::from_utf8(&data).map_err(|e| format!("catalog.ltx is not UTF-8 ({})", e)).and_then(|t| Ltx::parse(t, true)) {
    Ok(ini) => ini,
    Err(e) => {
      f.error("catalog_syntax", e, PATH);
      return None;
    }
  };
  if !ini.has_section("catalog") {
    f.error("catalog_no_section", "catalog.ltx has no [catalog] section", PATH);
    return None;
  }
  let mut card = CardSummary {
    name: localized(&ini, "name", NAME_MAX_CHARS, f),
    summary: localized(&ini, "summary", SUMMARY_MAX_CHARS, f),
    ..Default::default()
  };
  if card.name.is_empty() {
    f.error("catalog_no_name", "name or name_<lang> is required", PATH);
  }
  if card.summary.is_empty() {
    f.error("catalog_no_summary", "summary or summary_<lang> is required", PATH);
  }
  if card.name.values().chain(card.summary.values()).any(|v| v.contains("{{")) {
    f.error("repo_placeholder", "catalog.ltx still has {{...}} placeholders of the template", PATH);
  }
  for tag in split_list(ini.get("catalog", "tags")) {
    let t = tag.to_lowercase();
    if !card.tags.contains(&t) {
      card.tags.push(t);
    }
  }
  if card.tags.len() > TAGS_MAX {
    f.error("catalog_too_many_tags", format!("{} tags, at most {}", card.tags.len(), TAGS_MAX), PATH);
  }
  if !card.tags.is_empty() {
    f.note("catalog_tags_unchecked", "the tags are checked against tags.ltx of the index by the CI", PATH);
  }
  let authors = ini.get("catalog", "authors").unwrap_or("");
  if authors.chars().count() > AUTHORS_MAX_CHARS {
    f.error("catalog_too_long", format!("authors is {} characters, at most {}", authors.chars().count(), AUTHORS_MAX_CHARS), PATH);
  }
  if split_list(Some(authors)).is_empty() {
    f.warning("catalog_no_authors", "authors is empty: write who made the addon", PATH);
  }
  for login in split_list(ini.get("catalog", "maintainers")) {
    if !is_github_login(&login) {
      f.error("catalog_bad_maintainer", format!("'{}' is not a GitHub login", login), PATH);
    } else if !card.maintainers.contains(&login) {
      card.maintainers.push(login);
    }
  }
  if card.maintainers.is_empty() {
    f.warning("catalog_no_maintainers", "maintainers is empty: write the GitHub logins of who publishes", PATH);
  }
  card.license = match ini.get("catalog", "license") {
    None => {
      f.note("catalog_default_license", format!("license is not set: {} (R16)", DEFAULT_LICENSE), PATH);
      DEFAULT_LICENSE.to_string()
    }
    Some(l) => {
      if !is_license(l) {
        f.error("catalog_bad_license", format!("license '{}' is not an SPDX id / expression or 'custom'", l), PATH);
      }
      l.to_string()
    }
  };
  for key in ["permission", "homepage", "source", "donate"] {
    link(&ini, key, f);
  }

  // description*.md, icon.webp, screenshots/
  let mut names: Vec<String> = std::fs::read_dir(catalog_dir)
    .map(|rd| rd.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
    .unwrap_or_default();
  names.sort();
  for name in &names {
    if description_lang(name).is_none() {
      continue;
    }
    let path = format!("catalog/{}", name);
    let body = std::fs::read(catalog_dir.join(name)).unwrap_or_default();
    if body.len() as u64 > DESCRIPTION_MAX_BYTES {
      f.error("catalog_description_too_large", format!("{} bytes, at most {}", body.len(), DESCRIPTION_MAX_BYTES), path);
    } else if std::str::from_utf8(&body).is_err() {
      f.error("catalog_description_encoding", "not UTF-8", path);
    } else {
      card.descriptions.push(name.clone());
    }
  }
  if card.descriptions.is_empty() {
    f.error("catalog_no_description", "at least one catalog/description.md or description.<lang>.md is required", "catalog/");
  }
  // Cover embedded images in subdirectories of catalog/ as well as screenshots.
  let entries = walkdir::WalkDir::new(catalog_dir).follow_links(false).sort_by_file_name().into_iter()
    .filter_entry(|e| !e.file_type().is_dir() || !is_linked_dir(e.path()));
  for entry in entries.flatten() {
    if !entry.file_type().is_file() || !entry.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".png") {
      continue;
    }
    if let Ok(rel) = entry.path().strip_prefix(catalog_dir) {
      if rel != Path::new(LEGACY_ICON_NAME) {
        f.error("catalog_png", "convert the image to WebP and update its references", format!("catalog/{}", rel.to_string_lossy().replace('\\', "/")));
      }
    }
  }
  if names.iter().any(|name| name == LEGACY_ICON_NAME) {
    f.error("catalog_icon_legacy", format!("convert the icon to WebP and replace it with catalog/{}", ICON_NAME),
            format!("catalog/{}", LEGACY_ICON_NAME));
  }
  if let Ok(file) = std::fs::File::open(catalog_dir.join(ICON_NAME)) {
    let mut icon = Vec::new();
    if file.take(ICON_MAX_BYTES + 1).read_to_end(&mut icon).is_ok() {
      match validate_catalog_icon(&icon) {
        Ok(()) => card.icon = true,
        Err((code, message)) => f.error(code, message, format!("catalog/{}", ICON_NAME)),
      }
    }
  }
  let shots_dir = catalog_dir.join("screenshots");
  if shots_dir.is_dir() {
    let mut shots: Vec<(String, bool)> = std::fs::read_dir(&shots_dir)
      .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir())).collect())
      .unwrap_or_default();
    shots.sort();
    for (name, is_dir) in shots {
      let path = format!("catalog/screenshots/{}", name);
      if is_dir {
        f.error("catalog_screenshot_folder", "screenshots/ has no subfolders", path);
        continue;
      }
      let ext = name.rfind('.').map(|i| name[i..].to_lowercase()).unwrap_or_default();
      let want = match ext.as_str() {
        ".png" => continue, // already reported above
        ".jpg" | ".jpeg" => "jpeg",
        ".webp" => "webp",
        _ => {
          f.error("catalog_screenshot_type", "only .jpg, .jpeg, .webp", path);
          continue;
        }
      };
      let data = std::fs::read(shots_dir.join(&name)).unwrap_or_default();
      match image_info(&data) {
        Some((fmt, w, h)) if fmt == want => {
          if w.max(h) > SCREENSHOT_MAX_SIDE {
            f.error("catalog_screenshot_size", format!("{}x{}: the longer side is at most {} px", w, h, SCREENSHOT_MAX_SIDE), path);
          } else if data.len() as u64 > SCREENSHOT_MAX_BYTES {
            f.error("catalog_screenshot_bytes", format!("{} bytes, at most {}", data.len(), SCREENSHOT_MAX_BYTES), path);
          } else {
            card.screenshots += 1;
          }
        }
        _ => f.error("catalog_screenshot_format", format!("the file is not a {} image", want), path),
      }
    }
    if card.screenshots > SCREENSHOTS_MAX {
      f.error("catalog_too_many_screenshots", format!("{} screenshots, at most {}", card.screenshots, SCREENSHOTS_MAX), "catalog/screenshots/");
    }
  }
  Some(card)
}

// ---------------------------------------------------------------------------------------------------------------------
// The whole check of a working folder

/// The result of `check_folder`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCheck {
  pub folder: String,
  pub manifest: Option<ManifestSummary>,
  /// The complete file, including fields outside ManifestSummary. Used to match a restored packing to a fresh check.
  pub manifest_sha256: String,
  pub card: Option<CardSummary>,
  /// The folder the card was read from ("" — none found).
  pub catalog_folder: String,
  pub file_count: usize,
  pub total_size: u64,
  pub excluded: Vec<String>,
  pub findings: Vec<Finding>,
  pub errors: usize,
  /// The tag of the release: `v<version>` ("" — no usable version).
  pub tag: String,
  #[serde(skip)]
  pub files: BTreeMap<String, u64>,
}

/// Checks the working folder `root` (the package) and the card: `catalog_dir` given, or `<root>/catalog` when the
/// working folder is the repo too. `expect_id` — the name of the repo (the id must equal it, 11 R7).
pub fn check_folder(root: &Path, catalog_dir: Option<&Path>, expect_id: Option<&str>) -> FolderCheck {
  let mut f = Findings::default();
  let mut out = FolderCheck { folder: root.display().to_string(), ..Default::default() };
  if !root.is_dir() {
    f.error("folder_missing", "the folder does not exist", root.display().to_string());
    out.errors = f.errors();
    out.findings = f.0;
    return out;
  }
  let listing = folder_files(root, &mut f);
  out.excluded = listing.excluded;
  let manifest = match std::fs::read(root.join("addon.ltx")) {
    Ok(bytes) => {
      use sha2::{Digest, Sha256};
      out.manifest_sha256 = crate::utils::hash::hex_lower(&Sha256::digest(&bytes));
      check_manifest(&bytes, &mut f, expect_id)
    }
    Err(_) => None,
  };
  check_layout(&listing.files, manifest.as_ref(), &mut f);
  let catalog = catalog_dir.map(Path::to_path_buf).or_else(|| Some(root.join("catalog")).filter(|p| p.is_dir()));
  match catalog {
    Some(dir) => {
      out.catalog_folder = dir.display().to_string();
      out.card = check_catalog(&dir, &mut f);
      let repo_manifest = dir.parent().map(|p| p.join("addon.ltx"));
      if let (Some(rm), Some(m)) = (repo_manifest.filter(|p| p.is_file() && dir.parent() != Some(root)), manifest.as_ref()) {
        check_repo_manifest(&rm, m, &mut f);
      }
    }
    None => f.note("catalog_not_checked", "no catalog/ chosen: the card of the repo is not checked", "catalog/"),
  }
  f.note("ci_checks", "the Lua scanner, the references and the base replacements are checked by the CI after the upload", "");
  out.total_size = listing.files.values().sum();
  out.file_count = listing.files.len();
  if let Some(m) = manifest.as_ref().filter(|m| !m.version.is_empty()) {
    out.tag = tag_of(&m.version);
  }
  out.manifest = manifest;
  out.files = listing.files;
  out.errors = f.errors();
  out.findings = f.0;
  out
}

/// The repo keeps "the same addon.ltx as the package of the latest version" (11 §3.1): a copy of another id or version
/// is a warning (the index reads it for information only).
fn check_repo_manifest(path: &Path, package: &ManifestSummary, f: &mut Findings) {
  let Ok(bytes) = std::fs::read(path) else { return };
  let text = String::from_utf8_lossy(&bytes);
  // Only values: the template explains its {{...}} placeholders in a comment (";" or "//", both cut by the engine)
  let in_values = text.lines().any(|line| {
    let line = line.split(';').next().unwrap_or("");
    let line = line.split("//").next().unwrap_or("");
    line.contains("{{")
  });
  if in_values {
    f.error("repo_placeholder", "addon.ltx of the repo still has {{...}} placeholders of the template", "addon.ltx (repo)");
  }
  let Ok(ini) = Ltx::parse(&text, false) else {
    f.warning("repo_manifest", "addon.ltx of the repo cannot be read", "addon.ltx (repo)");
    return;
  };
  let (id, version) = (ini.get("addon", "id").unwrap_or(""), ini.get("addon", "version").unwrap_or(""));
  if id != package.id || version != package.version {
    f.warning(
      "repo_manifest_differs",
      format!("the repo has {} {}, the package {} {}: copy addon.ltx of the package into the repo", id, version, package.id, package.version),
      "addon.ltx (repo)",
    );
  }
}

#[cfg(test)]
#[path = "addon_author_tests.rs"]
mod tests;
