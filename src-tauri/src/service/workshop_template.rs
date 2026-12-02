//! The addon template built into the launcher (plans/addon_workshop/impl.md §2, plan.md D4, §13): a copy of
//! `catalog/template` in `resources/addon_template`, embedded at compile time (`build.rs`), so a new addon is made
//! without the network. Besides the template the folder holds:
//!
//! - `TEMPLATE_VERSION` — the version of the template (an integer);
//! - `gitignore.card` — the "card only" `.gitignore` (a whitelist, D2): a new addon gets it instead of the template's;
//! - `history/v<N>/` — the service files of every version (`.github/**`, `.gitattributes`, `gitignore.card`): a file of
//!   an addon equal to one of them is an older template file, a file equal to none was changed by the author.
//!
//! The placeholders are filled as the bot of the catalog fills them (`catalog/validator/gwcat/newaddon.py`
//! `initial_files`). Refreshed by `scripts/sync-addon-template.ps1`.

use std::path::Path;

use serde::Serialize;

mod embedded {
  include!(concat!(env!("OUT_DIR"), "/addon_template_files.rs"));
}

const VERSION_FILE: &str = "TEMPLATE_VERSION";
pub const GITIGNORE_CARD: &str = "gitignore.card";
const HISTORY_DIR: &str = "history/";
const DEFAULT_LICENSE: &str = "CC-BY-NC-4.0";
/// The workflows of the template (`.github/workflows/*`): left out of a repo of "own GitHub" without an index (F7).
pub const WORKFLOWS_DIR: &str = ".github/workflows/";

/// The bytes of a file of the resource folder (posix path).
pub fn file(path: &str) -> Option<&'static [u8]> {
  embedded::FILES.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

/// The version of the built-in template.
pub fn template_version() -> u32 {
  file(VERSION_FILE).and_then(|b| std::str::from_utf8(b).ok()).and_then(|t| t.trim().parse().ok()).unwrap_or(1)
}

/// The text of a template file with the line ends of the template (LF): a checkout of the launcher repo with
/// `core.autocrlf` must not change what a new addon gets.
pub fn text_lf(bytes: &[u8]) -> String {
  String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn launcher_own(path: &str) -> bool {
  path == VERSION_FILE || path == GITIGNORE_CARD || path.starts_with(HISTORY_DIR)
}

/// The files a new addon gets, by their path in the addon: the template without the files of the launcher, the
/// `.gitignore` of the template replaced by `gitignore.card`.
pub fn addon_files() -> Vec<(String, Vec<u8>)> {
  let mut out = Vec::new();
  for (path, bytes) in embedded::FILES {
    if launcher_own(path) || *path == ".gitignore" {
      continue;
    }
    out.push((path.to_string(), normalize(path, bytes)));
  }
  if let Some(card) = file(GITIGNORE_CARD) {
    out.push((".gitignore".to_string(), normalize(".gitignore", card)));
  }
  out
}

/// Text files with LF (the template's `.gitattributes`: `* text=auto eol=lf`); binary files as they are.
fn normalize(path: &str, bytes: &[u8]) -> Vec<u8> {
  let binary = [".png", ".jpg", ".jpeg", ".webp", ".zip"].iter().any(|e| path.to_ascii_lowercase().ends_with(e));
  if binary || std::str::from_utf8(bytes).is_err() {
    bytes.to_vec()
  } else {
    text_lf(bytes).into_bytes()
  }
}

/// The path of a service file in the resource folder (`.gitignore` is kept as `gitignore.card`).
fn resource_name(addon_path: &str) -> &str {
  if addon_path == ".gitignore" { GITIGNORE_CARD } else { addon_path }
}

fn is_service(path: &str) -> bool {
  path.starts_with(WORKFLOWS_DIR) || path == ".github/dependabot.yml" || path == ".gitattributes" || path == ".gitignore"
}

/// The service files of the current template (plan.md §13), by their path in the addon: `.github/workflows/*`,
/// `.github/dependabot.yml`, `.gitattributes`, `.gitignore` (the whitelist). `workflows = false` — without the
/// workflows ("own GitHub" without an index, F7).
pub fn service_files(workflows: bool) -> Vec<(String, Vec<u8>)> {
  addon_files().into_iter().filter(|(p, _)| is_service(p) && (workflows || !p.starts_with(WORKFLOWS_DIR))).collect()
}

/// Every version of a service file the template had: (version, text with LF).
pub fn known_versions(addon_path: &str) -> Vec<(u32, String)> {
  let name = resource_name(addon_path);
  let mut out: Vec<(u32, String)> = embedded::FILES
    .iter()
    .filter_map(|(p, b)| {
      let rest = p.strip_prefix(HISTORY_DIR)?.strip_prefix('v')?;
      let (version, file) = rest.split_once('/')?;
      (file == name).then(|| version.parse::<u32>().ok().map(|v| (v, text_lf(b))))?
    })
    .collect();
  out.sort_by_key(|(v, _)| *v);
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// Filling the placeholders (gwcat/newaddon.py `initial_files`)

/// The fields of a new addon, as the form of the request gives them to the bot.
#[derive(Debug, Clone, Default)]
pub struct Fields {
  pub id: String,
  pub type_name: String,
  pub name: String,
  pub summary: String,
  pub authors: String,
  pub maintainer: String,
  pub license: String,
  pub source: String,
  pub permission: String,
}

/// A value for the strict ltx (newaddon.py `_ltx_value`): no ';' (a comment) and no line breaks.
pub fn ltx_value(text: &str) -> String {
  text.replace(';', ",").replace(['\r', '\n'], " ").trim().to_string()
}

/// `{{id}} {{type}} {{name}} {{summary}} {{authors}} {{maintainer}} {{license}} {{source}} {{permission}}` of `text`.
pub fn fill(text: &str, f: &Fields) -> String {
  let name = ltx_value(&f.name);
  let summary = if f.summary.trim().is_empty() { name.clone() } else { ltx_value(&f.summary) };
  let license = if f.license.trim().is_empty() { DEFAULT_LICENSE.to_string() } else { f.license.trim().to_string() };
  let values = [
    ("id", f.id.clone()),
    ("type", f.type_name.to_lowercase()),
    ("name", name),
    ("summary", summary),
    ("authors", ltx_value(&f.authors)),
    ("maintainer", f.maintainer.trim().trim_start_matches('@').to_string()),
    ("license", license),
    ("source", ltx_value(&f.source)),
    ("permission", ltx_value(&f.permission)),
  ];
  let mut out = text.to_string();
  for (key, value) in values {
    out = out.replace(&format!("{{{{{}}}}}", key), &value);
  }
  out
}

/// `addon.ltx` of the template with `[lua] entry` uncommented (the type `script`: `<id>_main.script` exists).
pub fn enable_lua(text: &str) -> String {
  let mut in_lua = false;
  let mut out = Vec::new();
  for line in text.split('\n') {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix(';') {
      let rest_t = rest.trim_start();
      if rest_t.starts_with("[lua]") {
        in_lua = true;
        out.push(rest_t.to_string());
        continue;
      }
      if in_lua && rest_t.starts_with("entry") {
        out.push(rest_t.to_string());
        continue;
      }
    } else if trimmed.starts_with('[') {
      in_lua = trimmed.starts_with("[lua]");
    }
    out.push(line.to_string());
  }
  out.join("\n")
}

/// `addon.ltx` of the template with `api_min` set (the commented example line of `[addon]` uncommented).
pub fn set_api_min(text: &str, api: &str) -> String {
  let mut done = false;
  let mut out = Vec::new();
  for line in text.split('\n') {
    if !done {
      let trimmed = line.trim_start();
      if let Some(rest) = trimmed.strip_prefix(';') {
        let rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("api_min") {
          if let Some(value_and_comment) = after.trim_start().strip_prefix('=') {
            // keep the explanation after the value
            let comment = value_and_comment.find(';').map(|i| &value_and_comment[i..]).unwrap_or("");
            let head = format!("api_min  = {}", api);
            out.push(if comment.is_empty() { head } else { format!("{:<23}{}", head, comment) });
            done = true;
            continue;
          }
        }
      }
    }
    out.push(line.to_string());
  }
  out.join("\n")
}

/// `gamedata\scripts\<id>_main.script` of a new addon of the type `script`.
pub fn main_script(id: &str) -> String {
  format!(
    "-- The entry of the addon {id} ([lua] entry in addon.ltx): the engine calls on_load(ctx) when the addon is loaded.\n\
     -- The Addons API: wiki/doc/addons/lua_api.md (registries addons.register_*, hooks, event_bus, options).\n\
     \n\
     function on_load(ctx)\n\
     end\n"
  )
}

// ---------------------------------------------------------------------------------------------------------------------
// .gitignore: does it keep gamedata/ out of the repo

/// `gamedata/` (a folder at the root) is ignored by `text` (the rules of gitignore that matter here: the last
/// matching line wins, `!` re-includes, a pattern with a '/' (not only a trailing one) is anchored to the root).
pub fn gitignore_hides_gamedata(text: &str) -> bool {
  let mut ignored = false;
  for raw in text.lines() {
    let line = raw.trim_end();
    if line.is_empty() || line.starts_with('#') {
      continue;
    }
    let (negate, pattern) = match line.strip_prefix('!') {
      Some(rest) => (true, rest),
      None => (false, line),
    };
    // A trailing '/' — folders only: gamedata is one. A leading '/' anchors to the root, "**/" is any depth.
    let pattern = pattern.strip_suffix('/').unwrap_or(pattern).trim_start_matches('/');
    let pattern = pattern.strip_prefix("**/").unwrap_or(pattern);
    if pattern.is_empty() || pattern.contains('/') {
      // a path deeper than the root ("a/b") never names the folder gamedata/ itself
      continue;
    }
    let Ok(glob) = globset::GlobBuilder::new(pattern).literal_separator(true).build() else { continue };
    if glob.compile_matcher().is_match("gamedata") {
      ignored = !negate;
    }
  }
  ignored
}

// ---------------------------------------------------------------------------------------------------------------------
// The update of the service files (plan.md §13)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
  /// Not in the addon.
  New,
  /// An older version of the template: replaced.
  Changed,
  /// The current version.
  Same,
  /// Equal to no version of the template: the author changed it (not replaced by default).
  UserChanged,
  /// The new `.gitignore` would let `gamedata/` into the repo: never written.
  Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffFile {
  pub path: String,
  pub state: FileState,
  pub old: Option<String>,
  pub new: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TemplateDiff {
  pub from: Option<u32>,
  pub to: u32,
  pub files: Vec<DiffFile>,
}

/// The state of a service file of the addon against the template.
pub fn file_state(addon_path: &str, local: Option<&str>, new: &str) -> FileState {
  let known: Vec<String> = known_versions(addon_path).into_iter().map(|(_, t)| t).collect();
  file_state_with(addon_path, local, new, &known)
}

/// `file_state` against the given texts of the older versions (pure: the tests give them).
pub fn file_state_with(addon_path: &str, local: Option<&str>, new: &str, known: &[String]) -> FileState {
  if addon_path == ".gitignore" && !gitignore_hides_gamedata(new) {
    return FileState::Blocked;
  }
  let Some(local) = local.map(|l| l.replace("\r\n", "\n")) else { return FileState::New };
  if local == new {
    return FileState::Same;
  }
  if known.iter().any(|text| *text == local) {
    FileState::Changed
  } else {
    FileState::UserChanged
  }
}

/// The service files of the addon in `dir` against the built-in template. `workflows` — the workflows belong to the
/// repo (not "own GitHub" without an index, F7).
pub fn diff(dir: &Path, from: Option<u32>, workflows: bool) -> TemplateDiff {
  let mut files = Vec::new();
  for (path, bytes) in service_files(workflows) {
    let new = text_lf(&bytes);
    let local = std::fs::read(dir.join(&path)).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    let state = file_state(&path, local.as_deref(), &new);
    files.push(DiffFile { path, state, old: local, new });
  }
  TemplateDiff { from, to: template_version(), files }
}

/// The template version the service files of `dir` are of: the newest version every present service file equals
/// (`None` — none, or no service file at all).
pub fn detect_version(dir: &Path) -> Option<u32> {
  let current = template_version();
  let mut candidates: Vec<u32> = (1..=current).collect();
  let mut seen = false;
  for (path, _) in service_files(true) {
    let Ok(bytes) = std::fs::read(dir.join(&path)) else { continue };
    seen = true;
    let local = text_lf(&bytes);
    let versions: Vec<u32> = known_versions(&path).into_iter().filter(|(_, t)| *t == local).map(|(v, _)| v).collect();
    candidates.retain(|v| versions.contains(v));
  }
  if seen { candidates.last().copied() } else { None }
}
