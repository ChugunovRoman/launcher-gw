//! Engine build detection (plans/launcher/engine-distribution-fixes-plan.md §1.2).
//!
//! `xrCore` embeds the full commit SHA it was built from
//! (`GIT_INFO_CURRENT_COMMIT`, `xray-16/src/xrCore/.GitInfo.cmd`; Linux:
//! `XRAY_GIT_SHA`) as a plain ASCII string. The engine version is the xray-16
//! tag whose commit is that SHA; "published" means the `engine_1` repo of the
//! game release on the current provider has a release with that tag.
//!
//! Used by the `detect_engine_version` command (the frontend pre-fills the
//! pin field) and by the patch upload / release pack as a fallback when no
//! pin was passed (`decide_engine_pin`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::handlers::engine_publish::{github_get_json, is_safe_version, xray16_api_url};
use crate::providers::ApiProvider::ApiProvider;
use crate::service::main::Service;

/// Engine core library, relative to the source root: the file names inside the
/// engine zips of xray-16 — Windows `xrCore.dll`, Linux `xrCore.so`, macOS
/// `xrCore.dylib`. `libxrCore.so` is kept last as a legacy alias.
pub(crate) const ENGINE_CORE_FILES: &[&str] = &[
  "bin/xrCore.dll",
  "bin/xrCore.so",
  "bin/xrCore.dylib",
  "bin/libxrCore.so",
];

/// Length of a full git commit SHA in hex.
const SHA_HEX_LEN: usize = 40;

/// Page size / page cap of the xray-16 tag listing.
const TAGS_PER_PAGE: usize = 100;
const TAGS_MAX_PAGES: u32 = 30;
/// In-memory lifetime of the tag listing (anonymous GitHub API: 60 req/h).
/// A miss always re-reads the listing, so a tag pushed a minute ago is found.
const TAGS_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

/// Error codes (the frontend translates them).
pub(crate) const ERR_ENGINE_BINARY_NOT_FOUND: &str = "ENGINE_BINARY_NOT_FOUND";
pub(crate) const ERR_ENGINE_VERSION_INVALID: &str = "ENGINE_VERSION_INVALID";

/// Warning codes of the patch upload / release pack (the frontend translates them).
/// The detected build is not published in `engine_1` yet.
pub(crate) const WARN_ENGINE_NOT_PUBLISHED: &str = "ENGINE_NOT_PUBLISHED";
/// `xrCore` is not built from an xray-16 tag (no tag with its commit).
pub(crate) const WARN_ENGINE_NOT_RELEASE_BUILD: &str = "ENGINE_NOT_RELEASE_BUILD";
/// The pin passed by hand differs from the detected build.
pub(crate) const WARN_ENGINE_PIN_MISMATCH: &str = "ENGINE_PIN_MISMATCH";
/// Engine binaries are touched, but there is no `xrCore` to detect from and no pin.
pub(crate) const WARN_ENGINE_PIN_MISSING: &str = "ENGINE_PIN_MISSING";
/// Detection itself failed (network, GitHub rate limit, ...).
pub(crate) const WARN_ENGINE_DETECT_FAILED: &str = "ENGINE_DETECT_FAILED";

/// Result of `detect_engine_version` (contract §2).
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct EngineDetection {
  /// Commit SHA found in `xrCore` (the tag's commit when a tag matched).
  pub commit: Option<String>,
  /// xray-16 tag of that commit.
  pub version: Option<String>,
  /// `engine_1` of the release has a release with tag `version`.
  pub published: bool,
  /// `published` was really checked (a release name was given and the
  /// provider answered). Not part of the contract.
  #[serde(skip)]
  pub published_checked: bool,
}

/// What the detection step of a patch upload / release pack came to.
#[derive(Debug, Clone)]
pub(crate) enum DetectOutcome {
  /// No engine binaries in the patch: nothing to detect.
  NotNeeded,
  /// Engine binaries are touched, but no `xrCore` was found to read.
  NoCore,
  Detected(EngineDetection),
  /// Detection failed (message).
  Failed(String),
}

/// Non-fatal issue of the pin decision.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct EngineWarning {
  pub code: &'static str,
  pub message: String,
}

/// `xrCore` of an engine under `source` (see `ENGINE_CORE_FILES`: Windows
/// `bin/xrCore.dll`, Linux `bin/xrCore.so`, macOS `bin/xrCore.dylib`).
pub(crate) fn find_engine_core(source: &Path) -> Option<PathBuf> {
  ENGINE_CORE_FILES.iter().map(|rel| source.join(rel)).find(|p| p.is_file())
}

/// True when `rel` (relative to the game root, any separator) is an engine
/// binary of the flat `bin/`: `bin/<name>.dll|.exe|.so|.dylib` or the engine
/// executable of Linux/macOS `bin/xr_3da` (the edition dirs
/// `bin/<os>_<arch>_<edition>/` are not shipped in game archives).
pub(crate) fn is_engine_binary_path(rel: &str) -> bool {
  let rel = rel.replace('\\', "/");
  let Some(name) = rel.strip_prefix("bin/") else {
    return false;
  };
  if name.contains('/') {
    return false;
  }
  let lower = name.to_ascii_lowercase();
  lower.ends_with(".dll")
    || lower.ends_with(".exe")
    || lower.ends_with(".so")
    || lower.ends_with(".dylib")
    || lower == "xr_3da"
}

/// True when `<root>/bin/` holds an engine binary (`is_engine_binary_path`).
pub(crate) fn has_engine_binaries(root: &Path) -> bool {
  let Ok(entries) = std::fs::read_dir(root.join("bin")) else {
    return false;
  };
  entries
    .flatten()
    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
    .any(|e| is_engine_binary_path(&format!("bin/{}", e.file_name().to_string_lossy())))
}

/// Every standalone run of exactly 40 lowercase hex chars in `bytes` (git
/// prints SHAs lowercase), in order of appearance, without duplicates.
pub(crate) fn sha_candidates(bytes: &[u8]) -> Vec<String> {
  let is_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
  let mut out: Vec<String> = Vec::new();
  let mut i = 0;
  while i < bytes.len() {
    if !is_hex(bytes[i]) {
      i += 1;
      continue;
    }
    let start = i;
    while i < bytes.len() && is_hex(bytes[i]) {
      i += 1;
    }
    if i - start == SHA_HEX_LEN {
      // Only ASCII hex in the run: from_utf8 cannot fail.
      let sha = String::from_utf8_lossy(&bytes[start..i]).into_owned();
      if !out.contains(&sha) {
        out.push(sha);
      }
    }
  }
  out
}

/// One entry of `GET /repos/<owner>/xray-16/tags`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct XrayTag {
  pub name: String,
  pub commit: XrayTagCommit,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct XrayTagCommit {
  pub sha: String,
}

/// First tag (listing order = newest first) whose commit is one of `candidates`.
pub(crate) fn match_tag<'a>(tags: &'a [XrayTag], candidates: &[String]) -> Option<&'a XrayTag> {
  let set: HashSet<String> = candidates.iter().map(|s| s.to_ascii_lowercase()).collect();
  tags.iter().find(|t| set.contains(&t.commit.sha.to_ascii_lowercase()))
}

fn tags_cache() -> &'static StdMutex<Option<(Instant, Vec<XrayTag>)>> {
  static CACHE: std::sync::OnceLock<StdMutex<Option<(Instant, Vec<XrayTag>)>>> = std::sync::OnceLock::new();
  CACHE.get_or_init(|| StdMutex::new(None))
}

/// Every tag of xray-16 (paginated, through the engine publish GitHub client).
async fn fetch_xray16_tags(github: &(dyn ApiProvider + Send + Sync)) -> Result<Vec<XrayTag>> {
  let mut tags: Vec<XrayTag> = Vec::new();
  for page in 1..=TAGS_MAX_PAGES {
    let url = xray16_api_url(&format!("/tags?per_page={}&page={}", TAGS_PER_PAGE, page));
    let chunk: Vec<XrayTag> = github_get_json(github, &url).await.context("list xray-16 tags")?;
    let len = chunk.len();
    tags.extend(chunk);
    if len < TAGS_PER_PAGE {
      return Ok(tags);
    }
  }
  log::warn!("engine detect: xray-16 tag listing hit the page cap ({})", TAGS_MAX_PAGES);
  Ok(tags)
}

/// xray-16 tag of one of `candidates`: the cached listing first, on a miss
/// (or an expired cache) a fresh one.
async fn find_xray16_tag(github: &(dyn ApiProvider + Send + Sync), candidates: &[String]) -> Result<Option<XrayTag>> {
  if candidates.is_empty() {
    return Ok(None);
  }
  {
    let cache = crate::utils::locks::lock(tags_cache());
    if let Some((at, tags)) = cache.as_ref().filter(|(at, _)| at.elapsed() < TAGS_CACHE_TTL) {
      if let Some(tag) = match_tag(tags, candidates) {
        log::debug!("engine detect: tag '{}' from the listing cached {:?} ago", tag.name, at.elapsed());
        return Ok(Some(tag.clone()));
      }
    }
  }
  let tags = fetch_xray16_tags(github).await?;
  let found = match_tag(&tags, candidates).cloned();
  *crate::utils::locks::lock(tags_cache()) = Some((Instant::now(), tags));
  Ok(found)
}

/// True when the `engine_1` repo of the game release `release_name` on the
/// current provider has a release tagged `engine_version`. A release or
/// `engine_1` that does not exist yet is `false`, not an error.
pub(crate) async fn is_engine_published(api: &(dyn ApiProvider + Send + Sync), release_name: &str, engine_version: &str) -> Result<bool> {
  // The engine_1 key is the release group id on GitLab and the release name
  // on GitHub (same as `handlers::engine::resolve_engine_artifacts`).
  let releases = api.get_releases(true).await.context("get_releases")?;
  let Some(release) = releases.iter().find(|r| r.name == release_name || r.path == release_name) else {
    log::info!("engine detect: release '{}' not found at the provider", release_name);
    return Ok(false);
  };
  let engine_key = if api.is_suppot_subgroups() { release.id.to_string() } else { release.name.clone() };
  let repos = api.get_engine_repos_by_name(&engine_key).await.context("get_engine_repos_by_name")?;
  let Some(repo) = repos.first() else {
    log::info!("engine detect: release '{}' has no engine_1 repo", release_name);
    return Ok(false);
  };
  let project_id = if api.is_suppot_subgroups() { repo.id.to_string() } else { repo.name.clone() };
  // Fresh listing: the engine may have been published a minute ago.
  crate::utils::http_cache::invalidate_urls_containing(&format!("{}/releases", &project_id)).await;
  let repo_releases = api.get_repo_releases(&project_id).await.context("get engine repo releases")?;
  Ok(repo_releases.iter().any(|r| r.tag_name == engine_version))
}

/// Detect the engine build of `core` (an `xrCore` file). `release_name` =
/// game release for the `published` check; None/empty skips it.
pub(crate) async fn detect_engine_build(service: &Arc<Mutex<Service>>, core: &Path, release_name: Option<&str>) -> Result<EngineDetection> {
  let path = core.to_path_buf();
  let bytes = tokio::task::spawn_blocking(move || std::fs::read(&path))
    .await
    .context("read task")?
    .with_context(|| format!("read {:?}", core))?;
  let candidates = sha_candidates(&bytes);
  log::info!("engine detect: {} commit candidate(s) in {:?}", candidates.len(), core);

  let mut detection = EngineDetection::default();
  let api_client = service.lock().await.api_client.clone();
  let github = api_client.get_provider(crate::consts::GITHUB_PID)?;
  match find_xray16_tag(github, &candidates).await? {
    Some(tag) => {
      detection.commit = Some(tag.commit.sha.to_ascii_lowercase());
      detection.version = Some(tag.name);
    }
    // For the warning text only: the first SHA-looking string.
    None => detection.commit = candidates.first().cloned(),
  }

  if let (Some(version), Some(release_name)) = (detection.version.as_deref(), release_name.filter(|s| !s.is_empty())) {
    let api = api_client.current_provider()?;
    detection.published = is_engine_published(api, release_name, version).await?;
    detection.published_checked = true;
  }
  log::info!(
    "engine detect: {:?} -> version {:?}, commit {:?}, published {} (checked: {})",
    core,
    detection.version,
    detection.commit,
    detection.published,
    detection.published_checked
  );
  Ok(detection)
}

/// Detection step of a patch upload / release pack: `sources` are searched
/// for `xrCore` in order (patch folder, then the game source folder);
/// `touches_engine` = the payload carries engine binaries.
pub(crate) async fn detect_for_upload(service: &Arc<Mutex<Service>>, sources: &[&Path], touches_engine: bool, release_name: Option<&str>) -> DetectOutcome {
  if !touches_engine {
    return DetectOutcome::NotNeeded;
  }
  let Some(core) = sources.iter().find_map(|s| find_engine_core(s)) else {
    return DetectOutcome::NoCore;
  };
  match detect_engine_build(service, &core, release_name).await {
    Ok(d) => DetectOutcome::Detected(d),
    Err(e) => {
      log::warn!("engine detect of {:?} failed: {:#}", core, e);
      DetectOutcome::Failed(format!("{:#}", e))
    }
  }
}

/// Validate a pin passed by hand: trimmed, None when empty,
/// `ENGINE_VERSION_INVALID` when it cannot be a tag / cache dir name.
pub(crate) fn normalize_manual_pin(pin: Option<&str>) -> Result<Option<String>, &'static str> {
  match pin.map(str::trim).filter(|s| !s.is_empty()) {
    None => Ok(None),
    Some(p) if is_safe_version(p) => Ok(Some(p.to_string())),
    Some(_) => Err(ERR_ENGINE_VERSION_INVALID),
  }
}

/// Engine pin of a patch / release from the pin passed by hand (already
/// `normalize_manual_pin`'ed) and the detection (fixes plan §1.2):
/// - by hand: kept as is; the detection only warns (another build, a
///   non-release build, not published, detection failed);
/// - none: the detected tag (also when not published yet — the warning asks
///   to publish it; the index picks it up after that); no tag → no pin.
///
/// Returns the pin and the warnings, in the order to show them.
pub(crate) fn decide_engine_pin(manual: Option<&str>, detect: &DetectOutcome) -> (Option<String>, Vec<EngineWarning>) {
  let mut warnings: Vec<EngineWarning> = Vec::new();
  let warn = |warnings: &mut Vec<EngineWarning>, code: &'static str, message: String| warnings.push(EngineWarning { code, message });
  let commit_text = |d: &EngineDetection| d.commit.clone().unwrap_or_else(|| "unknown".to_string());

  let detected = match detect {
    DetectOutcome::Detected(d) => Some(d),
    _ => None,
  };
  // A tag name that cannot be a version is treated as no tag.
  let detected_version = detected.and_then(|d| d.version.as_deref()).filter(|v| is_safe_version(v));
  let not_published = |d: &EngineDetection| d.published_checked && !d.published;

  let pin = match manual {
    Some(m) => {
      match (detect, detected_version) {
        (DetectOutcome::Detected(d), Some(v)) if v != m => warn(
          &mut warnings,
          WARN_ENGINE_PIN_MISMATCH,
          format!("Engine pin {} differs from the detected engine build {} (commit {})", m, v, commit_text(d)),
        ),
        (DetectOutcome::Detected(d), Some(v)) if not_published(d) => warn(
          &mut warnings,
          WARN_ENGINE_NOT_PUBLISHED,
          format!("Engine {} is not published in engine_1 of this release: publish the engine first", v),
        ),
        (DetectOutcome::Detected(d), None) => warn(
          &mut warnings,
          WARN_ENGINE_NOT_RELEASE_BUILD,
          format!("The engine is not built from an xray-16 release (commit {}); pin {} is kept as set", commit_text(d), m),
        ),
        (DetectOutcome::Failed(e), _) => warn(&mut warnings, WARN_ENGINE_DETECT_FAILED, format!("Engine build detection failed: {}; pin {} is kept as set", e, m)),
        _ => {}
      }
      Some(m.to_string())
    }
    None => match detect {
      DetectOutcome::NotNeeded => None,
      DetectOutcome::NoCore => {
        warn(
          &mut warnings,
          WARN_ENGINE_PIN_MISSING,
          "Engine binaries (bin/*.dll|exe) are changed, but bin/xrCore.dll was not found to detect the engine build: the engine pin is not set".to_string(),
        );
        None
      }
      DetectOutcome::Failed(e) => {
        warn(
          &mut warnings,
          WARN_ENGINE_DETECT_FAILED,
          format!("Engine binaries are changed, but the engine build detection failed: {}; the engine pin is not set", e),
        );
        None
      }
      DetectOutcome::Detected(d) => match detected_version {
        Some(v) => {
          if not_published(d) {
            warn(
              &mut warnings,
              WARN_ENGINE_NOT_PUBLISHED,
              format!("Engine {} is not published in engine_1 of this release: publish the engine first", v),
            );
          }
          Some(v.to_string())
        }
        None => {
          warn(
            &mut warnings,
            WARN_ENGINE_NOT_RELEASE_BUILD,
            format!("The engine is not built from an xray-16 release (commit {}): the engine pin is not set", commit_text(d)),
          );
          None
        }
      },
    },
  };
  (pin, warnings)
}

/// Detect the engine build of the `xrCore` under `<sourcePath>/bin`
/// (`xrCore.dll` / `xrCore.so` / `xrCore.dylib`, see `ENGINE_CORE_FILES`) and
/// whether it is published in `engine_1` of `releaseName` (contract §2; empty
/// `releaseName` skips that check).
/// Errors: `ENGINE_BINARY_NOT_FOUND`, otherwise the error text.
#[tauri::command]
#[allow(non_snake_case)]
pub async fn detect_engine_version(
  service: tauri::State<'_, Arc<Mutex<Service>>>,
  sourcePath: String,
  releaseName: String,
) -> Result<EngineDetection, String> {
  let Some(core) = find_engine_core(Path::new(&sourcePath)) else {
    return Err(ERR_ENGINE_BINARY_NOT_FOUND.to_string());
  };
  detect_engine_build(service.inner(), &core, Some(releaseName.as_str())).await.map_err(|e| {
    crate::utils::errors::log_full_error(&e);
    format!("{:#}", e)
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const SHA_A: &str = "0123456789abcdef0123456789abcdef01234567";
  const SHA_B: &str = "fedcba9876543210fedcba9876543210fedcba98";

  fn tag(name: &str, sha: &str) -> XrayTag {
    XrayTag { name: name.to_string(), commit: XrayTagCommit { sha: sha.to_string() } }
  }

  fn detection(version: Option<&str>, published: bool, checked: bool) -> DetectOutcome {
    DetectOutcome::Detected(EngineDetection {
      commit: Some(SHA_A.to_string()),
      version: version.map(str::to_string),
      published,
      published_checked: checked,
    })
  }

  #[test]
  fn sha_candidates_finds_standalone_runs_in_binary() {
    let mut bytes: Vec<u8> = vec![0, 1, 2, 0xff];
    bytes.extend_from_slice(b"OpenXRay@");
    bytes.extend_from_slice(SHA_A.as_bytes());
    bytes.push(0);
    // Longer / shorter hex runs and uppercase hex are not SHAs.
    bytes.extend_from_slice(format!("{}0\0", SHA_B).as_bytes());
    bytes.extend_from_slice(&SHA_B.as_bytes()[..39]);
    bytes.push(0);
    bytes.extend_from_slice(SHA_B.to_ascii_uppercase().as_bytes());
    bytes.push(0);
    // Duplicate of the first one.
    bytes.extend_from_slice(SHA_A.as_bytes());
    bytes.push(b'"');
    // At the very end of the buffer.
    bytes.extend_from_slice(SHA_B.as_bytes());
    assert_eq!(sha_candidates(&bytes), vec![SHA_A.to_string(), SHA_B.to_string()]);
    assert!(sha_candidates(b"no sha here").is_empty());
  }

  #[test]
  fn match_tag_picks_the_tag_of_an_embedded_commit() {
    let tags = vec![tag("1.2.0", SHA_B), tag("1.1.0", SHA_A)];
    let bytes = format!("\0commit\0{}\0", SHA_A);
    let found = match_tag(&tags, &sha_candidates(bytes.as_bytes())).map(|t| t.name.as_str());
    assert_eq!(found, Some("1.1.0"));
    assert!(match_tag(&tags, &["0".repeat(40)]).is_none());
    // GitHub answers lowercase, but do not depend on it.
    let upper = vec![tag("1.3.0", &SHA_A.to_ascii_uppercase())];
    assert_eq!(match_tag(&upper, &[SHA_A.to_string()]).map(|t| t.name.as_str()), Some("1.3.0"));
  }

  #[test]
  fn engine_binary_paths() {
    assert!(is_engine_binary_path("bin/xrCore.dll"));
    assert!(is_engine_binary_path("bin\\xr_3da.EXE"));
    assert!(is_engine_binary_path("bin/xrCore.so"));
    assert!(is_engine_binary_path("bin/libxrCore.so"));
    assert!(is_engine_binary_path("bin/xrCore.dylib"));
    // The engine executable of Linux/macOS has no extension.
    assert!(is_engine_binary_path("bin/xr_3da"));
    assert!(!is_engine_binary_path("bin/xrCore.pdb"));
    assert!(!is_engine_binary_path("bin/windows_amd64_debug/xrCore.dll"));
    assert!(!is_engine_binary_path("gamedata/bin/xrCore.dll"));
  }

  /// The core file of every OS the launcher ships for, with the names inside
  /// the engine zips of xray-16 (`xrCore.dll`, `xrCore.so`, `xrCore.dylib`).
  #[test]
  fn engine_core_is_found_on_every_os() {
    let dir = std::env::temp_dir().join(format!("gw_core_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for name in ["xrCore.dll", "xrCore.so", "xrCore.dylib"] {
      let bin = dir.join("bin");
      std::fs::create_dir_all(&bin).unwrap();
      let _ = std::fs::remove_file(bin.join("xrCore.dll"));
      let _ = std::fs::remove_file(bin.join("xrCore.so"));
      let _ = std::fs::remove_file(bin.join("xrCore.dylib"));
      std::fs::write(bin.join(name), b"core").unwrap();
      assert_eq!(find_engine_core(&dir), Some(bin.join(name)), "{}", name);
    }
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn manual_pin_is_validated() {
    assert_eq!(normalize_manual_pin(None), Ok(None));
    assert_eq!(normalize_manual_pin(Some("  ")), Ok(None));
    assert_eq!(normalize_manual_pin(Some(" 1.2.3 ")), Ok(Some("1.2.3".to_string())));
    assert_eq!(normalize_manual_pin(Some("../x")), Err(ERR_ENGINE_VERSION_INVALID));
    assert_eq!(normalize_manual_pin(Some("..")), Err(ERR_ENGINE_VERSION_INVALID));
  }

  fn codes(w: &[EngineWarning]) -> Vec<&'static str> {
    w.iter().map(|w| w.code).collect()
  }

  #[test]
  fn pin_from_detection_when_none_was_passed() {
    let (pin, w) = decide_engine_pin(None, &DetectOutcome::NotNeeded);
    assert_eq!((pin, codes(&w)), (None, vec![]));

    let (pin, w) = decide_engine_pin(None, &detection(Some("1.2"), true, true));
    assert_eq!((pin.as_deref(), codes(&w)), (Some("1.2"), vec![]));

    // Not published: still pinned, with a warning to publish it.
    let (pin, w) = decide_engine_pin(None, &detection(Some("1.2"), false, true));
    assert_eq!((pin.as_deref(), codes(&w)), (Some("1.2"), vec![WARN_ENGINE_NOT_PUBLISHED]));
    // Publication not checked (no release name): no claim either way.
    let (_, w) = decide_engine_pin(None, &detection(Some("1.2"), false, false));
    assert!(w.is_empty());

    let (pin, w) = decide_engine_pin(None, &detection(None, false, false));
    assert_eq!((pin, codes(&w)), (None, vec![WARN_ENGINE_NOT_RELEASE_BUILD]));
    assert!(w[0].message.contains(SHA_A));

    let (pin, w) = decide_engine_pin(None, &DetectOutcome::NoCore);
    assert_eq!((pin, codes(&w)), (None, vec![WARN_ENGINE_PIN_MISSING]));
    let (pin, w) = decide_engine_pin(None, &DetectOutcome::Failed("rate limit".into()));
    assert_eq!((pin, codes(&w)), (None, vec![WARN_ENGINE_DETECT_FAILED]));
  }

  #[test]
  fn manual_pin_wins_and_is_checked_against_detection() {
    let (pin, w) = decide_engine_pin(Some("1.2"), &DetectOutcome::NotNeeded);
    assert_eq!((pin.as_deref(), codes(&w)), (Some("1.2"), vec![]));
    let (pin, w) = decide_engine_pin(Some("1.2"), &detection(Some("1.2"), true, true));
    assert_eq!((pin.as_deref(), codes(&w)), (Some("1.2"), vec![]));
    let (pin, w) = decide_engine_pin(Some("1.1"), &detection(Some("1.2"), true, true));
    assert_eq!((pin.as_deref(), codes(&w)), (Some("1.1"), vec![WARN_ENGINE_PIN_MISMATCH]));
    let (_, w) = decide_engine_pin(Some("1.2"), &detection(Some("1.2"), false, true));
    assert_eq!(codes(&w), vec![WARN_ENGINE_NOT_PUBLISHED]);
    let (pin, w) = decide_engine_pin(Some("1.2"), &detection(None, false, false));
    assert_eq!((pin.as_deref(), codes(&w)), (Some("1.2"), vec![WARN_ENGINE_NOT_RELEASE_BUILD]));
    let (_, w) = decide_engine_pin(Some("1.2"), &DetectOutcome::NoCore);
    assert!(w.is_empty());
  }
}
