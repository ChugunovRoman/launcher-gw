//! Slots with a choice of provider (plans/addons_api_support/13-extension-model.md §4.3–4.5, stage S6).
//!
//! The launcher reads what the engine reads at the start (`xray-16/src/xrGame/addon_host.cpp`,
//! `addon_slots.cpp`, `level_pack.cpp`) straight from the game folder, without running the game:
//! - the slots of the base: `$game_config$\misc\slots\slots.ltx` (`[<slot>] name, apply, save_bound`);
//! - the addons: `-addon_dir` folders of the launch parameters, then `appdata\addons.ltx` (`[addons]`,
//!   `[addon.<id>]`) or, without a list, the subfolders of `$game_addons$`; their `addon.ltx` give
//!   `[slots_declare]` (slots of addons) and `[slot.<slot>]` (providers);
//! - `world`: the location packs (`type = location`) and the built-in pack; chosen by `g_level_pack`
//!   (user.ltx) and the save, never by `[slots]` — the launcher only shows it (11-catalog-distribution.md §8.4);
//! - the choice: `appdata\addons.ltx [slots]`, `<slot> = <provider id>`, no line = `core`.
//!
//! The only write is [`write_slot_choice`]: the same line edit as the engine's `WriteSlotChoice`
//! (`service::addons_ltx`, shared with the rules of `[conflicts]`) — one line of `[slots]` changes, every other line
//! of the file (the list of addons, unknown sections, comments, line ends) is written back byte for byte. The launcher
//! does not write the list of addons yet; when it does, it must keep `[slots]`, `[conflicts]` and unknown sections too.
//!
//! Known gaps against the engine: `depends` is checked for presence only (no version conditions), a
//! required plugin that fails to load is not known, `[private]` and string table overrides by file
//! name are not taken into account; the addons are taken in the order found, not in the load order of
//! `depends`/`load_after` (it decides which addon declares a repeated slot, the order of the providers); DLTX patches
//! (`mod_slots_*.ltx`) of `slots.ltx` and `#include` masks are not read; `[addon] api_min` is not checked (the engine
//! fails an addon made for another Addons API, `CheckAddonApi`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::Result;
use serde::Serialize;

pub const CORE_PROVIDER: &str = "core";
pub const WORLD_SLOT: &str = "world";

const ADDONS_LTX: &str = "addons.ltx";
const USER_LTX: &str = "user.ltx";
const MANIFEST: &str = "addon.ltx";
const SLOTS_SECTION: &str = "slots";
/// `[conflicts]` of addons.ltx (pair:/file: rules of the player): known to the engine, kept as is by the write.
const CONFLICTS_SECTION: &str = "conflicts";
const LIST_ENTRY_PREFIX: &str = "addon.";
const SLOT_SECTION_PREFIX: &str = "slot.";
const SLOT_CATALOG: &str = "misc\\slots\\slots.ltx";
const LEVEL_PACK_CONFIG: &str = "misc\\level_pack\\level_pack.ltx";
const CORE_NAME: &str = "st_slot_provider_core";
const WORLD_NAME: &str = "st_slot_world";
const LEVEL_PACK_DEFAULT_ID: &str = "gw_base";
const LEVEL_PACK_NAME_PREFIX: &str = "st_level_pack_";
const LOCATION_TYPE: &str = "location";
const SLOT_DEFAULT_FILES: &str = "slots";

// ---------------------------------------------------------------------------------------------
// What the frontend gets
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
  pub id: String,
  /// String id of the name (`[slot.<slot>] name`, `[location] name`); `name` is its text or the id itself.
  pub name_id: String,
  pub name: String,
  pub description_id: Option<String>,
  pub description: Option<String>,
  pub version: Option<String>,
  /// `core` of a slot, the built-in location pack of `world`.
  pub builtin: bool,
  /// `false`: the provider has no `<files>\gamedata\` folder — it brings no files (the engine warns too).
  pub has_files: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotView {
  pub id: String,
  pub name_id: String,
  pub name: String,
  /// `core` for a slot of the base, the addon id for a slot from `[slots_declare]`.
  pub owner: String,
  pub save_bound: bool,
  /// `apply = restart`: the game takes a new choice at its next start only.
  pub restart: bool,
  /// `world`: chosen in the game (g_level_pack and saves), shown read-only.
  pub choose_in_game: bool,
  pub providers: Vec<ProviderView>,
  /// The provider the next start takes.
  pub selected: String,
  /// The value of `[slots]` for this slot, as written.
  pub stored_choice: Option<String>,
  /// `[slots]` names a provider this slot does not have (removed or switched-off addon): `core` is taken.
  pub stored_missing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotChoice {
  pub slot: String,
  pub provider: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotsState {
  pub game_root: String,
  pub addons_ltx_path: String,
  pub addons_ltx_exists: bool,
  /// The file has `[addons]` or `[addon.<id>]`: it is the list of addons, unlisted folders do not work.
  pub addons_ltx_is_list: bool,
  /// The file cannot be read or has a syntax error: the engine ignores it whole (no list, no `[slots]`).
  pub addons_ltx_error: Option<String>,
  /// `slots.ltx` of the base was found (it may be packed in an archive: then only `world` and slots of addons).
  pub catalog_found: bool,
  /// Working addons found (all types).
  pub addons_active: usize,
  pub slots: Vec<SlotView>,
  /// `[slots]` lines naming a slot nobody declares.
  pub unknown_choices: Vec<SlotChoice>,
  /// Diagnostics in the words of the engine log (manifest errors, ignored sections, ...).
  pub warnings: Vec<String>,
  /// Set by the handler.
  pub game_running: bool,
}

/// Where the game keeps things: resolved by the handler from the launcher's version entry.
#[derive(Debug, Clone)]
pub struct GameLayout {
  /// `$fs_root$`: the folder of fsgame.ltx.
  pub game_root: PathBuf,
  pub fsgame: PathBuf,
  /// A user.ltx set for the version by hand; `None` — `$app_data_root$\user.ltx`.
  pub user_ltx: Option<PathBuf>,
  /// The launch parameters typed by the player (`-addon_dir <path>` is taken from them).
  pub cmd_params: String,
  /// Launcher language: `ru` | `en`.
  pub lang: String,
}

// ---------------------------------------------------------------------------------------------
// Minimal ini reader, the rules of the engine's ParseSimpleIni (addon_host.cpp)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct IniSection {
  name: String, // lower case
  lines: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
struct SimpleIni {
  sections: Vec<IniSection>,
}

/// The blanks of a line of [`SimpleIni`]: strict — the engine's `Trim` (' ', TAB, CR, LF only: a no-break space, a
/// form feed are text there, `[a]<NBSP>` is a syntax error — `addons_ltx.json` of the shared test vectors); not strict
/// (CInifile) — any whitespace.
fn trim_ini(text: &str, strict: bool) -> &str {
  if strict {
    text.trim_matches([' ', '\t', '\r', '\n'])
  } else {
    text.trim()
  }
}

impl SimpleIni {
  /// `strict`: errors as in the engine (manifests, addons.ltx). Not strict: a file of the base read by
  /// CInifile in the engine — `[a]:b` inheritance is applied, `#include` lines are skipped (see
  /// [`read_ltx_with_includes`]), broken lines are skipped instead of failing.
  /// `merge_repeated = false`: a repeated section stays a separate entry; `find` sees the first one.
  fn parse(bytes: &[u8], strict: bool, merge_repeated: bool) -> Result<Self, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = String::from_utf8_lossy(bytes);
    let mut out = SimpleIni::default();
    let mut current: Option<usize> = None;
    // Not strict (CInifile): `[a]:b, c` — the section takes the keys of b and c (defined above it), its own win
    let mut inherits: Vec<(usize, Vec<String>)> = Vec::new();
    for (index, raw) in text.split('\n').enumerate() {
      let line = trim_ini(strip_comment(raw), strict);
      if line.is_empty() {
        continue;
      }
      let where_ = format!(" (line {})", index + 1);
      if let Some(rest) = line.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
          if strict {
            return Err(format!("section header without ']'{}", where_));
          }
          current = None;
          continue;
        };
        if strict && !trim_ini(&rest[close + 1..], strict).is_empty() {
          return Err(format!("unexpected text after section header (inheritance is not supported){}", where_));
        }
        let name = trim_ini(&rest[..close], strict).to_ascii_lowercase();
        if name.is_empty() {
          if strict {
            return Err(format!("empty section name{}", where_));
          }
          current = None;
          continue;
        }
        current = if merge_repeated {
          out.sections.iter().position(|s| s.name == name)
        } else {
          None
        };
        if current.is_none() {
          out.sections.push(IniSection { name, lines: Vec::new() });
          current = Some(out.sections.len() - 1);
        }
        if let (false, Some(parents), Some(at)) = (strict, rest[close + 1..].trim().strip_prefix(':'), current) {
          let parents = parents
            .split(',')
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
          inherits.push((at, parents));
        }
        continue;
      }
      if line.starts_with('#') {
        if strict {
          return Err(format!("directives such as #include are not supported{}", where_));
        }
        continue;
      }
      let Some(section) = current else {
        if strict {
          return Err(format!("value outside of any section{}", where_));
        }
        continue;
      };
      let (key, value) = match line.find('=') {
        Some(eq) => {
          let mut value = trim_ini(&line[eq + 1..], strict);
          if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            value = &value[1..value.len() - 1];
          }
          (trim_ini(&line[..eq], strict), value)
        }
        None => (line, ""),
      };
      if key.is_empty() {
        if strict {
          return Err(format!("empty key{}", where_));
        }
        continue;
      }
      out.sections[section].lines.push((key.to_string(), value.to_string()));
    }
    // The inherited keys go after the own ones (`find` takes the first): the own value overrides the parent's
    for (at, parents) in inherits {
      let mut inherited = Vec::new();
      for parent in &parents {
        if let Some(found) = out.sections[..at].iter().find(|s| s.name == *parent) {
          inherited.extend(found.lines.iter().cloned());
        }
      }
      out.sections[at].lines.extend(inherited);
    }
    Ok(out)
  }

  fn find(&self, name: &str) -> Option<&IniSection> {
    self.sections.iter().find(|s| s.name.eq_ignore_ascii_case(name))
  }

  /// `None` when the key is absent or empty (`key =`), as the engine's `get`.
  fn get(&self, section: &str, key: &str) -> Option<&str> {
    section_value(self.find(section)?, key)
  }
}

/// A file of the base that the engine reads with CInifile: `#include "<file>"` (relative to the folder of the file)
/// is put in place of its line. `None` — the file cannot be read. A missing include (fatal in the engine) or a mask
/// (`*.ltx`) is skipped.
fn read_ltx_with_includes(file: &Path, depth: u32) -> Option<Vec<u8>> {
  let bytes = std::fs::read(file).ok()?;
  let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
  let mut out = Vec::with_capacity(bytes.len());
  for line in bytes.split(|&b| b == b'\n') {
    let meaning = trim_bytes(strip_comment_bytes(line));
    if meaning.starts_with(b"#include") && depth < 8 {
      let text = String::from_utf8_lossy(meaning);
      let name = text.split('"').nth(1).unwrap_or_default();
      if !name.is_empty() && !name.contains('*') {
        if let Some(included) = file.parent().and_then(|dir| read_ltx_with_includes(&dir.join(rel_path(name)), depth + 1)) {
          out.extend_from_slice(&included);
          out.push(b'\n');
        }
      }
      continue;
    }
    out.extend_from_slice(line);
    out.push(b'\n');
  }
  Some(out)
}

fn section_value<'a>(section: &'a IniSection, key: &str) -> Option<&'a str> {
  section
    .lines
    .iter()
    .find(|(k, v)| k.eq_ignore_ascii_case(key) && !v.is_empty())
    .map(|(_, v)| v.as_str())
}

fn is_true(value: &str) -> bool {
  ["true", "on", "yes", "1"].iter().any(|t| value.eq_ignore_ascii_case(t))
}

/// The engine's ini comments: `;` or `//` to the end of the line.
fn strip_comment(line: &str) -> &str {
  let cut = [line.find(';'), line.find("//")].into_iter().flatten().min();
  match cut {
    Some(at) => &line[..at],
    None => line,
  }
}

fn strip_comment_bytes(line: &[u8]) -> &[u8] {
  let semicolon = line.iter().position(|&b| b == b';');
  let slashes = line.windows(2).position(|w| w == b"//");
  match [semicolon, slashes].into_iter().flatten().min() {
    Some(at) => &line[..at],
    None => line,
  }
}

fn trim_bytes(mut line: &[u8]) -> &[u8] {
  while let [first, rest @ ..] = line {
    if first.is_ascii_whitespace() {
      line = rest;
    } else {
      break;
    }
  }
  while let [rest @ .., last] = line {
    if last.is_ascii_whitespace() {
      line = rest;
    } else {
      break;
    }
  }
  line
}

// ---------------------------------------------------------------------------------------------
// Ids (addon_host.cpp IsValidId / IsValidSlotId, addon_slots.cpp SlotEntryValid)
// ---------------------------------------------------------------------------------------------

fn is_id_char(c: char) -> bool {
  c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
}

pub fn is_valid_addon_id(id: &str) -> bool {
  !id.is_empty() && id.len() <= 64 && id.chars().all(is_id_char)
}

pub fn is_valid_slot_id(id: &str) -> bool {
  !id.is_empty()
    && id.len() <= 64
    && !id.starts_with('.')
    && !id.ends_with('.')
    && !id.contains("..")
    && id.chars().all(|c| is_id_char(c) || c == '.')
}

fn slot_default_name(id: &str) -> String {
  format!("st_slot_{}", id.replace('.', "_"))
}

/// `files = <folder of the addon>`: relative, inside the addon (no drive, no root, no `..`).
fn slot_files_valid(files: &str) -> bool {
  if files.is_empty() || files.contains(':') || files.starts_with('\\') || files.starts_with('/') {
    return false;
  }
  !files.split(['\\', '/']).any(|part| part == "..")
}

// ---------------------------------------------------------------------------------------------
// Paths: fsgame.ltx aliases
// ---------------------------------------------------------------------------------------------

/// `"a\b/c"` -> a path of the OS: the engine writes `\`, std::path on POSIX does not split on it.
fn rel_path(text: &str) -> PathBuf {
  text.split(['\\', '/']).filter(|p| !p.is_empty()).collect()
}

/// A path as the engine names it: absolute as is, relative from `base`.
fn path_from(base: &Path, text: &str) -> PathBuf {
  let direct = PathBuf::from(text);
  if direct.is_absolute() || text.starts_with('\\') || text.starts_with('/') {
    return direct;
  }
  base.join(rel_path(text))
}

struct FsAliases {
  game_root: PathBuf,
  /// alias (lower case, with `$`) -> (root, add)
  entries: HashMap<String, (String, String)>,
}

pub(crate) fn app_data_dir(root: &Path) -> PathBuf {
  FsAliases::load(&root.join(crate::consts::FSGAME_LTX), root).resolve("$app_data_root$", "appdata")
}

impl FsAliases {
  fn load(fsgame: &Path, game_root: &Path) -> Self {
    let mut entries = HashMap::new();
    if let Ok(bytes) = std::fs::read(fsgame) {
      // UTF-8 or cp1251 (an old fsgame.ltx with a non-ASCII absolute path)
      for raw in decode_text(&bytes).lines() {
        let line = strip_comment(raw).trim();
        let Some(eq) = line.find('=') else { continue };
        let alias = line[..eq].trim().to_ascii_lowercase();
        if !(alias.len() > 2 && alias.starts_with('$') && alias.ends_with('$')) {
          continue;
        }
        let fields: Vec<&str> = line[eq + 1..].split('|').map(str::trim).collect();
        let root = fields.get(2).copied().unwrap_or_default().to_string();
        let add = fields.get(3).copied().unwrap_or_default().to_string();
        entries.insert(alias, (root, add));
      }
    }
    Self {
      game_root: game_root.to_path_buf(),
      entries,
    }
  }

  fn resolve_inner(&self, alias: &str, depth: u32) -> Option<PathBuf> {
    if depth > 16 {
      return None;
    }
    let key = alias.to_ascii_lowercase();
    let Some((root, add)) = self.entries.get(&key) else {
      return (key == "$fs_root$").then(|| self.game_root.clone());
    };
    let base = if root.starts_with('$') {
      self.resolve_inner(root, depth + 1)?
    } else if root.is_empty() {
      self.game_root.clone()
    } else {
      path_from(&self.game_root, root)
    };
    Some(base.join(rel_path(add)))
  }

  /// The folder of an alias; `fallback` (relative to the game root) when fsgame.ltx does not name it.
  fn resolve(&self, alias: &str, fallback: &str) -> PathBuf {
    self.resolve_inner(alias, 0).unwrap_or_else(|| self.game_root.join(rel_path(fallback)))
  }

  /// `$alias$rest`, or a path relative to the game folder, or an absolute one (addons.ltx `path`).
  fn resolve_entry_path(&self, text: &str) -> Option<PathBuf> {
    if let Some(rest) = text.strip_prefix('$') {
      let close = rest.find('$')?;
      let alias = &text[..close + 2];
      let base = self.resolve_inner(alias, 0)?;
      return Some(base.join(rel_path(&rest[close + 1..])));
    }
    // LauncherEntryFolder: absolute (a drive, UNC) as is; "\addons\x" has no drive on Windows - from $fs_root$ too
    let direct = PathBuf::from(text);
    let absolute = if cfg!(windows) {
      direct.is_absolute()
    } else {
      text.starts_with(['\\', '/'])
    };
    if absolute {
      return Some(if cfg!(windows) { direct } else { Path::new("/").join(rel_path(text)) });
    }
    Some(self.game_root.join(rel_path(text)))
  }
}

// ---------------------------------------------------------------------------------------------
// String tables: configs\text\<lang>\*.xml
// ---------------------------------------------------------------------------------------------

fn decode_text(bytes: &[u8]) -> String {
  let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
  match std::str::from_utf8(bytes) {
    Ok(text) => text.to_string(),
    Err(_) => encoding_rs::WINDOWS_1251.decode(bytes).0.into_owned(),
  }
}

fn string_regex() -> &'static regex::Regex {
  static RE: OnceLock<regex::Regex> = OnceLock::new();
  RE.get_or_init(|| {
    regex::Regex::new(r#"(?s)<string\s+id\s*=\s*["']([^"']+)["'][^>]*>\s*(?:<text\s*/>|<text\s*>(.*?)</text\s*>)"#).expect("string table regex")
  })
}

fn color_regex() -> &'static regex::Regex {
  static RE: OnceLock<regex::Regex> = OnceLock::new();
  RE.get_or_init(|| regex::Regex::new(r"%c\[[^\]]*\]").expect("color regex"))
}

/// The text of a string as the player sees it: entities decoded, `\n` and color codes of the game dropped.
fn clean_string_text(raw: &str) -> String {
  let text = raw
    .replace("&lt;", "<")
    .replace("&gt;", ">")
    .replace("&quot;", "\"")
    .replace("&apos;", "'")
    .replace("&amp;", "&");
  let text = text.replace("\\n", " ");
  let text = color_regex().replace_all(&text, "");
  text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Texts of the `needed` ids from the `*.xml` of `dirs`; a later folder wins (it is mounted over the earlier).
fn read_strings(dirs: &[PathBuf], needed: &HashSet<String>) -> HashMap<String, String> {
  let mut out = HashMap::new();
  if needed.is_empty() {
    return out;
  }
  for dir in dirs {
    let Ok(read_dir) = std::fs::read_dir(dir) else { continue };
    let mut files: Vec<PathBuf> = read_dir
      .flatten()
      .map(|e| e.path())
      .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
      .collect();
    files.sort();
    for file in files {
      let Ok(bytes) = std::fs::read(&file) else { continue };
      let text = decode_text(&bytes);
      for caps in string_regex().captures_iter(&text) {
        let id = &caps[1];
        if !needed.contains(id) {
          continue;
        }
        let value = clean_string_text(caps.get(2).map(|m| m.as_str()).unwrap_or_default());
        if !value.is_empty() {
          out.insert(id.to_string(), value);
        }
      }
    }
  }
  out
}

// ---------------------------------------------------------------------------------------------
// Addons: discovery as addon_host.cpp does it
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Addon {
  id: String,
  dir: PathBuf,
  version: String,
  type_name: String,
  /// `[addon] type` is written (not empty); `false` — taken as `content`.
  type_declared: bool,
  manifest: SimpleIni,
}

struct ListEntry {
  id: String,
  path: String,
  enabled: bool,
}

struct AddonsLtx {
  exists: bool,
  error: Option<String>,
  is_list: bool,
  entries: Vec<ListEntry>,
  choices: Vec<(String, String)>,
}

fn read_addons_ltx(file: &Path, warnings: &mut Vec<String>) -> AddonsLtx {
  let mut out = AddonsLtx {
    exists: file.is_file(),
    error: None,
    is_list: false,
    entries: Vec::new(),
    choices: Vec::new(),
  };
  if !out.exists {
    return out;
  }
  let bytes = match std::fs::read(file) {
    Ok(bytes) => bytes,
    Err(e) => {
      out.error = Some(format!("cannot read the file: {}", e));
      return out;
    }
  };
  let ini = match SimpleIni::parse(&bytes, true, false) {
    Ok(ini) => ini,
    Err(e) => {
      out.error = Some(format!("syntax error: {}", e));
      return out;
    }
  };
  // A5: an entry whose `path` is not UTF-8 fails in the engine (the lossy text here would name another folder)
  let path_not_utf8: Vec<String> =
    super::addons_ltx::read_list(&bytes).entries.into_iter().filter(|e| e.path_not_utf8).map(|e| e.id).collect();

  if let Some(section) = ini.find(SLOTS_SECTION) {
    for (key, value) in &section.lines {
      let slot = key.to_ascii_lowercase();
      let provider = value.to_ascii_lowercase();
      if !is_valid_slot_id(&slot) || (!is_valid_addon_id(&provider) && provider != CORE_PROVIDER) {
        warnings.push(format!(
          "appdata/addons.ltx: [slots] '{} = {}': expected <slot> = <addon id> (a-z 0-9 _ ., or core), ignored",
          key, value
        ));
        continue;
      }
      if out.choices.iter().any(|(s, _)| *s == slot) {
        warnings.push(format!("appdata/addons.ltx: [slots] {} is there twice, the first one counts", slot));
        continue;
      }
      out.choices.push((slot, provider));
    }
  }

  out.is_list = ini.find("addons").is_some();
  for section in &ini.sections {
    if section.name == "addons" || section.name == SLOTS_SECTION || section.name == CONFLICTS_SECTION {
      continue;
    }
    let Some(id) = section.name.strip_prefix(LIST_ENTRY_PREFIX) else {
      warnings.push(format!("appdata/addons.ltx: unknown section [{}], ignored by the engine", section.name));
      continue;
    };
    out.is_list = true;
    if !is_valid_addon_id(id) {
      warnings.push(format!("appdata/addons.ltx: [{}]: invalid addon id, ignored", section.name));
      continue;
    }
    if out.entries.iter().any(|e| e.id == id) {
      warnings.push(format!("appdata/addons.ltx: [{}] is listed twice, the first one counts", section.name));
      continue;
    }
    if path_not_utf8.iter().any(|p| p == id) {
      // Listed, but the engine loads nothing of it
      warnings.push(format!("[addon:{}] {}", id, super::addons_ltx::PATH_NOT_UTF8));
      out.entries.push(ListEntry { id: id.to_string(), path: String::new(), enabled: false });
      continue;
    }
    out.entries.push(ListEntry {
      id: id.to_string(),
      path: section_value(section, "path").unwrap_or_default().to_string(),
      enabled: section_value(section, "enabled").map(is_true).unwrap_or(true),
    });
  }
  out
}

/// `-addon_dir <path>` (repeatable, the path may be quoted), as CollectCommandLineRoots.
fn command_line_roots(cmd_params: &str, game_root: &Path) -> Vec<PathBuf> {
  const KEY: &str = "-addon_dir ";
  let mut roots: Vec<PathBuf> = Vec::new();
  let mut rest = cmd_params;
  while let Some(at) = rest.find(KEY) {
    let mut p = rest[at + KEY.len()..].trim_start_matches(' ');
    let path;
    if let Some(quoted) = p.strip_prefix('"') {
      let end = quoted.find('"').unwrap_or(quoted.len());
      path = &quoted[..end];
      p = quoted.get(end + 1..).unwrap_or_default();
    } else {
      let end = p.find(' ').unwrap_or(p.len());
      path = &p[..end];
      p = &p[end..];
    }
    // AddRoot: a folder named twice is one root (no "duplicate id" for each of its addons)
    let root = path_from(game_root, path);
    if !path.is_empty() && !roots.iter().any(|r| same_folder(r, &root)) {
      roots.push(root);
    }
    rest = p;
  }
  roots
}

/// `-slot <slot>=<provider>` of the launch parameters (addon_slots.cpp CommandLineChoice: the last one counts, it wins
/// over `[slots]` for one start).
fn command_line_slot(cmd_params: &str, slot: &str) -> Option<String> {
  const KEY: &str = "-slot ";
  let mut found = None;
  let mut rest = cmd_params;
  while let Some(at) = rest.find(KEY) {
    rest = &rest[at + KEY.len()..];
    let token = rest.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    if let Some((name, provider)) = token.split_once('=') {
      if name == slot {
        found = (!provider.is_empty()).then(|| provider.to_string());
      }
    }
  }
  found
}

/// The pack of the next start from the launch parameters: `-level_pack <id>`, else `-slot world=<id>`
/// (level_pack.cpp RequestStartupLevelPack); `None` — `g_level_pack` of user.ltx.
fn command_line_level_pack(cmd_params: &str) -> Option<String> {
  const KEY: &str = "-level_pack ";
  if let Some(at) = cmd_params.find(KEY) {
    return Some(cmd_params[at + KEY.len()..].split_whitespace().next().unwrap_or_default().to_string());
  }
  command_line_slot(cmd_params, WORLD_SLOT)
}

fn same_folder(a: &Path, b: &Path) -> bool {
  match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
    (Ok(a), Ok(b)) => a == b,
    _ => a
      .to_string_lossy()
      .trim_end_matches(['\\', '/'])
      .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/'])),
  }
}

/// `<root>\<dir>\addon.ltx`, one level deep, by folder name. A folder whose name starts with '.' is no addon, as in
/// the engine (`DiscoverInRoot`, 11-catalog-distribution.md §11 E3: `.staging`, `.trash`, `.git`); one the list names
/// by its `path` is still read (that branch does not come here).
fn folders_in_root(root: &Path) -> Vec<PathBuf> {
  let Ok(read_dir) = std::fs::read_dir(root) else { return Vec::new() };
  let mut dirs: Vec<PathBuf> = read_dir
    .flatten()
    .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
    .map(|e| e.path())
    .filter(|p| p.is_dir() && p.join(MANIFEST).is_file())
    .collect();
  dirs.sort();
  dirs
}

/// The type of an addon whose manifest has no `[addon] type` (addon_host.cpp).
pub const DEFAULT_TYPE: &str = "content";
/// The reason the catalog refuses a package without `[addon] type` (the engine takes it as `content`).
pub const NO_TYPE_REASON: &str = "manifest has no [addon] type";

/// The manifest of a folder; `Err` with the reason when the engine marks the addon failed.
fn parse_manifest(dir: &Path) -> Result<Addon, String> {
  let bytes = std::fs::read(dir.join(MANIFEST)).map_err(|_| "cannot read manifest".to_string())?;
  let manifest = SimpleIni::parse(&bytes, true, true).map_err(|e| format!("manifest syntax error: {}", e))?;
  let id = manifest.get("addon", "id").ok_or("manifest has no [addon] id")?.to_string();
  if !is_valid_addon_id(&id) {
    return Err(format!("invalid [addon] id '{}'", id));
  }
  // No type (or `type =`): plain content, as the engine takes it (addon_host.cpp: "manifest has no [addon] type, treated
  // as content", 00-roadmap.md §5а decision 63); the catalog and the author mode still require the field
  let type_declared = manifest.get("addon", "type").is_some();
  let type_name = manifest.get("addon", "type").unwrap_or(DEFAULT_TYPE).to_ascii_lowercase();
  let version = manifest.get("addon", "version").unwrap_or("0.0.0").to_string();
  Ok(Addon {
    id,
    dir: dir.to_path_buf(),
    version,
    type_name,
    type_declared,
    manifest,
  })
}

/// The ids of `[addon] depends` (version conditions are not checked).
fn depends_ids(addon: &Addon) -> Vec<String> {
  let Some(depends) = addon.manifest.get("addon", "depends") else {
    return Vec::new();
  };
  depends
    .split(',')
    .filter_map(|entry| {
      let id: String = entry.trim().chars().take_while(|c| is_id_char(*c)).collect();
      (!id.is_empty()).then_some(id)
    })
    .collect()
}

/// The working addons in the engine's order: `-addon_dir` folders, then the list (or the scan of the addons folder).
fn discover_addons(aliases: &FsAliases, list: &AddonsLtx, cmd_params: &str, warnings: &mut Vec<String>) -> Vec<Addon> {
  let game_addons = aliases.resolve("$game_addons$", "addons");
  let mut found: Vec<Addon> = Vec::new();
  let add = |dir: &Path, expected: Option<&str>, found: &mut Vec<Addon>, warnings: &mut Vec<String>| match parse_manifest(dir) {
    Ok(addon) => {
      if let Some(expected) = expected.filter(|e| *e != addon.id) {
        warnings.push(format!(
          "[addon:{}] appdata/addons.ltx lists this folder as '{}', its addon.ltx has id '{}'",
          expected, expected, addon.id
        ));
      } else if found.iter().any(|a| a.id == addon.id) {
        warnings.push(format!("[addon:{}] duplicate id, skipped: {}", addon.id, dir.display()));
      } else {
        found.push(addon);
      }
    }
    Err(reason) => warnings.push(format!(
      "[addon:{}] {}: {}",
      expected.unwrap_or("?"),
      reason,
      dir.join(MANIFEST).display()
    )),
  };

  for root in command_line_roots(cmd_params, &aliases.game_root) {
    if same_folder(&root, &game_addons) {
      continue; // the addons folder of the game stays the game folder
    }
    for dir in folders_in_root(&root) {
      add(&dir, None, &mut found, warnings);
    }
  }
  if list.is_list {
    for entry in list.entries.iter().filter(|e| e.enabled) {
      let dir = if entry.path.is_empty() {
        Some(game_addons.join(&entry.id))
      } else {
        aliases.resolve_entry_path(&entry.path)
      };
      match dir {
        Some(dir) if dir.join(MANIFEST).is_file() => add(&dir, Some(&entry.id), &mut found, warnings),
        _ => warnings.push(format!(
          "[addon:{}] listed in appdata/addons.ltx, but the folder has no addon.ltx",
          entry.id
        )),
      }
    }
  } else {
    for dir in folders_in_root(&game_addons) {
      add(&dir, None, &mut found, warnings);
    }
  }

  // depends: an addon without its dependency fails, and so do the addons depending on it
  loop {
    let ids: HashSet<String> = found.iter().map(|a| a.id.clone()).collect();
    let before = found.len();
    found.retain(|addon| match depends_ids(addon).into_iter().find(|d| !ids.contains(d)) {
      Some(missing) => {
        warnings.push(format!("[addon:{}] missing dependency '{}'", addon.id, missing));
        false
      }
      None => true,
    });
    if found.len() == before {
      break;
    }
  }
  found
}

// ---------------------------------------------------------------------------------------------
// Slots
// ---------------------------------------------------------------------------------------------

struct Provider {
  id: String,
  name: String,
  description: Option<String>,
  version: Option<String>,
  builtin: bool,
  has_files: bool,
  text_dir: Option<PathBuf>, // gamedata\ of the set: its strings
}

struct Slot {
  id: String,
  name: String,
  owner: String,
  save_bound: bool,
  restart: bool,
  providers: Vec<Provider>,
}

fn make_slot(id: &str, owner: &str) -> Slot {
  Slot {
    id: id.to_string(),
    name: slot_default_name(id),
    owner: owner.to_string(),
    save_bound: false,
    restart: false,
    providers: vec![Provider {
      id: CORE_PROVIDER.into(),
      name: CORE_NAME.into(),
      description: None,
      version: None,
      builtin: true,
      has_files: true,
      text_dir: None,
    }],
  }
}

fn read_base_slots(file: &Path, slots: &mut Vec<Slot>, warnings: &mut Vec<String>) -> bool {
  let Some(bytes) = read_ltx_with_includes(file, 0) else { return false };
  let ini = SimpleIni::parse(&bytes, false, true).unwrap_or_default();
  for section in &ini.sections {
    if !is_valid_slot_id(&section.name) || slots.iter().any(|s| s.id == section.name) {
      warnings.push(format!(
        "[slots] {}: [{}] is not a slot id (a-z 0-9 _ .) or is there twice, ignored",
        SLOT_CATALOG, section.name
      ));
      continue;
    }
    let mut slot = make_slot(&section.name, CORE_PROVIDER);
    if let Some(name) = section_value(section, "name") {
      slot.name = name.to_string();
    }
    slot.save_bound = section_value(section, "save_bound").map(is_true).unwrap_or(false);
    slot.restart = section_value(section, "apply").is_some_and(|a| a.eq_ignore_ascii_case("restart"));
    if slot.save_bound && slot.restart {
      slot.restart = false;
    }
    slots.push(slot);
  }
  true
}

/// `[slots_declare] <addon id>.<name> = <string id>[, save_bound][, restart]`
fn declare_addon_slot(addon: &Addon, key: &str, value: &str, slots: &mut Vec<Slot>, warnings: &mut Vec<String>) {
  let id = key.trim().to_ascii_lowercase();
  let prefix = format!("{}.", addon.id);
  if !is_valid_slot_id(&id) || id.len() <= prefix.len() || !id.starts_with(&prefix) {
    warnings.push(format!(
      "[addon:{}] [slots_declare] '{}': a slot of an addon is named {}<name> (a-z 0-9 _ .), ignored",
      addon.id, key, prefix
    ));
    return;
  }
  if let Some(existing) = slots.iter().find(|s| s.id == id) {
    warnings.push(format!(
      "[addon:{}] [slots_declare] {} is declared already (by {}), ignored",
      addon.id, id, existing.owner
    ));
    return;
  }
  let mut slot = make_slot(&id, &addon.id);
  for (part, token) in value.split(',').map(str::trim).enumerate() {
    if part == 0 {
      if !token.is_empty() {
        slot.name = token.to_string();
      }
      continue;
    }
    match token.to_ascii_lowercase().as_str() {
      "save_bound" => slot.save_bound = true,
      "restart" => slot.restart = true,
      // The game switches such a slot during a game too (plans/ui_appearance_options); the launcher writes the choice
      // the same way
      "live" => {}
      "" => {}
      _ => warnings.push(format!(
        "[addon:{}] [slots_declare] {}: unknown flag '{}' (save_bound, restart, live), ignored",
        addon.id, id, token
      )),
    }
  }
  if slot.save_bound && slot.restart {
    slot.restart = false;
  }
  slots.push(slot);
}

fn add_provider(
  addon: &Addon, section: &IniSection, set: &str, slots: &mut [Slot], ids: &HashSet<&str>, warnings: &mut Vec<String>,
) {
  // Match addon_slots.cpp. A literal slot declared by an older addon takes precedence.
  let mut slot_id = set;
  let mut provider = addon.id.clone();
  if !slots.iter().any(|s| s.id == set) {
    if let Some((parent, key)) = set.rsplit_once(".variant.") {
      provider = format!("{}__{}", addon.id, key);
      if key.is_empty() || key.starts_with('_') || key.contains("__")
        || !is_valid_addon_id(&provider) || ids.contains(provider.as_str())
      {
        warnings.push(format!("[addon:{}] [slot.{}]: invalid or reserved variant id '{}', ignored", addon.id, set, provider));
        return;
      }
      slot_id = parent;
    }
  }
  if slot_id == WORLD_SLOT {
    warnings.push(format!(
      "[addon:{}] [slot.{}]: the location packs (type = location, [location]) provide it, ignored",
      addon.id, WORLD_SLOT
    ));
    return;
  }
  let Some(slot) = slots.iter_mut().find(|s| s.id == slot_id) else {
    warnings.push(format!("[addon:{}] [slot.{}]: no such slot, ignored", addon.id, slot_id));
    return;
  };
  if slot.providers.iter().any(|p| p.id == provider) {
    warnings.push(format!("[addon:{}] [slot.{}]: provider '{}' already exists, ignored", addon.id, set, provider));
    return;
  }
  let files = section_value(section, "files")
    .map(str::to_string)
    .unwrap_or_else(|| format!("{}\\{}\\", SLOT_DEFAULT_FILES, set));
  if !slot_files_valid(&files) {
    warnings.push(format!(
      "[addon:{}] [slot.{}] files = {}: a folder inside the addon is expected, the provider is ignored",
      addon.id, slot.id, files
    ));
    return;
  }
  let gamedata = addon.dir.join(rel_path(&files)).join("gamedata");
  let has_files = gamedata.is_dir();
  if !has_files {
    warnings.push(format!(
      "[addon:{}] [slot.{}]: no folder {}gamedata, the provider brings no files",
      addon.id, slot.id, files
    ));
  }
  slot.providers.push(Provider {
    name: section_value(section, "name").unwrap_or(&provider).to_string(),
    id: provider,
    description: section_value(section, "description").map(str::to_string),
    version: Some(addon.version.clone()),
    builtin: false,
    has_files,
    text_dir: has_files.then_some(gamedata),
  });
}

/// The built-in pack: `misc\level_pack\level_pack.ltx` of the base (level_pack.cpp ReadBuiltinPack).
fn builtin_pack(config_dir: &Path) -> Provider {
  let ini = read_ltx_with_includes(&config_dir.join(rel_path(LEVEL_PACK_CONFIG)), 0)
    .and_then(|b| SimpleIni::parse(&b, false, true).ok())
    .unwrap_or_default();
  let id = ini.get("level_pack", "id").unwrap_or(LEVEL_PACK_DEFAULT_ID).to_string();
  Provider {
    name: ini
      .get("level_pack", "name")
      .map(str::to_string)
      .unwrap_or_else(|| format!("{}{}", LEVEL_PACK_NAME_PREFIX, id)),
    description: ini.get("level_pack", "description").map(str::to_string),
    version: Some(ini.get("level_pack", "version").unwrap_or("0.0.0").to_string()),
    id,
    builtin: true,
    has_files: true,
    text_dir: None,
  }
}

/// `g_level_pack <id>` of user.ltx; empty — the built-in pack.
fn read_level_pack_cvar(user_ltx: &Path) -> String {
  let Ok(bytes) = std::fs::read(user_ltx) else { return String::new() };
  for line in bytes.split(|&b| b == b'\n') {
    let text = String::from_utf8_lossy(line);
    let mut tokens = text.split_whitespace();
    if tokens.next() == Some("g_level_pack") {
      return tokens.next().unwrap_or_default().to_ascii_lowercase();
    }
  }
  String::new()
}

fn lang_dirs(lang: &str) -> [&'static str; 2] {
  if lang.eq_ignore_ascii_case("en") {
    ["eng", "rus"]
  } else {
    ["rus", "eng"]
  }
}

/// Everything the "Appearance" screen shows. Never fails: what cannot be read is reported in the state.
pub fn read_state(layout: &GameLayout) -> SlotsState {
  let aliases = FsAliases::load(&layout.fsgame, &layout.game_root);
  let app_data = aliases.resolve("$app_data_root$", "appdata");
  let config_dir = aliases.resolve("$game_config$", "gamedata\\configs");
  let addons_ltx = app_data.join(ADDONS_LTX);
  let mut warnings = Vec::new();

  let list = read_addons_ltx(&addons_ltx, &mut warnings);
  let addons = discover_addons(&aliases, &list, &layout.cmd_params, &mut warnings);

  // Slots of the base, then world, then slots of the addons, then their providers (addon_slots.cpp Init)
  let mut slots: Vec<Slot> = Vec::new();
  let catalog_found = read_base_slots(&config_dir.join(rel_path(SLOT_CATALOG)), &mut slots, &mut warnings);
  if !catalog_found {
    warnings.push(format!(
      "[slots] '{}' not found: the base declares the slot {} only",
      config_dir.join(rel_path(SLOT_CATALOG)).display(),
      WORLD_SLOT
    ));
  }
  if !slots.iter().any(|s| s.id == WORLD_SLOT) {
    let mut world = make_slot(WORLD_SLOT, CORE_PROVIDER);
    world.name = WORLD_NAME.into();
    slots.insert(0, world);
  }
  {
    let world = slots.iter_mut().find(|s| s.id == WORLD_SLOT).expect("world slot");
    world.save_bound = true;
    world.restart = false;
    world.providers = vec![builtin_pack(&config_dir)];
    for addon in addons.iter().filter(|a| a.type_name == LOCATION_TYPE) {
      if world.providers.iter().any(|p| p.id == addon.id) {
        // InitLevelPacks: the built-in pack (or another pack) has this id already
        warnings.push(format!(
          "[level_pack] addon '{}': a location pack with this id is there already, left out",
          addon.id
        ));
        continue;
      }
      let gamedata = addon.dir.join("gamedata");
      if !gamedata.join("spawns").join("all.spawn").is_file() {
        warnings.push(format!(
          "[level_pack] addon '{}' (type = location) has no gamedata\\spawns\\all.spawn, it is not a location pack",
          addon.id
        ));
        continue;
      }
      world.providers.push(Provider {
        id: addon.id.clone(),
        name: addon
          .manifest
          .get("location", "name")
          .map(str::to_string)
          .unwrap_or_else(|| format!("{}{}", LEVEL_PACK_NAME_PREFIX, addon.id)),
        description: addon.manifest.get("location", "description").map(str::to_string),
        version: Some(addon.version.clone()),
        builtin: false,
        has_files: true,
        text_dir: Some(gamedata),
      });
    }
  }
  for addon in &addons {
    if let Some(declare) = addon.manifest.find("slots_declare") {
      for (key, value) in &declare.lines {
        declare_addon_slot(addon, key, value, &mut slots, &mut warnings);
      }
    }
  }
  let ids: HashSet<_> = addons.iter().map(|addon| addon.id.as_str()).collect();
  for addon in &addons {
    for section in &addon.manifest.sections {
      if let Some(slot_id) = section.name.strip_prefix(SLOT_SECTION_PREFIX).filter(|s| !s.is_empty()) {
        add_provider(addon, section, slot_id, &mut slots, &ids, &mut warnings);
      }
    }
  }

  // The choice of the next start
  let user_ltx = layout.user_ltx.clone().unwrap_or_else(|| app_data.join(USER_LTX));
  let level_pack = read_level_pack_cvar(&user_ltx);
  let mut unknown_choices = Vec::new();
  for (slot, provider) in &list.choices {
    if slot == WORLD_SLOT {
      warnings.push(format!(
        "appdata/addons.ltx [slots] world = {}: the location pack is chosen by g_level_pack, ignored",
        provider
      ));
    } else if !slots.iter().any(|s| s.id == *slot) {
      unknown_choices.push(SlotChoice {
        slot: slot.clone(),
        provider: provider.clone(),
      });
    }
  }

  // Strings: the sets of providers and the packs (only theirs are new), the base, then the common content
  // of the addons (mounted over the base)
  let mut needed: HashSet<String> = HashSet::new();
  for slot in &slots {
    needed.insert(slot.name.clone());
    for provider in &slot.providers {
      needed.insert(provider.name.clone());
      if let Some(d) = &provider.description {
        needed.insert(d.clone());
      }
    }
  }
  let mut strings: HashMap<String, String> = HashMap::new();
  for lang in lang_dirs(&layout.lang) {
    let text_in = |gamedata_or_configs: &Path, configs: bool| -> PathBuf {
      let configs_dir = if configs {
        gamedata_or_configs.to_path_buf()
      } else {
        gamedata_or_configs.join("configs")
      };
      configs_dir.join("text").join(lang)
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for slot in &slots {
      for provider in &slot.providers {
        if let Some(gamedata) = &provider.text_dir {
          dirs.push(text_in(gamedata, false));
        }
      }
    }
    dirs.push(text_in(&config_dir, true));
    for addon in addons.iter().filter(|a| a.type_name != LOCATION_TYPE) {
      dirs.push(text_in(&addon.dir.join("gamedata"), false));
    }
    let missing: HashSet<String> = needed.iter().filter(|id| !strings.contains_key(*id)).cloned().collect();
    for (id, text) in read_strings(&dirs, &missing) {
      strings.entry(id).or_insert(text);
    }
  }
  let text_of = |id: &str| strings.get(id).cloned().unwrap_or_else(|| id.to_string());

  // The launch parameters win over [slots] and g_level_pack for the start (ChosenProvider, RequestStartupLevelPack)
  let cmd_level_pack = command_line_level_pack(&layout.cmd_params);
  if let Some(pack) = &cmd_level_pack {
    warnings.push(format!(
      "launch parameters: the location pack '{}' is taken instead of g_level_pack",
      pack
    ));
  }
  let mut cmd_choices: HashMap<String, String> = HashMap::new();
  for slot in slots.iter().filter(|s| s.id != WORLD_SLOT) {
    if let Some(provider) = command_line_slot(&layout.cmd_params, &slot.id) {
      warnings.push(format!(
        "launch parameters: -slot {}={} is taken instead of appdata/addons.ltx [slots]",
        slot.id, provider
      ));
      cmd_choices.insert(slot.id.clone(), provider);
    }
  }

  let views = slots
    .into_iter()
    .map(|slot| {
      let world = slot.id == WORLD_SLOT;
      let stored_choice = if world {
        None
      } else {
        list.choices.iter().find(|(s, _)| *s == slot.id).map(|(_, p)| p.clone())
      };
      let wanted = if world {
        cmd_level_pack.clone().unwrap_or_else(|| level_pack.clone())
      } else {
        cmd_choices.get(&slot.id).cloned().or_else(|| stored_choice.clone()).unwrap_or_default()
      };
      let found = slot.providers.iter().find(|p| p.id == wanted).map(|p| p.id.clone());
      let fallback = slot.providers.first().map(|p| p.id.clone()).unwrap_or_else(|| CORE_PROVIDER.into());
      let stored_missing = !world
        && stored_choice
          .as_deref()
          .is_some_and(|c| c != CORE_PROVIDER && !slot.providers.iter().any(|p| p.id == c));
      SlotView {
        name: text_of(&slot.name),
        name_id: slot.name,
        owner: slot.owner,
        save_bound: slot.save_bound,
        restart: slot.restart,
        choose_in_game: world,
        selected: found.unwrap_or(fallback),
        stored_choice,
        stored_missing,
        providers: slot
          .providers
          .into_iter()
          .map(|p| ProviderView {
            name: text_of(&p.name),
            name_id: p.name,
            description: p.description.as_deref().map(|d| text_of(d)),
            description_id: p.description,
            version: p.version,
            builtin: p.builtin,
            has_files: p.has_files,
            id: p.id,
          })
          .collect(),
        id: slot.id,
      }
    })
    .collect();

  SlotsState {
    game_root: layout.game_root.display().to_string(),
    addons_ltx_path: addons_ltx.display().to_string(),
    addons_ltx_exists: list.exists,
    addons_ltx_is_list: list.is_list,
    addons_ltx_error: list.error,
    catalog_found,
    addons_active: addons.len(),
    slots: views,
    unknown_choices,
    warnings,
    game_running: false,
  }
}

// ---------------------------------------------------------------------------------------------
// The write: appdata\addons.ltx [slots], line by line (addon_host.cpp WriteSlotChoice -> WriteLauncherLine)
// ---------------------------------------------------------------------------------------------

/// The new text of addons.ltx with `<slot> = <provider>` in its first `[slots]`; `core` (or empty) removes the
/// line. `None` — nothing changes. Every other line keeps its bytes and its line end (`addons_ltx::edit_line`).
pub fn edit_slot_choice(text: Option<&[u8]>, slot: &str, provider: &str) -> Option<Vec<u8>> {
  let slot_id = slot.to_ascii_lowercase();
  let provider_id = provider.to_ascii_lowercase();
  let value = if provider_id == CORE_PROVIDER { "" } else { provider_id.as_str() };
  super::addons_ltx::edit_line(text, SLOTS_SECTION, &slot_id, value)
}

/// Writes the choice into `file` (created with `[slots]` only when missing: such a file is no list of addons).
/// `Ok(false)` — the file already says so.
pub fn write_slot_choice(file: &Path, slot: &str, provider: &str) -> Result<bool> {
  let provider_id = provider.to_ascii_lowercase();
  let edit = super::addons_ltx::LineEdit {
    section: SLOTS_SECTION,
    key: slot.to_ascii_lowercase(),
    value: if provider_id == CORE_PROVIDER { String::new() } else { provider_id },
  };
  super::addons_ltx::write_lines(file, &[edit])
}

// ---------------------------------------------------------------------------------------------
// For the report of the merge (service::merge_report)
// ---------------------------------------------------------------------------------------------

/// Where the game keeps its files: `$app_data_root$\addons.ltx` and the folder of addons_report.json — `$logs$`, else
/// `$app_data_root$` itself, as `WriteAddonsReport` picks it (addon_content.cpp: `FS.path_exist("$logs$") ? "$logs$" :
/// "$app_data_root$"`).
pub fn app_paths(layout: &GameLayout) -> (PathBuf, PathBuf) {
  let aliases = FsAliases::load(&layout.fsgame, &layout.game_root);
  let app_data = aliases.resolve("$app_data_root$", "appdata");
  let logs = aliases.resolve_inner("$logs$", 0).unwrap_or_else(|| app_data.clone());
  (app_data.join(ADDONS_LTX), logs)
}

/// The lines of `[conflicts]` of addons.ltx (key, value) as the engine reads them. `Ok(None)` — no file;
/// `Err` — the engine ignores the file whole (cannot be read, syntax error).
pub fn read_conflict_lines(file: &Path) -> Result<Option<Vec<(String, String)>>, String> {
  let bytes = match std::fs::read(file) {
    Ok(bytes) => bytes,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
    Err(e) => return Err(format!("cannot read the file: {}", e)),
  };
  let ini = SimpleIni::parse(&bytes, true, false).map_err(|e| format!("syntax error: {}", e))?;
  Ok(Some(ini.find(CONFLICTS_SECTION).map(|s| s.lines.clone()).unwrap_or_default()))
}

// ---------------------------------------------------------------------------------------------
// For the addons of the catalog (service::addon_install, 11-catalog-distribution.md §8)
// ---------------------------------------------------------------------------------------------

/// `Err` — the engine ignores the whole addons.ltx (a syntax error of its strict reader): a list written into such a
/// file would not work, the launcher refuses to edit it.
///
/// The checks of `ParseSimpleIni` (addon_host.cpp) on the bytes as the engine has them: the BOM is skipped at the
/// start of the file only (further down it is text: `<BOM>[x]` is a key, not a header), `Trim` cuts ' ', '\t', '\r',
/// '\n' only (a no-break space or a form feed is text: `[a]<NBSP>` is text after the header, `<FF> = 1` a key).
pub fn check_addons_ltx(bytes: &[u8]) -> Result<(), String> {
  use super::addons_ltx::{trim_engine, UTF8_BOM};
  let bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
  let mut in_section = false;
  for (index, raw) in bytes.split(|&b| b == b'\n').enumerate() {
    let line = trim_engine(strip_comment_bytes(raw));
    if line.is_empty() {
      continue;
    }
    let error = |what: &str| Err(format!("syntax error: {} (line {})", what, index + 1));
    if line[0] == b'[' {
      let Some(close) = line.iter().position(|&b| b == b']') else {
        return error("section header without ']'");
      };
      if !trim_engine(&line[close + 1..]).is_empty() {
        return error("unexpected text after section header (inheritance is not supported)");
      }
      if trim_engine(&line[1..close]).is_empty() {
        return error("empty section name");
      }
      in_section = true;
      continue;
    }
    if line[0] == b'#' {
      return error("directives such as #include are not supported");
    }
    if !in_section {
      return error("value outside of any section");
    }
    let key = match line.iter().position(|&b| b == b'=') {
      Some(eq) => trim_engine(&line[..eq]),
      None => line,
    };
    if key.is_empty() {
      return error("empty key");
    }
  }
  Ok(())
}

/// Where the addons of an install live: `$game_addons$`, `$app_data_root$\addons.ltx`, `$app_data_root$\addons\`
/// (the data of the addons, 08 §4.6).
#[derive(Debug, Clone)]
pub struct AddonPaths {
  pub game_root: PathBuf,
  pub addons_dir: PathBuf,
  pub addons_ltx: PathBuf,
  pub addons_data: PathBuf,
}

pub fn addon_paths(layout: &GameLayout) -> AddonPaths {
  let aliases = FsAliases::load(&layout.fsgame, &layout.game_root);
  let app_data = aliases.resolve("$app_data_root$", "appdata");
  AddonPaths {
    game_root: layout.game_root.clone(),
    addons_dir: aliases.resolve("$game_addons$", "addons"),
    addons_ltx: app_data.join(ADDONS_LTX),
    addons_data: app_data.join("addons"),
  }
}

/// `$game_data$` of the install: the loose files of the base (a file of the base packed into `database\` is not
/// there).
pub fn game_data_dir(layout: &GameLayout) -> PathBuf {
  FsAliases::load(&layout.fsgame, &layout.game_root).resolve("$game_data$", "gamedata")
}

/// `path` of an `[addon.<id>]` as the engine resolves it (`$alias$rest`, relative to the game folder, absolute).
pub fn resolve_list_path(layout: &GameLayout, text: &str) -> Option<PathBuf> {
  FsAliases::load(&layout.fsgame, &layout.game_root).resolve_entry_path(text)
}

/// What the launcher needs of a manifest (`addon.ltx`) to order, check and show an installed addon.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestInfo {
  pub id: String,
  pub version: String,
  pub type_name: String,
  /// `[addon] type` is written; `false` — the engine takes the addon as `content` ([`DEFAULT_TYPE`]) with a warning,
  /// a package of the catalog is refused.
  pub type_declared: bool,
  pub depends: String,
  pub conflicts: String,
  pub load_after: String,
  /// `[addon] patches`: the addons this compatibility patch is made for (`CheckPatchTargets`, addon_host.cpp: it is
  /// skipped unless all of them load, and it loads after them).
  pub patches: String,
  /// `[addon] api_min`, empty — not set.
  pub api_min: String,
  /// `[plugin] api_min`, empty — not set or no plugin.
  pub plugin_api_min: String,
  pub has_plugin: bool,
  /// `[plugin] name`: the library `bin/<os>/<arch>/<name>.<ext>` beside addon.ltx.
  pub plugin_name: String,
  /// `[plugin] required = true`: the addon fails without its plugin (a first party addon so marked cannot be
  /// disabled, 11 R13).
  pub plugin_required: bool,
  /// The masks of `[private]` (one a key): files kept out of the common file system (files.md, "[private]").
  pub private_masks: Vec<String>,
  /// `[addon] name`, empty — not set (the light list of installed addons shows the id then).
  pub name: String,
  /// `[addon] game` as written (plans/addon_game_compat/plan.md §3), empty — not set. Read by the launcher only (the
  /// engine skips the key).
  pub games: String,
}

/// The manifest of `dir`; `Err` with the reason the engine would give.
pub fn read_manifest_info(dir: &Path) -> Result<ManifestInfo, String> {
  let addon = parse_manifest(dir)?;
  let get = |section: &str, key: &str| addon.manifest.get(section, key).unwrap_or_default().to_string();
  Ok(ManifestInfo {
    name: get("addon", "name"),
    depends: get("addon", "depends"),
    conflicts: get("addon", "conflicts"),
    load_after: get("addon", "load_after"),
    patches: get("addon", "patches"),
    api_min: get("addon", "api_min"),
    games: get("addon", "game"),
    plugin_api_min: get("plugin", "api_min"),
    has_plugin: addon.manifest.find("plugin").is_some(),
    plugin_name: get("plugin", "name"),
    plugin_required: addon.manifest.get("plugin", "required").map(is_true).unwrap_or(false),
    private_masks: addon
      .manifest
      .find("private")
      .map(|s| s.lines.iter().map(|(k, _)| k.clone()).filter(|k| !k.is_empty()).collect())
      .unwrap_or_default(),
    id: addon.id,
    version: addon.version,
    type_name: addon.type_name,
    type_declared: addon.type_declared,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn edit(text: Option<&str>, slot: &str, provider: &str) -> Option<String> {
    edit_slot_choice(text.map(str::as_bytes), slot, provider).map(|b| String::from_utf8(b).unwrap())
  }

  #[test]
  fn cursor_variants_share_a_slot_and_round_trip() {
    let root = std::env::temp_dir().join(format!("gw_variant_test_{}", std::process::id()));
    let set = root.join("slots/ui.cursor.variant.frost/gamedata");
    std::fs::create_dir_all(&set).unwrap();
    let text = "[addon]\nid = pack\ntype = ui\n[slot.ui.cursor]\nname = one\n[slot.ui.cursor.variant.frost]\nname = ice\n";
    std::fs::write(root.join(MANIFEST), text).unwrap();
    let addon = parse_manifest(&root).unwrap();
    let mut slots = vec![make_slot("ui.cursor", CORE_PROVIDER), make_slot(WORLD_SLOT, CORE_PROVIDER)];
    let ids = HashSet::from(["pack", "pack__taken"]);
    let mut warnings = Vec::new();
    for section in &addon.manifest.sections {
      if let Some(key) = section.name.strip_prefix(SLOT_SECTION_PREFIX) {
        add_provider(&addon, section, key, &mut slots, &ids, &mut warnings);
      }
    }
    assert!(warnings.iter().all(|w| w.contains("no folder")), "{warnings:?}");
    let p = &slots[0].providers;
    assert_eq!(p.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["core", "pack", "pack__frost"]);
    assert_eq!(p[2].name, "ice");
    assert_eq!(p[2].text_dir.as_deref(), Some(set.as_path()));
    let choice = root.join("addons.ltx");
    write_slot_choice(&choice, "ui.cursor", &p[2].id).unwrap();
    assert_eq!(read_addons_ltx(&choice, &mut warnings).choices, vec![("ui.cursor".into(), "pack__frost".into())]);
    for name in ["ui.cursor.variant.frost", "ui.cursor.variant.taken", "ui.cursor.variant.a.b",
                 "ui.cursor.variant._", "ui.cursor.variant.", "world.variant.bad"] {
      add_provider(&addon, &addon.manifest.sections[1], name, &mut slots, &ids, &mut warnings);
    }
    assert_eq!(slots[0].providers.len(), 3);
    assert_eq!(slots[1].providers.len(), 1);
    std::fs::remove_dir_all(&root).unwrap();
  }

  #[test]
  fn skips_dot_folders_like_engine() {
    // addons\.staging, .trash, .git: no addons even with addon.ltx inside (DiscoverInRoot)
    let root = std::env::temp_dir().join(format!("gw_slots_dot_test_{}", std::process::id()));
    for name in ["a_addon", ".hidden", ".staging"] {
      std::fs::create_dir_all(root.join(name)).unwrap();
      std::fs::write(root.join(name).join(MANIFEST), "[addon]\nid = x\n").unwrap();
    }
    let found = folders_in_root(&root);
    std::fs::remove_dir_all(&root).ok();
    assert_eq!(found, vec![root.join("a_addon")]);
  }

  /// Decision 63: a manifest without `[addon] type` (or with `type =`) is plain content, as the engine takes it
  /// (addon_host.cpp "manifest has no [addon] type, treated as content"); `type_declared` tells the catalog to refuse it.
  #[test]
  fn a_manifest_without_type_is_content() {
    let root = std::env::temp_dir().join(format!("gw_slots_no_type_test_{}", std::process::id()));
    let read = |text: &str| {
      std::fs::create_dir_all(&root).unwrap();
      std::fs::write(root.join(MANIFEST), text).unwrap();
      read_manifest_info(&root)
    };
    let none = read("[addon]\nid = plain\nversion = 1.0.0\n").unwrap();
    assert_eq!((none.type_name.as_str(), none.type_declared), (DEFAULT_TYPE, false));
    let empty = read("[addon]\nid = plain\nversion = 1.0.0\ntype =\n").unwrap();
    assert_eq!((empty.type_name.as_str(), empty.type_declared), (DEFAULT_TYPE, false));
    let ui = read("[addon]\nid = plain\nversion = 1.0.0\ntype = UI\n").unwrap();
    assert_eq!((ui.type_name.as_str(), ui.type_declared), ("ui", true));
    // The id is still required
    assert!(read("[addon]\nversion = 1.0.0\n").is_err());
    std::fs::remove_dir_all(&root).ok();
  }

  #[test]
  fn keeps_list_and_unknown_sections() {
    let text = "[addons]\r\nformat = 1\r\n\r\n[addon.a]\r\nenabled = true ; on\r\n\r\n[slots]\r\nui.main_menu = a\r\n\r\n[file_winners]\r\nx = y\r\n";
    let out = edit(Some(text), "ui.hud", "b").unwrap();
    assert_eq!(out, "[addons]\r\nformat = 1\r\n\r\n[addon.a]\r\nenabled = true ; on\r\n\r\n[slots]\r\nui.main_menu = a\r\nui.hud = b\r\n\r\n[file_winners]\r\nx = y\r\n");
    let out = edit(Some(&out), "UI.Main_Menu", "core").unwrap();
    assert_eq!(
      out,
      "[addons]\r\nformat = 1\r\n\r\n[addon.a]\r\nenabled = true ; on\r\n\r\n[slots]\r\nui.hud = b\r\n\r\n[file_winners]\r\nx = y\r\n"
    );
    assert_eq!(edit(Some(&out), "ui.hud", "b"), None);
    assert_eq!(edit(Some(&out), "ui.pda", "core"), None);
  }

  #[test]
  fn creates_section_and_file() {
    assert_eq!(
      edit(Some("[addons]\nformat = 1\n\n"), "ui.hud", "b").unwrap(),
      "[addons]\nformat = 1\n\n[slots]\nui.hud = b\n"
    );
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(edit(None, "ui.hud", "b").unwrap(), format!("[slots]{eol}ui.hud = b{eol}"));
    assert_eq!(edit(None, "ui.hud", "core"), None);
    assert_eq!(edit(Some("[slots]\nui.hud = a"), "ui.hud", "c").unwrap(), "[slots]\nui.hud = c");
  }

  #[test]
  fn parses_like_engine() {
    let ini = SimpleIni::parse(
      b"\xEF\xBB\xBF[Addon]\nid = x ; c\nname = \"q\"\n[slot.ui.hud]\nname = st_a // c\n",
      true,
      true,
    )
    .unwrap();
    assert_eq!(ini.get("addon", "id"), Some("x"));
    assert_eq!(ini.get("addon", "name"), Some("q"));
    assert_eq!(ini.get("slot.ui.hud", "name"), Some("st_a"));
    assert!(SimpleIni::parse(b"[a]:b\n", true, true).is_err());
    assert!(SimpleIni::parse(b"[a]:b\n#include \"x\"\nk = v\n", false, true).is_ok());
    // CInifile inheritance in the files of the base: the own key wins, the rest comes from the parent
    let ini = SimpleIni::parse(b"[base]\nsave_bound = true\napply = restart\n[ui.x]:Base\napply = menu\n", false, true).unwrap();
    assert_eq!(ini.get("ui.x", "apply"), Some("menu"));
    assert_eq!(ini.get("ui.x", "save_bound"), Some("true"));
  }

  #[test]
  fn keeps_conflicts_and_stops_at_broken_header() {
    let text = "[slots]\nui.hud = a\n[conflicts\nui.pda = b\n[conflicts]\npair:a = b\nfile:textures\\x.dds = core\n";
    // The engine ends [slots] at any '[' line: ui.pda below the broken header is not a line of [slots]
    let out = edit(Some(text), "ui.pda", "c").unwrap();
    assert_eq!(out, "[slots]\nui.hud = a\nui.pda = c\n[conflicts\nui.pda = b\n[conflicts]\npair:a = b\nfile:textures\\x.dds = core\n");
    let mut warnings = Vec::new();
    let dir = std::env::temp_dir().join(format!("gw_slots_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(ADDONS_LTX);
    std::fs::write(&file, "[slots]\nui.hud = a\n\n[conflicts]\npair:a = b\n").unwrap();
    let list = read_addons_ltx(&file, &mut warnings);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(list.error.is_none() && !list.is_list);
    assert_eq!(list.choices, vec![("ui.hud".to_string(), "a".to_string())]);
    assert!(warnings.is_empty(), "{:?}", warnings);
  }

  #[test]
  fn command_line_choices() {
    let cmd = "-dbg -slot ui.hud=a -slot UI.HUD=B -slot world=pack_x -nointro";
    assert_eq!(command_line_slot(cmd, "ui.hud").as_deref(), Some("b"));
    assert_eq!(command_line_slot(cmd, "ui.pda"), None);
    assert_eq!(command_line_level_pack(cmd).as_deref(), Some("pack_x"));
    assert_eq!(command_line_level_pack("-level_pack gw_x -slot world=y").as_deref(), Some("gw_x"));
  }

  #[test]
  fn reads_strings_and_roots() {
    assert_eq!(clean_string_text("A &amp; B\\n%c[255,0,0,0]C"), "A & B C");
    let roots = command_line_roots("-dbg -addon_dir \"D:\\a b\" -addon_dir x\\y -nointro", Path::new("C:\\g"));
    assert_eq!(roots.len(), 2);
    assert!(roots[0].ends_with("a b") && roots[1].ends_with("y"));
    assert!(is_valid_slot_id("ui.main_menu") && !is_valid_slot_id("ui..x") && !is_valid_slot_id(".x"));
  }

  /// addons.ltx as `ParseSimpleIni` checks it: `Trim` cuts ' ', '\t', '\r', '\n' only, the BOM goes at the start of
  /// the file only.
  #[test]
  fn addons_ltx_check_like_engine() {
    let err = |text: &[u8]| check_addons_ltx(text).unwrap_err();
    assert_eq!(check_addons_ltx(b"\xEF\xBB\xBF[addons] ; c\r\nformat = 1\r\n\r\n[addon.a]\r\nenabled\r\n"), Ok(()));
    assert_eq!(err(b"[addon.a\n"), "syntax error: section header without ']' (line 1)");
    assert_eq!(err(b"[addons]\n \t= 1\r\n"), "syntax error: empty key (line 2)");
    assert_eq!(err(b"\n\nformat = 1\n"), "syntax error: value outside of any section (line 3)");
    assert_eq!(err(b"[ ]\n"), "syntax error: empty section name (line 1)");
    assert_eq!(err(b"[a]:b\n"), "syntax error: unexpected text after section header (inheritance is not supported) (line 1)");
    assert_eq!(err(b"[a]\n#include \"x.ltx\"\n"), "syntax error: directives such as #include are not supported (line 2)");
    // Unicode blanks and other control bytes are text for the engine (str::trim would cut them)
    assert!(err(b"[addons]\xC2\xA0\n").starts_with("syntax error: unexpected text after section header"));
    assert_eq!(check_addons_ltx(b"[addons]\n\xC2\xA0#include \"x\"\n"), Ok(()));
    assert_eq!(check_addons_ltx(b"[addons]\n\x0C = 1\n\x0B\n"), Ok(()));
    assert_eq!(check_addons_ltx("[\u{3000}]\n".as_bytes()), Ok(()));
    // A BOM below the start is text of its line: a key of the section above, outside of any section an error
    assert_eq!(check_addons_ltx(b"[addons]\n\xEF\xBB\xBF[addon.a]\n"), Ok(()));
    assert_eq!(err(b"\n\xEF\xBB\xBF[addons]\n"), "syntax error: value outside of any section (line 2)");
    assert_eq!(err(b"\xEF\xBB\xBF\xEF\xBB\xBF[addons]\n"), "syntax error: value outside of any section (line 1)");
  }
}
