//! The workshop of the author, "Мастерская" (plans/addon_workshop/plan.md, impl.md): the own addons of a player —
//! made from the built-in template, edited (the card `catalog/`, the manifest `addon.ltx`), kept in git (only the
//! card, D2), published through the repo of the official catalog or an own one. The commands are
//! `handlers/workshop.rs`; git — `workshop_git`, GitHub — `workshop_github`, the template — `workshop_template`.
//!
//! The folder of an addon is the source of truth (D5): the config keeps only its path, id and the way it is published.
//! Every write stays inside the folder of the addon: the card only into `catalog/`, the manifest only `addon.ltx`.
//! Errors: `WORKSHOP_ERR_*` codes, `CODE: detail`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use base64::Engine;
use serde::{Deserialize, Serialize};

use super::addon_author::{self as author, Ltx};
use super::addon_catalog as cat;
use super::workshop_git as git;
use super::workshop_template as tpl;
use crate::configs::AppConfig::{WorkshopEntry, WorkshopMode};

pub const ERR_BAD_ID: &str = "WORKSHOP_ERR_BAD_ID";
pub const ERR_SCRIPT_ID: &str = "WORKSHOP_ERR_SCRIPT_ID";
pub const ERR_BAD_GAME: &str = "WORKSHOP_ERR_BAD_GAME";
pub const ERR_ID_RESERVED: &str = "WORKSHOP_ERR_ID_RESERVED";
pub const ERR_ID_TAKEN: &str = "WORKSHOP_ERR_ID_TAKEN";
pub const ERR_ID_MISMATCH: &str = "WORKSHOP_ERR_ID_MISMATCH";
pub const ERR_FOLDER_TAKEN: &str = "WORKSHOP_ERR_FOLDER_TAKEN";
pub const ERR_BAD_TYPE: &str = "WORKSHOP_ERR_BAD_TYPE";
pub const ERR_BAD_NAME: &str = "WORKSHOP_ERR_BAD_NAME";
pub const ERR_BAD_FIELD: &str = "WORKSHOP_ERR_BAD_FIELD";
pub const ERR_NO_ROOT: &str = "WORKSHOP_ERR_NO_ROOT";
pub const ERR_ROOT: &str = "WORKSHOP_ERR_ROOT";
pub const ERR_UNSAFE_PATH: &str = "WORKSHOP_ERR_UNSAFE_PATH";
pub const ERR_NOT_ADDON: &str = "WORKSHOP_ERR_NOT_ADDON";
pub const ERR_NOT_IN_LIST: &str = "WORKSHOP_ERR_NOT_IN_LIST";
pub const ERR_IO: &str = "WORKSHOP_ERR_IO";
pub const ERR_MANIFEST: &str = "WORKSHOP_ERR_MANIFEST";
pub const ERR_CARD: &str = "WORKSHOP_ERR_CARD";
pub const ERR_IMAGE: &str = "WORKSHOP_ERR_IMAGE";
pub const ERR_UNPUSHED: &str = "WORKSHOP_ERR_UNPUSHED";
pub const ERR_REPO_LINKED: &str = "WORKSHOP_ERR_REPO_LINKED";
pub const ERR_OTHER_REMOTE: &str = "WORKSHOP_ERR_OTHER_REMOTE";
pub const ERR_REPO_NAME: &str = "WORKSHOP_ERR_REPO_NAME";
pub const ERR_BAD_REPO: &str = "WORKSHOP_ERR_BAD_REPO";
pub const ERR_TEMPLATE_BLOCKED: &str = "WORKSHOP_ERR_TEMPLATE_BLOCKED";
pub const ERR_BUSY: &str = "WORKSHOP_ERR_BUSY";

/// The Addons API version of the launcher (`xray-16/src/xrAddonHost/include/gwp/gwp_api.h` `GWP_API_VERSION_*`): the
/// `api_min` of a new addon with scripts when no installed game tells its own.
pub const ADDONS_API_VERSION: &str = "0.1.0";
/// The types a new addon may take: the ones of the form of the request (`total_conversion` is not offered, plan §4).
pub const CREATE_TYPES: [&str; 8] = ["content", "graphics", "audio", "script", "ui", "localization", "library", "location"];
/// Types whose addon usually has scripts: they get `api_min` (plan §3 "Версия API аддонов").
pub const SCRIPT_TYPES: [&str; 2] = ["script", "library"];
const KNOWN_CAPS: [&str; 3] = ["ffi", "fs_write", "os_exec"];
/// The embedded copy of `catalog/index/reserved_ids.ltx` (the check of an id without the network).
const RESERVED_IDS_LTX: &str = include_str!("../../resources/reserved_ids.ltx");
/// A path of the folder of the addons longer than this is a warning (MAX_PATH of the files inside).
pub const LONG_ROOT_CHARS: usize = 120;

pub fn werr(code: &str, detail: impl std::fmt::Display) -> String {
  let detail = detail.to_string();
  if detail.is_empty() { code.to_string() } else { format!("{}: {}", code, detail) }
}

fn io_err(path: &Path, e: impl std::fmt::Display) -> String {
  werr(ERR_IO, format!("{}: {}", path.display(), e))
}

// ---------------------------------------------------------------------------------------------------------------------
// The types of the frontend (impl.md §3; the fields in snake_case as `src/lib/workshop.ts` has them)

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvRow {
  /// `git` | `git_identity` | `token` | `token_rights` | `two_factor` | `github` | `root` | `game` | `api`
  pub id: &'static str,
  /// `ok` | `warn` | `missing` | `unknown`
  pub status: &'static str,
  pub detail: Option<String>,
  /// `create` | `publish` | `test` | `info`
  pub needed_for: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvCheck {
  pub rows: Vec<EnvRow>,
  pub can_create: bool,
  pub can_publish: bool,
  pub git_version: Option<String>,
  pub git_name: Option<String>,
  pub git_email: Option<String>,
  pub login: Option<String>,
  /// `classic` | `fine_grained`
  pub token_kind: Option<&'static str>,
  pub scopes: Option<Vec<String>>,
  pub root: Option<String>,
  pub api_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitSummary {
  pub dirty: u32,
  pub ahead: u32,
  pub behind: u32,
  pub has_git: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkshopAddon {
  pub path: String,
  pub exists: bool,
  pub id: String,
  /// `[addon] id` of the folder is not the id the workshop knows the addon by (plan §7.1).
  pub id_mismatch: bool,
  pub name: Option<String>,
  pub version: Option<String>,
  #[serde(rename = "type")]
  pub type_name: Option<String>,
  /// The catalogue icon as a `data:` URL (WebP or a legacy PNG).
  pub icon: Option<String>,
  pub mode: WorkshopMode,
  pub repo: Option<String>,
  pub issue: Option<u64>,
  pub git: Option<GitSummary>,
  /// The installs of the game the folder is linked to (`addons.ltx` of each: `path` = the folder).
  pub linked_versions: Vec<String>,
  pub template_update: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IdCheck {
  pub format_ok: bool,
  pub reserved: bool,
  pub folder_taken: bool,
  pub workshop_taken: bool,
  /// `None` — the catalog could not be asked (no network).
  pub catalog_taken: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CreateRequest {
  pub id: String,
  #[serde(rename = "type")]
  pub type_name: String,
  pub name: String,
  #[serde(default)]
  pub name_en: Option<String>,
  #[serde(default)]
  pub summary: Option<String>,
  #[serde(default)]
  pub description: Option<String>,
  #[serde(default)]
  pub authors: Option<String>,
  #[serde(default)]
  pub maintainer: Option<String>,
  #[serde(default)]
  pub license: String,
  pub root: String,
  /// Target release masks, independent of the installed version used for testing.
  #[serde(default)]
  pub game: Option<String>,
  #[serde(default)]
  pub game_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
  /// Language ("" — none) -> text.
  pub name: BTreeMap<String, String>,
  pub summary: BTreeMap<String, String>,
  pub tags: Vec<String>,
  pub authors: String,
  pub maintainers: String,
  pub license: String,
  pub permission: String,
  pub homepage: String,
  pub source: String,
  pub donate: String,
  /// "" — `description.md`, "ru" — `description.ru.md` ...
  pub description: BTreeMap<String, String>,
  /// The catalogue icon as a `data:` URL (WebP or a legacy PNG).
  pub icon: Option<String>,
  /// `catalog/screenshots/*` as `data:` URLs, in the order of their names.
  pub screenshots: Vec<String>,
}

/// The images of `workshop_save_card`: `true` — write `icon` and `screenshots` of the card, `false` — keep the files;
/// or the images themselves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum ImagesArg {
  Flag(bool),
  Images(CardImages),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CardImages {
  /// A `data:` URL of a WebP to write, `""` — remove the icon, `null` — keep it.
  pub icon: Option<String>,
  /// The screenshots in their order: a `data:` URL (written) or the name of a file of `catalog/screenshots/` (kept);
  /// `null` — keep them all.
  pub screenshots: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
  pub id: String,
  pub version: String,
  #[serde(rename = "type")]
  pub type_name: String,
  pub api_min: Option<String>,
  /// `[addon] game`: the releases of the game the addon is made for (`0.5*-Beta, Global-War-Dev >= 0.5.5-patch3`,
  /// plans/addon_game_compat/plan.md §3); `None` — not set (the launcher does not install it from the catalog).
  pub game: Option<String>,
  pub depends: Vec<String>,
  pub load_after: Vec<String>,
  pub conflicts: Vec<String>,
  pub capabilities: Vec<String>,
  pub lua_entry: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApplicationState {
  pub issue: Option<u64>,
  /// `open` | `closed`
  pub issue_state: Option<&'static str>,
  pub approved: bool,
  pub rejected: bool,
  pub repo_exists: bool,
  pub invited: bool,
  pub member: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleaseStatus {
  pub version: String,
  /// `pending` | `listed` | `rejected` | `invalid` | `yanked` | `github` | `unknown`
  pub status: &'static str,
  pub reason: Option<String>,
  pub url: Option<String>,
  pub date: Option<String>,
}

/// The event `workshop-create-progress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreateProgress {
  /// `folder` | `template` | `fill` | `git` | `list`
  pub step: &'static str,
  /// `running` | `done` | `skipped` | `error`
  pub state: &'static str,
  pub detail: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------------
// The id

/// `^[a-z0-9_]{1,64}$`.
pub fn id_format_ok(id: &str) -> bool {
  !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `reserved_ids.ltx`: (`[reserved]` ids, `[prefixes]`).
pub fn parse_reserved(text: &str) -> (Vec<String>, Vec<String>) {
  let (mut ids, mut prefixes) = (Vec::new(), Vec::new());
  let mut section = String::new();
  for raw in text.lines() {
    let line = raw.split(';').next().unwrap_or("").split("//").next().unwrap_or("").trim();
    if line.is_empty() {
      continue;
    }
    if let Some(rest) = line.strip_prefix('[') {
      section = rest.trim_end_matches(']').trim().to_ascii_lowercase();
      continue;
    }
    let key = line.split('=').next().unwrap_or("").trim().to_ascii_lowercase();
    match section.as_str() {
      "reserved" if !key.is_empty() => ids.push(key),
      "prefixes" if !key.is_empty() => prefixes.push(key),
      _ => {}
    }
  }
  (ids, prefixes)
}

/// The ids no addon of the official catalog may take: `gw_*`, the list of `reserved_ids.ltx`, the service repos and
/// `core` (`addon_catalog::SERVICE_IDS`).
pub fn id_reserved(id: &str) -> bool {
  let (ids, prefixes) = parse_reserved(RESERVED_IDS_LTX);
  id.starts_with(cat::FIRST_PARTY_PREFIX) || cat::is_service_id(id) || ids.iter().any(|r| r == id) || prefixes.iter().any(|p| id.starts_with(p.as_str()))
}

/// The checks of an id that need no network (`catalog_taken` is filled by the caller).
pub fn check_id_local(id: &str, root: Option<&Path>, entries: &[WorkshopEntry]) -> IdCheck {
  let format_ok = id_format_ok(id);
  IdCheck {
    format_ok,
    reserved: format_ok && id_reserved(id),
    folder_taken: format_ok && root.is_some_and(|r| std::fs::symlink_metadata(r.join(id)).is_ok()),
    workshop_taken: entries.iter().any(|e| e.id == id || read_manifest_id(Path::new(&e.path)).as_deref() == Some(id)),
    catalog_taken: None,
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Paths

/// An absolute path without `.`/`..` and with the links of its existing part resolved (the `\\?\` prefix of Windows
/// dropped): two spellings of one folder compare equal.
pub fn norm(path: &Path) -> PathBuf {
  let absolute = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
  let mut clean = PathBuf::new();
  for c in absolute.components() {
    match c {
      Component::ParentDir => {
        clean.pop();
      }
      Component::CurDir => {}
      other => clean.push(other.as_os_str()),
    }
  }
  // The deepest existing ancestor, canonical; the rest joined as it is
  let mut base = clean.clone();
  let mut rest: Vec<std::ffi::OsString> = Vec::new();
  loop {
    if let Ok(canon) = std::fs::canonicalize(&base) {
      let mut out = strip_verbatim(&canon);
      for part in rest.iter().rev() {
        out.push(part);
      }
      return out;
    }
    match (base.file_name().map(|n| n.to_os_string()), base.parent().map(Path::to_path_buf)) {
      (Some(name), Some(parent)) => {
        rest.push(name);
        base = parent;
      }
      _ => return clean,
    }
  }
}

fn strip_verbatim(path: &Path) -> PathBuf {
  let text = path.to_string_lossy();
  if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
    return PathBuf::from(format!(r"\\{}", rest));
  }
  if let Some(rest) = text.strip_prefix(r"\\?\") {
    return PathBuf::from(rest);
  }
  path.to_path_buf()
}

/// The text a path is compared by: separators unified, case folded where the file system ignores it (Windows, macOS).
fn compare_key(path: &Path) -> String {
  let text = norm(path).to_string_lossy().replace('\\', "/");
  let text = text.trim_end_matches('/').to_string();
  if cfg!(any(windows, target_os = "macos")) { text.to_lowercase() } else { text }
}

/// `child` is `parent` or inside it.
pub fn is_inside(child: &Path, parent: &Path) -> bool {
  let (c, p) = (compare_key(child), compare_key(parent));
  c == p || c.starts_with(&format!("{}/", p))
}

pub fn same_folder(a: &Path, b: &Path) -> bool {
  compare_key(a) == compare_key(b)
}

/// A folder of a game install (`dirs`: the game roots, the install folders, their `addons\`) `path` is inside of, or
/// that is inside `path`: the workshop never writes there nor deletes it.
pub fn game_conflict(path: &Path, dirs: &[PathBuf]) -> Option<PathBuf> {
  dirs.iter().filter(|d| !d.as_os_str().is_empty()).find(|d| is_inside(path, d) || is_inside(d, path)).cloned()
}

/// A folder of the addons the workshop may use: absolute, not inside (or around) a game install. Created when missing,
/// checked for writing. `Ok(true)` — a long path (a warning).
pub fn check_root(root: &Path, game_dirs: &[PathBuf]) -> Result<bool, String> {
  if root.as_os_str().is_empty() || !root.is_absolute() {
    return Err(werr(ERR_ROOT, root.display()));
  }
  if let Some(game) = game_conflict(root, game_dirs) {
    return Err(werr(ERR_UNSAFE_PATH, game.display()));
  }
  std::fs::create_dir_all(root).map_err(|e| werr(ERR_ROOT, format!("{}: {}", root.display(), e)))?;
  if !root.is_dir() {
    return Err(werr(ERR_ROOT, root.display()));
  }
  let probe = root.join(format!(".gw-workshop-probe-{}", uuid::Uuid::new_v4().simple()));
  std::fs::write(&probe, b"probe").map_err(|e| werr(ERR_ROOT, format!("{}: {}", root.display(), e)))?;
  let _ = std::fs::remove_file(&probe);
  Ok(root.to_string_lossy().chars().count() > LONG_ROOT_CHARS)
}

/// A folder that can be deleted as the folder of an addon: it has `addon.ltx`, it is no drive root and no game install
/// is in it or around it.
pub fn check_deletable(path: &Path, game_dirs: &[PathBuf], root: Option<&Path>) -> Result<(), String> {
  if !path.is_absolute() || path.parent().is_none() || norm(path).parent().is_none() {
    return Err(werr(ERR_UNSAFE_PATH, path.display()));
  }
  if let Some(game) = game_conflict(path, game_dirs) {
    return Err(werr(ERR_UNSAFE_PATH, game.display()));
  }
  if root.is_some_and(|r| is_inside(r, path)) {
    // the folder of the addons itself, or a folder above it
    return Err(werr(ERR_UNSAFE_PATH, path.display()));
  }
  if !path.join(tpl_manifest()).is_file() {
    return Err(werr(ERR_NOT_ADDON, path.display()));
  }
  Ok(())
}

/// The folders a deletion must never take (on top of `check_deletable`): `protected` (the home folder, the data and
/// the install of the launcher) and every folder above one of them; a folder with another addon of the list inside.
pub fn check_not_protected(path: &Path, protected: &[PathBuf], others: &[PathBuf]) -> Result<(), String> {
  if let Some(p) = protected.iter().filter(|p| !p.as_os_str().is_empty()).find(|p| is_inside(p, path)) {
    return Err(werr(ERR_UNSAFE_PATH, p.display()));
  }
  if let Some(o) = others.iter().find(|o| !same_folder(o, path) && is_inside(o, path)) {
    return Err(werr(ERR_UNSAFE_PATH, o.display()));
  }
  Ok(())
}

/// What "open in editor" may open inside the folder of an addon (`rel`, `""` — the folder): a folder of it, `addon.ltx`,
/// `README*` / `LICENSE*` at the root (no extension, `.md`, `.txt`), the text files of `catalog/` (`.md`, `.ltx`,
/// `.txt`). Never a program or a shortcut; the real path (a junction resolved) stays inside the folder. Returns the
/// path to open (not the canonical one: `\\?\` paths do not open everywhere).
pub fn open_target(root: &Path, rel: &str) -> Result<PathBuf, String> {
  let rel = rel.trim().replace('\\', "/");
  let rel_path = Path::new(&rel);
  if rel_path.components().any(|c| !matches!(c, std::path::Component::Normal(_))) || rel.contains(':') {
    return Err(werr(ERR_UNSAFE_PATH, &rel));
  }
  let target = root.join(rel_path);
  let real_root = std::fs::canonicalize(root).map_err(|e| io_err(root, e))?;
  let real = std::fs::canonicalize(&target).map_err(|e| io_err(&target, e))?;
  if !is_inside(&real, &real_root) {
    return Err(werr(ERR_UNSAFE_PATH, &rel));
  }
  if real.is_dir() {
    return Ok(target);
  }
  let low = rel.to_ascii_lowercase();
  let text_ext = |exts: &[&str]| exts.iter().any(|e| low.ends_with(e));
  let allowed = if low.contains('/') {
    low.starts_with("catalog/") && text_ext(&[".md", ".ltx", ".txt"])
  } else {
    low == "addon.ltx" || ((low.starts_with("readme") || low.starts_with("license")) && (!low.contains('.') || text_ext(&[".md", ".txt"])))
  };
  if allowed { Ok(target) } else { Err(werr(ERR_UNSAFE_PATH, &rel)) }
}

fn tpl_manifest() -> &'static str {
  "addon.ltx"
}

/// Removes a folder whole, also the read-only files git keeps in `.git/objects` (Windows refuses to delete them).
pub fn remove_dir_force(path: &Path) -> Result<(), String> {
  if !path.exists() {
    return Ok(());
  }
  for entry in walkdir::WalkDir::new(path).follow_links(false).into_iter().flatten() {
    if entry.file_type().is_file() {
      if let Ok(meta) = entry.metadata() {
        let mut perms = meta.permissions();
        if perms.readonly() {
          #[allow(clippy::permissions_set_readonly_false)]
          perms.set_readonly(false);
          let _ = std::fs::set_permissions(entry.path(), perms);
        }
      }
    }
  }
  std::fs::remove_dir_all(path).map_err(|e| io_err(path, e))
}

/// Copies a folder (files and folders, no links) into `to`; existing files are replaced.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
  for entry in walkdir::WalkDir::new(from).follow_links(false) {
    let entry = entry.map_err(|e| io_err(from, e))?;
    let rel = entry.path().strip_prefix(from).map_err(|e| io_err(from, e))?;
    let dest = to.join(rel);
    if entry.file_type().is_dir() {
      std::fs::create_dir_all(&dest).map_err(|e| io_err(&dest, e))?;
    } else if entry.file_type().is_file() {
      if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
      }
      if dest.exists() {
        let _ = remove_readonly(&dest);
      }
      std::fs::copy(entry.path(), &dest).map_err(|e| io_err(&dest, e))?;
    }
  }
  Ok(())
}

fn remove_readonly(path: &Path) -> std::io::Result<()> {
  let mut perms = std::fs::metadata(path)?.permissions();
  #[allow(clippy::permissions_set_readonly_false)]
  perms.set_readonly(false);
  std::fs::set_permissions(path, perms)
}

/// Moves a folder; across volumes (the launcher data and the addon on other drives) — a copy, then the removal.
pub fn move_dir(from: &Path, to: &Path) -> Result<(), String> {
  if std::fs::rename(from, to).is_ok() {
    return Ok(());
  }
  copy_tree(from, to)?;
  remove_dir_force(from)
}

// ---------------------------------------------------------------------------------------------------------------------
// The LTX editor: changes keys in place, keeps the comments and the layout of the file

/// Where a comment starts (as `addon_author`): `url_safe` (catalog.ltx) — `//` only at the start or after a blank.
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

#[derive(Debug, Clone)]
pub struct LtxDoc {
  lines: Vec<String>,
  crlf: bool,
  url_safe: bool,
}

fn is_key_char(c: char) -> bool {
  c.is_ascii_alphanumeric() || c == '_' || c == '.'
}

impl LtxDoc {
  pub fn parse(text: &str, url_safe: bool) -> Self {
    let crlf = text.contains("\r\n");
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
      lines.pop();
    }
    LtxDoc { lines, crlf, url_safe }
  }

  pub fn render(&self) -> String {
    let eol = if self.crlf { "\r\n" } else { "\n" };
    let mut out = self.lines.join(eol);
    out.push_str(eol);
    out
  }

  fn active(&self, line: &str) -> String {
    let cut = comment_at(line, self.url_safe).map(|c| &line[..c]).unwrap_or(line);
    cut.trim().to_string()
  }

  fn header_of(&self, line: &str) -> Option<String> {
    let active = self.active(line);
    let rest = active.strip_prefix('[')?;
    Some(rest.split(']').next().unwrap_or("").trim().to_ascii_lowercase())
  }

  fn key_of(&self, line: &str) -> Option<String> {
    let active = self.active(line);
    if active.is_empty() || active.starts_with('[') {
      return None;
    }
    let key = active.split('=').next().unwrap_or("").trim().to_ascii_lowercase();
    (!key.is_empty()).then_some(key)
  }

  /// `; key = value ; note` / `; key ; note` -> `key` (an example the template keeps commented).
  fn commented_key_of(line: &str) -> Option<(String, String)> {
    let rest = line.trim_start().strip_prefix(';')?.trim_start();
    let key: String = rest.chars().take_while(|c| is_key_char(*c)).collect();
    if key.is_empty() {
      return None;
    }
    let after = rest[key.len()..].trim_start();
    if !(after.is_empty() || after.starts_with('=') || after.starts_with(';')) {
      return None; // a sentence, not a key
    }
    Some((key.to_ascii_lowercase(), rest.to_string()))
  }

  fn section_range(&self, name: &str) -> Option<(usize, usize)> {
    let name = name.to_ascii_lowercase();
    let start = self.lines.iter().position(|l| self.header_of(l).as_deref() == Some(name.as_str()))?;
    let end = self.lines.iter().enumerate().skip(start + 1).find(|(_, l)| self.header_of(l).is_some()).map(|(i, _)| i).unwrap_or(self.lines.len());
    Some((start, end))
  }

  fn find_key(&self, section: &str, key: &str) -> Option<usize> {
    let (s, e) = self.section_range(section)?;
    (s + 1..e).find(|i| self.key_of(&self.lines[*i]).as_deref() == Some(key))
  }

  fn find_commented_key(&self, section: &str, key: &str) -> Option<usize> {
    let (s, e) = self.section_range(section)?;
    (s + 1..e).find(|i| Self::commented_key_of(&self.lines[*i]).is_some_and(|(k, _)| k == key))
  }

  pub fn has_section(&self, name: &str) -> bool {
    self.section_range(name).is_some()
  }

  /// The header of `name`: the existing one, a commented one of the template uncommented (`; [lua]`), or a new one at
  /// the end.
  pub fn ensure_section(&mut self, name: &str) -> usize {
    if let Some((s, _)) = self.section_range(name) {
      return s;
    }
    let want = format!("[{}]", name.to_ascii_lowercase());
    if let Some(i) = self.lines.iter().position(|l| l.trim_start().strip_prefix(';').is_some_and(|r| r.trim_start().to_ascii_lowercase().starts_with(&want))) {
      self.lines[i] = self.lines[i].trim_start().trim_start_matches(';').trim_start().to_string();
      return i;
    }
    if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
      self.lines.push(String::new());
    }
    self.lines.push(want);
    self.lines.len() - 1
  }

  /// `key = value` with the spacing and the comment of the line kept.
  fn with_value(&self, line: &str, key: &str, value: &str) -> String {
    let Some(eq) = line.find('=').filter(|eq| comment_at(line, self.url_safe).is_none_or(|c| *eq < c)) else {
      // a bare key: `key ; note`
      let comment = comment_at(line, self.url_safe).map(|c| line[c..].to_string());
      let head = format!("{} = {}", key, value);
      return match comment {
        Some(c) => format!("{}  {}", head, c),
        None => head,
      };
    };
    let before = &line[..=eq];
    let after = &line[eq + 1..];
    let cut = comment_at(after, self.url_safe);
    let value_part = cut.map(|c| &after[..c]).unwrap_or(after);
    let comment = cut.map(|c| &after[c..]);
    let lead = value_part.len() - value_part.trim_start().len();
    let lead = if value_part.trim().is_empty() { lead.min(1) } else { lead };
    let lead_ws = if lead == 0 { " " } else { &value_part[..lead] };
    match comment {
      None => format!("{}{}{}", before, lead_ws, value),
      Some(c) => {
        let trail = value_part.len() - value_part.trim_end().len();
        let trail = if value_part.trim().is_empty() { value_part.len().saturating_sub(lead) } else { trail };
        let gap = if trail == 0 { "  ".to_string() } else { value_part[value_part.len() - trail..].to_string() };
        // keep the comment column when the new value is shorter or longer than the old one
        let old_len = value_part.trim().chars().count();
        let new_len = value.chars().count();
        let gap = if new_len < old_len {
          format!("{}{}", gap, " ".repeat(old_len - new_len))
        } else {
          let cut = new_len - old_len;
          if gap.len() > cut + 1 { gap[..gap.len() - cut].to_string() } else { " ".to_string() }
        };
        format!("{}{}{}{}{}", before, lead_ws, value, gap, c)
      }
    }
  }

  /// Sets `key` of `section`: its line, else its commented example uncommented, else a new line after the last key.
  pub fn set(&mut self, section: &str, key: &str, value: &str) {
    let key_l = key.to_ascii_lowercase();
    if let Some(i) = self.find_key(section, &key_l) {
      self.lines[i] = self.with_value(&self.lines[i], key, value);
      return;
    }
    if let Some(i) = self.find_commented_key(section, &key_l) {
      let (_, uncommented) = Self::commented_key_of(&self.lines[i]).expect("found");
      self.lines[i] = self.with_value(&uncommented, key, value);
      return;
    }
    let header = self.ensure_section(section);
    let (s, e) = self.section_range(section).unwrap_or((header, header + 1));
    let last_key = (s + 1..e).rev().find(|i| self.key_of(&self.lines[*i]).is_some()).unwrap_or(s);
    self.lines.insert(last_key + 1, format!("{} = {}", key, value));
  }

  /// `set` for a non-empty value; an empty one empties only a line that is there (a commented example stays).
  pub fn set_or_clear(&mut self, section: &str, key: &str, value: &str) {
    if !value.is_empty() || self.find_key(section, &key.to_ascii_lowercase()).is_some() {
      self.set(section, key, value);
    }
  }

  /// A bare key (`fs_write`) on: its commented line uncommented, or a new line; off: its line commented out.
  pub fn set_flag(&mut self, section: &str, key: &str, on: bool) {
    let key_l = key.to_ascii_lowercase();
    match (on, self.find_key(section, &key_l)) {
      (true, Some(_)) => {}
      (false, Some(i)) => self.lines[i] = format!("; {}", self.lines[i].trim_start()),
      (true, None) => {
        if let Some(i) = self.find_commented_key(section, &key_l) {
          let (_, uncommented) = Self::commented_key_of(&self.lines[i]).expect("found");
          self.lines[i] = uncommented;
        } else {
          let header = self.ensure_section(section);
          let (s, e) = self.section_range(section).unwrap_or((header, header + 1));
          let last_key = (s + 1..e).rev().find(|i| self.key_of(&self.lines[*i]).is_some()).unwrap_or(s);
          self.lines.insert(last_key + 1, key.to_string());
        }
      }
      (false, None) => {}
    }
  }

  pub fn remove_key(&mut self, section: &str, key: &str) {
    while let Some(i) = self.find_key(section, &key.to_ascii_lowercase()) {
      self.lines.remove(i);
    }
  }

  /// The header and the keys of `section` go; its comments stay.
  pub fn remove_section(&mut self, section: &str) {
    while let Some((s, e)) = self.section_range(section) {
      let keys: Vec<usize> = (s + 1..e).filter(|i| self.key_of(&self.lines[*i]).is_some()).collect();
      for i in keys.into_iter().rev() {
        self.lines.remove(i);
      }
      self.lines.remove(s);
    }
  }

  /// The keys of `section` in file order (lower case).
  pub fn keys(&self, section: &str) -> Vec<String> {
    let Some((s, e)) = self.section_range(section) else { return Vec::new() };
    (s + 1..e).filter_map(|i| self.key_of(&self.lines[i])).collect()
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// Files of the addon

fn read_text(path: &Path) -> Option<String> {
  std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Writes a file of the addon atomically enough (a temp file, then the rename).
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
  if let Some(parent) = path.parent() {
    std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
  }
  let tmp = path.with_extension(format!("{}.gw-tmp", path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()));
  std::fs::write(&tmp, bytes).map_err(|e| io_err(&tmp, e))?;
  if path.exists() {
    let _ = remove_readonly(path);
  }
  std::fs::rename(&tmp, path).map_err(|e| {
    let _ = std::fs::remove_file(&tmp);
    io_err(path, e)
  })
}

pub fn read_manifest_id(dir: &Path) -> Option<String> {
  let text = read_text(&dir.join("addon.ltx"))?;
  let ini = Ltx::parse(&text, false).ok()?;
  ini.get("addon", "id").map(str::to_string)
}

fn split_items(value: Option<&str>) -> Vec<String> {
  value.unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// `addon.ltx` of `dir` as the form of the manifest shows it.
pub fn read_manifest(dir: &Path) -> Result<Manifest, String> {
  let path = dir.join("addon.ltx");
  let text = read_text(&path).ok_or_else(|| werr(ERR_NOT_ADDON, path.display()))?;
  let ini = Ltx::parse(&text, false).map_err(|e| werr(ERR_MANIFEST, e))?;
  let truthy = |v: &str| v.is_empty() || matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on");
  let mut capabilities: Vec<String> = ini
    .items("capabilities")
    .into_iter()
    .filter(|(_, v)| truthy(v))
    .map(|(k, _)| k.to_ascii_lowercase())
    .collect();
  capabilities.sort();
  capabilities.dedup();
  Ok(Manifest {
    id: ini.get("addon", "id").unwrap_or("").to_string(),
    version: ini.get("addon", "version").unwrap_or("").to_string(),
    type_name: ini.get("addon", "type").unwrap_or("").to_ascii_lowercase(),
    api_min: ini.get("addon", "api_min").map(str::to_string),
    game: ini.get("addon", "game").map(str::to_string),
    depends: split_items(ini.get("addon", "depends")),
    load_after: split_items(ini.get("addon", "load_after")),
    conflicts: split_items(ini.get("addon", "conflicts")),
    capabilities,
    lua_entry: ini.get("lua", "entry").map(str::to_string),
  })
}

fn check_list(what: &str, items: &[String], depends_syntax: bool) -> Result<String, String> {
  let joined = items.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
  if joined.contains(';') || joined.contains("//") || joined.contains('\n') {
    return Err(werr(ERR_MANIFEST, format!("{}: {}", what, joined)));
  }
  if depends_syntax {
    cat::parse_depends(&joined).map_err(|e| werr(ERR_MANIFEST, format!("{}: {}", what, e)))?;
  } else if let Some(bad) = items.iter().map(|s| s.trim()).find(|s| !s.is_empty() && !cat::is_valid_id(s)) {
    return Err(werr(ERR_MANIFEST, format!("{}: {}", what, bad)));
  }
  Ok(joined)
}

/// `addon.ltx` with the values of the form (the layout and the comments of the file kept).
pub fn manifest_text(old: &str, m: &Manifest) -> Result<String, String> {
  if !cat::is_valid_id(&m.id) {
    return Err(werr(ERR_BAD_ID, &m.id));
  }
  if author::parse_version(&m.version).is_none_or(|v| author::version_str(v) != m.version) {
    return Err(werr(ERR_MANIFEST, format!("version {}", m.version)));
  }
  if !author::TYPES.contains(&m.type_name.as_str()) {
    return Err(werr(ERR_BAD_TYPE, &m.type_name));
  }
  let api = m.api_min.as_deref().map(str::trim).filter(|a| !a.is_empty());
  if let Some(api) = api {
    if author::parse_api_version(api).is_none() {
      return Err(werr(ERR_MANIFEST, format!("api_min {}", api)));
    }
  }
  // [addon] game: written only when the form changed it (the grammar of the validator, as it normalizes it); an
  // unchanged value stays as the author wrote it. `None` — keep the line, `Some(None)` — remove it
  let blank = |s: &str| s.trim_matches([' ', '\t', '\r', '\n']).to_string();
  let old_game = Ltx::parse(old, false).ok().and_then(|ini| ini.get("addon", "game").map(blank)).filter(|g| !g.is_empty());
  let new_game = m.game.as_deref().map(blank).filter(|g| !g.is_empty());
  let game: Option<Option<String>> = if new_game == old_game {
    None
  } else {
    match new_game {
      Some(g) => Some(Some(cat::games_text(&cat::parse_games(&g).map_err(|e| werr(ERR_MANIFEST, format!("game: {}", e)))?))),
      None => Some(None),
    }
  };
  if let Some(cap) = m.capabilities.iter().find(|c| !KNOWN_CAPS.contains(&c.as_str())) {
    return Err(werr(ERR_MANIFEST, format!("capability {}", cap)));
  }
  let entry = m.lua_entry.as_deref().map(str::trim).filter(|e| !e.is_empty());
  if let Some(entry) = entry {
    let ok = entry.len() <= 64 && !entry.as_bytes()[0].is_ascii_digit() && entry.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !ok {
      return Err(werr(ERR_MANIFEST, format!("lua entry {}", entry)));
    }
  }
  let depends = check_list("depends", &m.depends, true)?;
  let conflicts = check_list("conflicts", &m.conflicts, true)?;
  let load_after = check_list("load_after", &m.load_after, false)?;

  let mut doc = LtxDoc::parse(old, false);
  doc.ensure_section("addon");
  doc.set("addon", "id", &m.id);
  doc.set("addon", "version", &m.version);
  doc.set("addon", "type", &m.type_name);
  match api {
    Some(api) => doc.set("addon", "api_min", api),
    None => doc.remove_key("addon", "api_min"),
  }
  match &game {
    Some(Some(game)) => doc.set("addon", "game", game),
    Some(None) => doc.remove_key("addon", "game"),
    None => {}
  }
  for (key, value) in [("depends", depends), ("load_after", load_after), ("conflicts", conflicts)] {
    if value.is_empty() { doc.remove_key("addon", key) } else { doc.set("addon", key, &value) }
  }
  if !m.capabilities.is_empty() || doc.has_section("capabilities") {
    for cap in KNOWN_CAPS {
      doc.set_flag("capabilities", cap, m.capabilities.iter().any(|c| c == cap));
    }
  }
  match entry {
    Some(entry) => {
      doc.ensure_section("lua");
      doc.set("lua", "entry", entry);
    }
    None => doc.remove_section("lua"),
  }
  let text = doc.render();
  // What is written must read back as the same manifest
  Ltx::parse(&text, false).map_err(|e| werr(ERR_MANIFEST, e))?;
  Ok(text)
}

pub fn save_manifest(dir: &Path, m: &Manifest) -> Result<Manifest, String> {
  let path = dir.join("addon.ltx");
  let old = read_text(&path).ok_or_else(|| werr(ERR_NOT_ADDON, path.display()))?;
  let text = manifest_text(&old, m)?;
  write_file(&path, text.as_bytes())?;
  read_manifest(dir)
}

/// `1.2.3` + `patch|minor|major`.
pub fn bump(version: &str, part: &str) -> Option<String> {
  let v = author::parse_version(version)?;
  let next = match part {
    "patch" => [v[0], v[1], v[2] + 1],
    "minor" => [v[0], v[1] + 1, 0],
    "major" => [v[0] + 1, 0, 0],
    _ => return None,
  };
  Some(author::version_str(next))
}

pub fn bump_version(dir: &Path, part: &str) -> Result<Manifest, String> {
  let path = dir.join("addon.ltx");
  let old = read_text(&path).ok_or_else(|| werr(ERR_NOT_ADDON, path.display()))?;
  let current = read_manifest(dir)?;
  let next = bump(&current.version, part).ok_or_else(|| werr(ERR_MANIFEST, format!("version {} / {}", current.version, part)))?;
  let mut doc = LtxDoc::parse(&old, false);
  doc.set("addon", "version", &next);
  write_file(&path, doc.render().as_bytes())?;
  read_manifest(dir)
}

// ---------------------------------------------------------------------------------------------------------------------
// The card (catalog/)

pub fn data_url(bytes: &[u8], mime: &str) -> String {
  format!("data:{};base64,{}", mime, base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// `data:image/webp;base64,...` -> (mime, bytes).
pub fn parse_data_url(text: &str) -> Option<(String, Vec<u8>)> {
  let rest = text.strip_prefix("data:")?;
  let (head, body) = rest.split_once(',')?;
  let mime = head.strip_suffix(";base64")?.to_ascii_lowercase();
  let bytes = base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()?;
  Some((mime, bytes))
}

fn mime_of(name: &str) -> &'static str {
  let low = name.to_ascii_lowercase();
  if low.ends_with(".png") {
    "image/png"
  } else if low.ends_with(".jpg") || low.ends_with(".jpeg") {
    "image/jpeg"
  } else if low.ends_with(".webp") {
    "image/webp"
  } else {
    "application/octet-stream"
  }
}

fn screenshot_names(dir: &Path) -> Vec<String> {
  let mut names: Vec<String> = std::fs::read_dir(dir)
    .map(|rd| rd.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
    .unwrap_or_default();
  names.retain(|n| mime_of(n) != "application/octet-stream");
  names.sort();
  names
}

/// The icon of an addon as a `data:` URL (at most the size the catalog allows).
pub fn icon_url(dir: &Path) -> Option<String> {
  let catalog = dir.join("catalog");
  if let Some(webp) = read_webp_icon(&catalog) {
    return Some(data_url(&webp, "image/webp"));
  }
  let png = read_icon_bytes(&catalog.join(author::LEGACY_ICON_NAME), author::ICON_MAX_BYTES * 4)?;
  Some(data_url(&png, "image/png"))
}

fn read_icon_bytes(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
  let file = std::fs::File::open(path).ok()?;
  let mut bytes = Vec::new();
  file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
  (bytes.len() as u64 <= max_bytes).then_some(bytes)
}

fn read_webp_icon(catalog: &Path) -> Option<Vec<u8>> {
  let bytes = read_icon_bytes(&catalog.join(author::ICON_NAME), author::ICON_MAX_BYTES)?;
  author::validate_catalog_icon(&bytes).ok()?;
  Some(bytes)
}

fn remove_card_icon(path: &Path) -> Result<(), String> {
  match std::fs::remove_file(path) {
    Ok(()) => Ok(()),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(e) => Err(io_err(path, e)),
  }
}

/// `description.md` -> "", `description.ru.md` -> "ru".
fn description_lang(name: &str) -> Option<String> {
  let rest = name.strip_prefix("description")?.strip_suffix(".md")?;
  if rest.is_empty() {
    return Some(String::new());
  }
  let lang = rest.strip_prefix('.')?;
  ((2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase())).then(|| lang.to_string())
}

fn lang_ok(lang: &str) -> bool {
  lang.is_empty() || ((2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase()))
}

pub fn read_card(dir: &Path) -> Result<Card, String> {
  let catalog = dir.join("catalog");
  let mut card = Card::default();
  if let Some(text) = read_text(&catalog.join("catalog.ltx")) {
    let ini = Ltx::parse(&text, true).map_err(|e| werr(ERR_CARD, e))?;
    for (key, value) in ini.items("catalog") {
      let k = key.to_ascii_lowercase();
      for (field, map) in [("name", &mut card.name), ("summary", &mut card.summary)] {
        if k == field {
          map.insert(String::new(), value.to_string());
        } else if let Some(lang) = k.strip_prefix(&format!("{}_", field)) {
          map.insert(lang.to_string(), value.to_string());
        }
      }
    }
    // The template writes `name` / `summary` without a language; the card edits ru and en: one without a language is
    // shown (and saved) as ru while there is no ru of its own
    for map in [&mut card.name, &mut card.summary] {
      if !map.contains_key("ru") {
        if let Some(text) = map.remove("") {
          map.insert("ru".to_string(), text);
        }
      }
    }
    card.tags = split_items(ini.get("catalog", "tags"));
    let get = |k: &str| ini.get("catalog", k).unwrap_or("").to_string();
    card.authors = get("authors");
    card.maintainers = get("maintainers");
    card.license = get("license");
    card.permission = get("permission");
    card.homepage = get("homepage");
    card.source = get("source");
    card.donate = get("donate");
  }
  if let Ok(read) = std::fs::read_dir(&catalog) {
    for entry in read.flatten().filter(|e| e.path().is_file()) {
      let name = entry.file_name().to_string_lossy().into_owned();
      if let Some(lang) = description_lang(&name) {
        card.description.insert(lang, read_text(&entry.path()).unwrap_or_default());
      }
    }
  }
  card.icon = icon_url(dir);
  let shots = catalog.join("screenshots");
  card.screenshots = screenshot_names(&shots)
    .into_iter()
    .filter_map(|n| std::fs::read(shots.join(&n)).ok().map(|b| data_url(&b, mime_of(&n))))
    .collect();
  Ok(card)
}

/// `catalog/catalog.ltx` with the values of the card (the layout and the comments of the file kept).
pub fn catalog_text(old: &str, card: &Card) -> Result<String, String> {
  let mut doc = LtxDoc::parse(old, true);
  doc.ensure_section("catalog");
  for (field, map, max) in [("name", &card.name, author::NAME_MAX_CHARS), ("summary", &card.summary, author::SUMMARY_MAX_CHARS)] {
    for (lang, text) in map {
      if !lang_ok(lang) {
        return Err(werr(ERR_CARD, format!("{}: language '{}'", field, lang)));
      }
      if text.chars().count() > max {
        return Err(werr(ERR_CARD, format!("{}: more than {} characters", field, max)));
      }
    }
    // the keys of the field the card no longer has go
    for key in doc.keys("catalog") {
      let lang = if key == field { Some(String::new()) } else { key.strip_prefix(&format!("{}_", field)).map(str::to_string) };
      if let Some(lang) = lang {
        if !map.get(&lang).is_some_and(|t| !t.trim().is_empty()) {
          doc.remove_key("catalog", &key);
        }
      }
    }
    for (lang, text) in map {
      let value = tpl::ltx_value(text);
      if value.is_empty() {
        continue;
      }
      let key = if lang.is_empty() { field.to_string() } else { format!("{}_{}", field, lang) };
      doc.set("catalog", &key, &value);
    }
  }
  if card.tags.len() > author::TAGS_MAX {
    return Err(werr(ERR_CARD, format!("tags: more than {}", author::TAGS_MAX)));
  }
  let tags = card.tags.iter().map(|t| tpl::ltx_value(t).to_lowercase().replace(',', "")).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
  doc.set_or_clear("catalog", "tags", &tags);
  for (key, value) in [("authors", &card.authors), ("maintainers", &card.maintainers), ("license", &card.license)] {
    doc.set_or_clear("catalog", key, &tpl::ltx_value(value));
  }
  for (key, value) in [("permission", &card.permission), ("homepage", &card.homepage), ("source", &card.source), ("donate", &card.donate)] {
    let value = tpl::ltx_value(value);
    if !value.is_empty() && !value.starts_with("https://") && !value.starts_with("http://") {
      return Err(werr(ERR_CARD, format!("{}: not a link", key)));
    }
    doc.set_or_clear("catalog", key, &value);
  }
  let text = doc.render();
  Ltx::parse(&text, true).map_err(|e| werr(ERR_CARD, e))?;
  Ok(text)
}

fn image_ext(mime: &str) -> Option<&'static str> {
  match mime {
    "image/jpeg" | "image/jpg" => Some("jpg"),
    "image/webp" => Some("webp"),
    _ => None,
  }
}

/// Writes the card into `catalog/` (and only there): catalog.ltx, description*.md, the images.
pub fn save_card(dir: &Path, card: &Card, images: Option<&ImagesArg>) -> Result<Card, String> {
  if !dir.join("addon.ltx").is_file() {
    return Err(werr(ERR_NOT_ADDON, dir.display()));
  }
  let catalog = dir.join("catalog");
  std::fs::create_dir_all(&catalog).map_err(|e| io_err(&catalog, e))?;
  let ltx_path = catalog.join("catalog.ltx");
  let old = read_text(&ltx_path).unwrap_or_else(|| "[catalog]\n".to_string());
  let text = catalog_text(&old, card)?;

  // The descriptions
  for (lang, body) in &card.description {
    if !lang_ok(lang) {
      return Err(werr(ERR_CARD, format!("description: language '{}'", lang)));
    }
    if body.len() as u64 > author::DESCRIPTION_MAX_BYTES {
      return Err(werr(ERR_CARD, format!("description {}: more than {} bytes", lang, author::DESCRIPTION_MAX_BYTES)));
    }
  }
  // The images, decided before anything is written
  let images = match images {
    None | Some(ImagesArg::Flag(false)) => None,
    Some(ImagesArg::Flag(true)) => Some(CardImages { icon: Some(card.icon.clone().unwrap_or_default()), screenshots: Some(card.screenshots.clone()) }),
    Some(ImagesArg::Images(i)) => Some(i.clone()),
  };
  let shots_dir = catalog.join("screenshots");
  let mut icon_write: Option<Option<Vec<u8>>> = None;
  let mut shots_write: Option<Vec<(String, Vec<u8>)>> = None;
  if let Some(images) = &images {
    if let Some(icon) = &images.icon {
      icon_write = Some(if icon.is_empty() {
        None
      } else {
        let (mime, bytes) = parse_data_url(icon).ok_or_else(|| werr(ERR_IMAGE, "catalog_icon_format"))?;
        if mime != "image/webp" {
          return Err(werr(ERR_IMAGE, "catalog_icon_format"));
        }
        author::validate_catalog_icon(&bytes).map_err(|(code, _)| werr(ERR_IMAGE, code))?;
        Some(bytes)
      });
    }
    if let Some(list) = &images.screenshots {
      if list.len() > author::SCREENSHOTS_MAX {
        return Err(werr(ERR_IMAGE, format!("more than {} screenshots", author::SCREENSHOTS_MAX)));
      }
      let mut out = Vec::new();
      for (n, item) in list.iter().enumerate() {
        let (ext, bytes) = if item.starts_with("data:") {
          let (mime, bytes) = parse_data_url(item).ok_or_else(|| werr(ERR_IMAGE, format!("screenshot {}", n + 1)))?;
          let ext = image_ext(&mime).ok_or_else(|| werr(ERR_IMAGE, format!("screenshot {}: {}", n + 1, mime)))?;
          (ext.to_string(), bytes)
        } else {
          // the name of a file kept: a bare name inside screenshots/
          let name = item.trim();
          let bare = {
            let mut parts = Path::new(name).components();
            matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(_)), None))
          };
          let ext_ok = name.rsplit_once('.').is_some_and(|(_, e)| ["jpg", "jpeg", "webp"].contains(&e.to_ascii_lowercase().as_str()));
          if !bare || !ext_ok || name.contains([':', '/', '\\']) {
            return Err(werr(ERR_IMAGE, format!("screenshot {}", name)));
          }
          let bytes = std::fs::read(shots_dir.join(name)).map_err(|e| werr(ERR_IMAGE, format!("{}: {}", name, e)))?;
          let ext = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
          let ext = if ext == "jpeg" { "jpg".to_string() } else { ext };
          (ext, bytes)
        };
        let expected = if ext == "jpg" { "jpeg" } else { "webp" };
        if bytes.len() as u64 > author::SCREENSHOT_MAX_BYTES
          || !matches!(author::image_info(&bytes), Some((fmt, w, h)) if fmt == expected && w.max(h) <= author::SCREENSHOT_MAX_SIDE)
        {
          return Err(werr(ERR_IMAGE, format!("invalid screenshot {}", n + 1)));
        }
        out.push((format!("{:02}.{}", n + 1, ext), bytes));
      }
      shots_write = Some(out);
    }
  }

  write_file(&ltx_path, text.as_bytes())?;
  if let Ok(read) = std::fs::read_dir(&catalog) {
    for entry in read.flatten().filter(|e| e.path().is_file()) {
      let name = entry.file_name().to_string_lossy().into_owned();
      if let Some(lang) = description_lang(&name) {
        if !card.description.contains_key(&lang) {
          std::fs::remove_file(entry.path()).map_err(|e| io_err(&entry.path(), e))?;
        }
      }
    }
  }
  for (lang, body) in &card.description {
    let name = if lang.is_empty() { "description.md".to_string() } else { format!("description.{}.md", lang) };
    write_file(&catalog.join(name), body.replace("\r\n", "\n").as_bytes())?;
  }
  if let Some(shots) = shots_write {
    let previous = screenshot_names(&shots_dir);
    for (name, bytes) in &shots {
      write_file(&shots_dir.join(name), bytes)?;
    }
    for name in previous {
      if !shots.iter().any(|(new, _)| new == &name || (cfg!(windows) && new.eq_ignore_ascii_case(&name))) {
        let p = shots_dir.join(&name);
        std::fs::remove_file(&p).map_err(|e| io_err(&p, e))?;
      }
    }
    if shots.is_empty() {
      let _ = std::fs::remove_dir(&shots_dir);
    }
  }
  let webp = catalog.join(author::ICON_NAME);
  let legacy = catalog.join(author::LEGACY_ICON_NAME);
  match icon_write {
    Some(Some(bytes)) => {
      write_file(&webp, &bytes)?;
      remove_card_icon(&legacy)?;
    }
    Some(None) => {
      remove_card_icon(&webp)?;
      remove_card_icon(&legacy)?;
    }
    None => {}
  }
  read_card(dir)
}

// ---------------------------------------------------------------------------------------------------------------------
// Creating an addon (plan §5)

/// The checked fields of a new addon.
pub fn validate_create(req: &CreateRequest) -> Result<(), String> {
  if !id_format_ok(&req.id) {
    return Err(werr(ERR_BAD_ID, &req.id));
  }
  if id_reserved(&req.id) {
    return Err(werr(ERR_ID_RESERVED, &req.id));
  }
  if !CREATE_TYPES.contains(&req.type_name.as_str()) {
    return Err(werr(ERR_BAD_TYPE, &req.type_name));
  }
  // The generated Lua module is <id>_main. Content-only addons can still use the full id grammar.
  if req.type_name == "script" && (req.id.as_bytes()[0].is_ascii_digit() || req.id.len() + "_main".len() > 64) {
    return Err(werr(ERR_SCRIPT_ID, &req.id));
  }
  if let Some(game) = &req.game {
    if game.trim().is_empty() || game.contains(['\n', '\r']) {
      return Err(werr(ERR_BAD_GAME, game));
    }
    cat::parse_games(game).map_err(|e| werr(ERR_BAD_GAME, e))?;
  }
  let name = req.name.trim();
  if name.is_empty() || name.chars().count() > author::NAME_MAX_CHARS || name.contains(['\n', '\r']) {
    return Err(werr(ERR_BAD_NAME, name));
  }
  if let Some(en) = req.name_en.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
    if en.chars().count() > author::NAME_MAX_CHARS || en.contains(['\n', '\r']) {
      return Err(werr(ERR_BAD_NAME, en));
    }
  }
  if req.summary.as_deref().is_some_and(|s| s.chars().count() > author::SUMMARY_MAX_CHARS || s.contains(['\n', '\r'])) {
    return Err(werr(ERR_BAD_FIELD, "summary"));
  }
  let license = req.license.trim();
  if !license.is_empty() && !(license.len() <= 100 && license.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-() ".contains(&b))) {
    return Err(werr(ERR_BAD_FIELD, "license"));
  }
  let maintainer = req.maintainer.as_deref().unwrap_or("").trim().trim_start_matches('@');
  if !maintainer.is_empty() && !(maintainer.len() <= 39 && maintainer.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
    return Err(werr(ERR_BAD_FIELD, "maintainer"));
  }
  if req.root.trim().is_empty() {
    return Err(werr(ERR_NO_ROOT, ""));
  }
  Ok(())
}

/// The files of a new addon, before git: (relative posix path, bytes). Pure: the tests check it.
pub fn new_addon_files(req: &CreateRequest, api_min: &str) -> Vec<(String, Vec<u8>)> {
  let fields = tpl::Fields {
    id: req.id.clone(),
    type_name: req.type_name.clone(),
    name: req.name.trim().to_string(),
    summary: req.summary.clone().unwrap_or_default(),
    authors: req.authors.clone().unwrap_or_default(),
    maintainer: req.maintainer.clone().unwrap_or_default(),
    license: req.license.clone(),
    source: String::new(),
    permission: String::new(),
  };
  let script = req.type_name == "script";
  let mut out = Vec::new();
  for (path, bytes) in tpl::addon_files() {
    let bytes = match path.as_str() {
      // The two files the bot fills (newaddon.py `initial_files`)
      "addon.ltx" => {
        let mut text = tpl::fill(&tpl::text_lf(&bytes), &fields);
        if SCRIPT_TYPES.contains(&req.type_name.as_str()) {
          text = tpl::set_api_min(&text, api_min);
        }
        if script {
          text = tpl::enable_lua(&text);
        }
        if let Some(game) = &req.game {
          let mut doc = LtxDoc::parse(&text, false);
          doc.set("addon", "game", game.trim());
          text = doc.render();
        }
        text.into_bytes()
      }
      "catalog/catalog.ltx" => {
        let mut text = tpl::fill(&tpl::text_lf(&bytes), &fields);
        if let Some(en) = req.name_en.as_deref().map(tpl::ltx_value).filter(|s| !s.is_empty()) {
          let mut doc = LtxDoc::parse(&text, true);
          doc.set("catalog", "name_en", &en);
          text = doc.render();
        }
        text.into_bytes()
      }
      "catalog/description.md" => match req.description.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => format!("{}\n", d.replace("\r\n", "\n")).into_bytes(),
        None => bytes,
      },
      _ => bytes,
    };
    out.push((path, bytes));
  }
  if script {
    out.push((format!("gamedata/scripts/{}_main.script", req.id), tpl::main_script(&req.id).into_bytes()));
  }
  out
}

/// The steps of `create` after the folder: writes the files, the folder `gamedata/`, git. `progress(step, state,
/// detail)`. The folder `target` exists and is empty (made by the caller, which removes it on an error).
pub fn create_files(target: &Path, req: &CreateRequest, api_min: &str, progress: &dyn Fn(&'static str, &'static str, Option<String>)) -> Result<(), String> {
  progress("template", "running", None);
  let files = new_addon_files(req, api_min);
  for (path, bytes) in &files {
    let dest = target.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(parent) = dest.parent() {
      std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    std::fs::write(&dest, bytes).map_err(|e| io_err(&dest, e))?;
  }
  progress("template", "done", None);
  progress("fill", "running", None);
  let gamedata = target.join("gamedata");
  std::fs::create_dir_all(&gamedata).map_err(|e| io_err(&gamedata, e))?;
  // What was written is what the check of the author reads
  let manifest = read_manifest(target)?;
  if manifest.id != req.id {
    return Err(werr(ERR_MANIFEST, format!("id {} != {}", manifest.id, req.id)));
  }
  progress("fill", "done", None);

  progress("git", "running", None);
  match git::version() {
    None => progress("git", "skipped", Some(git::ERR_GIT_MISSING.to_string())),
    Some(_) => {
      git::init(target)?;
      let (name, email) = git::identity();
      if name.is_none() || email.is_none() {
        progress("git", "skipped", Some("WORKSHOP_ERR_GIT_IDENTITY".to_string()));
      } else {
        let paths = git::card_files(target);
        git::commit_paths(target, &paths, &format!("Create {} from the template", req.id))?;
        progress("git", "done", None);
      }
    }
  }
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The list (plan §7)

/// The name a tile shows: no language, then ru, en, any.
fn card_name(dir: &Path) -> Option<String> {
  let text = read_text(&dir.join("catalog").join("catalog.ltx"))?;
  let ini = Ltx::parse(&text, true).ok()?;
  ["name", "name_ru", "name_en"]
    .iter()
    .find_map(|k| ini.get("catalog", k))
    .or_else(|| ini.items("catalog").into_iter().find(|(k, v)| k.to_ascii_lowercase().starts_with("name_") && !v.is_empty()).map(|(_, v)| v))
    .map(str::to_string)
    .filter(|n| !n.contains("{{"))
}

/// The tile of one addon. `git_available` — ask git for the state; `linked` — the installs it is linked to.
pub fn addon_view(entry: &WorkshopEntry, linked: Vec<String>, git_available: bool) -> WorkshopAddon {
  let dir = PathBuf::from(&entry.path);
  let exists = dir.join("addon.ltx").is_file();
  let manifest = if exists { read_manifest(&dir).ok() } else { None };
  let git_state = if exists && git::has_git_dir(&dir) {
    if git_available {
      git::status(&dir, false, None).ok().map(|s| GitSummary { dirty: s.dirty.len() as u32, ahead: s.ahead, behind: s.behind, has_git: true })
    } else {
      Some(GitSummary { dirty: 0, ahead: 0, behind: 0, has_git: true })
    }
  } else {
    None
  };
  let current = tpl::template_version();
  WorkshopAddon {
    path: entry.path.clone(),
    exists,
    id: entry.id.clone(),
    id_mismatch: manifest.as_ref().is_some_and(|m| m.id != entry.id),
    name: if exists { card_name(&dir) } else { None },
    version: manifest.as_ref().map(|m| m.version.clone()).filter(|v| !v.is_empty()),
    type_name: manifest.as_ref().map(|m| m.type_name.clone()).filter(|t| !t.is_empty()),
    icon: if exists { icon_url(&dir) } else { None },
    mode: entry.mode,
    repo: entry.repo.clone(),
    issue: entry.issue,
    git: git_state,
    linked_versions: linked,
    template_update: exists && entry.template_version.is_some_and(|v| v < current),
  }
}

/// The repo of a folder by its remote: `owner/name` of github.com.
pub fn repo_of_remote(url: &str) -> Option<String> {
  let url = git::strip_credentials(url);
  let rest = url
    .strip_prefix("https://github.com/")
    .or_else(|| url.strip_prefix("http://github.com/"))
    .or_else(|| url.strip_prefix("git@github.com:"))
    .or_else(|| url.strip_prefix("ssh://git@github.com/"))?;
  let (owner, name) = super::addon_author_publish::parse_repo(rest.trim_end_matches('/'))?;
  Some(format!("{}/{}", owner, name))
}

/// The entry of a folder added with "Add existing": the id of its manifest, the repo of its remote.
pub fn import_entry(dir: &Path) -> Result<WorkshopEntry, String> {
  let manifest = read_manifest(dir)?;
  if !cat::is_valid_id(&manifest.id) {
    return Err(werr(ERR_BAD_ID, &manifest.id));
  }
  let repo = git::remote_url(dir).as_deref().and_then(repo_of_remote);
  let mode = match &repo {
    Some(r) if r.split('/').next().is_some_and(|o| o.eq_ignore_ascii_case(super::workshop_github::OFFICIAL_ORG)) => WorkshopMode::Official,
    Some(_) => WorkshopMode::Existing,
    None => WorkshopMode::None,
  };
  Ok(WorkshopEntry {
    path: dir.to_string_lossy().into_owned(),
    id: manifest.id,
    mode,
    repo,
    issue: None,
    template_version: tpl::detect_version(dir),
    own_index_repo: None,
  })
}

// ---------------------------------------------------------------------------------------------------------------------
// The template files (plan §13)

/// Writes the chosen service files of the template (never a blocked `.gitignore`, never anything else). Returns the
/// paths written.
pub fn apply_template(dir: &Path, files: &[String], workflows: bool) -> Result<Vec<String>, String> {
  let diff = tpl::diff(dir, None, workflows);
  let mut written = Vec::new();
  for path in files {
    let Some(f) = diff.files.iter().find(|f| f.path == *path) else {
      return Err(werr(ERR_BAD_FIELD, path));
    };
    if f.state == tpl::FileState::Blocked {
      return Err(werr(ERR_TEMPLATE_BLOCKED, path));
    }
    if f.state == tpl::FileState::Same {
      continue;
    }
    write_file(&dir.join(path.replace('/', std::path::MAIN_SEPARATOR_STR)), f.new.as_bytes())?;
    written.push(path.clone());
  }
  Ok(written)
}

/// "Own GitHub" without an index (F7). Preserve custom workflows even if the filename is the same.
pub fn remove_template_workflows(dir: &Path) -> Result<Vec<String>, String> {
  let mut removed = Vec::new();
  for (path, template) in tpl::service_files(true) {
    if path.starts_with(tpl::WORKFLOWS_DIR) {
      let p = dir.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
      if !p.is_file() || p.is_symlink() || !is_inside(&p, dir) {
        continue;
      }
      let local = std::fs::read_to_string(&p).map_err(|e| io_err(&p, e))?;
      if matches!(tpl::file_state(&path, Some(&local), &tpl::text_lf(&template)), tpl::FileState::Same | tpl::FileState::Changed) {
        std::fs::remove_file(&p).map_err(|e| io_err(&p, e))?;
        removed.push(path);
      }
    }
  }
  Ok(removed)
}

// ---------------------------------------------------------------------------------------------------------------------
// Linking the repo the bot made (plan §8.5)

/// Puts the history of the clone `clone` under the folder of the addon `dir`: the local card goes over the files of
/// the clone and is committed ("Move card from the local folder"), the files of the repo the folder does not have are
/// copied into it. Keep the original repository intact under the new git directory, outside the package and
/// the history that gets pushed. A linked worktree must keep its gitdir at the original location.
pub fn adopt_clone(dir: &Path, clone: &Path) -> Result<(), String> {
  let local_git = dir.join(".git");
  let had_git = match std::fs::symlink_metadata(&local_git) {
    Ok(meta) if meta.file_type().is_dir() && !local_git.join("worktrees").exists() && is_inside(&local_git, dir) => true,
    Ok(_) => return Err(werr(ERR_UNSAFE_PATH, local_git.display())),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
    Err(e) => return Err(io_err(&local_git, e)),
  };
  let local = git::card_files(dir);
  for rel in &local {
    let from = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let to = clone.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(parent) = to.parent() {
      std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    std::fs::copy(&from, &to).map_err(|e| io_err(&to, e))?;
  }
  git::commit_paths(clone, &local, "Move card from the local folder")?;
  // The files of the repo the folder lacks (README.EN.md of the template ...): the work tree must match the history
  for entry in walkdir::WalkDir::new(clone).follow_links(false).into_iter().filter_entry(|e| e.depth() != 1 || e.file_name() != ".git").flatten() {
    if !entry.file_type().is_file() {
      continue;
    }
    let Ok(rel) = entry.path().strip_prefix(clone) else { continue };
    let to = dir.join(rel);
    if !to.exists() {
      if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
      }
      std::fs::copy(entry.path(), &to).map_err(|e| io_err(&to, e))?;
    }
  }
  // Finish any cross-volume copy before touching the author's .git. The staging folder is a sibling of
  // the addon, so neither the packer nor the cleanup of the temporary clone can take the backup.
  let staging = dir.with_file_name(format!(".gw-link-{}", uuid::Uuid::new_v4().simple()));
  std::fs::create_dir(&staging).map_err(|e| io_err(&staging, e))?;
  let incoming = staging.join(".git");
  let backup = incoming.join("gw-local-backup");
  let result = (|| {
    move_dir(&clone.join(".git"), &incoming)?;
    if had_git {
      std::fs::rename(&local_git, &backup).map_err(|e| io_err(&local_git, e))?;
    }
    if let Err(e) = std::fs::rename(&incoming, &local_git) {
      if had_git {
        std::fs::rename(&backup, &local_git).map_err(|restore| io_err(&backup, restore))?;
      }
      return Err(io_err(&local_git, e));
    }
    Ok(())
  })();
  if matches!(backup.try_exists(), Ok(false)) {
    let _ = remove_dir_force(&staging);
  }
  result?;
  let _ = remove_dir_force(clone);
  Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The state of the releases (F6)

/// The versions of `state/<id>.json` of an index, the newest first. `repo` — the repo of the addon (the links of the
/// issues of a failed check).
pub fn release_statuses(state: &serde_json::Value) -> Vec<ReleaseStatus> {
  let repo = state["repo"].as_str().unwrap_or("");
  let mut out: Vec<ReleaseStatus> = state["versions"]
    .as_object()
    .map(|versions| {
      versions
        .iter()
        .map(|(version, sv)| {
          let status = match sv["status"].as_str().unwrap_or("") {
            "pending" => "pending",
            "listed" => "listed",
            "rejected" => "rejected",
            "invalid" => "invalid",
            "yanked" => "yanked",
            _ => "unknown",
          };
          let issue = sv["issue"].as_u64();
          let url = match (issue, repo.is_empty()) {
            (Some(n), false) => Some(format!("https://github.com/{}/issues/{}", repo, n)),
            _ => None,
          };
          ReleaseStatus {
            version: version.clone(),
            status,
            reason: sv["reason"].as_str().map(str::to_string).filter(|r| !r.is_empty()),
            url,
            date: sv["checked_at"].as_str().or_else(|| sv["date"].as_str()).map(str::to_string),
          }
        })
        .collect()
    })
    .unwrap_or_default();
  out.sort_by(|a, b| cat::cmp_versions(&b.version, &a.version));
  out
}

#[cfg(test)]
#[path = "workshop_tests.rs"]
mod tests;
