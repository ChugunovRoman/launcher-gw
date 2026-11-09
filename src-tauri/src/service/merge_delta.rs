//! The S9 delta of an addon from the catalog: `<addon>\.gw_merge\delta.json` (plans/addons_api_support/
//! 15-merge-implementation.md §2.3, §7.2–7.3, decisions 00-roadmap.md §5а п.48, п.50; stage M11).
//!
//! - The delta always lies in a file of its own, `files/<id>/<ver>.merge.json` (the format of 15 §7.2). The immutable
//!   `files/<id>/<ver>.json` only refers to it: `"merge": {"file": "<ver>.merge.json", "algo": "gw-merge/2",
//!   "sha256": "<hex>", "size": <bytes>}` (no `merge` — no delta). The launcher checks the size and the sha256 of the
//!   file against the reference and writes its bytes **as is** into `delta.json` (one schema for CI, the launcher and
//!   the engine, nothing is converted).
//! - A delta recomputed by a newer parser of atoms (`algo`) lies beside it as `files/<id>/<ver>.merge.<algo>.json`
//!   (`/` of `algo` -> `-`), the same format; `<ver>.json` is not rewritten, so it has no reference to it. The launcher
//!   takes the delta of the `algo` of the engine: that file when it is valid and of that `algo`, else `<ver>.merge.json`.
//!   A delta of another `algo` is still written: the engine does not apply it and reports `stale_delta`, which tells
//!   the player why.
//! - A broken reference, a missing, damaged or mismatched `<ver>.merge.json` (invalid JSON, repeated keys, another size,
//!   sha256 or `algo` than the reference) does not fail the install: the addon goes in without a delta (an old
//!   `delta.json` goes, the engine merges the addon as a local one, S8) and [`DeltaOutcome::warnings`] says why.
//! - No `merge` reference, or a delta without `files` — no delta: an old `delta.json` goes too.
//! - The engine reads only `delta.json` (addon_merge.cpp MergeReadDelta) and checks its `algo`: a recomputed delta of
//!   the catalog is installed under the same name, other `delta.<...>.json` files in the folder are not read by anyone
//!   (left as they are). The folder is the launcher's (15 §2.3).
//!
//! No network here: the install of K5 (11-catalog-distribution.md §8.3, step 4 — after the unpack into `.staging`)
//! and "Verify files" fetch the files ([`merge_reference`] names what to fetch) and call [`install_delta`].

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

pub const DELTA_DIR: &str = ".gw_merge";
pub const DELTA_FILE: &str = "delta.json";
/// The parser of atoms of the engine the launcher installs (`xray-16/src/xrCore/ContentMerge/ContentMerge.h`
/// `kAlgorithmVersion`): the fallback when the report of the last start has no `merge_summary.algo`
/// (`merge_report::engine_algo` takes the one the engine wrote).
pub const ENGINE_ALGO: &str = "gw-merge/2";

/// The prefix of the localized strings of the warnings (`src/locales/*.json`, `app.merge.deltaWarnings`).
const WARNING_ID_PREFIX: &str = "app.merge.deltaWarnings.";

/// `algo` in a file name: `/`, `\` and `:` as `-` (ContentMerge `AlgoFileTag`).
pub fn algo_file_tag(algo: &str) -> String {
  algo.replace(['/', '\\', ':'], "-")
}

/// `<ver>.merge.json`, the name of the delta of a version in `files/<id>/` (the `file` of the reference).
pub fn merge_file_name(version: &str) -> String {
  format!("{}.merge.json", version)
}

/// `<ver>.merge.<algo>.json`, the name of a recomputed delta in `files/<id>/` (`/` of `algo` -> `-`).
pub fn recomputed_file_name(version: &str, algo: &str) -> String {
  format!("{}.merge.{}.json", version, algo_file_tag(algo))
}

/// `files/<id>/<file>` of a reference ([`MergeRef::file`]), relative to the root of the index repo.
pub fn merge_catalog_path(id: &str, file: &str) -> String {
  format!("files/{}/{}", id, file)
}

/// `files/<id>/<ver>.merge.<algo>.json`, relative to the root of the index repo.
pub fn recomputed_catalog_path(id: &str, version: &str, algo: &str) -> String {
  format!("files/{}/{}", id, recomputed_file_name(version, algo))
}

/// `<addon>\.gw_merge\delta.json`.
pub fn delta_path(addon_dir: &Path) -> PathBuf {
  addon_dir.join(DELTA_DIR).join(DELTA_FILE)
}

/// The delta the engine applies to an addon, as `gw_merge plan` chose it (`addons[].delta`: the file the engine reads —
/// addon_merge.cpp `MergeReadDelta`, `cm::DeltaFileNames`; `stale` — not used at all): `<dir>\<file>`; `None` — no
/// delta, or a stale one (the engine merges the addon against the current base).
pub fn plan_delta_file(addon: &super::merge_plan::PlanAddon) -> Option<PathBuf> {
  let delta = addon.delta.as_ref().filter(|d| !d.stale && !d.file.is_empty())?;
  let path = delta.file.split(['\\', '/']).filter(|p| !p.is_empty()).fold(PathBuf::from(&addon.dir), |p, part| p.join(part));
  Some(path).filter(|p| p.is_file())
}

/// The `merge` reference of `files/<id>/<ver>.json`. A repeated known key is an error of serde's derive; repeated keys
/// anywhere in the object are caught by [`check_json`] first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct MergeRef {
  /// `<ver>.merge.json`: a file name beside `<ver>.json`, no path.
  pub file: String,
  /// The `algo` of the delta in the file.
  pub algo: String,
  /// The sha256 of the bytes of the file, hex.
  pub sha256: String,
  /// The size of the file in bytes.
  pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeltaWarningCode {
  /// `files/<id>/<ver>.json` is no JSON object (or repeats `merge`).
  BadVersionJson,
  /// The `merge` reference is no object with a file name, `algo`, `sha256` and `size`, or repeats a key.
  BadReference,
  /// The version has a delta, but its file was not given (not downloaded).
  MissingFile,
  /// The file is not the one of the reference: another size, sha256 or `algo`.
  Mismatch,
  /// The file is no valid delta: invalid JSON, repeated keys, no object, no `algo`.
  BadFile,
  /// The recomputed delta of the `algo` of the engine is broken: the delta of the version is taken.
  BadRecomputed,
}

impl DeltaWarningCode {
  fn key(self) -> &'static str {
    match self {
      DeltaWarningCode::BadVersionJson => "badVersionJson",
      DeltaWarningCode::BadReference => "badReference",
      DeltaWarningCode::MissingFile => "missingFile",
      DeltaWarningCode::Mismatch => "mismatch",
      DeltaWarningCode::BadFile => "badFile",
      DeltaWarningCode::BadRecomputed => "badRecomputed",
    }
  }
}

/// Why the delta of the catalog is not installed (or not the recomputed one): shown to the player, the install goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeltaWarning {
  pub code: DeltaWarningCode,
  /// The localized string: `app.merge.deltaWarnings.<code>`.
  pub id: String,
  /// The technical detail, as is (not localized).
  pub detail: String,
}

impl DeltaWarning {
  fn new(code: DeltaWarningCode, detail: impl Into<String>) -> Self {
    DeltaWarning {
      code,
      id: format!("{}{}", WARNING_ID_PREFIX, code.key()),
      detail: detail.into(),
    }
  }
}

impl fmt::Display for DeltaWarning {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{:?}: {}", self.code, self.detail)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeltaSource {
  /// `files/<id>/<ver>.merge.json`, the file of the reference of `<ver>.json`.
  Version,
  /// `files/<id>/<ver>.merge.<algo>.json`.
  Recomputed,
}

/// The delta to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedDelta<'a> {
  /// The file as the catalog has it, byte for byte.
  pub bytes: &'a [u8],
  pub algo: String,
  pub files: usize,
  pub source: DeltaSource,
  /// `algo` is the one of the engine: the engine applies it.
  pub algo_matches: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Selection<'a> {
  /// `None` — no delta (no reference, a broken one, no `files`).
  pub delta: Option<SelectedDelta<'a>>,
  /// The reference of `<ver>.json`, when it is valid.
  pub reference: Option<MergeRef>,
  /// A recomputed file was given but not taken: why.
  pub recomputed_ignored: Option<String>,
  pub warnings: Vec<DeltaWarning>,
}

// ---------------------------------------------------------------------------------------------------------------------
// JSON with no repeated keys

/// Any JSON value whose objects have no repeated key (at any depth). `serde_json` keeps the last of repeated keys of a
/// map or a `Value` silently, and the derive of serde rejects only the repeats of the known fields of a struct: the
/// delta and the engine could then read different values.
struct NoDupKeys;

impl<'de> Deserialize<'de> for NoDupKeys {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
    deserializer.deserialize_any(NoDupKeysVisitor)
  }
}

struct NoDupKeysVisitor;

impl<'de> Visitor<'de> for NoDupKeysVisitor {
  type Value = NoDupKeys;

  fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("a JSON value")
  }

  fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<NoDupKeys, E> {
    Ok(NoDupKeys)
  }
  fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<NoDupKeys, E> {
    Ok(NoDupKeys)
  }
  fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<NoDupKeys, E> {
    Ok(NoDupKeys)
  }
  fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<NoDupKeys, E> {
    Ok(NoDupKeys)
  }
  fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<NoDupKeys, E> {
    Ok(NoDupKeys)
  }
  fn visit_unit<E: de::Error>(self) -> std::result::Result<NoDupKeys, E> {
    Ok(NoDupKeys)
  }

  fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<NoDupKeys, A::Error> {
    while seq.next_element::<NoDupKeys>()?.is_some() {}
    Ok(NoDupKeys)
  }

  fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<NoDupKeys, A::Error> {
    // The keys come unescaped: "a" and "\u0061" are the same key
    let mut keys = HashSet::new();
    while let Some(key) = map.next_key::<String>()? {
      if keys.contains(&key) {
        return Err(de::Error::custom(format!("repeated key \"{}\"", key)));
      }
      map.next_value::<NoDupKeys>()?;
      keys.insert(key);
    }
    Ok(NoDupKeys)
  }
}

/// `bytes` is one JSON object (nothing after it) with no repeated key at any depth.
fn check_json(bytes: &[u8]) -> std::result::Result<(), String> {
  if !bytes.trim_ascii_start().starts_with(b"{") {
    return Err("not a JSON object".into());
  }
  serde_json::from_slice::<NoDupKeys>(bytes).map(|_| ()).map_err(|e| e.to_string())
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
  bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
  crate::utils::hash::hex_lower(&Sha256::digest(bytes))
}

// ---------------------------------------------------------------------------------------------------------------------
// The reference and the files

#[derive(Deserialize)]
struct VersionFile<'a> {
  #[serde(borrow, default)]
  merge: Option<&'a RawValue>,
}

/// The `merge` reference of `files/<id>/<ver>.json`: `Ok(None)` — the version has no delta.
pub fn merge_reference(version_json: &[u8]) -> std::result::Result<Option<MergeRef>, DeltaWarning> {
  let bytes = strip_bom(version_json);
  if !bytes.trim_ascii_start().starts_with(b"{") {
    return Err(DeltaWarning::new(DeltaWarningCode::BadVersionJson, "not a JSON object"));
  }
  let version: VersionFile = serde_json::from_slice(bytes).map_err(|e| DeltaWarning::new(DeltaWarningCode::BadVersionJson, e.to_string()))?;
  let Some(raw) = version.merge else { return Ok(None) };
  let bad = |detail: String| DeltaWarning::new(DeltaWarningCode::BadReference, detail);
  check_json(raw.get().as_bytes()).map_err(bad)?;
  let reference: MergeRef = serde_json::from_str(raw.get()).map_err(|e| bad(e.to_string()))?;
  if !is_plain_json_file_name(&reference.file) {
    return Err(bad(format!("file \"{}\" is not a file name", reference.file)));
  }
  if reference.algo.trim().is_empty() {
    return Err(bad("no algo".into()));
  }
  if !is_sha256_hex(&reference.sha256) {
    return Err(bad(format!("sha256 \"{}\" is not 64 hex digits in lower case", reference.sha256)));
  }
  Ok(Some(reference))
}

/// A file beside `<ver>.json`: a `.json` name, no folder, no `..`.
fn is_plain_json_file_name(name: &str) -> bool {
  !name.is_empty()
    && name != "."
    && name != ".."
    && name.to_ascii_lowercase().ends_with(".json")
    && !name.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
}

/// (`algo`, number of files) of a delta file (`<ver>.merge.json` or `<ver>.merge.<algo>.json`): read as the engine reads
/// it ([`check_delta_json`]); a delta without `algo` is no delta for the launcher (the engine would read it as
/// `stale_delta`).
fn delta_head(bytes: &[u8]) -> std::result::Result<(String, usize), String> {
  let (algo, files) = check_delta_json(bytes)?;
  let algo = Some(algo).filter(|a| !a.trim().is_empty()).ok_or_else(|| "no algo".to_string())?;
  Ok((algo, files))
}

// ---------------------------------------------------------------------------------------------------------------------
// The strict JSON of a delta: the port of `xray::content_merge::json::Parse` (xrCore/ContentMerge/DeltaJson.cpp) and
// of `DeltaFromJson` (Delta.cpp), the reference of the reading of a delta (ContentMerge.h): the launcher refuses the
// texts the engine refuses.

/// The arrays / objects one in another at most (DeltaJson.cpp `kMaxDepth`; serde_json allows 128).
const MAX_JSON_DEPTH: usize = 64;
/// `kDeltaFormat`.
const DELTA_FORMAT: i64 = 1;

#[derive(Debug, Clone, PartialEq)]
enum JsonValue {
  Null,
  Bool(bool),
  /// The number as written (`NumberOf` reads an integer only: no `.`, `e`, `E`).
  Number(String),
  Str(String),
  Array(Vec<JsonValue>),
  /// The members in the order of the text (no name twice).
  Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
  fn find(&self, name: &str) -> Option<&JsonValue> {
    match self {
      JsonValue::Object(members) => members.iter().find(|(n, _)| n == name).map(|(_, v)| v),
      _ => None,
    }
  }

  fn str_of(&self, name: &str) -> &str {
    match self.find(name) {
      Some(JsonValue::Str(s)) => s,
      _ => "",
    }
  }
}

struct JsonReader<'a> {
  text: &'a [u8],
  pos: usize,
}

impl JsonReader<'_> {
  fn fail<T>(&self, message: &str) -> std::result::Result<T, String> {
    let before = &self.text[..self.pos.min(self.text.len())];
    let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
    let column = before.len() - before.iter().rposition(|&b| b == b'\n').map(|p| p + 1).unwrap_or(0) + 1;
    Err(format!("line {}, column {}: {}", line, column, message))
  }

  fn spaces(&mut self) {
    while self.pos < self.text.len() && matches!(self.text[self.pos], b' ' | b'\t' | b'\n' | b'\r') {
      self.pos += 1;
    }
  }

  fn word(&mut self, word: &[u8]) -> bool {
    if self.text[self.pos..].starts_with(word) {
      self.pos += word.len();
      return true;
    }
    false
  }

  /// `depth` — the arrays / objects around the value.
  fn any(&mut self, depth: usize) -> std::result::Result<JsonValue, String> {
    let Some(&ch) = self.text.get(self.pos) else { return self.fail("a value is expected") };
    if (ch == b'{' || ch == b'[') && depth >= MAX_JSON_DEPTH {
      return self.fail("the values are nested too deep");
    }
    match ch {
      b'{' => self.object(depth),
      b'[' => self.array(depth),
      b'"' => self.string().map(JsonValue::Str),
      _ if self.word(b"true") => Ok(JsonValue::Bool(true)),
      _ if self.word(b"false") => Ok(JsonValue::Bool(false)),
      _ if self.word(b"null") => Ok(JsonValue::Null),
      b'-' | b'0'..=b'9' => self.number(),
      _ => self.fail("a value is expected"),
    }
  }

  fn digits(&mut self) -> bool {
    let from = self.pos;
    while self.pos < self.text.len() && self.text[self.pos].is_ascii_digit() {
      self.pos += 1;
    }
    self.pos > from
  }

  /// RFC 8259: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`.
  fn number(&mut self) -> std::result::Result<JsonValue, String> {
    let start = self.pos;
    if self.text[self.pos] == b'-' {
      self.pos += 1;
    }
    let int_start = self.pos;
    if !self.digits() || (self.text[int_start] == b'0' && self.pos - int_start > 1) {
      return self.fail("a bad number");
    }
    if self.text.get(self.pos) == Some(&b'.') {
      self.pos += 1;
      if !self.digits() {
        return self.fail("a bad number");
      }
    }
    if matches!(self.text.get(self.pos), Some(b'e' | b'E')) {
      self.pos += 1;
      if matches!(self.text.get(self.pos), Some(b'+' | b'-')) {
        self.pos += 1;
      }
      if !self.digits() {
        return self.fail("a bad number");
      }
    }
    Ok(JsonValue::Number(String::from_utf8_lossy(&self.text[start..self.pos]).into_owned()))
  }

  fn hex4(&mut self) -> std::result::Result<u32, String> {
    let Some(hex) = self.text.get(self.pos..self.pos + 4) else { return self.fail("a bad \\u escape") };
    let Some(cp) = std::str::from_utf8(hex).ok().filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u32::from_str_radix(h, 16).ok()) else {
      return self.fail("a bad \\u escape");
    };
    self.pos += 4;
    Ok(cp)
  }

  fn string(&mut self) -> std::result::Result<String, String> {
    self.pos += 1; // '"'
    let mut out: Vec<u8> = Vec::new();
    while self.pos < self.text.len() {
      let ch = self.text[self.pos];
      self.pos += 1;
      if ch == b'"' {
        // The text is checked UTF-8 and the escapes give whole chars
        return String::from_utf8(out).or_else(|_| self.fail("not UTF-8"));
      }
      if ch < 0x20 {
        return self.fail("a control char in a string");
      }
      if ch != b'\\' {
        out.push(ch);
        continue;
      }
      let Some(&esc) = self.text.get(self.pos) else { break };
      self.pos += 1;
      let simple = match esc {
        b'"' => Some(b'"'),
        b'\\' => Some(b'\\'),
        b'/' => Some(b'/'),
        b'b' => Some(0x08),
        b'f' => Some(0x0C),
        b'n' => Some(b'\n'),
        b'r' => Some(b'\r'),
        b't' => Some(b'\t'),
        _ => None,
      };
      if let Some(b) = simple {
        out.push(b);
        continue;
      }
      if esc != b'u' {
        return self.fail("a bad escape in a string");
      }
      let mut cp = self.hex4()?;
      if (0xD800..=0xDBFF).contains(&cp) {
        if !self.word(b"\\u") {
          return self.fail("a lone surrogate in a \\u escape");
        }
        let low = self.hex4()?;
        if !(0xDC00..=0xDFFF).contains(&low) {
          return self.fail("a lone surrogate in a \\u escape");
        }
        cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
      } else if (0xDC00..=0xDFFF).contains(&cp) {
        return self.fail("a lone surrogate in a \\u escape");
      }
      let Some(c) = char::from_u32(cp) else { return self.fail("a bad \\u escape") };
      let mut buf = [0u8; 4];
      out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
    self.fail("an unclosed string")
  }

  fn array(&mut self, depth: usize) -> std::result::Result<JsonValue, String> {
    self.pos += 1; // '['
    let mut items = Vec::new();
    self.spaces();
    if self.text.get(self.pos) == Some(&b']') {
      self.pos += 1;
      return Ok(JsonValue::Array(items));
    }
    loop {
      self.spaces();
      items.push(self.any(depth + 1)?);
      self.spaces();
      match self.text.get(self.pos) {
        Some(b',') => self.pos += 1,
        Some(b']') => {
          self.pos += 1;
          return Ok(JsonValue::Array(items));
        }
        _ => return self.fail("',' or ']' is expected"),
      }
    }
  }

  fn object(&mut self, depth: usize) -> std::result::Result<JsonValue, String> {
    self.pos += 1; // '{'
    let mut members: Vec<(String, JsonValue)> = Vec::new();
    let mut names = HashSet::new();
    self.spaces();
    if self.text.get(self.pos) == Some(&b'}') {
      self.pos += 1;
      return Ok(JsonValue::Object(members));
    }
    loop {
      self.spaces();
      if self.text.get(self.pos) != Some(&b'"') {
        return self.fail("a member name is expected");
      }
      let name = self.string()?;
      // A name twice: readers would take different values (the first, the last) — the text is broken
      if !names.insert(name.clone()) {
        return self.fail("a member name is repeated in an object");
      }
      self.spaces();
      if self.text.get(self.pos) != Some(&b':') {
        return self.fail("':' is expected");
      }
      self.pos += 1;
      self.spaces();
      let value = self.any(depth + 1)?;
      members.push((name, value));
      self.spaces();
      match self.text.get(self.pos) {
        Some(b',') => self.pos += 1,
        Some(b'}') => {
          self.pos += 1;
          return Ok(JsonValue::Object(members));
        }
        _ => return self.fail("',' or '}' is expected"),
      }
    }
  }
}

/// `json::Parse`: one UTF-8 BOM skipped, strict UTF-8 (std's decoder: no overlong form, no surrogate, nothing over
/// U+10FFFF), one value, nothing but the spaces ` \t\n\r` around it.
fn parse_strict_json(bytes: &[u8]) -> std::result::Result<JsonValue, String> {
  let bytes = strip_bom(bytes);
  if std::str::from_utf8(bytes).is_err() {
    return Err("not UTF-8".into());
  }
  let mut reader = JsonReader { text: bytes, pos: 0 };
  reader.spaces();
  let value = reader.any(0)?;
  reader.spaces();
  if reader.pos != bytes.len() {
    return reader.fail("extra data after the value");
  }
  Ok(value)
}

/// An atom of a delta as `AtomFromValue` (Delta.cpp) takes it.
fn check_delta_atom(v: &JsonValue) -> std::result::Result<(), String> {
  if !matches!(v, JsonValue::Object(_)) {
    return Err("an atom is not an object".into());
  }
  let label = v.str_of("atom");
  for (name, ok) in [
    ("atom", (|x: &JsonValue| matches!(x, JsonValue::Str(_))) as fn(&JsonValue) -> bool),
    ("op", |x| matches!(x, JsonValue::Str(_))),
    ("path", |x| matches!(x, JsonValue::Array(_))),
    ("after", |x| matches!(x, JsonValue::Str(_))),
    ("anchor", |x| matches!(x, JsonValue::Str(_))),
    ("format", |x| matches!(x, JsonValue::Bool(_))),
  ] {
    if v.find(name).is_some_and(|m| !ok(m)) {
      return Err(format!("atom '{}': \"{}\" is of a wrong type", label, name));
    }
  }
  if label.is_empty() {
    return Err("an atom without a label (\"atom\")".into());
  }
  let op = v.str_of("op");
  if !matches!(op, "add" | "modify" | "delete") {
    return Err(format!("atom '{}': a bad op '{}'", label, op));
  }
  let path = match v.find("path") {
    Some(JsonValue::Array(keys)) => keys.as_slice(),
    _ => &[],
  };
  if path.iter().any(|k| !matches!(k, JsonValue::Str(s) if !s.is_empty())) {
    return Err(format!("atom '{}': a key of the path is not a non-empty string", label));
  }
  if path.is_empty() && label != "@lines" {
    return Err(format!("atom '{}': no path", label));
  }
  let is_str = |name: &str| matches!(v.find(name), Some(JsonValue::Str(_)));
  if (op != "add" && !is_str("ancestor")) || (op != "delete" && !is_str("text")) {
    return Err(format!("atom '{}': no ancestor / text for op {}", label, op));
  }
  Ok(())
}

/// `DeltaFromJson` (Delta.cpp) as an accept / refuse: (`algo`, the number of files). The entries are not checked one by
/// one here (`DeltaFileProblem`: the engine makes only the file of a bad entry `stale_delta`).
pub fn check_delta_json(bytes: &[u8]) -> std::result::Result<(String, usize), String> {
  let root = parse_strict_json(bytes).map_err(|e| format!("not JSON: {}", e))?;
  if !matches!(root, JsonValue::Object(_)) {
    return Err("the delta is not a JSON object".into());
  }
  // NumberOf: an integer only ("1.0" or "1e0" is not 1), no key — 0
  let format = match root.find("format") {
    Some(JsonValue::Number(n)) if !n.contains(['.', 'e', 'E']) => n.parse::<i64>().unwrap_or(0),
    _ => 0,
  };
  if format != DELTA_FORMAT {
    return Err(format!("an unsupported format {} (this one reads {})", format, DELTA_FORMAT));
  }
  for name in ["algo", "game"] {
    if root.find(name).is_some_and(|m| !matches!(m, JsonValue::Str(_))) {
      return Err(format!("\"{}\" is not a string", name));
    }
  }
  if root.find("guessed").is_some_and(|m| !matches!(m, JsonValue::Bool(_))) {
    return Err("\"guessed\" is not a boolean".into());
  }
  let Some(JsonValue::Object(files)) = root.find("files") else {
    return Err("no \"files\" object".into());
  };
  let mut seen = HashSet::new();
  for (vpath, value) in files {
    if !matches!(value, JsonValue::Object(_)) || vpath.is_empty() {
      return Err(format!("files[{}] is not an object of a file", vpath));
    }
    for (name, ok) in [
      ("kind", (|x: &JsonValue| matches!(x, JsonValue::Str(_))) as fn(&JsonValue) -> bool),
      ("ancestor_sha256", |x| matches!(x, JsonValue::Str(_))),
      ("addon_sha256", |x| matches!(x, JsonValue::Str(_))),
      ("note", |x| matches!(x, JsonValue::Str(_))),
      ("same_as_ancestor", |x| matches!(x, JsonValue::Bool(_))),
      ("not_in_ancestor", |x| matches!(x, JsonValue::Bool(_))),
      ("final_eol", |x| matches!(x, JsonValue::Bool(_))),
      ("atoms", |x| matches!(x, JsonValue::Array(_))),
    ] {
      if value.find(name).is_some_and(|m| !ok(m)) {
        return Err(format!("files[{}]: \"{}\" is of a wrong type", vpath, name));
      }
    }
    // One file under two spellings (LowerPath: ASCII lower case, '/' -> '\'): FindDeltaFile takes the first silently
    if !seen.insert(vpath.to_ascii_lowercase().replace('/', "\\")) {
      return Err(format!("files[{}]: the file is in the delta twice", vpath));
    }
    if let Some(JsonValue::Array(atoms)) = value.find("atoms") {
      for atom in atoms {
        check_delta_atom(atom).map_err(|e| format!("files[{}]: {}", vpath, e))?;
      }
    }
  }
  Ok((root.str_of("algo").to_string(), files.len()))
}

/// 64 hex chars in lower case (ContentMerge `IsSha256Hex`): an upper case fingerprint is not one — it is never
/// normalized, a sha256 is compared byte to byte.
pub fn is_sha256_hex(text: &str) -> bool {
  text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `<ver>.merge.json` checked against its reference: (`algo`, number of files).
fn verify_merge_file(reference: &MergeRef, bytes: Option<&[u8]>) -> std::result::Result<(String, usize), DeltaWarning> {
  let Some(bytes) = bytes else {
    return Err(DeltaWarning::new(DeltaWarningCode::MissingFile, reference.file.clone()));
  };
  if bytes.len() as u64 != reference.size {
    return Err(DeltaWarning::new(
      DeltaWarningCode::Mismatch,
      format!("{}: size {} instead of {}", reference.file, bytes.len(), reference.size),
    ));
  }
  let sha256 = sha256_hex(bytes);
  if sha256 != reference.sha256 {
    return Err(DeltaWarning::new(
      DeltaWarningCode::Mismatch,
      format!("{}: sha256 {} instead of {}", reference.file, sha256, reference.sha256),
    ));
  }
  let (algo, files) = delta_head(bytes).map_err(|e| DeltaWarning::new(DeltaWarningCode::BadFile, format!("{}: {}", reference.file, e)))?;
  if algo != reference.algo {
    return Err(DeltaWarning::new(
      DeltaWarningCode::Mismatch,
      format!("{}: algo {} instead of {}", reference.file, algo, reference.algo),
    ));
  }
  Ok((algo, files))
}

/// Chooses the delta. `version_json` — `files/<id>/<ver>.json`; `merge_file` — the file of its reference
/// (`<ver>.merge.json`); `recomputed` — `files/<id>/<ver>.merge.<algo>.json` of the `algo` of the engine, when the
/// catalog has it (not needed when the reference is of that `algo`). Never fails: a broken input is no delta and a
/// warning.
pub fn select_delta<'a>(version_json: &[u8], merge_file: Option<&'a [u8]>, recomputed: Option<&'a [u8]>, engine_algo: &str) -> Selection<'a> {
  let mut selection = Selection::default();
  let reference = match merge_reference(version_json) {
    Ok(reference) => reference,
    Err(warning) => {
      selection.warnings.push(warning);
      None
    }
  };
  let Some(reference) = reference else {
    if recomputed.is_some() {
      selection.recomputed_ignored = Some("the version has no valid delta reference".into());
    }
    return selection;
  };
  let base = verify_merge_file(&reference, merge_file);
  selection.reference = Some(reference);
  let (base_algo, base_files) = match base {
    Ok(head) => head,
    Err(warning) => {
      selection.warnings.push(warning);
      if recomputed.is_some() {
        selection.recomputed_ignored = Some("the delta of the version is not valid".into());
      }
      return selection;
    }
  };

  if let Some(bytes) = recomputed {
    match delta_head(bytes) {
      Ok((algo, files)) if algo == engine_algo => {
        selection.delta = (files > 0).then(|| SelectedDelta {
          bytes,
          algo,
          files,
          source: DeltaSource::Recomputed,
          algo_matches: true,
        });
        return selection;
      }
      Ok((algo, _)) => {
        selection.recomputed_ignored = Some(format!("algo {} is not the one of the engine ({})", algo, engine_algo));
      }
      Err(e) => {
        selection.recomputed_ignored = Some(e.clone());
        selection.warnings.push(DeltaWarning::new(DeltaWarningCode::BadRecomputed, e));
      }
    }
  }

  if base_files > 0 {
    selection.delta = Some(SelectedDelta {
      bytes: merge_file.expect("verified above"),
      algo_matches: base_algo == engine_algo,
      algo: base_algo,
      files: base_files,
      source: DeltaSource::Version,
    });
  }
  selection
}

// ---------------------------------------------------------------------------------------------------------------------
// The install

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeltaOutcome {
  pub path: PathBuf,
  /// `delta.json` was written (it was missing or different).
  pub written: bool,
  /// The version has no (valid) delta: an old `delta.json` was removed.
  pub removed: bool,
  pub source: Option<DeltaSource>,
  pub algo: Option<String>,
  pub algo_matches: bool,
  pub files: usize,
  pub recomputed_ignored: Option<String>,
  /// Why the delta of the catalog is not installed (or not the recomputed one); the install goes on.
  pub warnings: Vec<DeltaWarning>,
}

/// The `algo` of the installed `<addon_dir>\.gw_merge\delta.json`; `None` — no delta, or one that does not parse.
pub fn installed_delta_algo(addon_dir: &Path) -> Option<String> {
  let bytes = std::fs::read(delta_path(addon_dir)).ok()?;
  delta_head(&bytes).ok().map(|(algo, _)| algo)
}

/// Puts the delta of the version into `<addon_dir>\.gw_merge\delta.json` (or removes an old one when the version has
/// none or its delta is broken — see [`select_delta`] for the arguments). `addon_dir` — the folder of the addon
/// (`addons\.staging\<id>-<ver>` at the install, `addons\<id>` at "Verify files"). Writes only when the bytes differ,
/// through a temporary file. A broken delta is no error ([`DeltaOutcome::warnings`]); errors are of the disk only.
pub fn install_delta(
  addon_dir: &Path,
  version_json: &[u8],
  merge_file: Option<&[u8]>,
  recomputed: Option<&[u8]>,
  engine_algo: &str,
) -> Result<DeltaOutcome> {
  let selection = select_delta(version_json, merge_file, recomputed, engine_algo);
  let path = delta_path(addon_dir);
  let mut outcome = DeltaOutcome {
    path: path.clone(),
    written: false,
    removed: false,
    source: None,
    algo: None,
    algo_matches: false,
    files: 0,
    recomputed_ignored: selection.recomputed_ignored,
    warnings: selection.warnings,
  };
  let dir = path.parent().expect("delta.json has a folder").to_path_buf();
  let Some(delta) = selection.delta else {
    if path.is_file() {
      std::fs::remove_file(&path).with_context(|| format!("cannot remove {}", path.display()))?;
      outcome.removed = true;
      let _ = std::fs::remove_dir(&dir); // only when empty
    }
    return Ok(outcome);
  };
  outcome.source = Some(delta.source);
  outcome.algo = Some(delta.algo.clone());
  outcome.algo_matches = delta.algo_matches;
  outcome.files = delta.files;
  if std::fs::read(&path).ok().as_deref() == Some(delta.bytes) {
    return Ok(outcome);
  }
  std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
  crate::configs::atomic_write_bytes(&path, delta.bytes)?;
  outcome.written = true;
  Ok(outcome)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::BTreeMap;

  /// `files/<id>/<ver>.merge.json` as the catalog keeps it: the delta of 15 §7.2.
  const MERGE: &str = r#"{
    "format": 1,
    "algo": "gw-merge/2",
    "game": "v1.3.0",
    "guessed": false,
    "files": {
      "scripts\\sim_squad.script": {
        "kind": "lua",
        "ancestor_sha256": "aa",
        "addon_sha256": "bb",
        "atoms": [
          { "atom": "sim_squad.get_spawn_section_name", "op": "modify", "path": ["get_spawn_section_name"],
            "after": "sim_squad.get_squad_community",
            "ancestor": "function get_spawn_section_name(...)\n  return \"старый\"\nend\n",
            "text":     "function get_spawn_section_name(...)\n  return \"новый\"\nend\n" }
        ]
      },
      "configs\\misc\\new_in_base.ltx": { "kind": "ltx", "addon_sha256": "cc", "not_in_ancestor": true }
    }
  }"#;

  const OLD_ALGO: &str = "gw-merge/1";

  /// The reference of `<ver>.json` to `bytes`.
  fn reference_to(bytes: &[u8], algo: &str) -> String {
    format!(
      r#"{{"file": "1.2.0.merge.json", "algo": "{}", "sha256": "{}", "size": {}}}"#,
      algo,
      sha256_hex(bytes),
      bytes.len()
    )
  }

  /// `files/<id>/<ver>.json` with a `merge` value among other keys.
  fn version_json(merge: &str) -> String {
    format!(
      "{{\n  \"id\": \"my_addon\",\n  \"version\": \"1.2.0\",\n  \"merge\": {},\n  \"assets\": []\n}}\n",
      merge
    )
  }

  /// `<ver>.json` that refers to `bytes`, a delta of `algo`.
  fn version_for(bytes: &[u8], algo: &str) -> String {
    version_json(&reference_to(bytes, algo))
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gw_merge_delta_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
  }

  fn codes(warnings: &[DeltaWarning]) -> Vec<DeltaWarningCode> {
    warnings.iter().map(|w| w.code).collect()
  }

  #[test]
  fn names_of_files() {
    assert_eq!(ENGINE_ALGO, "gw-merge/2");
    assert_eq!(merge_file_name("1.2.0"), "1.2.0.merge.json");
    assert_eq!(merge_catalog_path("my_addon", "1.2.0.merge.json"), "files/my_addon/1.2.0.merge.json");
    assert_eq!(recomputed_file_name("1.2.0", "gw-merge/2"), "1.2.0.merge.gw-merge-2.json");
    assert_eq!(algo_file_tag("gw:merge\\2/x"), "gw-merge-2-x");
    assert_eq!(
      recomputed_catalog_path("my_addon", "1.2.0", "gw-merge/2"),
      "files/my_addon/1.2.0.merge.gw-merge-2.json"
    );
  }

  #[test]
  fn reads_the_reference() {
    let json = version_for(MERGE.as_bytes(), ENGINE_ALGO);
    let reference = merge_reference(json.as_bytes()).unwrap().unwrap();
    assert_eq!(reference.file, "1.2.0.merge.json");
    assert_eq!(reference.algo, ENGINE_ALGO);
    assert_eq!(reference.size, MERGE.len() as u64);
    // No merge, "merge": null — no delta
    assert_eq!(merge_reference(br#"{"id": "my_addon"}"#).unwrap(), None);
    assert_eq!(merge_reference(version_json("null").as_bytes()).unwrap(), None);
  }

  #[test]
  fn writes_the_file_byte_for_byte() {
    let dir = temp_dir("bytes");
    let json = version_for(MERGE.as_bytes(), ENGINE_ALGO);
    let outcome = install_delta(&dir, json.as_bytes(), Some(MERGE.as_bytes()), None, ENGINE_ALGO).unwrap();
    let written = std::fs::read(delta_path(&dir)).unwrap();
    // A second install of the same version changes nothing
    let again = install_delta(&dir, json.as_bytes(), Some(MERGE.as_bytes()), None, ENGINE_ALGO).unwrap();
    // A BOM stays: the sha256 is of the bytes of the file, the engine skips the BOM
    let with_bom = [b"\xEF\xBB\xBF".as_slice(), MERGE.as_bytes()].concat();
    let bom = install_delta(&dir, version_for(&with_bom, ENGINE_ALGO).as_bytes(), Some(&with_bom), None, ENGINE_ALGO).unwrap();
    let written_bom = std::fs::read(delta_path(&dir)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(outcome.written && outcome.algo_matches && outcome.files == 2 && outcome.warnings.is_empty());
    assert_eq!(outcome.source, Some(DeltaSource::Version));
    assert_eq!(written, MERGE.as_bytes());
    assert!(!again.written && !again.removed);
    assert!(bom.written && bom.warnings.is_empty());
    assert_eq!(written_bom, with_bom);
  }

  #[test]
  fn takes_the_recomputed_file_of_the_engine_algo() {
    let old = MERGE.replace(ENGINE_ALGO, OLD_ALGO);
    let json = version_for(old.as_bytes(), OLD_ALGO);
    let recomputed = MERGE.as_bytes();

    // The engine of algo 2: the recomputed file wins, byte for byte
    let pick = select_delta(json.as_bytes(), Some(old.as_bytes()), Some(recomputed), ENGINE_ALGO);
    let delta = pick.delta.unwrap();
    assert_eq!((delta.source, delta.algo_matches, delta.bytes), (DeltaSource::Recomputed, true, recomputed));
    assert!(pick.warnings.is_empty());

    // No recomputed file: the delta of the version, marked as of another algo (the engine reports stale_delta)
    let pick = select_delta(json.as_bytes(), Some(old.as_bytes()), None, ENGINE_ALGO);
    let delta = pick.delta.unwrap();
    assert_eq!((delta.source, delta.algo_matches, delta.bytes), (DeltaSource::Version, false, old.as_bytes()));

    // A recomputed file of another algo: ignored silently, the delta of the version is taken
    let pick = select_delta(json.as_bytes(), Some(old.as_bytes()), Some(recomputed), OLD_ALGO);
    assert!(pick.recomputed_ignored.is_some() && pick.warnings.is_empty());
    assert_eq!(pick.delta.unwrap().bytes, old.as_bytes());

    // A broken recomputed file (invalid JSON, repeated keys): the delta of the version and a warning
    let repeated = MERGE.replace("\"guessed\": false,", "\"guessed\": false, \"game\": \"v9\",");
    for broken in [b"{ broken".as_slice(), repeated.as_bytes()] {
      let pick = select_delta(json.as_bytes(), Some(old.as_bytes()), Some(broken), ENGINE_ALGO);
      assert_eq!(codes(&pick.warnings), vec![DeltaWarningCode::BadRecomputed]);
      assert_eq!(pick.delta.unwrap().source, DeltaSource::Version);
    }

    // The old wrapped form ({"merge": ...}) is no delta file any more
    let wrapped = format!("{{\"id\": \"my_addon\", \"merge\": {}}}", MERGE);
    let pick = select_delta(json.as_bytes(), Some(old.as_bytes()), Some(wrapped.as_bytes()), ENGINE_ALGO);
    assert_eq!(pick.delta.unwrap().source, DeltaSource::Version);
  }

  #[test]
  fn no_delta_removes_an_old_one() {
    let dir = temp_dir("remove");
    let json = version_for(MERGE.as_bytes(), ENGINE_ALGO);
    install_delta(&dir, json.as_bytes(), Some(MERGE.as_bytes()), None, ENGINE_ALGO).unwrap();
    assert!(delta_path(&dir).is_file());
    // The next version replaces no text file of the base: no merge reference; a recomputed file alone is not taken
    let outcome = install_delta(&dir, b"{\"id\": \"my_addon\", \"version\": \"1.3.0\"}", None, Some(MERGE.as_bytes()), ENGINE_ALGO).unwrap();
    let gone = !delta_path(&dir).exists() && !dir.join(DELTA_DIR).exists();
    // A delta without files: no delta either
    let empty = br#"{"format": 1, "algo": "gw-merge/2", "files": {}}"#;
    let empty = install_delta(&dir, version_for(empty, ENGINE_ALGO).as_bytes(), Some(empty), None, ENGINE_ALGO).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(outcome.removed && gone && outcome.warnings.is_empty() && outcome.recomputed_ignored.is_some());
    assert!(!empty.written && !empty.removed && empty.source.is_none() && empty.warnings.is_empty());
  }

  /// Review 2026-11-06 §4.1 п.1: the engine reads `delta.json` only, so the launcher writes only it; a
  /// `delta.<algo>.json` the package brought is not read by anyone and is not touched.
  #[test]
  fn writes_only_delta_json() {
    let dir = temp_dir("only_delta_json");
    let folder = dir.join(DELTA_DIR);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("delta.gw-merge-2.json"), b"{}").unwrap();
    let json = version_for(MERGE.as_bytes(), ENGINE_ALGO);
    let outcome = install_delta(&dir, json.as_bytes(), Some(MERGE.as_bytes()), None, ENGINE_ALGO).unwrap();
    let written = std::fs::read(delta_path(&dir)).unwrap() == MERGE.as_bytes();
    let foreign_kept = folder.join("delta.gw-merge-2.json").is_file();
    let names: Vec<String> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    // No delta in the version: delta.json goes, the folder stays while it has other files
    let none = install_delta(&dir, b"{}", None, None, ENGINE_ALGO).unwrap();
    let folder_kept = folder.is_dir() && !delta_path(&dir).exists();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(outcome.written && written && foreign_kept && names.len() == 2);
    assert!(none.removed && folder_kept);
  }

  /// A broken reference or delta file: the install goes on without a delta (an old one goes) and with a warning.
  fn installs_without_delta(name: &str, version: &[u8], merge_file: Option<&[u8]>, code: DeltaWarningCode) {
    let dir = temp_dir(name);
    let good = version_for(MERGE.as_bytes(), ENGINE_ALGO);
    install_delta(&dir, good.as_bytes(), Some(MERGE.as_bytes()), None, ENGINE_ALGO).unwrap();
    let outcome = install_delta(&dir, version, merge_file, Some(MERGE.as_bytes()), ENGINE_ALGO);
    let gone = !delta_path(&dir).exists();
    let _ = std::fs::remove_dir_all(&dir);
    let outcome = outcome.unwrap_or_else(|e| panic!("{}: the install failed: {}", name, e));
    assert!(outcome.removed && gone && outcome.source.is_none(), "{}: an old delta stays", name);
    assert_eq!(codes(&outcome.warnings), vec![code], "{}", name);
    assert_eq!(outcome.warnings[0].id, format!("app.merge.deltaWarnings.{}", code.key()), "{}", name);
    // The recomputed file is not taken without a valid delta of the version
    assert!(outcome.recomputed_ignored.is_some(), "{}", name);
  }

  #[test]
  fn broken_version_json_or_reference_is_no_delta() {
    use DeltaWarningCode::*;
    let file = Some(MERGE.as_bytes());
    let sha = sha256_hex(MERGE.as_bytes());
    let size = MERGE.len();
    let reference = |body: String| version_json(&body);

    installs_without_delta("ver_json", b"[1, 2", file, BadVersionJson);
    installs_without_delta("ver_array", format!("[{}]", version_for(MERGE.as_bytes(), ENGINE_ALGO)).as_bytes(), file, BadVersionJson);
    let twice = version_for(MERGE.as_bytes(), ENGINE_ALGO).replace("\"assets\"", "\"merge\": null, \"assets\"");
    installs_without_delta("ver_merge_twice", twice.as_bytes(), file, BadVersionJson);

    installs_without_delta("ref_array", reference("[1]".into()).as_bytes(), file, BadReference);
    // The old form: the delta itself in <ver>.json
    installs_without_delta("ref_inline", reference(MERGE.into()).as_bytes(), file, BadReference);
    let no_sha = format!(r#"{{"file": "1.2.0.merge.json", "algo": "gw-merge/2", "size": {}}}"#, size);
    installs_without_delta("ref_no_sha", reference(no_sha).as_bytes(), file, BadReference);
    let bad_sha = format!(r#"{{"file": "1.2.0.merge.json", "algo": "gw-merge/2", "sha256": "xyz", "size": {}}}"#, size);
    installs_without_delta("ref_bad_sha", reference(bad_sha).as_bytes(), file, BadReference);
    let path = format!(r#"{{"file": "../1.2.0.merge.json", "algo": "gw-merge/2", "sha256": "{}", "size": {}}}"#, sha, size);
    installs_without_delta("ref_path", reference(path).as_bytes(), file, BadReference);
    let no_algo = format!(r#"{{"file": "1.2.0.merge.json", "algo": " ", "sha256": "{}", "size": {}}}"#, sha, size);
    installs_without_delta("ref_no_algo", reference(no_algo).as_bytes(), file, BadReference);
    let negative = format!(r#"{{"file": "1.2.0.merge.json", "algo": "gw-merge/2", "sha256": "{}", "size": -1}}"#, sha);
    installs_without_delta("ref_size", reference(negative).as_bytes(), file, BadReference);
    // A repeated key of the reference, known or not
    let repeated = format!(
      r#"{{"file": "1.2.0.merge.json", "algo": "gw-merge/2", "sha256": "{}", "size": {}, "file": "x.json"}}"#,
      sha, size
    );
    installs_without_delta("ref_repeated", reference(repeated).as_bytes(), file, BadReference);
    let repeated_extra = format!(
      r#"{{"file": "1.2.0.merge.json", "algo": "gw-merge/2", "sha256": "{}", "size": {}, "x": 1, "x": 2}}"#,
      sha, size
    );
    installs_without_delta("ref_repeated_extra", reference(repeated_extra).as_bytes(), file, BadReference);
  }

  #[test]
  fn broken_or_mismatched_file_is_no_delta() {
    use DeltaWarningCode::*;
    let json = version_for(MERGE.as_bytes(), ENGINE_ALGO);
    installs_without_delta("file_missing", json.as_bytes(), None, MissingFile);

    // Another size, another sha256 of the same size, another algo than the reference
    let longer = format!("{} ", MERGE);
    installs_without_delta("file_size", json.as_bytes(), Some(longer.as_bytes()), Mismatch);
    let changed = MERGE.replace("\"guessed\": false", "\"guessed\": fals ");
    assert_eq!(changed.len(), MERGE.len());
    installs_without_delta("file_sha", json.as_bytes(), Some(changed.as_bytes()), Mismatch);
    installs_without_delta("file_algo", version_for(MERGE.as_bytes(), OLD_ALGO).as_bytes(), Some(MERGE.as_bytes()), Mismatch);
    // The sha256 of the reference in capitals is no sha256 (IsSha256Hex: lower case only, never normalized)
    let upper = version_json(&reference_to(MERGE.as_bytes(), ENGINE_ALGO).replace(&sha256_hex(MERGE.as_bytes()), &sha256_hex(MERGE.as_bytes()).to_ascii_uppercase()));
    let pick = select_delta(upper.as_bytes(), Some(MERGE.as_bytes()), None, ENGINE_ALGO);
    assert!(pick.delta.is_none() && codes(&pick.warnings) == [BadReference], "{:?}", pick.warnings);

    // The reference matches, the file is no valid delta
    let broken: Vec<(&str, String)> = vec![
      ("file_json", "{ \"algo\": \"gw-merge/2\", ".into()),
      ("file_array", r#"["gw-merge/2", {"a": {}}]"#.into()),
      ("file_no_algo", r#"{"format": 1, "files": {"a": {}}}"#.into()),
      ("file_trailing", format!("{} {{}}", MERGE)),
      // Repeated keys: at the top, in a file, in an atom (serde_json would keep the last silently)
      ("file_dup_top", MERGE.replace("\"format\": 1,", "\"format\": 1, \"format\": 2,")),
      ("file_dup_files", MERGE.replace("\"files\": {", "\"files\": { \"configs\\\\misc\\\\new_in_base.ltx\": {},")),
      ("file_dup_atom", MERGE.replace("\"op\": \"modify\",", "\"op\": \"modify\", \"op\": \"add\",")),
      ("file_dup_escaped", MERGE.replace("\"guessed\": false,", "\"guessed\": false, \"\\u0067uessed\": true,")),
    ];
    for (name, bytes) in &broken {
      installs_without_delta(name, version_for(bytes.as_bytes(), ENGINE_ALGO).as_bytes(), Some(bytes.as_bytes()), BadFile);
    }
  }

  /// serde's derive rejects a repeated known field of a struct (the reference), `Value` and maps keep the last one:
  /// hence [`check_json`].
  #[test]
  fn repeated_keys() {
    let repeated = r#"{"file": "a.json", "algo": "gw-merge/2", "sha256": "00", "size": 1, "size": 2}"#;
    let err = serde_json::from_str::<MergeRef>(repeated).unwrap_err().to_string();
    assert!(err.contains("duplicate field"), "{}", err);
    assert!(serde_json::from_str::<serde_json::Value>(r#"{"a": 1, "a": 2}"#).is_ok());
    assert!(serde_json::from_str::<BTreeMap<String, u32>>(r#"{"a": 1, "a": 2}"#).is_ok());

    assert!(check_json(br#"{"a": {"b": [1, {"c": null, "d": "x"}]}, "b": 1.5}"#).is_ok());
    assert!(check_json(br#"{"a": 1, "a": 1}"#).is_err());
    assert!(check_json(br#"{"a": [{"b": 1}, {"b": 1, "c": {"d": 1, "d": 2}}]}"#).is_err());
    assert!(check_json(br#"{"a": 1, "\u0061": 1}"#).is_err());
    // The same key in different objects is no repeat
    assert!(check_json(br#"{"a": {"k": 1}, "b": {"k": 1}}"#).is_ok());
    assert!(check_json(b"[1]").is_err() && check_json(b"\"x\"").is_err());
  }

  /// The reading of a delta is the one of the engine (ContentMerge.h `DeltaFromJson`, DeltaJson.cpp `Parse`): the
  /// texts it refuses are refused here, the ones it reads are read.
  #[test]
  fn strict_json_of_a_delta_as_the_engine_reads_it() {
    let ok = |text: &str| check_delta_json(text.as_bytes());
    let file = |extra: &str| format!(r#"{{"format": 1, "algo": "gw-merge/2", "files": {{"configs\\a.ltx": {{"kind": "ltx"{}}}}}}}"#, extra);
    assert_eq!(ok(MERGE).unwrap(), ("gw-merge/2".to_string(), 2));
    assert_eq!(ok(&file("")).unwrap(), ("gw-merge/2".to_string(), 1));
    // One BOM; spaces ' ' \t \n \r only
    let bom = [b"\xEF\xBB\xBF".as_slice(), file("").as_bytes()].concat();
    assert!(check_delta_json(&bom).is_ok());
    let two_boms = [b"\xEF\xBB\xBF\xEF\xBB\xBF".as_slice(), file("").as_bytes()].concat();
    assert!(check_delta_json(&two_boms).is_err());
    assert!(ok(&format!(" \t\r\n{}\n", file(""))).is_ok());
    for space in ["\u{0B}", "\u{0C}", "\u{A0}", "\u{3000}"] {
      assert!(ok(&format!("{}{}", space, file(""))).is_err(), "{:?}", space);
    }
    // Strict UTF-8: a cp1251 byte, an overlong form, an encoded surrogate
    for bad in [b"\xC8".as_slice(), b"\xC0\xAF", b"\xED\xA0\x80", b"\xF4\x90\x80\x80"] {
      let text = [br#"{"format": 1, "game": ""#.as_slice(), bad, br#"", "files": {}}"#].concat();
      assert!(check_delta_json(&text).is_err());
    }
    assert!(ok(r#"{"format": 1, "game": "Зона", "files": {}}"#).is_ok());
    // Numbers: RFC 8259 only; format an integer equal to 1
    for format in ["1.0", "1e0", "1E0", "01", "+1", "2", "NaN", "Infinity", "-Infinity", "\"1\"", "true", "null"] {
      assert!(ok(&format!(r#"{{"format": {}, "files": {{}}}}"#, format)).is_err(), "{}", format);
    }
    assert!(ok(r#"{"files": {}}"#).is_err(), "no format is 0");
    assert!(ok(r#"{"format": 1, "files": {}, "x": -0.5e-3}"#).is_ok());
    assert!(ok(r#"{"format": 1, "files": {}, "x": 1.}"#).is_err() && ok(r#"{"format": 1, "files": {}, "x": .5}"#).is_err());
    // Strings: no raw control char, the escapes of RFC 8259, no lone surrogate
    assert!(ok("{\"format\": 1, \"game\": \"a\tb\", \"files\": {}}").is_err());
    assert!(ok(r#"{"format": 1, "game": "a\tb\u0000😀\/", "files": {}}"#).is_ok());
    for esc in [r"\ud800", r"\udc00", r"\ud800A", r"\ud800x", r"\x41", r"\u12", r"\u12g4", r"\'"] {
      assert!(ok(&format!(r#"{{"format": 1, "game": "{}", "files": {{}}}}"#, esc)).is_err(), "{}", esc);
    }
    // No name twice (after the escapes), nothing after the value, at most 64 arrays / objects one in another
    assert!(ok(r#"{"format": 1, "files": {}, "format": 1}"#).is_err());
    assert!(ok(&format!("{} x", file(""))).is_err() && ok(&format!("{} {{}}", file(""))).is_err());
    let nested = |n: usize| format!(r#"{{"format": 1, "files": {{}}, "x": {}{}}}"#, "[".repeat(n), "]".repeat(n));
    assert!(ok(&nested(63)).is_ok(), "the root and 63 lists: 64");
    assert!(ok(&nested(64)).is_err());
    // The shape: types of the keys of the root, of a file, of an atom
    for bad in [
      r#"{"format": 1, "algo": 2, "files": {}}"#,
      r#"{"format": 1, "guessed": "no", "files": {}}"#,
      r#"{"format": 1, "files": []}"#,
      r#"{"format": 1}"#,
      r#"[1]"#,
      r#"{"format": 1, "files": {"": {}}}"#,
      r#"{"format": 1, "files": {"a.ltx": 1}}"#,
    ] {
      assert!(ok(bad).is_err(), "{}", bad);
    }
    for extra in [r#", "kind": 1"#, r#", "final_eol": "yes""#, r#", "atoms": {}"#, r#", "note": null"#] {
      assert!(ok(&file(extra).replacen(r#""kind": "ltx""#, r#""x": 0"#, 1)).is_err(), "{}", extra);
    }
    // One file under two spellings
    assert!(ok(r#"{"format": 1, "files": {"Configs/A.ltx": {}, "configs\\a.ltx": {}}}"#).is_err());
    // Atoms
    let atom = |a: &str| file(&format!(r#", "atoms": [{}]"#, a));
    assert!(ok(&atom(r#"{"atom": "[s] k", "op": "modify", "path": ["[s]", "k"], "ancestor": "k = 1\n", "text": "k = 2\n"}"#)).is_ok());
    assert!(ok(&atom(r#"{"atom": "@lines", "op": "modify", "ancestor": "a", "text": "b"}"#)).is_ok());
    assert!(ok(&atom(r#"{"atom": "[s] k", "op": "add", "path": ["[s]", "k"], "text": "k = 2\n"}"#)).is_ok());
    assert!(ok(&atom(r#"{"atom": "[s] k", "op": "delete", "path": ["[s]", "k"], "ancestor": "k = 1\n"}"#)).is_ok());
    for bad in [
      r#"1"#,
      r#"{"op": "modify", "path": ["k"], "ancestor": "a", "text": "b"}"#,
      r#"{"atom": "k", "op": "change", "path": ["k"], "ancestor": "a", "text": "b"}"#,
      r#"{"atom": "k", "op": "modify", "ancestor": "a", "text": "b"}"#,
      r#"{"atom": "k", "op": "modify", "path": [], "ancestor": "a", "text": "b"}"#,
      r#"{"atom": "k", "op": "modify", "path": [""], "ancestor": "a", "text": "b"}"#,
      r#"{"atom": "k", "op": "modify", "path": [1], "ancestor": "a", "text": "b"}"#,
      r#"{"atom": "k", "op": "modify", "path": ["k"], "text": "b"}"#,
      r#"{"atom": "k", "op": "add", "path": ["k"]}"#,
      r#"{"atom": "k", "op": "delete", "path": ["k"], "ancestor": 1}"#,
      r#"{"atom": "k", "op": "modify", "path": ["k"], "ancestor": "a", "text": "b", "format": "no"}"#,
      r#"{"atom": "k", "op": "modify", "path": ["k"], "ancestor": "a", "text": "b", "anchor": 1}"#,
    ] {
      assert!(ok(&atom(bad)).is_err(), "{}", bad);
    }
    // A bad entry in itself (DeltaFileProblem: an upper case sha256, no atoms) is the engine's: only its file is stale
    assert!(ok(&file(r#", "addon_sha256": "ABC""#)).is_ok());
    assert!(is_sha256_hex(&"a".repeat(64)) && !is_sha256_hex(&"A".repeat(64)) && !is_sha256_hex(&"a".repeat(63)) && !is_sha256_hex(&"g".repeat(64)));
  }
}
