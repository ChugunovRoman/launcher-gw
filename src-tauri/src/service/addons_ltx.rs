//! Line edits of `appdata\addons.ltx`: the same edit as the engine's `WriteLauncherLine`
//! (`xray-16/src/xrGame/addon_host.cpp`), so the launcher and the console of the game never lose each other's lines.
//!
//! - one line `<key> = <value>` of the first `[<section>]` changes (an empty value removes it); the key is compared as
//!   `LauncherLineKey` does: lower case, `pair:<id>` without blanks, `file:<file>` normalized as the rules keep it,
//!   `atom:<file>|<atom>` with the atom decoded and encoded again in its case. A key written more than once keeps the
//!   first line, the later ones go (the readers take the first one or merge them);
//! - every other line (the list of addons, unknown sections and keys, comments, line ends, BOM) keeps its bytes.
//!
//! The rules of `[conflicts]` (`ReadConflictRules`): `pair:<winner> = <loser>[, ...]`,
//! `file:<file in gamedata\> = <addon id | core>`, `atom:<file>|<atom> = <addon id | core>`; in the atom `%`, `=`, `;`
//! and the second `/` of `//` are written as `%XX` (the ini reader takes `=` for the value, `;` and `//` for a comment).
//! Plans: 15-merge-implementation.md §4.4, 13-extension-model.md §4.4.

use std::path::Path;

use anyhow::{Context, Result};

pub const SLOTS_SECTION: &str = "slots";
pub const CONFLICTS_SECTION: &str = "conflicts";
pub const PAIR_PREFIX: &str = "pair:";
pub const FILE_PREFIX: &str = "file:";
pub const ATOM_PREFIX: &str = "atom:";
pub const ATOM_SEPARATOR: char = '|';
/// `file:<file> = core`, `atom:... = core`: the base serves the file or the atom.
pub const CORE_WINNER: &str = "core";

// ---------------------------------------------------------------------------------------------
// The pieces of a key (addon_host.cpp: Trim, ToLower, RuleFileChar, NormalizeRuleFileText, EncodeRuleAtomText,
// DecodeRuleAtomText, ParseAtomRuleKey, LauncherLineKey)
// ---------------------------------------------------------------------------------------------

/// The UTF-8 BOM: the engine's reader of addons.ltx (`ParseSimpleIni`) skips it at the start of the file only; further
/// down it is text of its line (such a line is no header).
pub(crate) const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The engine's `Trim` (addon_host.cpp, the one `ParseSimpleIni` uses): ' ', '\t', '\r', '\n' only — no other ASCII
/// control byte, no Unicode blank.
pub(crate) fn trim_engine(text: &[u8]) -> &[u8] {
  let blank = |b: &u8| matches!(*b, b' ' | b'\t' | b'\r' | b'\n');
  let Some(begin) = text.iter().position(|b| !blank(b)) else {
    return &[];
  };
  let end = text.iter().rposition(|b| !blank(b)).unwrap_or(begin);
  &text[begin..=end]
}

fn trim_str(text: &str) -> &str {
  // Only ASCII bytes are cut: the rest stays valid UTF-8
  text.trim_matches([' ', '\t', '\r', '\n'])
}

/// A byte of a file of a rule as the file system index of the engine has it: `/` -> `\`, lower case on Windows only
/// (the index of POSIX keeps the names as the disk spells them).
fn rule_file_byte(c: u8) -> u8 {
  if c == b'/' {
    return b'\\';
  }
  if cfg!(windows) {
    c.to_ascii_lowercase()
  } else {
    c
  }
}

/// `file:<file>`, `atom:<file>|...`: the file relative to `gamedata\` as the rules keep it; `None` — not a file name
/// (a folder, a drive, a way out, a mask, `;` or `=`).
pub fn normalize_rule_file(text: &str) -> Option<String> {
  let mut out: Vec<u8> = Vec::with_capacity(text.len());
  for &c in text.as_bytes() {
    let normalized = rule_file_byte(c);
    if normalized == b'\\' && (out.is_empty() || out.last() == Some(&b'\\')) {
      continue; // no leading separator, no empty folder
    }
    out.push(normalized);
  }
  if out.last() == Some(&b'\\') {
    return None; // a folder
  }
  let out = String::from_utf8(out).ok()?;
  let wrapped = format!("\\{}\\", out);
  let valid = !out.is_empty()
    && out.len() < 256
    && !out.contains([':', '*', '?', '"', '<', '>', '|', ';', '='])
    && !wrapped.contains("\\..\\")
    && !wrapped.contains("\\.\\");
  valid.then_some(out)
}

/// The atom in a line of addons.ltx: the case and the blanks inside stay; `%`, `=`, `;` and the second `/` of `//` as
/// `%XX`.
pub fn encode_rule_atom(atom: &str) -> String {
  let mut out = String::with_capacity(atom.len() + 8);
  for c in atom.chars() {
    match c {
      '%' => out.push_str("%25"),
      '=' => out.push_str("%3D"),
      ';' => out.push_str("%3B"),
      '/' if out.ends_with('/') => out.push_str("%2F"),
      _ => out.push(c),
    }
  }
  out
}

fn hex_digit(c: u8) -> Option<u8> {
  match c {
    b'0'..=b'9' => Some(c - b'0'),
    b'a'..=b'f' => Some(c - b'a' + 10),
    b'A'..=b'F' => Some(c - b'A' + 10),
    _ => None,
  }
}

/// `None` — not an atom: empty, a line end, a bad `%XX`.
pub fn decode_rule_atom(text: &str) -> Option<String> {
  let bytes = text.as_bytes();
  let mut atom: Vec<u8> = Vec::with_capacity(bytes.len());
  let mut i = 0;
  while i < bytes.len() {
    let c = bytes[i];
    if matches!(c, b'\n' | b'\r' | 0) {
      return None;
    }
    if c != b'%' {
      atom.push(c);
      i += 1;
      continue;
    }
    let high = bytes.get(i + 1).copied().and_then(hex_digit)?;
    let low = bytes.get(i + 2).copied().and_then(hex_digit)?;
    atom.push(high * 16 + low);
    i += 3;
  }
  let atom = String::from_utf8_lossy(trim_engine(&atom)).into_owned();
  (!atom.is_empty()).then_some(atom)
}

/// `<file>|<atom>` (the key without `atom:`): the file as the rules keep it, the atom decoded.
pub fn parse_atom_rule_key(key: &str) -> Option<(String, String)> {
  let (file, atom) = key.split_once(ATOM_SEPARATOR)?;
  Some((normalize_rule_file(trim_str(file))?, decode_rule_atom(trim_str(atom))?))
}

/// The key of a line as the engine compares it (`LauncherLineKey`).
pub fn launcher_line_key(key: &str) -> String {
  let trimmed = trim_str(key);
  let mut result = trimmed.to_ascii_lowercase();
  if result.starts_with(ATOM_PREFIX) {
    if let Some((file, atom)) = parse_atom_rule_key(&trimmed[ATOM_PREFIX.len()..]) {
      return format!("{}{}{}{}", ATOM_PREFIX, file, ATOM_SEPARATOR, encode_rule_atom(&atom));
    }
  }
  if let Some(rest) = result.strip_prefix(PAIR_PREFIX) {
    result = format!("{}{}", PAIR_PREFIX, trim_str(rest));
  } else if result.starts_with(FILE_PREFIX) {
    let rest = trim_str(&trimmed[FILE_PREFIX.len()..]);
    result = match normalize_rule_file(rest) {
      Some(file) => format!("{}{}", FILE_PREFIX, file),
      None => {
        let bytes: Vec<u8> = rest.bytes().map(rule_file_byte).collect();
        format!("{}{}", FILE_PREFIX, String::from_utf8_lossy(&bytes))
      }
    };
  }
  result
}

fn is_valid_id(id: &str) -> bool {
  super::addon_slots::is_valid_addon_id(id)
}

// ---------------------------------------------------------------------------------------------
// The rules as lines (WriteFileRule, WriteAtomRule, WritePairRule)
// ---------------------------------------------------------------------------------------------

/// Why a rule cannot be written; the text is for the log and the detail of the error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
  NotAFile,
  NotAnAtom,
  NotAWinner,
  NotTwoAddons,
}

impl std::fmt::Display for RuleError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(match self {
      RuleError::NotAFile => "not a file name",
      RuleError::NotAnAtom => "not an atom (the labels of the report)",
      RuleError::NotAWinner => "not an addon id (a-z 0-9 _) or core",
      RuleError::NotTwoAddons => "two different addon ids are needed (a-z 0-9 _)",
    })
  }
}

impl std::error::Error for RuleError {}

/// One line to set in a section: an empty `value` removes the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
  pub section: &'static str,
  pub key: String,
  pub value: String,
}

/// An addon id, `core` or empty (the rule goes).
fn rule_winner(winner: &str) -> Result<String, RuleError> {
  let winner = trim_str(winner).to_ascii_lowercase();
  if !winner.is_empty() && !is_valid_id(&winner) && winner != CORE_WINNER {
    return Err(RuleError::NotAWinner);
  }
  Ok(winner)
}

/// `file:<file> = <winner>` (`winner` empty: the line goes) — as `WriteFileRule`.
pub fn file_rule_edit(file: &str, winner: &str) -> Result<LineEdit, RuleError> {
  let name = normalize_rule_file(file).ok_or(RuleError::NotAFile)?;
  Ok(LineEdit {
    section: CONFLICTS_SECTION,
    key: format!("{}{}", FILE_PREFIX, name),
    value: rule_winner(winner)?,
  })
}

/// `atom:<file>|<atom> = <winner>` (`winner` empty: the line goes) — as `WriteAtomRule`: the atom as the report and
/// `addon_merges` name it.
pub fn atom_rule_edit(file: &str, atom: &str, winner: &str) -> Result<LineEdit, RuleError> {
  let name = normalize_rule_file(file).ok_or(RuleError::NotAFile)?;
  let label = trim_str(atom);
  if label.is_empty() || label.contains(['\r', '\n']) {
    return Err(RuleError::NotAnAtom);
  }
  Ok(LineEdit {
    section: CONFLICTS_SECTION,
    key: format!("{}{}{}{}", ATOM_PREFIX, name, ATOM_SEPARATOR, encode_rule_atom(label)),
    value: rule_winner(winner)?,
  })
}

/// A changed gap of a delta: `@gap <the label the merge gives it>` (addon_merge.cpp `kMergeGapPrefix`).
pub const GAP_PREFIX: &str = "@gap ";

/// The atom as the merge names it: `@gap X` of a delta is the atom `X`. The engine takes a rule `X` and a rule
/// `@gap X` for the same atom in the rebase by a delta (addon_merge.cpp `MergeRuleOf`), the merge of the sides only
/// `X` (the exact label).
pub fn rule_atom_label(atom: &str) -> &str {
  let atom = trim_str(atom);
  match atom.strip_prefix(GAP_PREFIX.trim_end()) {
    // "@gap" with nothing after it is no atom: the label is empty
    Some(rest) if rest.is_empty() || rest.starts_with(' ') => trim_str(rest),
    _ => atom,
  }
}

/// The two labels name the same atom of a rule (`MergeRuleOf`).
pub fn same_rule_atom(a: &str, b: &str) -> bool {
  rule_atom_label(a) == rule_atom_label(b)
}

/// `atom:<file>|<atom> = <winner>` for an atom of the merge or of the rebase by a delta: written as the merge names the
/// atom ([`rule_atom_label`] — so the merge of the sides follows it too), the line of the other spelling
/// (`@gap <atom>`) goes: one atom, one rule (`ReadConflictRules` keeps both, the engine would take the first one).
pub fn atom_rule_edits(file: &str, atom: &str, winner: &str) -> Result<Vec<LineEdit>, RuleError> {
  let label = rule_atom_label(atom);
  if label.is_empty() {
    return Err(RuleError::NotAnAtom);
  }
  Ok(vec![
    atom_rule_edit(file, label, winner)?,
    atom_rule_edit(file, &format!("{}{}", GAP_PREFIX, label), "")?,
  ])
}

/// `pair:` rules as `ReadConflictRules` reads them: (winner, loser) in the order of the file, no repeats.
pub fn pair_rules(conflicts: &[(String, String)]) -> Vec<(String, String)> {
  let mut rules: Vec<(String, String)> = Vec::new();
  for (key, value) in conflicts {
    let key = key.to_ascii_lowercase();
    let Some(rest) = key.strip_prefix(PAIR_PREFIX) else { continue };
    let winner = trim_str(rest).to_string();
    let value = value.to_ascii_lowercase();
    if !is_valid_id(&winner) || value.is_empty() {
      continue;
    }
    for loser in value.split(',').map(trim_str).filter(|l| !l.is_empty()) {
      if !is_valid_id(loser) || loser == winner {
        continue;
      }
      if !rules.iter().any(|(w, l)| *w == winner && l == loser) {
        rules.push((winner.clone(), loser.to_string()));
      }
    }
  }
  rules
}

fn pair_line(rules: &[(String, String)], winner: &str) -> LineEdit {
  let losers: Vec<&str> = rules.iter().filter(|(w, _)| w == winner).map(|(_, l)| l.as_str()).collect();
  LineEdit {
    section: CONFLICTS_SECTION,
    key: format!("{}{}", PAIR_PREFIX, winner),
    value: losers.join(", "),
  }
}

/// The lines `WritePairRule` writes for "`winner` wins over `loser`" (`loser` empty: every pair of `winner` goes),
/// given the pair rules of the file now. A rule the other way round goes (its line is written first).
pub fn pair_rule_edits(current: &[(String, String)], winner: &str, loser: &str) -> Result<Vec<LineEdit>, RuleError> {
  let winner = trim_str(winner).to_ascii_lowercase();
  let loser = trim_str(loser).to_ascii_lowercase();
  if !is_valid_id(&winner) || (!loser.is_empty() && (!is_valid_id(&loser) || loser == winner)) {
    return Err(RuleError::NotTwoAddons);
  }
  let mut rules = current.to_vec();
  if loser.is_empty() {
    rules.retain(|(w, _)| *w != winner);
    return Ok(vec![pair_line(&rules, &winner)]);
  }
  let reverse = rules.iter().position(|(w, l)| *w == loser && *l == winner);
  if let Some(at) = reverse {
    rules.remove(at);
  }
  if !rules.iter().any(|(w, l)| *w == winner && *l == loser) {
    // On the line of the winner (right after its last rule), or at the end of the rules
    let at = rules.iter().rposition(|(w, _)| *w == winner).map(|i| i + 1).unwrap_or(rules.len());
    rules.insert(at, (winner.clone(), loser.clone()));
  }
  let mut edits = Vec::new();
  if reverse.is_some() {
    edits.push(pair_line(&rules, &loser));
  }
  edits.push(pair_line(&rules, &winner));
  Ok(edits)
}

/// The line of `pair:<winner>` without one of its losers (the other losers stay; none left — the line goes).
pub fn pair_remove_edit(current: &[(String, String)], winner: &str, loser: &str) -> Result<LineEdit, RuleError> {
  let winner = trim_str(winner).to_ascii_lowercase();
  let loser = trim_str(loser).to_ascii_lowercase();
  if !is_valid_id(&winner) || !is_valid_id(&loser) {
    return Err(RuleError::NotTwoAddons);
  }
  let rules: Vec<(String, String)> = current.iter().filter(|(w, l)| !(*w == winner && *l == loser)).cloned().collect();
  Ok(pair_line(&rules, &winner))
}

// ---------------------------------------------------------------------------------------------
// The edit of the text (WriteLauncherLine)
// ---------------------------------------------------------------------------------------------

/// What a line says: without the comment (`;`, `//`) and the blanks — as the engine's ini reader (`ParseSimpleIni`).
/// The BOM of the file is no part of the first line ([`LtxLines`] keeps it apart); a BOM further down stays text, as
/// for the engine's reader: such a line is no header.
fn line_meaning(line: &[u8]) -> &[u8] {
  let semicolon = line.iter().position(|&b| b == b';');
  let slashes = line.windows(2).position(|w| w == b"//");
  let cut = [semicolon, slashes].into_iter().flatten().min().unwrap_or(line.len());
  trim_engine(&line[..cut])
}

/// The new text with `<key> = <value>` in the first `[<section>]` (`value` empty: the line of the key goes); `None` —
/// nothing changes. `key` is written as given (the callers give it in the engine's form). A file without any line end
/// yet takes the one of the platform; every other line keeps its bytes and its line end, the BOM of the file stays.
///
/// A BOM in the middle of the file is text, as for the engine's reader (`ParseSimpleIni` skips it at the start only):
/// a line `<BOM>[x]` there is no header. (The engine's own `WriteLauncherLine` skips a BOM on every line — the reader,
/// which decides what the game does, is followed here.)
pub fn edit_line(text: Option<&[u8]>, section_name: &str, key: &str, value: &str) -> Option<Vec<u8>> {
  let remove = value.is_empty();
  let mut doc = LtxLines::parse(text);
  let lines = &mut doc.lines;

  // The first section of the name and the line after its last line: any line that starts with '[' ends it, even a
  // broken header without ']'
  let mut section: Option<usize> = None;
  let mut section_end = lines.len();
  for (i, line) in lines.iter().enumerate() {
    let meaning = line_meaning(line);
    if meaning.first() != Some(&b'[') {
      continue;
    }
    if section.is_some() {
      section_end = i;
      break;
    }
    if let Some(close) = meaning.iter().position(|&b| b == b']') {
      if trim_engine(&meaning[1..close]).eq_ignore_ascii_case(section_name.as_bytes()) {
        section = Some(i);
      }
    }
  }

  let wanted = launcher_line_key(key);
  let entry = format!("{} = {}", key, value).into_bytes();
  let mut changed = false;
  match section {
    Some(start) => {
      // The key written more than once: the lines after the first go
      let mut found: Option<usize> = None;
      for i in (start + 1..section_end).rev() {
        let meaning = line_meaning(&lines[i]);
        if meaning.is_empty() {
          continue;
        }
        let key_part = match meaning.iter().position(|&b| b == b'=') {
          Some(eq) => &meaning[..eq],
          None => meaning,
        };
        if launcher_line_key(&String::from_utf8_lossy(key_part)) != wanted {
          continue;
        }
        if let Some(later) = found {
          lines.remove(later);
          changed = true;
        }
        found = Some(i);
      }
      match found {
        Some(i) if remove => {
          lines.remove(i);
          changed = true;
        }
        Some(i) => {
          changed = changed || lines[i] != entry;
          lines[i] = entry;
        }
        None if !remove => {
          let mut at = section_end; // right after the last line of the section that says something
          while at > start + 1 && line_meaning(&lines[at - 1]).is_empty() {
            at -= 1;
          }
          lines.insert(at, entry);
          changed = true;
        }
        None => {}
      }
    }
    None if !remove => {
      while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
      }
      if !lines.is_empty() {
        lines.push(Vec::new());
      }
      lines.push(format!("[{}]", section_name).into_bytes());
      lines.push(entry);
      changed = true;
    }
    None => {}
  }
  if !changed {
    return None;
  }
  Some(doc.render())
}

/// The edits one after another, as the engine would write them line by line; `None` — nothing changes.
pub fn edit_lines(text: Option<&[u8]>, edits: &[LineEdit]) -> Option<Vec<u8>> {
  let mut current: Option<Vec<u8>> = text.map(<[u8]>::to_vec);
  let mut changed = false;
  for edit in edits {
    if let Some(next) = edit_line(current.as_deref(), edit.section, &edit.key, &edit.value) {
      current = Some(next);
      changed = true;
    }
  }
  if changed {
    current
  } else {
    None
  }
}

/// Reads `file` (missing: no text), applies the edits and writes it through a temporary file. `Ok(false)` — the file
/// already says so. A missing file is created with the sections of the edits only (no list of addons).
///
/// Under [`lock_list`]: the operations of addons (the list), the rules and the slots read, change and write the one file,
/// none of them loses the lines of another. A file that is there without any section is refused ([`has_no_section`]):
/// a line written into it would make a file of only `[slots]` / `[conflicts]` — "no list" for the engine, every addon on
/// and every plugin unchecked.
pub fn write_lines(file: &Path, edits: &[LineEdit]) -> Result<bool> {
  let _list = lock_list();
  let current = match std::fs::read(file) {
    Ok(bytes) => Some(bytes),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
    Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
  };
  if current.as_deref().is_some_and(has_no_section) {
    anyhow::bail!(
      "{} has no section (damaged, e.g. by a power loss): the game does not load plugins with it; any change on the tab Addons writes the list again",
      file.display()
    );
  }
  let Some(text) = edit_lines(current.as_deref(), edits) else {
    return Ok(false);
  };
  if let Some(parent) = file.parent() {
    std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
  }
  crate::configs::atomic_write_bytes(file, &text)?;
  Ok(true)
}

// ---------------------------------------------------------------------------------------------
// The list of addons: [addons] and [addon.<id>] (wiki/doc/plugins/loading.md, "Список аддонов от лаунчера";
// 11-catalog-distribution.md §8.3 step 6, §8.5). The engine reads the list only; the order of the [addon.<id>]
// sections is the load order. The edits below move or change whole sections of addons and keep every other line
// (comments, [slots], [conflicts], unknown sections and keys, line ends) byte for byte.
// ---------------------------------------------------------------------------------------------

/// `[addons]`: the header of the list (`format`).
pub const LIST_SECTION: &str = "addons";
/// `[addon.<id>]`: one section per addon.
pub const ENTRY_PREFIX: &str = "addon.";
/// `[addons] format`: the version of the file the engine knows.
pub const LIST_FORMAT: &str = "1";

/// One `[addon.<id>]` of the list as the engine reads it: the keys in the order of the file, values without the
/// comment, the blanks and the quotes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListEntry {
  pub id: String,
  pub keys: Vec<(String, String)>,
  /// The `path` the engine reads (the first non-empty one) is not valid UTF-8 (the file saved in another encoding):
  /// the engine fails the addon ([`PATH_NOT_UTF8`], A5) — its text here has U+FFFD in it and names no folder.
  pub path_not_utf8: bool,
}

/// The reason of an entry whose `path` is not UTF-8 (the engine's `LauncherEntryFolder`, A5).
pub const PATH_NOT_UTF8: &str =
  "path is not UTF-8 (appdata/addons.ltx saved in another encoding?): save the file as UTF-8, or remove the addon in the launcher and add it again";

impl ListEntry {
  /// The first value of `key` (case-insensitive); `None` — absent or empty, as the engine's `get`.
  pub fn get(&self, key: &str) -> Option<&str> {
    self
      .keys
      .iter()
      .find(|(k, v)| k.eq_ignore_ascii_case(key) && !v.is_empty())
      .map(|(_, v)| v.as_str())
  }

  /// `enabled`: `true`, `yes`, `on`, `1` (no value — enabled), as the engine.
  pub fn enabled(&self) -> bool {
    match self.get("enabled") {
      None => true,
      Some(v) => ["true", "yes", "on", "1"].iter().any(|t| v.eq_ignore_ascii_case(t)),
    }
  }
}

/// The list in a file: `is_list` — the engine takes the file as a list (it has `[addons]` or an `[addon.<id>]`);
/// a repeated section — the first one counts (the engine warns about the others).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddonList {
  pub is_list: bool,
  pub entries: Vec<ListEntry>,
}

impl AddonList {
  pub fn find(&self, id: &str) -> Option<&ListEntry> {
    self.entries.iter().find(|e| e.id == id)
  }
}

/// The lines of a file with its line end convention and its BOM, as the edits keep them. The BOM of the start of the
/// file is kept apart: it is no part of the first line (`ParseSimpleIni`) and stays at the start when the sections
/// move.
struct LtxLines {
  lines: Vec<Vec<u8>>,
  bom: bool,
  crlf: bool,
  final_newline: bool,
}

impl LtxLines {
  fn parse(text: Option<&[u8]>) -> Self {
    let exists = text.is_some();
    let text = text.unwrap_or_default();
    let bom = text.starts_with(UTF8_BOM);
    let text = if bom { &text[UTF8_BOM.len()..] } else { text };
    let crlf = if text.contains(&b'\n') {
      text.windows(2).any(|w| w == b"\r\n")
    } else {
      cfg!(windows)
    };
    let final_newline = !exists || text.is_empty() || text.ends_with(b"\n");
    let mut lines = Vec::new();
    if !text.is_empty() {
      let body = text.strip_suffix(b"\n").unwrap_or(text);
      for line in body.split(|&b| b == b'\n') {
        lines.push(line.strip_suffix(b"\r").unwrap_or(line).to_vec());
      }
    }
    Self {
      lines,
      bom,
      crlf,
      final_newline,
    }
  }

  fn render(&self) -> Vec<u8> {
    let eol: &[u8] = if self.crlf { b"\r\n" } else { b"\n" };
    let mut out = Vec::new();
    if self.bom {
      out.extend_from_slice(UTF8_BOM);
    }
    for (i, line) in self.lines.iter().enumerate() {
      out.extend_from_slice(line);
      if i + 1 < self.lines.len() || self.final_newline {
        out.extend_from_slice(eol);
      }
    }
    out
  }

  /// The section name of a header line (lower case), `None` — no header. A broken header without `]` starts a
  /// section with no name (it still ends the one before, as in [`edit_line`]).
  fn header(line: &[u8]) -> Option<String> {
    let meaning = line_meaning(line);
    if meaning.first() != Some(&b'[') {
      return None;
    }
    let name = match meaning.iter().position(|&b| b == b']') {
      Some(close) => trim_engine(&meaning[1..close]),
      None => &[][..],
    };
    Some(String::from_utf8_lossy(name).to_ascii_lowercase())
  }

  /// (name, header line, end): `end` — the line after the last line of the section that says something (the
  /// comments and blank lines after it stay where they are when the section moves).
  fn sections(&self) -> Vec<(String, usize, usize)> {
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    for (i, line) in self.lines.iter().enumerate() {
      if let Some(name) = Self::header(line) {
        out.push((name, i, i + 1));
      } else if !line_meaning(line).is_empty() {
        if let Some(last) = out.last_mut() {
          last.2 = i + 1;
        }
      }
    }
    out
  }

  /// Every `[addon.<id>]` section with a valid id: (id, start, end), the repeats of an id too, in the order of the file.
  fn all_entry_blocks(&self) -> Vec<(String, usize, usize)> {
    self
      .sections()
      .into_iter()
      .filter_map(|(name, start, end)| {
        let id = name.strip_prefix(ENTRY_PREFIX)?;
        super::addon_slots::is_valid_addon_id(id).then(|| (id.to_string(), start, end))
      })
      .collect()
  }

  /// The `[addon.<id>]` sections the engine reads: (id, start, end), the first one of an id only. `ReadLauncherList`
  /// parses with `merge_repeated = false` and skips a repeat ("is listed twice, the first one counts"): the keys of
  /// a repeat are not read either.
  fn entry_blocks(&self) -> Vec<(String, usize, usize)> {
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    for block in self.all_entry_blocks() {
      if !out.iter().any(|(i, _, _)| *i == block.0) {
        out.push(block);
      }
    }
    out
  }
}

/// A section was cut out before `at`: one blank line between the lines around it is enough, two go to one.
fn join_gap(lines: &mut Vec<Vec<u8>>, at: usize) {
  if at > 0 && at < lines.len() && lines[at - 1].is_empty() && lines[at].is_empty() {
    lines.remove(at);
  }
}

/// `key = value` of a line as the engine reads it: no comment, no blanks, quotes around the value removed.
fn key_value(line: &[u8]) -> Option<(String, String)> {
  let meaning = line_meaning(line);
  if meaning.is_empty() || meaning.first() == Some(&b'[') {
    return None;
  }
  let text = String::from_utf8_lossy(meaning);
  let (key, value) = match text.find('=') {
    Some(eq) => (trim_str(&text[..eq]), trim_str(&text[eq + 1..])),
    None => (trim_str(&text), ""),
  };
  let value = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
    &value[1..value.len() - 1]
  } else {
    value
  };
  (!key.is_empty()).then(|| (key.to_string(), value.to_string()))
}

/// A file that is there without a single section (0 bytes, only blanks, comments, a BOM): a write cut short (a power loss
/// right after it), not "no list". The engine (`ReadLauncherList`) loads no plugin with it and its writer refuses to write
/// into it; the launcher warns and writes the whole list again (`list_damaged` of the view).
pub fn has_no_section(text: &[u8]) -> bool {
  LtxLines::parse(Some(text)).sections().is_empty()
}

/// The lock of `appdata\addons.ltx`: every read-change-write of the file in the launcher holds it from the read to the
/// write (the operations of addons, the rules of `[conflicts]`, the choice of a slot). Re-entrant on one thread (an
/// operation calls others that take it too); not `Send`, so it is never held across an `.await`.
pub struct ListLock {
  _not_send: std::marker::PhantomData<*const ()>,
}

static LIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
  static LIST_HELD: std::cell::RefCell<(usize, Option<std::sync::MutexGuard<'static, ()>>)> = const { std::cell::RefCell::new((0, None)) };
}

/// Takes [`ListLock`] (waits for another thread that holds it).
pub fn lock_list() -> ListLock {
  LIST_HELD.with(|held| {
    let mut held = held.borrow_mut();
    if held.0 == 0 {
      held.1 = Some(crate::utils::locks::lock(&LIST_LOCK));
    }
    held.0 += 1;
  });
  ListLock { _not_send: std::marker::PhantomData }
}

impl Drop for ListLock {
  fn drop(&mut self) {
    let guard = LIST_HELD.with(|held| {
      let mut held = held.borrow_mut();
      held.0 -= 1;
      if held.0 == 0 {
        held.1.take()
      } else {
        None
      }
    });
    drop(guard);
  }
}

/// The list of addons in `text` (no syntax check: [`super::addon_slots::check_addons_ltx`] tells whether the engine
/// reads the file at all).
pub fn read_list(text: &[u8]) -> AddonList {
  let doc = LtxLines::parse(Some(text));
  let sections = doc.sections();
  let mut out = AddonList {
    is_list: sections.iter().any(|(n, _, _)| n == LIST_SECTION || n.starts_with(ENTRY_PREFIX)),
    entries: Vec::new(),
  };
  for (id, start, end) in doc.entry_blocks() {
    let lines = &doc.lines[start + 1..end];
    let keys = lines.iter().filter_map(|l| key_value(l)).collect();
    // The line of the `path` the engine takes: the first one with a value
    let path_not_utf8 = lines
      .iter()
      .find(|l| key_value(l).is_some_and(|(k, v)| k.eq_ignore_ascii_case("path") && !v.is_empty()))
      .is_some_and(|l| std::str::from_utf8(line_meaning(l)).is_err());
    out.entries.push(ListEntry { id, keys, path_not_utf8 });
  }
  out
}

/// `text` with `[addon.<id>]` set: each `(key, value)` of `values` changes its line (an empty value removes it), the
/// other lines of the section stay. A missing section is added after the last section of an addon (the end of the
/// load order; [`reorder_entries`] moves it); a file that is no list yet gets `[addons] format = 1` first. A repeated
/// `[addon.<id>]`: the first one changes (the one the engine reads), the repeats stay as they are.
pub fn upsert_entry(text: Option<&[u8]>, id: &str, values: &[(&str, &str)]) -> Vec<u8> {
  let section = format!("{}{}", ENTRY_PREFIX, id);
  let mut current: Vec<u8> = text.map(<[u8]>::to_vec).unwrap_or_default();
  let exists = text.is_some();
  let list = read_list(&current);
  if !list.is_list {
    if let Some(next) = edit_line(exists.then_some(current.as_slice()), LIST_SECTION, "format", LIST_FORMAT) {
      current = next;
    }
  }
  if read_list(&current).find(id).is_none() {
    let mut doc = LtxLines::parse(Some(&current));
    let blocks = doc.entry_blocks();
    let at = match blocks.last() {
      Some((_, _, end)) => *end,
      None => doc.sections().iter().find(|(n, _, _)| n == LIST_SECTION).map(|(_, _, end)| *end).unwrap_or(doc.lines.len()),
    };
    let mut block: Vec<Vec<u8>> = vec![Vec::new(), format!("[{}]", section).into_bytes()];
    for (key, value) in values.iter().filter(|(_, v)| !v.is_empty()) {
      block.push(format!("{} = {}", key, value).into_bytes());
    }
    let after_is_text = doc.lines.get(at).is_some_and(|l| !l.is_empty());
    if after_is_text {
      block.push(Vec::new());
    }
    doc.lines.splice(at..at, block);
    return doc.render();
  }
  for (key, value) in values {
    if let Some(next) = edit_line(Some(&current), &section, key, value) {
      current = next;
    }
  }
  current
}

/// `text` without `[addon.<id>]` (its header and lines; the comments after it stay); a repeated section goes with
/// all its repeats (else the engine would take the next one). `None` — no such section.
pub fn remove_entry(text: &[u8], id: &str) -> Option<Vec<u8>> {
  let mut doc = LtxLines::parse(Some(text));
  let blocks: Vec<(usize, usize)> = doc
    .all_entry_blocks()
    .into_iter()
    .filter(|(i, _, _)| i == id)
    .map(|(_, start, end)| (start, end))
    .collect();
  if blocks.is_empty() {
    return None;
  }
  // From the end: the places of the sections above stay
  for &(start, end) in blocks.iter().rev() {
    doc.lines.drain(start..end);
    join_gap(&mut doc.lines, start);
  }
  Some(doc.render())
}

/// `text` with the sections of the addons in `order` (ids missing from `order` keep their place after the named
/// ones, in the order of the file). Each section keeps its lines; the places of the sections in the file stay — only
/// which addon fills each place changes. A repeated `[addon.<id>]` (the engine reads the first one only) goes: the
/// first one moves, each id is in the result once. `None` — the order is already so and nothing repeats.
pub fn reorder_entries(text: &[u8], order: &[String]) -> Option<Vec<u8>> {
  let doc = LtxLines::parse(Some(text));
  let all = doc.all_entry_blocks();
  let blocks = doc.entry_blocks();
  let current: Vec<&str> = blocks.iter().map(|(id, _, _)| id.as_str()).collect();
  let mut wanted: Vec<&str> = Vec::with_capacity(blocks.len());
  for id in order {
    if current.contains(&id.as_str()) && !wanted.contains(&id.as_str()) {
      wanted.push(id);
    }
  }
  for id in &current {
    if !wanted.contains(id) {
      wanted.push(id);
    }
  }
  if wanted == current && all.len() == blocks.len() {
    return None;
  }
  let mut lines: Vec<Vec<u8>> = Vec::with_capacity(doc.lines.len());
  let mut gaps: Vec<usize> = Vec::new(); // where a repeat was cut out
  let mut next = 0usize;
  let mut slot = 0usize;
  for (index, (id, start, end)) in all.iter().enumerate() {
    lines.extend_from_slice(&doc.lines[next..*start]);
    next = *end;
    if all[..index].iter().any(|(other, _, _)| other == id) {
      gaps.push(lines.len());
      continue;
    }
    let (_, s, e) = blocks.iter().find(|(id, _, _)| id == wanted[slot]).expect("an id of the blocks");
    lines.extend_from_slice(&doc.lines[*s..*e]);
    slot += 1;
  }
  lines.extend_from_slice(&doc.lines[next..]);
  for at in gaps.into_iter().rev() {
    join_gap(&mut lines, at);
  }
  Some(
    LtxLines {
      lines,
      bom: doc.bom,
      crlf: doc.crlf,
      final_newline: doc.final_newline,
    }
    .render(),
  )
}

#[cfg(test)]
mod list_tests {
  use super::*;

  #[test]
  fn a_path_that_is_not_utf8() {
    // A5: cp1251 "Моды" in `path` — the engine fails the entry; a valid path and a bad other key do not count
    let list = read_list(b"[addons]\nformat = 1\n[addon.a]\npath = D:\\\xCC\xEE\xE4\xFB\\a\n[addon.b]\npath = D:\\\xD0\x9C\\b\nnote = \xFF\n");
    assert!(list.find("a").unwrap().path_not_utf8);
    assert!(!list.find("b").unwrap().path_not_utf8);
  }

  #[test]
  fn a_file_without_any_section_is_damaged() {
    // A2: 0 bytes, blanks, comments, a BOM: no section; [slots] alone is a file the game wrote (no list, not damaged)
    for text in [&b""[..], b"\r\n  \r\n", b"; c\n// d\n", b"\xEF\xBB\xBF", b"\xEF\xBB\xBF; only\r\n"] {
      assert!(has_no_section(text), "{:?}", text);
    }
    assert!(!has_no_section(b"[slots]\nhud = x\n"));
    assert!(!has_no_section(b"\xEF\xBB\xBF[addons]\nformat = 1\n"));

    let dir = std::env::temp_dir().join(format!("gw-ltx-damaged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("addons.ltx");
    std::fs::write(&file, b"; only a comment\r\n").unwrap();
    let rule = LineEdit { section: CONFLICTS_SECTION, key: "pair:a".to_string(), value: "b".to_string() };
    assert!(write_lines(&file, std::slice::from_ref(&rule)).is_err(), "a line is never written into a damaged list");
    assert_eq!(std::fs::read(&file).unwrap(), b"; only a comment\r\n");
    std::fs::remove_file(&file).unwrap();
    assert!(write_lines(&file, &[rule]).unwrap(), "a missing file is created");
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn the_lock_of_the_list_is_reentrant_and_exclusive() {
    let outer = lock_list();
    let inner = lock_list();
    drop(inner);
    let (tx, rx) = std::sync::mpsc::channel();
    let other = std::thread::spawn(move || {
      let _l = lock_list();
      tx.send(()).unwrap();
    });
    assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "another thread waits while the lock is held");
    drop(outer);
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    other.join().unwrap();
  }

  const LIST: &str = "; the list\r\n[addons]\r\nformat = 1\r\n\r\n[addon.gw_npc]\r\npath = addons\\gw_npc ; c\r\nenabled = true\r\ntrust = first_party\r\n\r\n; about b\r\n[addon.b]\r\nenabled = no\r\nfuture_key = x\r\n\r\n[slots]\r\nhud = b\r\n";

  #[test]
  fn reads_the_list_like_engine() {
    let list = read_list(LIST.as_bytes());
    assert!(list.is_list);
    let ids: Vec<&str> = list.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["gw_npc", "b"]);
    assert_eq!(list.entries[0].get("path"), Some("addons\\gw_npc"));
    assert!(list.entries[0].enabled());
    assert!(!list.entries[1].enabled());
    assert_eq!(list.entries[1].get("FUTURE_KEY"), Some("x"));
    assert!(!read_list(b"[slots]\nhud = x\n").is_list);
    assert!(read_list(b"[addon.x]\n").is_list);
  }

  #[test]
  fn upsert_adds_and_changes_keeping_other_lines() {
    let out = upsert_entry(Some(LIST.as_bytes()), "c", &[("enabled", "true"), ("trust", "index"), ("catalog", "global-war-addons")]);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("[addon.b]\r\nenabled = no\r\nfuture_key = x\r\n\r\n[addon.c]\r\nenabled = true\r\ntrust = index\r\ncatalog = global-war-addons\r\n\r\n[slots]\r\nhud = b\r\n"), "{}", text);
    assert!(!text.contains("\r\n\r\n\r\n"));
    // Change: one line, unknown keys and the comment of path stay
    let out = upsert_entry(Some(text.as_bytes()), "b", &[("enabled", "true"), ("catalog", "")]);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("[addon.b]\r\nenabled = true\r\nfuture_key = x\r\n"), "{}", text);
    assert!(text.contains("path = addons\\gw_npc ; c\r\n"));
    // Not a list yet: [addons] format = 1 first, [slots] stays
    let out = String::from_utf8(upsert_entry(Some(b"[slots]\nhud = x\n"), "a", &[("enabled", "true")])).unwrap();
    assert_eq!(out, "[slots]\nhud = x\n\n[addons]\nformat = 1\n\n[addon.a]\nenabled = true\n");
    assert!(read_list(out.as_bytes()).is_list);
    // No file
    let out = String::from_utf8(upsert_entry(None, "a", &[("enabled", "false")])).unwrap();
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(out, ["[addons]", "format = 1", "", "[addon.a]", "enabled = false", ""].join(eol));
  }

  #[test]
  fn remove_and_reorder_move_whole_sections() {
    let out = String::from_utf8(remove_entry(LIST.as_bytes(), "gw_npc").unwrap()).unwrap();
    assert_eq!(out, "; the list\r\n[addons]\r\nformat = 1\r\n\r\n; about b\r\n[addon.b]\r\nenabled = no\r\nfuture_key = x\r\n\r\n[slots]\r\nhud = b\r\n");
    assert!(remove_entry(LIST.as_bytes(), "zzz").is_none());

    let out = String::from_utf8(reorder_entries(LIST.as_bytes(), &["b".to_string()]).unwrap()).unwrap();
    assert_eq!(
      out,
      "; the list\r\n[addons]\r\nformat = 1\r\n\r\n[addon.b]\r\nenabled = no\r\nfuture_key = x\r\n\r\n; about b\r\n[addon.gw_npc]\r\npath = addons\\gw_npc ; c\r\nenabled = true\r\ntrust = first_party\r\n\r\n[slots]\r\nhud = b\r\n"
    );
    let ids: Vec<String> = read_list(out.as_bytes()).entries.into_iter().map(|e| e.id).collect();
    assert_eq!(ids, ["b", "gw_npc"]);
    assert!(reorder_entries(LIST.as_bytes(), &["gw_npc".to_string(), "b".to_string()]).is_none());
  }

  /// `[addon.a]` twice: the engine (`ParseSimpleIni` with `merge_repeated = false`, `ReadLauncherList`) reads the
  /// first one, the keys of the repeat are not merged.
  const REPEATED: &str = "[addons]\nformat = 1\n\n[addon.a]\nenabled = no\npath = first\n\n[addon.b]\nenabled = yes\n\n; repeat\n[ADDON.A]\nenabled = yes\nextra = 1\n\n[slots]\nhud = b\n";

  #[test]
  fn repeated_entries_like_engine() {
    let list = read_list(REPEATED.as_bytes());
    let ids: Vec<&str> = list.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    let a = list.find("a").unwrap();
    assert!(!a.enabled());
    assert_eq!(a.get("path"), Some("first"));
    assert_eq!(a.get("extra"), None);

    // Remove: every repeat goes (else the engine would take the next one)
    let out = String::from_utf8(remove_entry(REPEATED.as_bytes(), "a").unwrap()).unwrap();
    assert_eq!(out, "[addons]\nformat = 1\n\n[addon.b]\nenabled = yes\n\n; repeat\n\n[slots]\nhud = b\n");
    assert!(read_list(out.as_bytes()).find("a").is_none());

    // Reorder: the first one moves, the repeat goes
    let out = String::from_utf8(reorder_entries(REPEATED.as_bytes(), &["b".to_string()]).unwrap()).unwrap();
    assert_eq!(
      out,
      "[addons]\nformat = 1\n\n[addon.b]\nenabled = yes\n\n[addon.a]\nenabled = no\npath = first\n\n; repeat\n\n[slots]\nhud = b\n"
    );
    // The order as it is: the repeat goes all the same, each id once
    let out = String::from_utf8(reorder_entries(REPEATED.as_bytes(), &["a".to_string(), "b".to_string()]).unwrap()).unwrap();
    assert_eq!(
      out,
      "[addons]\nformat = 1\n\n[addon.a]\nenabled = no\npath = first\n\n[addon.b]\nenabled = yes\n\n; repeat\n\n[slots]\nhud = b\n"
    );
    assert!(reorder_entries(out.as_bytes(), &["a".to_string(), "b".to_string()]).is_none());
    // Two repeats side by side: no run of blank lines stays
    let text = "[addon.a]\nk = 1\n\n[addon.a]\nk = 2\n\n[addon.a]\nk = 3\n\n[addon.b]\n";
    let out = String::from_utf8(reorder_entries(text.as_bytes(), &["b".to_string()]).unwrap()).unwrap();
    assert_eq!(out, "[addon.b]\n\n[addon.a]\nk = 1\n");
    let out = String::from_utf8(remove_entry(text.as_bytes(), "a").unwrap()).unwrap();
    assert_eq!(out, "\n[addon.b]\n");

    // Upsert: the first one changes, the repeat stays as it is
    let out = String::from_utf8(upsert_entry(Some(REPEATED.as_bytes()), "a", &[("enabled", "true")])).unwrap();
    assert_eq!(out, REPEATED.replacen("enabled = no", "enabled = true", 1));
    assert!(read_list(out.as_bytes()).find("a").unwrap().enabled());
  }

  /// The BOM is no part of the first line and stays at the start of the file; a BOM further down is text (no header),
  /// as for `ParseSimpleIni`.
  #[test]
  fn bom_only_at_the_start() {
    let text = "\u{feff}[addon.a]\r\nk = 1\r\n\r\n[addon.b]\r\n";
    let list = read_list(text.as_bytes());
    assert!(list.is_list);
    let ids: Vec<&str> = list.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    let out = String::from_utf8(reorder_entries(text.as_bytes(), &["b".to_string()]).unwrap()).unwrap();
    assert_eq!(out, "\u{feff}[addon.b]\r\n\r\n[addon.a]\r\nk = 1\r\n");
    let out = String::from_utf8(remove_entry(text.as_bytes(), "a").unwrap()).unwrap();
    assert_eq!(out, "\u{feff}\r\n[addon.b]\r\n");

    // In the middle: a key of [addon.a], not a section
    let text = "[addon.a]\nk = 1\n\u{feff}[addon.b]\nm = 2\n";
    let list = read_list(text.as_bytes());
    let ids: Vec<&str> = list.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a"]);
    assert_eq!(list.entries[0].get("m"), Some("2"));
    assert!(remove_entry(text.as_bytes(), "b").is_none());
    assert_eq!(String::from_utf8(remove_entry(text.as_bytes(), "a").unwrap()).unwrap(), "");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn edit(text: &str, edits: &[LineEdit]) -> Option<String> {
    edit_lines(Some(text.as_bytes()), edits).map(|b| String::from_utf8(b).unwrap())
  }

  #[test]
  fn atom_key_encoding() {
    assert_eq!(encode_rule_atom("[probe] k=1;x//y%"), "[probe] k%3D1%3Bx/%2Fy%25");
    assert_eq!(encode_rule_atom("a///b"), "a/%2F/b");
    assert_eq!(decode_rule_atom(" [probe] k%3D1%3bx/%2Fy%25 ").as_deref(), Some("[probe] k=1;x//y%"));
    assert_eq!(decode_rule_atom("a%2"), None);
    assert_eq!(decode_rule_atom("a%zz"), None);
    assert_eq!(decode_rule_atom("  "), None);
    // The UTF-8 of an xml id stays as is
    assert_eq!(
      encode_rule_atom("string_table/string[id=тест]/text#text"),
      "string_table/string[id%3Dтест]/text#text"
    );
  }

  #[test]
  fn rule_files() {
    let expect = |s: &str| if cfg!(windows) { s.to_ascii_lowercase() } else { s.to_string() };
    assert_eq!(normalize_rule_file("/Scripts//Ranks.script"), Some(expect("scripts\\Ranks.script")));
    assert_eq!(normalize_rule_file("configs\\"), None);
    assert_eq!(normalize_rule_file("c:\\x.ltx"), None);
    assert_eq!(normalize_rule_file("a\\..\\x.ltx"), None);
    assert_eq!(normalize_rule_file("a\\.\\x.ltx"), None);
    assert_eq!(normalize_rule_file("a;b.ltx"), None);
    assert_eq!(normalize_rule_file("*.ltx"), None);
    assert_eq!(normalize_rule_file(""), None);
  }

  #[test]
  fn line_keys_like_engine() {
    assert_eq!(launcher_line_key(" PAIR:  Mod_A "), "pair:mod_a");
    assert_eq!(
      launcher_line_key("File:/Configs/X.ltx"),
      format!("file:{}", if cfg!(windows) { "configs\\x.ltx" } else { "configs\\X.ltx" })
    );
    // The atom keeps its case; another spelling of the same %XX is the same line
    assert_eq!(
      launcher_line_key("ATOM:Scripts/Gw.script | gw.F%3d1 "),
      format!(
        "atom:{}|gw.F%3D1",
        if cfg!(windows) { "scripts\\gw.script" } else { "Scripts\\Gw.script" }
      )
    );
    // A broken atom key stays lower case text (the engine compares it so too)
    assert_eq!(launcher_line_key("atom:x.script|a%zz"), "atom:x.script|a%zz");
  }

  /// The bytes the engine writes for `addon_atom_winner configs\test_merge\probe.ltx|[probe] k=1;x//y% test_merge_a`
  /// (WriteAtomRule -> WriteLauncherLine), derived from addon_host.cpp by hand.
  #[test]
  fn atom_line_bytes_as_engine() {
    let rule = atom_rule_edit("/configs//test_merge/probe.ltx", " [probe] k=1;x//y% ", "Test_Merge_A").unwrap();
    let file = "configs\\test_merge\\probe.ltx";
    assert_eq!(rule.key, format!("atom:{}|[probe] k%3D1%3Bx/%2Fy%25", file));
    assert_eq!(rule.value, "test_merge_a");

    let text = "\u{feff}[addons]\r\nformat = 1\r\n\r\n[addon.test_merge_a]\r\nenabled = true ; on\r\n\r\n[conflicts]\r\npair:a = b\r\n\r\n[x_unknown]\r\nkey = v\r\n";
    let out = edit(text, std::slice::from_ref(&rule)).unwrap();
    assert_eq!(
      out,
      format!(
        "\u{feff}[addons]\r\nformat = 1\r\n\r\n[addon.test_merge_a]\r\nenabled = true ; on\r\n\r\n[conflicts]\r\npair:a = b\r\natom:{}|[probe] k%3D1%3Bx/%2Fy%25 = test_merge_a\r\n\r\n[x_unknown]\r\nkey = v\r\n",
        file
      )
    );
    // Another spelling of the same key (written by hand): replaced, its repeat goes, the rest stays
    let text = "[conflicts]\nATOM:configs/test_merge/probe.ltx|[probe] k%3d1%3bx/%2fy%25 = core ; mine\nfile:x.ltx = a\natom:configs\\test_merge\\probe.ltx|[probe] k%3D1%3Bx/%2Fy%25 = b\n";
    let out = edit(text, std::slice::from_ref(&rule)).unwrap();
    assert_eq!(
      out,
      format!("[conflicts]\natom:{}|[probe] k%3D1%3Bx/%2Fy%25 = test_merge_a\nfile:x.ltx = a\n", file)
    );
    // The same again: nothing to write; an empty winner removes the line
    assert_eq!(edit(&out, std::slice::from_ref(&rule)), None);
    let remove = atom_rule_edit("configs\\test_merge\\probe.ltx", "[probe] k=1;x//y%", "").unwrap();
    assert_eq!(edit(&out, &[remove]).unwrap(), "[conflicts]\nfile:x.ltx = a\n");
    assert!(matches!(atom_rule_edit("x.ltx", " ", "a"), Err(RuleError::NotAnAtom)));
    assert!(matches!(atom_rule_edit("x.ltx", "a", "A-B"), Err(RuleError::NotAWinner)));
  }

  #[test]
  fn keeps_unknown_sections_and_creates_conflicts() {
    let text = "[addons]\nformat = 1\n[addon.a]\nplugin_consent = 00ff\nfuture_key = 1\n[future_section]\nx = 1\n";
    let rule = file_rule_edit("textures\\a.dds", "core").unwrap();
    assert_eq!(
      edit(text, std::slice::from_ref(&rule)).unwrap(),
      "[addons]\nformat = 1\n[addon.a]\nplugin_consent = 00ff\nfuture_key = 1\n[future_section]\nx = 1\n\n[conflicts]\nfile:textures\\a.dds = core\n"
    );
    // No file: the platform line end, the section only
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    let out = edit_lines(None, &[rule]).map(|b| String::from_utf8(b).unwrap()).unwrap();
    assert_eq!(out, format!("[conflicts]{eol}file:textures\\a.dds = core{eol}"));
    // No final line end stays so
    let out = edit("[conflicts]\nfile:a.ltx = b", &[file_rule_edit("a.ltx", "c").unwrap()]).unwrap();
    assert_eq!(out, "[conflicts]\nfile:a.ltx = c");
  }

  #[test]
  fn pair_rules_as_engine() {
    let conflicts = vec![
      ("pair:a".to_string(), "b, c".to_string()),
      ("pair:d".to_string(), "a".to_string()),
      ("Pair: A ".to_string(), "b,e".to_string()),
    ];
    let rules = pair_rules(&conflicts);
    let pairs: Vec<(&str, &str)> = rules.iter().map(|(w, l)| (w.as_str(), l.as_str())).collect();
    assert_eq!(pairs, vec![("a", "b"), ("a", "c"), ("d", "a"), ("a", "e")]);

    // a over d: the reverse rule d -> a goes, its line first
    let edits = pair_rule_edits(&rules, "A", "d").unwrap();
    assert_eq!(edits.len(), 2);
    assert_eq!((edits[0].key.as_str(), edits[0].value.as_str()), ("pair:d", ""));
    assert_eq!((edits[1].key.as_str(), edits[1].value.as_str()), ("pair:a", "b, c, e, d"));
    // Every pair of a goes
    let edits = pair_rule_edits(&rules, "a", "").unwrap();
    assert_eq!((edits[0].key.as_str(), edits[0].value.as_str()), ("pair:a", ""));
    assert!(pair_rule_edits(&rules, "a", "a").is_err());

    // The file: two lines of pair:a are one key — the later one goes, so the reader does not merge an old loser back
    let text = "[conflicts]\npair:a = b, c\npair:d = a\nPair: A  = b,e\n";
    let out = edit(text, &pair_rule_edits(&rules, "a", "d").unwrap()).unwrap();
    assert_eq!(out, "[conflicts]\npair:a = b, c, e, d\n");

    // One loser goes, the others stay; the last one takes the line with it
    let edit = pair_remove_edit(&rules, "a", "c").unwrap();
    assert_eq!((edit.key.as_str(), edit.value.as_str()), ("pair:a", "b, e"));
    let edit = pair_remove_edit(&rules, "d", "a").unwrap();
    assert_eq!((edit.key.as_str(), edit.value.as_str()), ("pair:d", ""));
  }

  #[test]
  fn slots_line_stops_at_broken_header() {
    let text = "[slots]\nui.hud = a\n[conflicts\nui.pda = b\n";
    let out = edit_line(Some(text.as_bytes()), SLOTS_SECTION, "ui.pda", "c").map(|b| String::from_utf8(b).unwrap());
    assert_eq!(out.unwrap(), "[slots]\nui.hud = a\nui.pda = c\n[conflicts\nui.pda = b\n");
  }

  /// A BOM below the first line is text for the engine's reader: `<BOM>[conflicts]` there is a key of `[slots]`, no
  /// header; the BOM of the start of the file stays and does not hide the first header.
  #[test]
  fn bom_in_the_middle_is_no_header() {
    let text = "[slots]\na = 1\n\u{feff}[conflicts]\nb = 2\n";
    let out = edit_line(Some(text.as_bytes()), SLOTS_SECTION, "c", "3").map(|b| String::from_utf8(b).unwrap());
    assert_eq!(out.unwrap(), "[slots]\na = 1\n\u{feff}[conflicts]\nb = 2\nc = 3\n");
    let out = edit(text, &[file_rule_edit("x.ltx", "core").unwrap()]).unwrap();
    assert_eq!(out, "[slots]\na = 1\n\u{feff}[conflicts]\nb = 2\n\n[conflicts]\nfile:x.ltx = core\n");

    let text = "\u{feff}[slots]\r\na = 1\r\n";
    let out = edit_line(Some(text.as_bytes()), SLOTS_SECTION, "a", "2").map(|b| String::from_utf8(b).unwrap());
    assert_eq!(out.unwrap(), "\u{feff}[slots]\r\na = 2\r\n");
    // Only a BOM: the section goes after it
    let out = edit_line(Some(UTF8_BOM), SLOTS_SECTION, "a", "1").map(|b| String::from_utf8(b).unwrap()).unwrap();
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(out, format!("\u{feff}[slots]{eol}a = 1{eol}"));
  }

  /// `@gap X` of a delta and `X` of the merge are one atom (`MergeRuleOf`): the rule is written as `X`, the line
  /// `@gap X` goes; removing works for both spellings.
  #[test]
  fn rebase_atom_rules() {
    assert_eq!(rule_atom_label(" @gap after ranks.init "), "after ranks.init");
    assert_eq!(rule_atom_label("ranks.init"), "ranks.init");
    assert_eq!(rule_atom_label("@gapx"), "@gapx");
    assert!(same_rule_atom("@gap [s] k", "[s] k") && !same_rule_atom("@gap [s] k", "[s] j"));

    let text = "[conflicts]
atom:x.script|@gap after ranks.init = test_merge_a
file:y.ltx = core
";
    let edits = atom_rule_edits("x.script", "@gap after ranks.init", "core").unwrap();
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].key, "atom:x.script|after ranks.init");
    assert_eq!(
      edit(text, &edits).unwrap(),
      "[conflicts]
file:y.ltx = core
atom:x.script|after ranks.init = core
"
    );
    // The choice of an atom of the merge is the same line
    assert_eq!(atom_rule_edits("x.script", "after ranks.init", "core").unwrap(), edits);
    // Back to the order: both spellings go
    let both = "[conflicts]
atom:x.script|after ranks.init = core
atom:x.script|@gap after ranks.init = a
";
    assert_eq!(edit(both, &atom_rule_edits("x.script", "@gap after ranks.init", "").unwrap()).unwrap(), "[conflicts]
");
    assert!(matches!(atom_rule_edits("x.script", "@gap  ", "core"), Err(RuleError::NotAnAtom)));
  }
}
