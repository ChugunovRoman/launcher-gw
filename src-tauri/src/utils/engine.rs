//! Engine platform identity: which engine build a player needs, where it
//! installs and what is on disk there.
//! See plans/launcher/engine-distribution-plan.md and
//! plans/launcher/engine-distribution-fixes-plan.md (§1.1, §1.3, §1.5).
//!
//! Layout (fixes plan §1.1): Windows + release always runs from the flat
//! `bin/` (the Release build ships with the game and patch archives); every
//! other edition / OS lives in `bin/<os>_<arch>_<edition>`. Each engine dir
//! carries its state file `.gw_engine.json` (`EngineDirState`).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::configs::AppConfig::Version;
use crate::service::index::EngineAsset;
use crate::utils::resources::{STALKER_LAUNCHER_STEMS, game_exe};

/// All engine editions the CI produces, in UI order.
pub const ENGINE_EDITIONS: &[&str] = &["release", "debug", "mixed", "mastergold"];
pub const DEFAULT_ENGINE_EDITION: &str = "release";
/// Operating systems of the canonical artifact names (plan §4.1).
pub const ENGINE_OSES: &[&str] = &["windows", "linux", "macos"];
/// Linux build variants (plan §4.1). `generic` is the static fallback build.
pub const ENGINE_DISTROS: &[&str] = &["ubuntu", "fedora", "alpine", "generic"];
pub const GENERIC_DISTRO: &str = "generic";
/// Architectures the launcher matches on (after `normalize_arch`).
const ENGINE_ARCHES: &[&str] = &["amd64", "arm64", "x86"];

/// Engine state file inside an engine dir (fixes plan §1.3).
pub const ENGINE_STATE_FILE: &str = ".gw_engine.json";
/// Pre-§1.3 marker (plain version string); removed whenever the state is written.
const LEGACY_ENGINE_VERSION_MARKER: &str = ".gw_engine_version";

/// Normalize an edition token (CI config names and UI input) to the canonical
/// lowercase id. `Release Master Gold` / `ReleaseMasterGold` → `mastergold`.
pub fn normalize_edition(raw: &str) -> Option<&'static str> {
  match raw.to_ascii_lowercase().replace([' ', '-', '_'], "").as_str() {
    "release" => Some("release"),
    "debug" => Some("debug"),
    "mixed" => Some("mixed"),
    "mastergold" | "releasemastergold" => Some("mastergold"),
    _ => None,
  }
}

/// Edition recorded in a config field: normalized, `release` when missing or
/// garbage.
pub fn edition_or_default(raw: Option<&str>) -> &'static str {
  raw.and_then(normalize_edition).unwrap_or(DEFAULT_ENGINE_EDITION)
}

/// Normalize an arch token to the `EngineTarget::arch` form: CI matrices use
/// `x86_64`/`x64` and `aarch64`, the launcher matches on `amd64`/`arm64`.
pub fn normalize_arch(raw: &str) -> String {
  let lower = raw.to_ascii_lowercase();
  match lower.as_str() {
    "x86_64" | "x64" | "amd64" => "amd64".to_string(),
    "aarch64" | "arm64" => "arm64".to_string(),
    "x86" | "i386" | "i686" => "x86".to_string(),
    _ => lower,
  }
}

/// Parse `/etc/os-release` content into the engine distro variant (plan §4.1).
/// `ID` / `ID_LIKE` are compared as whole tokens (`pop` must not match
/// `popcorn`). Unknown distros map to `generic` (the static fallback build).
pub fn detect_linux_distro(os_release: &str) -> &'static str {
  let mut tokens: Vec<String> = Vec::new();
  for line in os_release.lines() {
    let Some((key, value)) = line.trim().split_once('=') else { continue };
    if matches!(key.trim(), "ID" | "ID_LIKE") {
      let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
      tokens.extend(value.split_whitespace().map(str::to_string));
    }
  }
  let has = |list: &[&str]| tokens.iter().any(|t| list.contains(&t.as_str()));
  if has(&["ubuntu", "debian", "linuxmint", "pop", "elementary", "zorin"]) {
    "ubuntu"
  } else if has(&["fedora", "rhel", "centos", "rocky", "almalinux", "nobara"]) {
    "fedora"
  } else if has(&["alpine"]) {
    "alpine"
  } else {
    GENERIC_DISTRO
  }
}

/// Platform of the running launcher (one identity per process).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineTarget {
  pub os: &'static str,
  /// Linux only: distro variant of the engine build (plan §4.1).
  pub distro: Option<&'static str>,
  pub arch: &'static str,
}

impl EngineTarget {
  /// Identity of this machine, computed once per process. `distro` is Some
  /// only on Linux and is read from `/etc/os-release` (fallback `generic`).
  pub fn current() -> Self {
    static CURRENT: OnceLock<EngineTarget> = OnceLock::new();
    *CURRENT.get_or_init(Self::detect)
  }

  fn detect() -> Self {
    let os = if cfg!(target_os = "windows") {
      "windows"
    } else if cfg!(target_os = "macos") {
      "macos"
    } else {
      "linux"
    };
    let arch = if cfg!(target_arch = "x86_64") {
      "amd64"
    } else if cfg!(target_arch = "aarch64") {
      "arm64"
    } else if cfg!(target_arch = "x86") {
      "x86"
    } else {
      "unknown"
    };
    let distro = if os == "linux" {
      Some(match std::fs::read_to_string("/etc/os-release") {
        Ok(text) => detect_linux_distro(&text),
        Err(_) => GENERIC_DISTRO,
      })
    } else {
      None
    };
    Self { os, distro, arch }
  }

  /// Directory under `<game>/bin` for one edition: `<os>_<arch>_<edition>`
  /// (e.g. `linux_amd64_release`). The distro picks WHICH build is
  /// extracted, not the directory name.
  pub fn dir_name(&self, edition: &str) -> String {
    format!("{}_{}_{}", self.os, self.arch, edition)
  }

  /// Relative path of an edition dir inside the game root.
  pub fn dir_rel(&self, edition: &str) -> String {
    format!("{}/{}", crate::consts::BIN_DIR, self.dir_name(edition))
  }

  /// Windows + release: the engine is the flat `bin/` itself, shipped by the
  /// game and patch archives — engine zips are never downloaded for it and no
  /// edition dir is ever created (fixes plan §1.1).
  pub fn is_flat_edition(&self, edition: &str) -> bool {
    self.os == "windows" && edition == DEFAULT_ENGINE_EDITION
  }

  /// Relative engine dir of one edition: flat `bin/` for Windows + release,
  /// `bin/<os>_<arch>_<edition>` otherwise. Symbols and `.gw_engine.json`
  /// live in the same dir.
  pub fn engine_dir_rel(&self, edition: &str) -> String {
    if self.is_flat_edition(edition) {
      crate::consts::BIN_DIR.to_string()
    } else {
      self.dir_rel(edition)
    }
  }
}

/// Engine dir of `edition` for the current platform inside `install`.
pub fn engine_dir_for(install: &Path, edition: &str) -> PathBuf {
  install.join(EngineTarget::current().engine_dir_rel(edition))
}

/// Platform identity parsed from a canonical engine artifact name (plan §4.1):
/// `engine-<os>[-<distro>]-<arch>-<edition>.zip` /
/// `symbols-<os>[-<distro>]-<arch>-<edition>.zip`.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineAssetId {
  /// One of `ENGINE_OSES`.
  pub os: String,
  /// Linux builds only: one of `ENGINE_DISTROS`.
  pub distro: Option<String>,
  /// `amd64` / `arm64` / `x86`.
  pub arch: String,
  /// Canonical edition id (see `normalize_edition`).
  pub edition: &'static str,
  /// True for `symbols-*.zip` (debug symbols, not engine binaries).
  pub symbols: bool,
}

/// Strict parser of engine artifact names (plan §4.1). Accepts only the
/// `engine-`/`symbols-` prefix, a `.zip` suffix, `os` ∈ `ENGINE_OSES`, a
/// known arch (CI spellings `x86_64`/`x64`/`aarch64` normalize), an edition
/// that normalizes, and a distro token ∈ `ENGINE_DISTROS` that is required on
/// Linux builds and forbidden elsewhere. Anything else returns None.
pub fn parse_engine_asset_name(name: &str) -> Option<EngineAssetId> {
  let (symbols, body) = match name.strip_prefix("symbols-") {
    Some(rest) => (true, rest),
    None => (false, name.strip_prefix("engine-")?),
  };
  let stem = body.strip_suffix(".zip")?;
  let parts: Vec<&str> = stem.split('-').collect();
  if parts.iter().any(|p| p.is_empty()) {
    return None;
  }
  let (os, distro, arch, edition_raw) = match parts.as_slice() {
    [os, arch, edition] => (*os, None, *arch, *edition),
    [os, distro, arch, edition] => (*os, Some(*distro), *arch, *edition),
    _ => return None,
  };
  let os = os.to_ascii_lowercase();
  if !ENGINE_OSES.contains(&os.as_str()) {
    return None;
  }
  // The distro token exists in (and only in) Linux builds.
  let distro = distro.map(str::to_ascii_lowercase);
  match (&distro, os == "linux") {
    (Some(d), true) if ENGINE_DISTROS.contains(&d.as_str()) => {}
    (None, false) => {}
    _ => return None,
  }
  let arch = normalize_arch(arch);
  if !ENGINE_ARCHES.contains(&arch.as_str()) {
    return None;
  }
  let edition = normalize_edition(edition_raw)?;
  Some(EngineAssetId {
    os,
    distro,
    arch,
    edition,
    symbols,
  })
}

/// Engine artifacts of one platform + edition (see `select_engine_assets`).
#[derive(Debug, Default)]
pub struct EngineSelection<'a> {
  /// `engine-*.zip` (binaries). Not needed for Windows + release
  /// (`EngineTarget::is_flat_edition`): that engine ships with the game.
  pub engine: Vec<&'a EngineAsset>,
  /// `symbols-*.zip` (optional debug symbols).
  pub symbols: Vec<&'a EngineAsset>,
  /// Linux: the distro of the selected build (the machine's own or the
  /// `generic` fallback). None elsewhere.
  pub distro: Option<String>,
  /// True when no engine of this architecture is published and the build of
  /// `fallback_arch` is installed instead (emulated: x86_64 on Windows on ARM,
  /// x86_64 under Rosetta 2 on Apple Silicon).
  pub emulated: bool,
}

/// Architecture whose engine can run on `arch` when the engine of `arch`
/// itself is not published: Windows on ARM runs x86_64 under emulation, macOS
/// on Apple Silicon runs it under Rosetta 2. Linux arm64 cannot run an x86_64
/// engine, so it has no fallback.
pub fn fallback_arch(os: &str, arch: &str) -> Option<&'static str> {
  match (os, arch) {
    ("windows", "arm64") | ("macos", "arm64") => Some("amd64"),
    _ => None,
  }
}

/// Every artifact of `edition` for `target` (plan §4.7): `os`/`arch`/`edition`
/// must match exactly; when the engine of this architecture is not published at
/// all, the build of `fallback_arch` is taken (marked `emulated`). Linux picks
/// the machine's distro build when the engine zip exists for it, else the
/// `generic` build (fixes plan §1.1); engine and symbols always come from the
/// same distro. The result is purely what is published — whether the engine zip
/// must be downloaded at all is the caller's decision
/// (`EngineTarget::is_flat_edition`).
pub fn select_engine_assets<'a>(assets: &'a [EngineAsset], target: &EngineTarget, edition: &str) -> EngineSelection<'a> {
  let of_arch = |arch: &str| -> Vec<&EngineAsset> {
    assets
      .iter()
      .filter(|a| a.os == target.os && a.arch == arch && a.edition == edition)
      .collect()
  };
  let mut arch = target.arch;
  let mut candidates = of_arch(arch);
  if candidates.is_empty() {
    if let Some(fallback) = fallback_arch(target.os, target.arch) {
      let emulated = of_arch(fallback);
      if !emulated.is_empty() {
        log::info!(
          "No '{}' engine build for {}/{} {}, using the '{}' build instead",
          target.arch,
          target.os,
          edition,
          if target.os == "macos" { "(Rosetta 2)" } else { "(emulation)" },
          fallback
        );
        arch = fallback;
        candidates = emulated;
      }
    }
  }
  let distro: Option<String> = target.distro.map(|own| {
    let has_engine = |d: &str| candidates.iter().any(|a| !a.symbols && a.distro.as_deref() == Some(d));
    if has_engine(own) || !has_engine(GENERIC_DISTRO) {
      own.to_string()
    } else {
      log::info!("No '{}' engine build for {}/{}, falling back to '{}'", own, arch, edition, GENERIC_DISTRO);
      GENERIC_DISTRO.to_string()
    }
  });
  let mut selection = EngineSelection {
    distro: distro.clone(),
    emulated: arch != target.arch,
    ..Default::default()
  };
  for a in candidates.into_iter().filter(|a| a.distro == distro) {
    if a.symbols {
      selection.symbols.push(a);
    } else {
      selection.engine.push(a);
    }
  }
  selection
}

// ---------------------------------------------------------------------------
// Engine dir state (.gw_engine.json, fixes plan §1.3)
// ---------------------------------------------------------------------------

/// What is installed in one engine dir. Written by every engine install /
/// symbols change; the config only records the player's choice
/// (`engine_edition`) and the target version (`engine_pin`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EngineDirState {
  /// Engine version (xray-16 release tag) of the binaries in this dir.
  pub version: String,
  pub edition: String,
  pub os: String,
  pub arch: String,
  /// Linux: distro of the extracted build (may be the `generic` fallback).
  #[serde(default)]
  pub distro: Option<String>,
  /// Files extracted from the engine zip ('/'-separated, relative to the dir)
  /// → sha256. Empty for the flat Windows `bin/` (the game manifest owns it).
  #[serde(default)]
  pub files: BTreeMap<String, String>,
  /// Exact entries extracted from the symbols zip (relative, '/'-separated).
  /// Non-empty ⇔ symbols are installed.
  #[serde(default)]
  pub symbols: Vec<String>,
  /// Addons API version of the build (`EngineIndex::api_version` of the
  /// index when the engine was installed; K1, 11-catalog-distribution.md §6).
  /// None = unknown (a flat `bin/` written without the index, a local build).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub api_version: Option<String>,
}

impl EngineDirState {
  /// Empty state for `version`/`edition` of the current platform.
  pub fn new(version: &str, edition: &str, distro: Option<String>) -> Self {
    let target = EngineTarget::current();
    Self {
      version: version.to_string(),
      edition: edition.to_string(),
      os: target.os.to_string(),
      arch: target.arch.to_string(),
      distro,
      files: BTreeMap::new(),
      symbols: Vec::new(),
      api_version: None,
    }
  }

  pub fn has_symbols(&self) -> bool {
    !self.symbols.is_empty()
  }
}

/// State of the engine dir `dir`; None when missing or unreadable.
pub fn read_engine_state(dir: &Path) -> Option<EngineDirState> {
  let path = dir.join(ENGINE_STATE_FILE);
  let text = std::fs::read_to_string(&path).ok()?;
  match serde_json::from_str(&text) {
    Ok(state) => Some(state),
    Err(e) => {
      log::warn!("Ignoring unreadable engine state {:?}: {}", path, e);
      None
    }
  }
}

/// Write the state of `dir` (tmp file + rename, so a crash never leaves a
/// half-written JSON). Drops the legacy `.gw_engine_version` marker.
pub fn write_engine_state(dir: &Path, state: &EngineDirState) -> Result<()> {
  std::fs::create_dir_all(dir).with_context(|| format!("create engine dir {:?}", dir))?;
  let path = dir.join(ENGINE_STATE_FILE);
  let tmp = dir.join(format!("{}.tmp", ENGINE_STATE_FILE));
  let json = serde_json::to_string_pretty(state).context("serialize engine state")?;
  std::fs::write(&tmp, json).with_context(|| format!("write {:?}", tmp))?;
  std::fs::rename(&tmp, &path).with_context(|| format!("rename {:?} -> {:?}", tmp, path))?;
  let _ = std::fs::remove_file(dir.join(LEGACY_ENGINE_VERSION_MARKER));
  Ok(())
}

/// Relative entry from a state file / zip as a safe path below its dir:
/// no absolute paths, no `..`, no empty names.
pub fn safe_relative_path(rel: &str) -> Option<PathBuf> {
  let path = Path::new(rel);
  if rel.is_empty() || path.is_absolute() {
    return None;
  }
  let mut out = PathBuf::new();
  for c in path.components() {
    match c {
      Component::Normal(n) => out.push(n),
      Component::CurDir => {}
      _ => return None,
    }
  }
  if out.as_os_str().is_empty() { None } else { Some(out) }
}

/// Remove exactly the listed files (relative to `dir`, as recorded in
/// `EngineDirState::symbols`) and prune the dirs they leave empty, never
/// going above `dir`. Unsafe entries are skipped, missing ones ignored.
/// Returns how many files were removed.
pub fn delete_listed_files(dir: &Path, entries: &[String]) -> std::io::Result<u32> {
  let mut removed = 0u32;
  for rel in entries {
    let Some(rel_path) = safe_relative_path(rel) else {
      log::warn!("Skipping unsafe engine entry '{}' in {:?}", rel, dir);
      continue;
    };
    let path = dir.join(&rel_path);
    // symlink_metadata: a listed symlink is removed itself, never followed.
    match std::fs::symlink_metadata(&path) {
      Ok(meta) if !meta.is_dir() => {
        std::fs::remove_file(&path)?;
        removed += 1;
      }
      Ok(_) => continue,
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
      Err(e) => return Err(e),
    }
    // Prune empty parents (e.g. `Foo.dSYM/Contents/DWARF`) up to `dir`.
    let mut parent = rel_path.parent();
    while let Some(p) = parent.filter(|p| !p.as_os_str().is_empty()) {
      if std::fs::remove_dir(dir.join(p)).is_err() {
        break;
      }
      parent = p.parent();
    }
  }
  Ok(removed)
}

/// Total size of the regular files below `dir` (0 when missing). Symlinks are
/// not followed.
pub fn dir_size(dir: &Path) -> u64 {
  walkdir::WalkDir::new(dir)
    .into_iter()
    .filter_map(|e| e.ok())
    .filter(|e| e.file_type().is_file())
    .filter_map(|e| e.metadata().ok())
    .map(|m| m.len())
    .sum()
}

// ---------------------------------------------------------------------------
// Engine exe lookup (fixes plan §1.5)
// ---------------------------------------------------------------------------

/// True when the file name of `exe_path` is one of the known Stalker launcher
/// stubs (Stalker-CoC.exe / Stalker-CoP.exe / Stalker-CS.exe / Stalker.exe).
/// The stubs are never launched — see `handlers::process::resolve_launch_target`.
pub fn is_stalker_launcher_stub(exe_path: &str) -> bool {
  let Some(file_name) = Path::new(exe_path).file_name().and_then(|n| n.to_str()) else {
    return false;
  };
  STALKER_LAUNCHER_STEMS.iter().any(|stem| {
    if cfg!(windows) {
      file_name.eq_ignore_ascii_case(&format!("{stem}.exe"))
    } else {
      file_name.eq_ignore_ascii_case(stem)
    }
  })
}

/// Where `find_engine_exe` found the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineExeSource {
  /// Manual `engine_path` + `fsgame_path` (not checked for existence: a
  /// missing manual engine must fail the launch, not silently run another).
  Manual,
  /// The preferred edition's engine dir (flat `bin/` for Windows + release).
  Edition(&'static str),
  /// `exe_path` of the release manifest.
  ManifestExe,
  /// Legacy flat `bin/<game_exe()>`.
  FlatBin,
  /// Another edition dir of this platform (the preferred one is missing).
  OtherEdition(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineExe {
  pub exe: PathBuf,
  /// Working directory for the launch.
  pub cwd: PathBuf,
  pub source: EngineExeSource,
}

/// Find the engine binary of an install (fixes plan §1.5). Order:
/// manual `engine_path`+`fsgame_path` → preferred edition dir
/// (`version.engine_edition`, default release; flat `bin/` for Windows +
/// release) → manifest `exe_path` (Stalker stubs ignored) → flat
/// `bin/<game_exe()>` → any other edition dir of this platform (warned).
/// `version = None` = no preference (detection only, see `has_game_exe`).
pub fn find_engine_exe(install: &Path, version: Option<&Version>) -> Option<EngineExe> {
  let found = |exe: PathBuf, source: EngineExeSource| EngineExe {
    exe,
    cwd: install.to_path_buf(),
    source,
  };

  if let Some((engine, fsgame)) = version.and_then(|v| v.engine_path.as_deref().zip(v.fsgame_path.as_deref())) {
    if !engine.is_empty() && !fsgame.is_empty() {
      let cwd = Path::new(fsgame)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| install.to_path_buf());
      return Some(EngineExe {
        exe: PathBuf::from(engine),
        cwd,
        source: EngineExeSource::Manual,
      });
    }
  }

  let exe_name = game_exe();
  let edition = edition_or_default(version.and_then(|v| v.engine_edition.as_deref()));
  let preferred = engine_dir_for(install, edition).join(&exe_name);
  if preferred.is_file() {
    return Some(found(preferred, EngineExeSource::Edition(edition)));
  }

  if let Some(exe_rel) = version.and_then(|v| v.exe_path.as_deref()).filter(|p| !p.is_empty()) {
    if is_stalker_launcher_stub(exe_rel) {
      log::info!("engine exe: exe_path {:?} is a Stalker launcher stub, ignored", exe_rel);
    } else {
      let candidate = install.join(exe_rel);
      if candidate.is_file() {
        return Some(found(candidate, EngineExeSource::ManifestExe));
      }
      log::warn!("engine exe: exe_path set but not found: {:?}", candidate);
    }
  }

  let flat = install.join(crate::consts::BIN_DIR).join(&exe_name);
  if flat.is_file() {
    return Some(found(flat, EngineExeSource::FlatBin));
  }

  for other in ENGINE_EDITIONS.iter().copied().filter(|e| *e != edition) {
    let candidate = engine_dir_for(install, other).join(&exe_name);
    if candidate.is_file() {
      log::warn!(
        "engine exe: edition '{}' is missing in {:?}, using '{}' instead",
        edition,
        install,
        other
      );
      return Some(found(candidate, EngineExeSource::OtherEdition(other)));
    }
  }
  None
}

/// True when the folder contains a runnable engine (same lookup as the
/// launch, without a preferred edition).
pub fn has_game_exe(install: &Path) -> bool {
  find_engine_exe(install, None).is_some()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("gw-engine-utils-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
  }

  fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
  }

  #[test]
  fn edition_normalization_accepts_ci_and_ui_forms() {
    assert_eq!(normalize_edition("release"), Some("release"));
    assert_eq!(normalize_edition("Debug"), Some("debug"));
    assert_eq!(normalize_edition("Mixed"), Some("mixed"));
    assert_eq!(normalize_edition("Release Master Gold"), Some("mastergold"));
    assert_eq!(normalize_edition("ReleaseMasterGold"), Some("mastergold"));
    assert_eq!(normalize_edition("mastergold"), Some("mastergold"));
    assert_eq!(normalize_edition("nightly"), None);
    assert_eq!(normalize_edition(""), None);
    assert_eq!(edition_or_default(None), "release");
    assert_eq!(edition_or_default(Some("garbage")), "release");
    assert_eq!(edition_or_default(Some("Debug")), "debug");
  }

  #[test]
  fn linux_distro_detection_follows_os_release() {
    // Debian-family → ubuntu build.
    let mint = "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
    assert_eq!(detect_linux_distro(mint), "ubuntu");
    let debian = "ID=debian\n";
    assert_eq!(detect_linux_distro(debian), "ubuntu");
    // RHEL-family → fedora build.
    let rocky = "ID=rocky\nID_LIKE=\"rhel centos fedora\"\n";
    assert_eq!(detect_linux_distro(rocky), "fedora");
    // musl.
    let alpine = "ID=alpine\n";
    assert_eq!(detect_linux_distro(alpine), "alpine");
    // Unknown → generic static fallback build.
    let arch = "ID=arch\nID_LIKE=arch\n";
    assert_eq!(detect_linux_distro(arch), "generic");
    assert_eq!(detect_linux_distro(""), "generic");
  }

  #[test]
  fn linux_distro_detection_compares_whole_tokens() {
    // Substrings of a known id must not match (`pop` in `popcorn`,
    // `rhel` in `rhelix`, `alpine` in `alpinelike`).
    assert_eq!(detect_linux_distro("ID=popcorn\n"), "generic");
    assert_eq!(detect_linux_distro("ID=foo\nID_LIKE=\"rhelix\"\n"), "generic");
    assert_eq!(detect_linux_distro("ID=alpinelike\n"), "generic");
    // Single-quoted values and other keys are handled.
    assert_eq!(detect_linux_distro("NAME=\"Pop!_OS\"\nID='pop'\n"), "ubuntu");
    assert_eq!(detect_linux_distro("VERSION_ID=\"debian\"\nID=void\n"), "generic");
  }

  #[test]
  fn target_naming_matches_the_plan() {
    let linux = EngineTarget { os: "linux", distro: Some("ubuntu"), arch: "amd64" };
    assert_eq!(linux.dir_name("release"), "linux_amd64_release");
    assert_eq!(linux.dir_rel("debug"), "bin/linux_amd64_debug");
    assert_eq!(linux.engine_dir_rel("release"), "bin/linux_amd64_release");
    assert!(!linux.is_flat_edition("release"));

    let win = EngineTarget { os: "windows", distro: None, arch: "amd64" };
    assert_eq!(win.dir_name("debug"), "windows_amd64_debug");
    // Windows + release is always the flat `bin/` (fixes plan §1.1).
    assert!(win.is_flat_edition("release"));
    assert_eq!(win.engine_dir_rel("release"), "bin");
    assert_eq!(win.engine_dir_rel("debug"), "bin/windows_amd64_debug");

    let mac = EngineTarget { os: "macos", distro: None, arch: "arm64" };
    assert_eq!(mac.engine_dir_rel("release"), "bin/macos_arm64_release");
  }

  #[test]
  fn current_target_is_cached() {
    assert_eq!(EngineTarget::current(), EngineTarget::current());
  }

  fn asset(name: &str) -> EngineAsset {
    let id = parse_engine_asset_name(name).unwrap();
    EngineAsset {
      name: name.to_string(),
      size: 1,
      url: format!("https://x/{}", name),
      sha256: None,
      os: id.os,
      distro: id.distro,
      arch: id.arch,
      edition: id.edition.to_string(),
      symbols: id.symbols,
    }
  }

  fn names<'a>(selected: &[&'a EngineAsset]) -> Vec<&'a str> {
    selected.iter().map(|a| a.name.as_str()).collect()
  }

  #[test]
  fn select_engine_assets_matches_platform_and_edition() {
    let linux = EngineTarget { os: "linux", distro: Some("ubuntu"), arch: "amd64" };
    let assets = vec![
      asset("engine-linux-ubuntu-amd64-release.zip"),
      asset("engine-linux-ubuntu-amd64-debug.zip"),
      asset("symbols-linux-ubuntu-amd64-debug.zip"),
      asset("engine-linux-ubuntu-arm64-release.zip"),
      asset("engine-windows-amd64-release.zip"),
    ];
    let sel = select_engine_assets(&assets, &linux, "release");
    assert_eq!(names(&sel.engine), ["engine-linux-ubuntu-amd64-release.zip"]);
    assert!(sel.symbols.is_empty());
    assert_eq!(sel.distro.as_deref(), Some("ubuntu"));
    let sel = select_engine_assets(&assets, &linux, "debug");
    assert_eq!(names(&sel.engine), ["engine-linux-ubuntu-amd64-debug.zip"]);
    assert_eq!(names(&sel.symbols), ["symbols-linux-ubuntu-amd64-debug.zip"]);
  }

  #[test]
  fn select_engine_assets_falls_back_to_generic_distro() {
    let fedora = EngineTarget { os: "linux", distro: Some("fedora"), arch: "amd64" };
    let assets = vec![
      asset("engine-linux-ubuntu-amd64-release.zip"),
      asset("engine-linux-generic-amd64-release.zip"),
      asset("symbols-linux-generic-amd64-release.zip"),
      asset("engine-linux-fedora-amd64-debug.zip"),
      asset("engine-linux-generic-amd64-debug.zip"),
    ];
    // No fedora release build → generic, symbols from the same build.
    let sel = select_engine_assets(&assets, &fedora, "release");
    assert_eq!(names(&sel.engine), ["engine-linux-generic-amd64-release.zip"]);
    assert_eq!(names(&sel.symbols), ["symbols-linux-generic-amd64-release.zip"]);
    assert_eq!(sel.distro.as_deref(), Some("generic"));
    // The exact distro wins when it exists.
    let sel = select_engine_assets(&assets, &fedora, "debug");
    assert_eq!(names(&sel.engine), ["engine-linux-fedora-amd64-debug.zip"]);
    assert_eq!(sel.distro.as_deref(), Some("fedora"));
    // Nothing at all for the edition → empty selection.
    let sel = select_engine_assets(&assets, &fedora, "mixed");
    assert!(sel.engine.is_empty() && sel.symbols.is_empty());
  }

  #[test]
  fn select_engine_assets_on_windows_returns_both_kinds() {
    let win = EngineTarget { os: "windows", distro: None, arch: "amd64" };
    let assets = vec![
      asset("engine-windows-amd64-release.zip"),
      asset("symbols-windows-amd64-release.zip"),
      asset("engine-windows-amd64-debug.zip"),
      asset("engine-linux-generic-amd64-debug.zip"),
    ];
    // Selection is purely what is published; skipping the release engine
    // zip (flat `bin/`) is the caller's decision.
    let sel = select_engine_assets(&assets, &win, "release");
    assert_eq!(names(&sel.engine), ["engine-windows-amd64-release.zip"]);
    assert_eq!(names(&sel.symbols), ["symbols-windows-amd64-release.zip"]);
    assert_eq!(sel.distro, None);
    let sel = select_engine_assets(&assets, &win, "debug");
    assert_eq!(names(&sel.engine), ["engine-windows-amd64-debug.zip"]);
  }

  #[test]
  fn parse_engine_asset_name_accepts_canonical_forms() {
    // 3-token body: os-arch-edition (no distro on Windows/macOS).
    let id = parse_engine_asset_name("engine-windows-amd64-release.zip").unwrap();
    assert_eq!(id.os, "windows");
    assert_eq!(id.distro, None);
    assert_eq!(id.arch, "amd64");
    assert_eq!(id.edition, "release");
    assert!(!id.symbols);

    // 4-token Linux body: os-distro-arch-edition.
    let id = parse_engine_asset_name("engine-linux-ubuntu-amd64-mastergold.zip").unwrap();
    assert_eq!(id.os, "linux");
    assert_eq!(id.distro.as_deref(), Some("ubuntu"));
    assert_eq!(id.edition, "mastergold");

    // Symbols prefix.
    let id = parse_engine_asset_name("symbols-linux-generic-arm64-debug.zip").unwrap();
    assert!(id.symbols);
    assert_eq!(id.distro.as_deref(), Some("generic"));
    assert_eq!(id.arch, "arm64");

    // Edition token normalizes (`ReleaseMasterGold` → `mastergold`).
    let id = parse_engine_asset_name("symbols-windows-amd64-ReleaseMasterGold.zip").unwrap();
    assert_eq!(id.edition, "mastergold");

    // CI arch spellings map to the launcher's `amd64`/`arm64`.
    let id = parse_engine_asset_name("engine-linux-fedora-x86_64-Release.zip").unwrap();
    assert_eq!(id.arch, "amd64");
    assert_eq!(parse_engine_asset_name("engine-windows-x64-debug.zip").unwrap().arch, "amd64");
    assert_eq!(parse_engine_asset_name("engine-macos-aarch64-mixed.zip").unwrap().arch, "arm64");
  }

  #[test]
  fn parse_engine_asset_name_rejects_unknown_forms() {
    // Not a .zip.
    assert_eq!(parse_engine_asset_name("engine-linux-ubuntu-amd64-release.7z"), None);
    assert_eq!(parse_engine_asset_name("engine-windows-amd64-release.tar.gz"), None);
    // Missing / wrong prefix.
    assert_eq!(parse_engine_asset_name("windows-amd64-release.zip"), None);
    assert_eq!(parse_engine_asset_name("data0.zip"), None);
    // Wrong token count (2 and 5 body tokens).
    assert_eq!(parse_engine_asset_name("engine-windows-amd64.zip"), None);
    assert_eq!(parse_engine_asset_name("engine-windows-win-amd64-x64-release.zip"), None);
    // Distro token is valid on Linux builds only — and required there.
    assert_eq!(parse_engine_asset_name("engine-windows-ubuntu-amd64-release.zip"), None);
    assert_eq!(parse_engine_asset_name("symbols-macos-alpine-arm64-debug.zip"), None);
    assert_eq!(parse_engine_asset_name("engine-linux-amd64-release.zip"), None);
    // Unknown os / distro / arch / edition.
    assert_eq!(parse_engine_asset_name("engine-freebsd-amd64-release.zip"), None);
    assert_eq!(parse_engine_asset_name("engine-linux-arch-amd64-release.zip"), None);
    assert_eq!(parse_engine_asset_name("engine-windows-riscv64-release.zip"), None);
    assert_eq!(parse_engine_asset_name("engine-windows-amd64-nightly.zip"), None);
    // Empty tokens.
    assert_eq!(parse_engine_asset_name("engine--amd64-release.zip"), None);
    assert_eq!(parse_engine_asset_name("engine-windows-amd64-.zip"), None);
  }

  #[test]
  fn engine_state_roundtrip_and_legacy_marker_cleanup() {
    let root = temp_root("state");
    assert_eq!(read_engine_state(&root), None);
    std::fs::write(root.join(LEGACY_ENGINE_VERSION_MARKER), "1.0").unwrap();

    let mut state = EngineDirState::new("1.2.3", "debug", Some("ubuntu".into()));
    state.files.insert("xr_3da".into(), "ab".into());
    state.symbols.push("xr_3da.debug".into());
    write_engine_state(&root, &state).unwrap();
    assert_eq!(read_engine_state(&root), Some(state));
    assert!(!root.join(LEGACY_ENGINE_VERSION_MARKER).exists());

    // A broken file reads as "no state".
    std::fs::write(root.join(ENGINE_STATE_FILE), "{").unwrap();
    assert_eq!(read_engine_state(&root), None);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn delete_listed_files_removes_exactly_the_list() {
    let root = temp_root("symbols");
    let dir = root.join("bin");
    // Flat Windows `bin/`: mod `.pdb`, edition dirs and binaries must survive.
    touch(&dir.join("xrEngine.exe"));
    touch(&dir.join("mod_plugin.pdb"));
    touch(&dir.join("windows_amd64_debug").join("xrCore.pdb"));
    touch(&dir.join("xrCore.pdb"));
    touch(&dir.join("Foo.dSYM").join("Contents").join("DWARF").join("Foo"));
    touch(&dir.join("Foo.dSYM").join("Contents").join("Info.plist"));
    touch(&root.join("outside.pdb"));

    let list = vec![
      "xrCore.pdb".to_string(),
      "Foo.dSYM/Contents/DWARF/Foo".to_string(),
      "Foo.dSYM/Contents/Info.plist".to_string(),
      "missing.pdb".to_string(),
      "../outside.pdb".to_string(),
      "/abs.pdb".to_string(),
    ];
    assert_eq!(delete_listed_files(&dir, &list).unwrap(), 3);

    assert!(!dir.join("xrCore.pdb").exists());
    // The emptied bundle is pruned entirely, `dir` itself stays.
    assert!(!dir.join("Foo.dSYM").exists());
    assert!(dir.is_dir());
    assert!(dir.join("xrEngine.exe").exists());
    assert!(dir.join("mod_plugin.pdb").exists());
    assert!(dir.join("windows_amd64_debug").join("xrCore.pdb").exists());
    assert!(root.join("outside.pdb").exists());
    let _ = std::fs::remove_dir_all(&root);
  }

  fn version(edition: Option<&str>, exe_path: Option<&str>) -> Version {
    Version {
      id: 0,
      name: String::new(),
      path: String::new(),
      installed_path: String::new(),
      engine_path: None,
      fsgame_path: None,
      userltx_path: None,
      exe_path: exe_path.map(str::to_string),
      download_path: String::new(),
      installed_updates: vec![],
      is_local: true,
      engine_edition: edition.map(str::to_string),
      engine_pin: None,
      manifest: None,
      ..Default::default()
    }
  }

  #[test]
  fn find_engine_exe_follows_the_plan_order() {
    let root = temp_root("find");
    let exe = game_exe();
    let target = EngineTarget::current();
    // Not the flat dir on any OS: `debug` is always an edition dir.
    let debug_exe = root.join(target.dir_rel("debug")).join(&exe);
    let mixed_exe = root.join(target.dir_rel("mixed")).join(&exe);
    let flat_exe = root.join("bin").join(&exe);
    let manifest_exe = root.join("custom").join(&exe);

    // Nothing on disk.
    assert_eq!(find_engine_exe(&root, None), None);
    assert!(!has_game_exe(&root));

    // Only another edition dir → used as the last resort.
    touch(&mixed_exe);
    let found = find_engine_exe(&root, Some(&version(Some("debug"), None))).unwrap();
    assert_eq!(found.source, EngineExeSource::OtherEdition("mixed"));
    assert!(has_game_exe(&root));

    // Flat `bin/` beats other edition dirs.
    touch(&flat_exe);
    let found = find_engine_exe(&root, Some(&version(Some("debug"), None))).unwrap();
    assert_eq!(found.exe, flat_exe);

    // Manifest exe_path beats flat `bin/`; a Stalker stub is ignored.
    touch(&manifest_exe);
    let rel = format!("custom/{}", exe);
    let found = find_engine_exe(&root, Some(&version(Some("debug"), Some(&rel)))).unwrap();
    assert_eq!(found.source, EngineExeSource::ManifestExe);
    let found = find_engine_exe(&root, Some(&version(Some("debug"), Some("Stalker-CoC.exe")))).unwrap();
    assert_eq!(found.exe, flat_exe);

    // The preferred edition dir beats exe_path.
    touch(&debug_exe);
    let found = find_engine_exe(&root, Some(&version(Some("debug"), Some(&rel)))).unwrap();
    assert_eq!(found.exe, debug_exe);
    assert_eq!(found.source, EngineExeSource::Edition("debug"));
    assert_eq!(found.cwd, root);

    // Manual engine_path + fsgame_path beats everything (no existence check).
    let mut manual = version(Some("debug"), Some(&rel));
    manual.engine_path = Some("C:/engine/xrEngine.exe".into());
    manual.fsgame_path = Some("C:/game/fsgame.ltx".into());
    let found = find_engine_exe(&root, Some(&manual)).unwrap();
    assert_eq!(found.source, EngineExeSource::Manual);
    assert_eq!(found.exe, PathBuf::from("C:/engine/xrEngine.exe"));
    assert_eq!(found.cwd, PathBuf::from("C:/game"));

    let _ = std::fs::remove_dir_all(&root);
  }

  /// The engine of an architecture is taken when it is published; when it is
  /// not, the emulated x86_64 engine is used where the OS can run it (Windows
  /// on ARM, macOS on Apple Silicon). Linux arm64 has no such fallback.
  #[test]
  fn select_engine_assets_falls_back_to_the_emulated_arch() {
    let assets = vec![
      asset("engine-windows-amd64-release.zip"),
      asset("engine-macos-amd64-release.zip"),
      asset("engine-macos-arm64-mixed.zip"),
      asset("engine-linux-generic-amd64-release.zip"),
      asset("engine-linux-generic-arm64-release.zip"),
    ];
    // Windows on ARM: no arm64 engine is published, the x86_64 one is used.
    let win_arm = EngineTarget { os: "windows", distro: None, arch: "arm64" };
    let sel = select_engine_assets(&assets, &win_arm, "release");
    assert_eq!(names(&sel.engine), ["engine-windows-amd64-release.zip"]);
    assert!(sel.emulated);
    // A published arm64 engine wins over the emulated one.
    let mac_arm = EngineTarget { os: "macos", distro: None, arch: "arm64" };
    let sel = select_engine_assets(&assets, &mac_arm, "mixed");
    assert_eq!(names(&sel.engine), ["engine-macos-arm64-mixed.zip"]);
    assert!(!sel.emulated);
    // The arm64 macOS engine is missing for `release`: the x86_64 build (Rosetta) is used.
    let sel = select_engine_assets(&assets, &mac_arm, "release");
    assert_eq!(names(&sel.engine), ["engine-macos-amd64-release.zip"]);
    assert!(sel.emulated);
    // Linux arm64 runs the native build and never falls back to x86_64.
    let lin_arm = EngineTarget { os: "linux", distro: Some("ubuntu"), arch: "arm64" };
    let sel = select_engine_assets(&assets, &lin_arm, "release");
    assert_eq!(names(&sel.engine), ["engine-linux-generic-arm64-release.zip"]);
    assert!(!sel.emulated);
    let no_arm = vec![asset("engine-linux-ubuntu-amd64-release.zip")];
    let sel = select_engine_assets(&no_arm, &lin_arm, "release");
    assert!(sel.engine.is_empty());
    assert!(!sel.emulated);
  }
}
