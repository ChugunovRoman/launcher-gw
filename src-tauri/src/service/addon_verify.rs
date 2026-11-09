//! "Verify files" (plans/addons_api_support/11-catalog-distribution.md §8.2, §9, stage K7): the files of an addon the
//! launcher installed against its package.
//!
//! - **Full**: the addon of a catalog whose archives are still in `addons-cache` with the sha256 of the marker — every
//!   file of the archives is compared byte by byte with the file on disk (the archive is read, nothing is unpacked).
//! - **Quick**: the list of the marker (`files` of `files/<id>/<ver>.json`, or what the install found) — missing files
//!   and files of another size. An addon from a `.zip` or a copied folder (no archive in the cache), or one whose
//!   archive is gone or damaged.
//! - Files on disk the package does not have are listed (`extra`): the engine mounts them too.
//!
//! The marker, `.gw_merge\` (the launcher's delta) are not files of the package. For an addon of the catalog the delta
//! of the merge is written again from the catalog (15-merge-implementation.md §7.3: "at Verify files and after the
//! recount of `algo` the launcher rewrites `delta.json`"); offline the delta is left as it is.
//!
//! Repair = the install of the same version again (`addons_reinstall`); an addon from a file — install the file again.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::addon_catalog::{self as cat};
use super::addon_install::{
  self as inst, AResult, AddonError, AddonWarning, AddonsContext, CatalogHttp, InstalledAddon, LoadedCatalog, MARKER_FILE, SOURCE_GAME,
  SOURCE_INDEX, DOWNLOAD_SLACK_BYTES, ERR_NOT_INSTALLED, MAX_CATALOG_FILE_BYTES,
};
use super::merge_delta;

/// How the files were compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VerifyMode {
  /// Byte by byte with the archives of the cache.
  Full,
  /// By the list of the marker: present, the same size.
  Quick,
  /// Nothing to compare with: an official addon, a folder of the player, a folder of development.
  None,
}

/// The delta of the merge written again from the catalog.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeltaCheck {
  /// `delta.json` was written (missing or different).
  pub written: bool,
  /// The version has no delta: an old one was removed.
  pub removed: bool,
  /// The catalog could not be reached: the delta is left as it is.
  pub skipped: bool,
  pub warnings: Vec<AddonWarning>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyReport {
  pub id: String,
  pub version: Option<String>,
  /// The marker `source`: `index` | `zip` | `local` | `game`; none — a folder of the player.
  pub source: Option<String>,
  pub mode: VerifyMode,
  /// The archive of the version is not in the cache (only a quick check was possible).
  pub archive_missing: bool,
  /// An archive of the cache did not match the sha256 of the marker: deleted, a quick check was made.
  pub archive_damaged: bool,
  pub checked: u64,
  pub missing: Vec<String>,
  pub modified: Vec<String>,
  /// Files of the folder the package does not have.
  pub extra: Vec<String>,
  pub delta: Option<DeltaCheck>,
  /// The same version can be installed again from its catalog (`addons_reinstall`).
  pub can_reinstall: bool,
}

/// Not files of the package: the marker, the delta of the launcher.
fn is_launcher_file(rel: &str) -> bool {
  let lower = rel.to_ascii_lowercase();
  lower == MARKER_FILE || lower.starts_with(".gw_merge/")
}

/// The key of a relative path: `/`, lower case on Windows (the disk does not tell the case apart there).
fn key_of(rel: &str) -> String {
  let rel = rel.replace('\\', "/");
  if cfg!(windows) {
    rel.to_lowercase()
  } else {
    rel
  }
}

/// The files of the folder (relative, `/`), not the launcher's.
fn files_on_disk(dir: &Path) -> Vec<String> {
  inst::walk_files(dir).into_iter().map(|f| f.path).filter(|p| !is_launcher_file(p)).collect()
}

/// `a` and `b` have the same bytes (`b` is read up to the size of `a` + 1).
fn same_bytes(mut a: impl Read, path: &Path) -> std::io::Result<bool> {
  let mut b = std::fs::File::open(path)?;
  let mut x = vec![0u8; 64 * 1024];
  let mut y = vec![0u8; 64 * 1024];
  loop {
    let n = read_full(&mut a, &mut x)?;
    let m = read_full(&mut b, &mut y[..n.max(1)])?;
    if n != m || x[..n] != y[..m] {
      return Ok(false);
    }
    if n == 0 {
      return Ok(true);
    }
  }
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
  let mut done = 0;
  while done < buf.len() {
    let n = r.read(&mut buf[done..])?;
    if n == 0 {
      break;
    }
    done += n;
  }
  Ok(done)
}

/// Compares the folder with the archives (multi-part: all of them).
fn compare_with_archives(dir: &Path, archives: &[PathBuf], report: &mut VerifyReport) -> Result<(), String> {
  let mut expected: HashSet<String> = HashSet::new();
  for path in archives {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {}", path.display(), e))?;
    for i in 0..zip.len() {
      let entry = zip.by_index(i).map_err(|e| format!("{}: {}", path.display(), e))?;
      let Some(name) = entry.enclosed_name() else { continue };
      let rel = name.to_string_lossy().replace('\\', "/");
      if entry.is_dir() || is_launcher_file(&rel) {
        continue;
      }
      expected.insert(key_of(&rel));
      report.checked += 1;
      let disk = dir.join(&name);
      match std::fs::metadata(&disk) {
        Err(_) => report.missing.push(rel),
        Ok(m) if !m.is_file() || m.len() != entry.size() => report.modified.push(rel),
        Ok(_) => match same_bytes(entry, &disk) {
          Ok(true) => {}
          Ok(false) => report.modified.push(rel),
          Err(e) => {
            log::warn!("addons: verify {:?}: {}", disk, e);
            report.modified.push(rel);
          }
        },
      }
    }
  }
  report.extra = files_on_disk(dir).into_iter().filter(|f| !expected.contains(&key_of(f))).collect();
  Ok(())
}

/// Compares the folder with the list of the marker.
fn compare_with_list(dir: &Path, files: &[cat::PackageFile], report: &mut VerifyReport) {
  let mut expected: HashSet<String> = HashSet::new();
  for f in files.iter().filter(|f| !is_launcher_file(&f.path)) {
    // A path of the list is the text of a catalog: it must stay inside the folder
    let safe = !f.path.is_empty() && !f.path.split(['/', '\\']).any(|p| p.is_empty() || p == "." || p == "..") && !f.path.contains(':');
    if !safe {
      continue;
    }
    expected.insert(key_of(&f.path));
    report.checked += 1;
    match std::fs::metadata(dir.join(f.path.replace('/', std::path::MAIN_SEPARATOR_STR))) {
      Err(_) => report.missing.push(f.path.clone()),
      Ok(m) if !m.is_file() || m.len() != f.size => report.modified.push(f.path.clone()),
      Ok(_) => {}
    }
  }
  report.extra = files_on_disk(dir).into_iter().filter(|f| !expected.contains(&key_of(f))).collect();
}

/// The archives of the marker in the cache, their sha256 checked; `Ok(None)` — one is missing; `Err` — one is
/// damaged (it is deleted: the next install downloads it again).
fn cached_archives(ctx: &AddonsContext, addon: &InstalledAddon) -> Result<Option<Vec<PathBuf>>, ()> {
  let Some(m) = &addon.marker else { return Ok(None) };
  if m.assets.is_empty() {
    return Ok(None);
  }
  let mut out = Vec::new();
  for asset in &m.assets {
    let plain = !asset.name.is_empty() && !asset.name.contains(['/', '\\', ':']) && asset.name != "..";
    if !plain || !cat::is_valid_id(&addon.id) || cat::SemVer::parse(&m.version).is_none() {
      return Ok(None);
    }
    let path = inst::archive_path(ctx, &addon.id, &m.version, &asset.name);
    if !path.is_file() {
      return Ok(None);
    }
    match crate::utils::hash::sha256_file(&path, None, None) {
      Ok(sha) if sha.eq_ignore_ascii_case(&asset.sha256) => out.push(path),
      Ok(sha) => {
        log::warn!("addons: verify: {:?} has sha256 {}, the marker says {}: deleted", path, sha, asset.sha256);
        let _ = std::fs::remove_file(&path);
        return Err(());
      }
      Err(e) => {
        log::warn!("addons: verify: cannot hash {:?}: {:#}", path, e);
        return Ok(None);
      }
    }
  }
  Ok(Some(out))
}

/// The comparison of one installed addon (no network, blocking).
pub fn verify_files(ctx: &AddonsContext, addon: &InstalledAddon) -> VerifyReport {
  let marker = addon.marker.as_ref().filter(|m| m.id == addon.id);
  let mut report = VerifyReport {
    id: addon.id.clone(),
    version: addon.version().map(str::to_string),
    source: addon.marker.as_ref().map(|m| m.source.clone()),
    mode: VerifyMode::None,
    archive_missing: false,
    archive_damaged: false,
    checked: 0,
    missing: Vec::new(),
    modified: Vec::new(),
    extra: Vec::new(),
    delta: None,
    can_reinstall: false,
  };
  let Some(marker) = marker.filter(|m| m.source != SOURCE_GAME && addon.in_addons_dir) else {
    return report;
  };
  if marker.source == SOURCE_INDEX {
    match cached_archives(ctx, addon) {
      Ok(Some(archives)) => match compare_with_archives(&addon.dir, &archives, &mut report) {
        Ok(()) => {
          report.mode = VerifyMode::Full;
          report.missing.sort();
          report.modified.sort();
          report.extra.sort();
          return report;
        }
        Err(e) => {
          log::warn!("addons: verify {}: {} — the list of the marker is used", addon.id, e);
          report = VerifyReport { checked: 0, missing: Vec::new(), modified: Vec::new(), extra: Vec::new(), archive_damaged: true, ..report };
        }
      },
      Ok(None) => report.archive_missing = true,
      Err(()) => report.archive_damaged = true,
    }
  }
  if marker.files.is_empty() {
    return report;
  }
  report.mode = VerifyMode::Quick;
  compare_with_list(&addon.dir, &marker.files, &mut report);
  report.missing.sort();
  report.modified.sort();
  report.extra.sort();
  report
}

/// The delta of the merge of an installed addon of `catalog` written again (15 §7.3). Unlike an install, a file of
/// the catalog that cannot be fetched leaves the delta as it is (`skipped`): offline the check must not take a valid
/// delta away; a file the catalog says is not there (404) or a broken one does as at the install — except a 404 of
/// `<ver>.json` of a version `latest` does not have: that delta stays too (`skipped`, logged).
pub async fn rewrite_delta(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog, addon: &InstalledAddon) -> AResult<DeltaCheck> {
  let Some(version) = addon.version().map(str::to_string) else { return Ok(DeltaCheck { skipped: true, ..Default::default() }) };
  let index = &catalog.index;
  let skipped = |why: String| {
    log::warn!("addons: verify {}: the delta is left as it is: {}", addon.id, why);
    Ok(DeltaCheck { skipped: true, ..Default::default() })
  };
  let version_url = cat::index_file_url(index, &format!("files/{}/{}.json", addon.id, version));
  let version_json = match http.get(&version_url, MAX_CATALOG_FILE_BYTES).await {
    Ok(v) => v,
    Err(e) => return skipped(format!("{}: {:#}", version_url, e)),
  };
  let in_latest = index.find(&addon.id).and_then(|a| a.latest.iter().find(|v| v.v == version));
  let merge_files = in_latest.map(|v| v.merge_files).unwrap_or(0);
  let (merge, recomputed) = match version_json.as_deref().map(merge_delta::merge_reference) {
    Some(Ok(Some(reference))) => {
      let cap = if reference.size > 0 { reference.size.saturating_add(DOWNLOAD_SLACK_BYTES) } else { MAX_CATALOG_FILE_BYTES };
      let url = cat::index_file_url(index, &merge_delta::merge_catalog_path(&addon.id, &reference.file));
      let merge = match http.get(&url, cap).await {
        Ok(m) => m,
        Err(e) => return skipped(format!("{}: {:#}", url, e)),
      };
      let recomputed = if reference.algo != ctx.engine_algo {
        let url = cat::index_file_url(index, &merge_delta::recomputed_catalog_path(&addon.id, &version, &ctx.engine_algo));
        match http.get(&url, cap.max(MAX_CATALOG_FILE_BYTES)).await {
          Ok(r) => r,
          Err(e) => return skipped(format!("{}: {:#}", url, e)),
        }
      } else {
        None
      };
      (merge, recomputed)
    }
    _ => (None, None),
  };
  let version_bytes: Vec<u8> = match version_json {
    Some(bytes) => bytes,
    // A version `latest` does not have (an older one, from the history): a 404 tells nothing of its delta — the
    // catalog may keep only the files of `latest` — so a delta there is not taken away
    None if in_latest.is_none() => return skipped(format!("{}: 404, {} is not in latest of the index", version_url, version)),
    None if merge_files > 0 => Vec::new(),
    None => b"{}".to_vec(),
  };
  let dir = addon.dir.clone();
  let algo = ctx.engine_algo.clone();
  let outcome = tokio::task::spawn_blocking(move || merge_delta::install_delta(&dir, &version_bytes, merge.as_deref(), recomputed.as_deref(), &algo))
    .await
    .map_err(|e| AddonError::new(inst::ERR_IO, e.to_string()))?
    .map_err(AddonError::io)?;
  Ok(DeltaCheck {
    written: outcome.written,
    removed: outcome.removed,
    skipped: false,
    warnings: outcome
      .warnings
      .iter()
      .map(|w| AddonWarning { id: w.id.clone(), addon: addon.id.clone(), detail: w.detail.clone() })
      .collect(),
  })
}

/// `<catalog-cache>\delta_algo.json`: per installed addon of a catalog, the version and the `algo` of the engine its
/// delta was last written again for ([`refresh_stale_deltas`]).
pub const DELTA_ALGO_FILE: &str = "delta_algo.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct DeltaAlgoRecord {
  version: String,
  algo: String,
}

/// The key of an addon in [`DELTA_ALGO_FILE`]: its folder ('/', lower case on Windows), so two installs of the game
/// never share it.
fn delta_algo_key(dir: &Path) -> String {
  let key = dir.to_string_lossy().replace('\\', "/");
  if cfg!(windows) {
    key.to_lowercase()
  } else {
    key
  }
}

fn read_delta_algo_records(path: &Path) -> BTreeMap<String, DeltaAlgoRecord> {
  std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The attempts of this run of the launcher (`<key>|<version>|<algo>`): offline [`refresh_stale_deltas`] is not
/// tried again at every look at the view.
static DELTA_ALGO_TRIED: std::sync::LazyLock<std::sync::Mutex<HashSet<String>>> = std::sync::LazyLock::new(Default::default);

/// The deltas of the installed addons of `catalog` written for another `algo` than the one the engine applies now
/// (`merge_summary.algo` of `addons_report.json`, [`AddonsContext::engine_algo`]) are written again
/// ([`rewrite_delta`]: `<ver>.merge.<algo>.json` of the catalog when it has one; 15-merge-implementation.md §7.3).
/// Once per addon, version and `algo` ([`DELTA_ALGO_FILE`]): a catalog without the recomputed file keeps the old
/// delta, and it is not fetched again until the engine or the addon changes. The catalog unreachable — the delta stays
/// as it is and the attempt is not recorded (tried again at the next start of the launcher). The caller holds the
/// lock of the operations and checks that the game does not run. The ids whose delta was written or removed.
pub async fn refresh_stale_deltas(http: &dyn CatalogHttp, ctx: &AddonsContext, catalog: &LoadedCatalog) -> Vec<String> {
  if ctx.engine_algo.trim().is_empty() {
    return Vec::new();
  }
  // 15 §7.3 п.5: the `algo` the engine wrote into the report of its last start; without one (no report, it cannot be
  // read, an engine before M9) the engine is not known and nothing is rewritten — `engine_algo` then is only the
  // launcher's constant, the fallback of the install
  if ctx.layout.as_ref().is_some_and(|l| super::merge_report::reported_engine_algo(l).is_none()) {
    return Vec::new();
  }
  let record_path = ctx.catalog_cache_dir.join(DELTA_ALGO_FILE);
  let mut records = read_delta_algo_records(&record_path);
  let mut changed_records = false;
  let mut rewritten = Vec::new();
  // Not from a source of its id at another address now (decision 61/1): its files are not taken from there
  for addon in inst::scan(ctx).addons.iter().filter(|a| a.bound_to(catalog)) {
    let (Some(marker), Some(version)) = (addon.marker.as_ref(), addon.version()) else { continue };
    if marker.id != addon.id {
      continue;
    }
    let Some(algo) = merge_delta::installed_delta_algo(&addon.dir) else { continue };
    if algo == ctx.engine_algo {
      continue;
    }
    let key = delta_algo_key(&addon.dir);
    let wanted = DeltaAlgoRecord { version: version.to_string(), algo: ctx.engine_algo.clone() };
    if records.get(&key) == Some(&wanted) {
      continue;
    }
    let attempt = format!("{}|{}|{}", key, wanted.version, wanted.algo);
    if !crate::utils::locks::lock(&DELTA_ALGO_TRIED).insert(attempt) {
      continue;
    }
    log::info!("addons: the delta of {} {} is of {}, the engine applies {}: written again", addon.id, version, algo, ctx.engine_algo);
    match rewrite_delta(http, ctx, catalog, addon).await {
      Ok(check) if check.skipped => {}
      Ok(check) => {
        for w in &check.warnings {
          log::warn!("addons: the delta of {}: {} {}", addon.id, w.id, w.detail);
        }
        if check.written || check.removed {
          rewritten.push(addon.id.clone());
        }
        records.insert(key, wanted);
        changed_records = true;
      }
      Err(e) => log::warn!("addons: the delta of {} is not written again: {}", addon.id, e),
    }
  }
  if changed_records {
    // Only the addons still there
    records.retain(|k, _| Path::new(k).is_dir());
    match serde_json::to_vec_pretty(&records) {
      Ok(bytes) => {
        if let Some(parent) = record_path.parent() {
          let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = crate::configs::atomic_write_bytes(&record_path, &bytes) {
          log::warn!("addons: {:?} not written: {:#}", record_path, e);
        }
      }
      Err(e) => log::warn!("addons: {:?}: {}", record_path, e),
    }
  }
  rewritten
}

/// "Verify files" of `ids` (none — every addon the launcher installed: marker `index`, `zip`, `local`): the comparison
/// of the files, and the delta of an addon of a catalog written again from its own source (`catalogs` — one catalog or
/// the enabled sources, K10). The caller holds the lock of the operations (the delta is written) and checks that the
/// game does not run.
pub async fn verify_addons(http: &dyn CatalogHttp, ctx: &AddonsContext, catalogs: impl inst::Catalogs, ids: Option<&[String]>) -> AResult<Vec<VerifyReport>> {
  let installed = inst::scan(ctx);
  let wanted: Vec<InstalledAddon> = match ids {
    Some(ids) => {
      let mut out = Vec::new();
      for id in ids {
        out.push(installed.find(id).cloned().ok_or_else(|| AddonError::new(ERR_NOT_INSTALLED, id.clone()))?);
      }
      out
    }
    None => installed
      .addons
      .iter()
      .filter(|a| a.in_addons_dir && a.marker.as_ref().is_some_and(|m| m.id == a.id && m.source != SOURCE_GAME))
      .cloned()
      .collect(),
  };
  let mut reports = Vec::new();
  for addon in wanted {
    let task_ctx = ctx.clone();
    let task_addon = addon.clone();
    let mut report = tokio::task::spawn_blocking(move || verify_files(&task_ctx, &task_addon))
      .await
      .map_err(|e| AddonError::new(inst::ERR_IO, e.to_string()))?;
    if let Some(c) = catalogs.of_installed(&addon) {
      report.can_reinstall = c.index.find(&addon.id).is_some_and(|e| e.status == "listed");
      report.delta = Some(rewrite_delta(http, ctx, c, &addon).await?);
    }
    log::info!(
      "addons: verify {}: {:?}, {} checked, {} missing, {} modified, {} extra",
      report.id,
      report.mode,
      report.checked,
      report.missing.len(),
      report.modified.len(),
      report.extra.len()
    );
    reports.push(report);
  }
  Ok(reports)
}
