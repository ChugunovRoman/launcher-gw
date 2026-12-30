use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::ZipArchive;
use crate::service::archive_index::Extraction;

use crate::consts::{UNPACK_EXTRACTED_LOG_LIMIT, UNPACK_SKIPPED_LOG_LIMIT};

pub type NetSpeedCallback = Box<dyn Fn(&str, &str, usize, usize) + Send + Sync>;

/// Files that were written to disk before an error interrupted the extraction.
/// The name list is capped (`UNPACK_EXTRACTED_LOG_LIMIT`) so a 50k-entry
/// archive cannot blow up memory, while `total` still reports the real count.
#[derive(Default)]
struct ExtractedFiles {
  total: usize,
  names: Vec<String>,
}

impl ExtractedFiles {
  fn push(&mut self, name: String) {
    self.total += 1;
    if self.names.len() < UNPACK_EXTRACTED_LOG_LIMIT {
      self.names.push(name);
    }
  }
}

pub struct ServiceUnpacker {
  callback: Arc<NetSpeedCallback>,
}

impl ServiceUnpacker {
  pub fn new<F>(callback: F) -> Self
  where
    F: Fn(&str, &str, usize, usize) + Send + Sync + 'static,
  {
    Self {
      callback: Arc::new(Box::new(callback)),
    }
  }

  /// Extract `file_path` into `extract_to`.
  ///
  /// `skip_mod_files` enables the engine-archive denylist (plan §4.7): engine
  /// artifacts carry only `bin/` binaries, so entries the mod owns or ships
  /// (`fsgame.ltx`, `patches/`, `utils/`, `license*`, `readme*`) are skipped
  /// with a warning. Game zips pass `false` and extract unchanged (the mod
  /// ships its own `fsgame.ltx` into the install root).
  ///
  /// On failure the files already written to disk are listed in the log: the
  /// extraction has no rollback, so that list is the only way to tell what a
  /// half-updated install contains.
  pub fn extract_zip(
    &self,
    release_name: &str,
    file_name: &str,
    file_path: &Path,
    extract_to: &Path,
    skip_mod_files: bool,
  ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let callback = self.callback.clone();
    let mut progress = |done: usize, total: usize| (callback)(release_name, file_name, done, total);
    extract_archive(file_name, file_path, extract_to, skip_mod_files, &mut progress, None, None, None, None)
  }

  pub(crate) fn extract_download(
    &self, release: &str, name: &str, path: &Path, dest: &Path, cancelled: Option<&std::sync::atomic::AtomicBool>, job: Extraction,
  ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut progress = |done, total| (self.callback)(release, name, done, total);
    extract_archive(name, path, dest, false, &mut progress, None, None, cancelled, Some(job))
  }

  /// [`Self::extract_zip`] of an archive the user picked (an addon from a `.zip`): the bytes actually unpacked are
  /// counted while they are written and the extraction stops with an error over `max_bytes` — the sizes the archive
  /// declares are no limit (a zip bomb may lie about them). What was written stays (the caller unpacks into a
  /// staging folder and removes it).
  pub fn extract_zip_capped(
    &self,
    release_name: &str,
    file_name: &str,
    file_path: &Path,
    extract_to: &Path,
    max_bytes: u64,
  ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let callback = self.callback.clone();
    let mut progress = |done: usize, total: usize| (callback)(release_name, file_name, done, total);
    extract_archive(file_name, file_path, extract_to, false, &mut progress, None, Some(max_bytes), None, None)
  }
}

/// Extract `file_path` into `extract_to`, reporting `progress(done, total)`
/// (throttled, see below). `written`, when given, receives the relative
/// '/'-separated path of every file written (engine state bookkeeping).
/// On failure the files already written are logged (no rollback here).
/// `max_bytes`: the cap of the bytes actually unpacked (counted while written).
fn extract_archive(
  file_name: &str,
  file_path: &Path,
  extract_to: &Path,
  skip_mod_files: bool,
  progress: &mut dyn FnMut(usize, usize),
  written: Option<&mut Vec<String>>,
  max_bytes: Option<u64>,
  cancelled: Option<&std::sync::atomic::AtomicBool>,
  job: Option<Extraction>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
  let mut extracted = ExtractedFiles::default();
  let mut job = job;
  let result = extract_archive_inner(file_name, file_path, extract_to, skip_mod_files, progress, written, &mut extracted, max_bytes, cancelled, job.as_mut());

  if let Err(ref e) = result {
    log::error!("Failed to extract {:?} into {:?}: {}", file_path, extract_to, e);
    log_extracted_files(extract_to, &extracted);
  }

  result?;
  if let Some(job) = job {
    job.finish()?;
  }
  Ok(())
}

fn extract_archive_inner(
  file_name: &str,
  file_path: &Path,
  extract_to: &Path,
  skip_mod_files: bool,
  progress: &mut dyn FnMut(usize, usize),
  mut written: Option<&mut Vec<String>>,
  extracted: &mut ExtractedFiles,
  max_bytes: Option<u64>,
  cancelled: Option<&std::sync::atomic::AtomicBool>,
  mut job: Option<&mut Extraction>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
  let file = fs::File::open(file_path)?;
  let mut archive = ZipArchive::new(file)?;

  if !extract_to.exists() {
    fs::create_dir_all(extract_to)?;
  }

  let total_files = archive.len();
  let mut skipped: Vec<String> = Vec::new();
  // The bytes unpacked so far (`max_bytes`)
  let mut unpacked: u64 = 0;

  if total_files == 0 {
    return Err(format!("empty archive: {}", file_name).into());
  }

  // ~2 Hz throttle, same policy as the download progress in `ServiceFiles`:
  // the frontend rebuilds its whole progress state on every event, and a
  // dataN.zip with tens of thousands of entries fired one event per entry,
  // which froze the UI for the length of the extraction. The guaranteed
  // final 100% call still happens below.
  const PROGRESS_EMIT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
  let mut last_emit = std::time::Instant::now();

  for i in 0..total_files {
    if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
      return Err(crate::consts::ERR_USER_CANCELLED.into());
    }
    // Первый вызов — сразу (иначе прогресс стоит на нуле до 500 мс),
    // дальше не чаще PROGRESS_EMIT_INTERVAL.
    if i == 0 || last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
      progress(i, total_files);
      last_emit = std::time::Instant::now();
    }

    let mut file = archive.by_index(i)?;
    if file.is_symlink() || file.name().replace('\\', "/").split('/').any(|part| part == "..") {
      return Err(format!("unsafe archive entry: {}", file.name()).into());
    }

    // Plan §4.7: engine archives must never write over mod-owned files —
    // the mod ships its own `fsgame.ltx`, `patches/` and `utils/` content.
    // Only target-set (engine) zips get this denylist; game zips extract
    // into the install root unchanged.
    let normalized = file.name().replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    if normalized.is_empty() && file.is_dir() {
      continue;
    }
    if crate::service::install::reserved(Path::new(normalized)) {
      return Err(format!("reserved archive entry: {}", file.name()).into());
    }
    if skip_mod_files && is_denied_engine_entry(normalized) {
      let name = file.name().to_string();
      log::warn!("Skipping mod-owned entry '{}' from engine archive '{}'", &name, file_name);
      skipped.push(name);
      continue;
    }

    // Ключевое изменение: получаем путь, который безопасен для системы
    let rel_name: String;
    let outpath = match file.enclosed_name() {
      Some(path) => {
        let path = path.strip_prefix(".").unwrap_or(&path);
        // Validate each path component for Windows-illegal characters and
        // reserved device names (CON, NUL, COM1 …).
        if !is_safe_path(&path) {
          let name = file.name().to_string();
          log::warn!("Skipping archive entry with unsafe path component: {}", &name);
          skipped.push(name);
          continue;
        }
        rel_name = path.to_string_lossy().replace('\\', "/");
        if let Some(job) = job.as_deref_mut() {
          if !job.select(&rel_name, file.is_dir()) {
            continue;
          }
        }
        crate::utils::paths::check_install_path(extract_to, &path)?;
        extract_to.join(path)
      }
      None => return Err(format!("invalid archive entry: {}", file.name()).into()),
    };

    // Используем встроенный метод is_dir() вместо проверки на '/'
    if file.is_dir() {
      fs::create_dir_all(&outpath)?;
    } else {
      // Убеждаемся, что родительская директория существует
      if let Some(p) = outpath.parent() {
        if !p.exists() {
          fs::create_dir_all(p)?;
        }
      }

      // Never truncate an existing game file before decompression and CRC
      // validation succeed. Use a sibling so the final rename is on one volume.
      // The private staging tree has exactly one post-process worker. Its
      // scratch file must be reused after a crash, never published with the
      // game. A legacy or repair destination can contain unrelated files.
      let pending = if cancelled.is_some() && extract_to.file_name().and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix(".gw-stage-")).is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()) {
        let path = extract_to.join(".gw-unpack.tmp");
        if path.try_exists()? {
          fs::remove_file(&path)?;
        }
        path
      } else {
        outpath.with_file_name(format!(".gw-{}.tmp", uuid::Uuid::new_v4()))
      };
      let _cleanup = scopeguard::guard(&pending, |p| { let _ = fs::remove_file(p); });
      let mut outfile = fs::File::create_new(&pending)
        .map_err(|e| format!("Failed to create {:?}: {}", outpath, e))?;

      // Name the file in the error: a bare `?` here reported only "disk full"
      // or "access denied" with no way to tell which entry died.
      let entry_name = file.name().to_string();
      let copied = match max_bytes {
        // One byte over the rest is enough to tell the cap is passed
        Some(cap) => {
          let rest = cap.saturating_sub(unpacked);
          std::io::copy(&mut std::io::Read::take(&mut file, rest.saturating_add(1)), &mut outfile)
        }
        None => match job.as_deref_mut() {
          Some(job) => job.copy(&rel_name, &mut file, &mut outfile),
          None => std::io::copy(&mut file, &mut outfile),
        },
      }
      .map_err(|e| format!("Failed to write {:?} (archive entry '{}'): {}", outpath, entry_name, e))?;
      unpacked = unpacked.saturating_add(copied);
      if let Some(cap) = max_bytes.filter(|cap| unpacked > *cap) {
        return Err(format!("the archive unpacks to more than {} bytes (stopped at '{}')", cap, entry_name).into());
      }

      if copied != file.size() {
        return Err(format!("wrong size for '{}': {} of {} bytes", entry_name, copied, file.size()).into());
      }
      drop(outfile);
      replace_file(&pending, &outpath)?;
      scopeguard::ScopeGuard::into_inner(_cleanup);
      extracted.push(outpath.to_string_lossy().into_owned());
      if let Some(list) = written.as_deref_mut() {
        list.push(rel_name.clone());
      }
    }

    // Установка прав доступа для Unix
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      if let Some(mode) = file.unix_mode() {
        fs::set_permissions(&outpath, fs::Permissions::from_mode(mode & 0o777))?;
      }
    }
  }

  // Skipping is a warning, not a failure. Failing here used to mark the whole
  // install as unsuccessful *after* the archive had already been written to
  // disk (and there is no rollback), so a single mod folder whose name ends
  // with a space made every install of that version fail forever.
  if !skipped.is_empty() {
    log::warn!(
      "Skipped {} archive entries with unsafe names while extracting {:?}: {}{}",
      skipped.len(),
      file_path,
      skipped
        .iter()
        .take(UNPACK_SKIPPED_LOG_LIMIT)
        .cloned()
        .collect::<Vec<_>>()
        .join(", "),
      if skipped.len() > UNPACK_SKIPPED_LOG_LIMIT { ", …" } else { "" }
    );
  }

  if extracted.total == 0 && !skip_mod_files {
    return Err(format!("no usable files in archive: {}", file_name).into());
  }

  // Финальный вызов callback
  progress(total_files, total_files);
  log::info!(
    "Successfully extracted {:?} to {:?} ({} files written, {} skipped)",
    file_path, extract_to, extracted.total, skipped.len()
  );

  Ok(())
}

pub(crate) fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
  #[cfg(windows)]
  let old = fs::symlink_metadata(to).ok().filter(|m| m.is_file() && m.permissions().readonly());
  #[cfg(windows)]
  if let Some(meta) = &old {
    let mut perms = meta.permissions();
    perms.set_readonly(false);
    fs::set_permissions(to, perms)?;
  }
  for attempt in 0..3 {
    match fs::rename(from, to) {
      Ok(()) => return Ok(()),
      Err(e) if attempt < 2 && e.kind() == std::io::ErrorKind::PermissionDenied => {
        std::thread::sleep(std::time::Duration::from_millis(100 * (attempt + 1)));
      }
      Err(e) => {
        #[cfg(windows)]
        if let Some(meta) = old {
          let _ = fs::set_permissions(to, meta.permissions());
        }
        return Err(std::io::Error::new(e.kind(), format!("replace {:?}: {}", to, e)));
      }
    }
  }
  unreachable!()
}

/// Dump what already landed on disk so a broken install can be cleaned up by
/// hand. The destination directory is logged too, since the name list is capped.
fn log_extracted_files(extract_to: &Path, extracted: &ExtractedFiles) {
  if extracted.total == 0 {
    log::warn!("No files had been extracted into {:?} before the failure", extract_to);
    return;
  }

  log::warn!(
    "{} file(s) were already extracted into {:?} and are NOT rolled back; first {}: {}",
    extracted.total,
    extract_to,
    extracted.names.len(),
    extracted.names.join(", ")
  );
}

// ---------------------------------------------------------------------------
// Engine dirs (plans/launcher/engine-distribution-fixes-plan.md §1.4)
// ---------------------------------------------------------------------------

/// Progress of an engine extraction: `(zip file name, entries done, total)`.
pub(crate) type EngineExtractProgress<'a> = &'a mut dyn FnMut(&str, usize, usize);

/// Sibling work dir of `dir`: `<parent>/.<name>.<suffix>`.
fn sibling_dir(dir: &Path, suffix: &str) -> anyhow::Result<PathBuf> {
  let parent = dir.parent().ok_or_else(|| anyhow::anyhow!("engine dir {:?} has no parent", dir))?;
  let name = dir
    .file_name()
    .ok_or_else(|| anyhow::anyhow!("engine dir {:?} has no name", dir))?
    .to_string_lossy();
  Ok(parent.join(format!(".{}.{}", name, suffix)))
}

fn remove_dir_if_exists(dir: &Path) {
  if dir.exists() {
    if let Err(e) = fs::remove_dir_all(dir) {
      log::warn!("Cannot remove {:?}: {}", dir, e);
    }
  }
}

/// Extract every zip of `zips` into `dest` with the engine denylist and
/// return the written entries (relative, '/'-separated, deduplicated, sorted).
fn extract_engine_zips(zips: &[PathBuf], dest: &Path, progress: EngineExtractProgress<'_>) -> anyhow::Result<Vec<String>> {
  let mut written: Vec<String> = Vec::new();
  for zip in zips {
    let label = zip.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut on_progress = |done: usize, total: usize| progress(&label, done, total);
    extract_archive(&label, zip, dest, true, &mut on_progress, Some(&mut written), None, None, None)
      .map_err(|e| anyhow::anyhow!("extract '{}': {}", label, e))?;
  }
  written.sort();
  written.dedup();
  Ok(written)
}

/// Install a complete engine build into the edition dir `engine_dir`
/// atomically (fixes plan §1.4): the engine zips (and symbols zips, if any)
/// are extracted into `.<dir>.staging`, `state.files` (sha256 per engine
/// file) and `state.symbols` are filled and written there, then `<dir>` is
/// renamed to `.<dir>.old`, the staging dir to `<dir>`, and `.old` is
/// removed. Any failure removes the staging dir and puts `.old` back, so the
/// previous build stays intact and no file of it survives a success.
///
/// Never use it for the flat Windows `bin/` (it holds the game itself) —
/// only `symbols` are ever added there (`add_engine_symbols`).
pub(crate) fn install_engine_dir_atomic(
  engine_dir: &Path,
  engine_zips: &[PathBuf],
  symbols_zips: &[PathBuf],
  state: &mut crate::utils::engine::EngineDirState,
  progress: EngineExtractProgress<'_>,
) -> anyhow::Result<()> {
  use anyhow::Context;

  let staging = sibling_dir(engine_dir, "staging")?;
  let old = sibling_dir(engine_dir, "old")?;

  // Leftovers of an interrupted run: a stray `.old` next to a missing dir is
  // the previous build caught between the two renames — restore it.
  remove_dir_if_exists(&staging);
  if old.exists() {
    if engine_dir.exists() {
      remove_dir_if_exists(&old);
    } else {
      log::warn!("Restoring engine dir {:?} from an interrupted swap", engine_dir);
      fs::rename(&old, engine_dir).with_context(|| format!("restore {:?}", old))?;
    }
  }

  let filled = (|| -> anyhow::Result<()> {
    fs::create_dir_all(&staging).with_context(|| format!("create {:?}", staging))?;
    let files = extract_engine_zips(engine_zips, &staging, progress)?;
    state.files.clear();
    for rel in files {
      let sha = crate::utils::hash::sha256_file(&staging.join(&rel), None, None)?;
      state.files.insert(rel, sha);
    }
    state.symbols = extract_engine_zips(symbols_zips, &staging, progress)?;
    if !staging.join(crate::utils::resources::game_exe()).is_file() {
      anyhow::bail!("Engine archives of {:?} carry no {}", engine_dir, crate::utils::resources::game_exe());
    }
    crate::utils::engine::write_engine_state(&staging, state)
  })();
  if let Err(e) = filled {
    remove_dir_if_exists(&staging);
    return Err(e);
  }

  // Swap. A running engine keeps its dir locked on Windows: the first rename
  // fails and nothing changed.
  let had_old = engine_dir.exists();
  if had_old {
    if let Err(e) = fs::rename(engine_dir, &old) {
      remove_dir_if_exists(&staging);
      return Err(e).with_context(|| format!("move {:?} aside (is the game running?)", engine_dir));
    }
  }
  if let Err(e) = fs::rename(&staging, engine_dir) {
    if had_old {
      if let Err(back) = fs::rename(&old, engine_dir) {
        log::error!("Rollback of {:?} failed: {} (previous build left in {:?})", engine_dir, back, old);
      }
    }
    remove_dir_if_exists(&staging);
    return Err(e).with_context(|| format!("move {:?} into place", staging));
  }
  remove_dir_if_exists(&old);
  log::info!(
    "Engine {} installed into {:?} ({} files, {} symbol entries)",
    state.version,
    engine_dir,
    state.files.len(),
    state.symbols.len()
  );
  Ok(())
}

/// Add the symbols zips to an existing engine dir (edition dir or the flat
/// Windows `bin/`): extract into `.<dir>.symbols.staging`, then move every
/// entry into `engine_dir`. On failure the entries moved so far are removed
/// again. Returns the moved entries (for `EngineDirState::symbols`).
pub(crate) fn add_engine_symbols(engine_dir: &Path, symbols_zips: &[PathBuf], progress: EngineExtractProgress<'_>) -> anyhow::Result<Vec<String>> {
  use anyhow::Context;

  let staging = sibling_dir(engine_dir, "symbols.staging")?;
  remove_dir_if_exists(&staging);
  let result = (|| -> anyhow::Result<Vec<String>> {
    let entries = extract_engine_zips(symbols_zips, &staging, progress)?;
    let mut moved: Vec<String> = Vec::new();
    for rel in &entries {
      let from = staging.join(rel);
      let to = engine_dir.join(rel);
      let step = (|| -> std::io::Result<()> {
        if let Some(parent) = to.parent() {
          fs::create_dir_all(parent)?;
        }
        if to.is_file() {
          fs::remove_file(&to)?;
        }
        fs::rename(&from, &to)
      })();
      if let Err(e) = step {
        let _ = crate::utils::engine::delete_listed_files(engine_dir, &moved);
        return Err(e).with_context(|| format!("move symbol entry '{}' into {:?}", rel, engine_dir));
      }
      moved.push(rel.clone());
    }
    Ok(moved)
  })();
  remove_dir_if_exists(&staging);
  result
}

/// Plan §4.7 denylist for engine archives: entries the mod owns (`fsgame.ltx`),
/// ships itself (`patches/*`, `utils/*`) or that are pure documentation
/// (`license*`, `readme*`, matched on the file name) are never extracted over
/// the install. Comparison is case-insensitive and '/'-normalized — Windows
/// file systems are case-insensitive, and a `FSGAME.LTX` entry would otherwise
/// still overwrite the mod's `fsgame.ltx`.
fn is_denied_engine_entry(entry_name: &str) -> bool {
  let normalized = entry_name.replace('\\', "/");
  let lower = normalized.to_ascii_lowercase();
  let bare = lower.trim_end_matches('/');
  if bare == "fsgame.ltx" || lower.starts_with("patches/") || lower.starts_with("utils/") {
    return true;
  }
  let file_name = bare.rsplit('/').next().unwrap_or(bare);
  file_name.starts_with("license") || file_name.starts_with("readme")
}

/// Windows reserved device names that must not appear as file/directory names (`COM0`/`LPT0` and the superscript
/// digits 1-3 are devices too; `CONIN$`/`CONOUT$` open the console).
const RESERVED_NAMES: &[&str] = &[
  "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$",
  "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "COM\u{B9}", "COM\u{B2}", "COM\u{B3}",
  "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "LPT\u{B9}", "LPT\u{B2}", "LPT\u{B3}",
];

/// Every component of a relative path can be created on Windows as written, on any platform (an addon package is
/// installed on Windows): no forbidden character (`< > : " | ? *` — `:` would also write an alternate data stream), no
/// control character, no trailing dot or space (Windows strips them), no reserved device name (with or without an
/// extension, blanks before the dot ignored: `CON .txt` is `CON`).
pub(crate) fn is_portable_path(path: &std::path::Path) -> bool {
  path.components().all(|component| match component {
    std::path::Component::Normal(n) => is_portable_name(&n.to_string_lossy()),
    _ => true,
  })
}

/// One component of a path by the rule of [`is_portable_path`]; also the rule of author mode
/// (`addon_author::check_name`) and of the validator (`gwcat/package.py` `_check_name`): a package the installer refuses
/// must not pass them (`package_paths.json` of the shared test vectors).
pub(crate) fn is_portable_name(name: &str) -> bool {
  if name.contains(|c: char| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || c.is_control()) {
    return false;
  }
  if name.ends_with('.') || name.ends_with(' ') {
    return false;
  }
  let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
  !RESERVED_NAMES.contains(&stem.to_uppercase().as_str())
}

/// Check that every component of a relative path is safe to create on disk ([`is_portable_path`]).
///
/// All of these are Windows-only restrictions, so on other platforms every
/// `enclosed_name()` is accepted (path traversal is already blocked by `zip`).
#[cfg(windows)]
fn is_safe_path(path: &std::path::Path) -> bool {
  is_portable_path(path)
}

#[cfg(not(windows))]
fn is_safe_path(_path: &std::path::Path) -> bool {
  true
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::PathBuf;

  #[test]
  fn extracted_files_caps_the_name_list_but_not_the_counter() {
    let mut extracted = ExtractedFiles::default();
    for i in 0..(UNPACK_EXTRACTED_LOG_LIMIT + 25) {
      extracted.push(format!("file{}.txt", i));
    }

    assert_eq!(extracted.total, UNPACK_EXTRACTED_LOG_LIMIT + 25);
    assert_eq!(extracted.names.len(), UNPACK_EXTRACTED_LOG_LIMIT);
    assert_eq!(extracted.names[0], "file0.txt");
  }

  fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("gw-unpack-{}-{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
  }

  fn make_zip(path: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in entries {
      zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
      zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    path.to_path_buf()
  }

  fn no_progress() -> impl FnMut(&str, usize, usize) {
    |_: &str, _: usize, _: usize| {}
  }

  #[test]
  fn verified_zip_records_member_hashes_and_only_repairs_requested_files() {
    use sha2::{Digest, Sha256};
    let root = temp_root("repair");
    let archive = make_zip(&root.join("data.zip"), &[("./gamedata/a", b"asset"), ("gamedata/b", b"base")]);
    let index = root.join("index");
    let dest = root.join(format!(".gw-stage-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join(".gw-unpack.tmp"), b"aborted").unwrap();
    let sha = format!("{:x}", Sha256::digest(fs::read(&archive).unwrap()));
    let svc = ServiceUnpacker::new(|_, _, _, _| {});
    let stop = std::sync::atomic::AtomicBool::new(false);
    let extract = |wanted| svc.extract_download("v", "data.zip", &archive, &dest, Some(&stop),
      Extraction::new(Some(index.clone()), Some(&sha), wanted));
    extract(None).unwrap();
    assert!(!dest.join(".gw-unpack.tmp").exists());
    let members = crate::service::archive_index::read(&index, &sha).unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].path, "gamedata/a");
    assert_eq!(members[0].sha256, format!("{:x}", Sha256::digest(b"asset")));
    fs::write(dest.join("gamedata/a"), b"broken").unwrap();
    fs::write(dest.join("gamedata/b"), b"patched").unwrap();
    extract(Some(vec!["gamedata/a".into()])).unwrap();
    assert_eq!(fs::read(dest.join("gamedata/a")).unwrap(), b"asset");
    assert_eq!(fs::read(dest.join("gamedata/b")).unwrap(), b"patched");
    assert_eq!(crate::service::archive_index::read(&index, &sha).unwrap().len(), 2);
    assert!(extract(Some(vec!["missing".into()])).is_err());
    assert!(extract(Some(Vec::new())).is_err());
    assert_eq!(fs::read(dest.join("gamedata/b")).unwrap(), b"patched");
    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn a_capped_extraction_counts_the_bytes_written() {
    let root = temp_root("capped");
    let zip = make_zip(&root.join("addon.zip"), &[("addon.ltx", &[b'a'; 60]), ("gamedata/x.ltx", &[b'b'; 40])]);
    let unpacker = ServiceUnpacker::new(|_: &str, _: &str, _: usize, _: usize| {});
    unpacker.extract_zip_capped("t", "addon.zip", &zip, &root.join("ok"), 100).unwrap();
    assert_eq!(fs::read(root.join("ok").join("gamedata").join("x.ltx")).unwrap().len(), 40);
    let err = unpacker.extract_zip_capped("t", "addon.zip", &zip, &root.join("over"), 99).unwrap_err();
    assert!(err.to_string().contains("more than 99 bytes"), "{}", err);

    // An archive that declares less than it holds (a stored entry of 1000 bytes said to be 10): the declared size
    // is the cap, and the extraction never writes the rest
    let liar = root.join("liar.zip");
    {
      use std::io::Write;
      let mut z = zip::ZipWriter::new(fs::File::create(&liar).unwrap());
      let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
      z.start_file("big.bin", stored).unwrap();
      z.write_all(&[b'c'; 1000]).unwrap();
      z.finish().unwrap();
    }
    let mut bytes = fs::read(&liar).unwrap();
    let patch = |bytes: &mut Vec<u8>, sig: &[u8], offset: usize| {
      let at = bytes.windows(4).position(|w| w == sig).unwrap() + offset;
      bytes[at..at + 4].copy_from_slice(&10u32.to_le_bytes());
    };
    patch(&mut bytes, b"PK\x03\x04", 22);
    patch(&mut bytes, b"PK\x01\x02", 24);
    fs::write(&liar, &bytes).unwrap();
    let out = root.join("liar");
    assert!(unpacker.extract_zip_capped("t", "liar.zip", &liar, &out, 10).is_err());
    assert!(fs::metadata(out.join("big.bin")).map(|m| m.len() <= 11).unwrap_or(true));
    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn archive_accepts_dot_prefix_but_rejects_launcher_state() {
    let root = temp_root("prefix");
    let svc = ServiceUnpacker::new(|_, _, _, _| {});
    let zip = make_zip(&root.join("data.zip"), &[("././bin/library.dll", b"one"), ("./fsgame.ltx", b"mod")]);
    svc.extract_zip("v", "data.zip", &zip, &root, true).unwrap();
    assert_eq!(fs::read(root.join("bin/library.dll")).unwrap(), b"one");
    assert!(!root.join("fsgame.ltx").exists());
    let zip = make_zip(&root.join("state.zip"), &[("./.gw-install", b"replace")]);
    assert!(svc.extract_zip("v", "state.zip", &zip, &root, false).is_err());
    assert!(!root.join(".gw-install").exists());
    fs::remove_dir_all(root).unwrap();
  }

  #[test]
  fn a_crc_failure_preserves_the_previous_file() {
    use std::io::Write;
    let root = temp_root("crc");
    let zip = root.join("data.zip");
    let mut z = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
    z.start_file("level.bin", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
    z.write_all(b"payload").unwrap();
    z.finish().unwrap();
    let mut bytes = fs::read(&zip).unwrap();
    let pos = bytes.windows(7).position(|w| w == b"payload").unwrap();
    bytes[pos] ^= 1;
    fs::write(&zip, bytes).unwrap();
    fs::write(root.join("level.bin"), b"original").unwrap();
    let svc = ServiceUnpacker::new(|_, _, _, _| {});
    assert!(svc.extract_zip("v", "data.zip", &zip, &root, false).is_err());
    assert_eq!(fs::read(root.join("level.bin")).unwrap(), b"original");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    fs::remove_dir_all(root).unwrap();
  }

  #[test]
  fn missing_executable_keeps_old_engine() {
    let root = temp_root("no-exe");
    let dir = root.join("engine");
    fs::create_dir(&dir).unwrap();
    let exe = dir.join(crate::utils::resources::game_exe());
    fs::write(&exe, b"old").unwrap();
    let zip = make_zip(&root.join("engine.zip"), &[("library", b"x")]);
    let mut state = crate::utils::engine::EngineDirState::new("2", "debug", None);
    assert!(install_engine_dir_atomic(&dir, &[zip], &[], &mut state, &mut no_progress()).is_err());
    assert_eq!(fs::read(exe).unwrap(), b"old");
    fs::remove_dir_all(root).unwrap();
  }

  #[test]
  fn engine_dir_install_replaces_the_old_build_atomically() {
    use crate::utils::engine::{EngineDirState, read_engine_state};
    let exe = crate::utils::resources::game_exe();
    let root = temp_root("atomic");
    let dir = root.join("bin").join("linux_amd64_debug");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("old_only.so"), b"old").unwrap();
    fs::write(dir.join(exe.as_str()), b"old").unwrap();

    let engine = make_zip(&root.join("engine.zip"), &[(exe.as_str(), b"new"), ("libxrCore.so", b"core"), ("fsgame.ltx", b"mod")]);
    let symbols = make_zip(&root.join("symbols.zip"), &[("xr_3da.debug", b"dbg")]);
    let mut state = EngineDirState::new("1.2.3", "debug", Some("ubuntu".into()));
    install_engine_dir_atomic(&dir, &[engine], &[symbols], &mut state, &mut no_progress()).unwrap();

    // New build only: files of the previous one do not survive.
    assert_eq!(fs::read(dir.join(exe.as_str())).unwrap(), b"new");
    assert!(!dir.join("old_only.so").exists());
    // The denylist still applies.
    assert!(!dir.join("fsgame.ltx").exists());
    assert_eq!(state.files.keys().collect::<Vec<_>>(), ["libxrCore.so", exe.as_str()]);
    assert_eq!(state.files[exe.as_str()], crate::utils::hash::sha256_file(&dir.join(exe.as_str()), None, None).unwrap());
    assert_eq!(state.symbols, ["xr_3da.debug"]);
    assert_eq!(read_engine_state(&dir), Some(state));
    // No work dirs left behind.
    let leftovers: Vec<_> = fs::read_dir(root.join("bin")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(leftovers, ["linux_amd64_debug"]);
    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn engine_dir_install_rolls_back_on_a_broken_archive() {
    let root = temp_root("rollback");
    let dir = root.join("bin").join("linux_amd64_debug");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("xr_3da"), b"old").unwrap();

    let good = make_zip(&root.join("good.zip"), &[("xr_3da", b"new")]);
    let broken = root.join("broken.zip");
    fs::write(&broken, b"not a zip").unwrap();
    let mut state = crate::utils::engine::EngineDirState::new("2.0", "debug", None);
    assert!(install_engine_dir_atomic(&dir, &[good, broken], &[], &mut state, &mut no_progress()).is_err());

    // The previous build is untouched, the staging dir is gone.
    assert_eq!(fs::read(dir.join("xr_3da")).unwrap(), b"old");
    assert!(!root.join("bin").join(".linux_amd64_debug.staging").exists());
    assert!(!root.join("bin").join(".linux_amd64_debug.old").exists());
    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn engine_dir_install_restores_an_interrupted_swap() {
    // A crash between the two renames leaves only `.old`: it is the previous
    // build and is put back before the next attempt.
    let root = temp_root("interrupted");
    let bin = root.join("bin");
    let old = bin.join(".linux_amd64_debug.old");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("xr_3da"), b"old").unwrap();
    let dir = bin.join("linux_amd64_debug");
    let broken = root.join("broken.zip");
    fs::write(&broken, b"not a zip").unwrap();
    let mut state = crate::utils::engine::EngineDirState::new("2.0", "debug", None);
    assert!(install_engine_dir_atomic(&dir, &[broken], &[], &mut state, &mut no_progress()).is_err());
    assert_eq!(fs::read(dir.join("xr_3da")).unwrap(), b"old");
    assert!(!old.exists());
    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn symbols_are_added_into_an_existing_dir() {
    let root = temp_root("symbols");
    let dir = root.join("bin");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("xrEngine.exe"), b"exe").unwrap();
    fs::write(dir.join("xrCore.pdb"), b"stale").unwrap();
    let symbols = make_zip(
      &root.join("symbols.zip"),
      &[("xrCore.pdb", b"pdb"), ("sub/xrGame.pdb", b"pdb"), ("readme.txt", b"doc")],
    );
    let added = add_engine_symbols(&dir, &[symbols], &mut no_progress()).unwrap();
    assert_eq!(added, ["sub/xrGame.pdb", "xrCore.pdb"]);
    assert_eq!(fs::read(dir.join("xrCore.pdb")).unwrap(), b"pdb");
    assert!(dir.join("sub").join("xrGame.pdb").exists());
    assert!(!dir.join("readme.txt").exists());
    assert!(dir.join("xrEngine.exe").exists());
    assert!(!root.join(".bin.symbols.staging").exists());

    // Deleting exactly the recorded list leaves the dir as it was otherwise.
    assert_eq!(crate::utils::engine::delete_listed_files(&dir, &added).unwrap(), 2);
    assert!(!dir.join("sub").exists());
    assert!(dir.join("xrEngine.exe").exists());
    let _ = fs::remove_dir_all(&root);
  }

  /// Plan §4.7: engine archives must never touch mod-owned files.
  #[test]
  fn engine_denylist_covers_mod_owned_entries() {
    // The mod ships its own fsgame.ltx — root exact match only.
    assert!(is_denied_engine_entry("fsgame.ltx"));
    assert!(is_denied_engine_entry("FSGAME.LTX"));
    assert!(is_denied_engine_entry("patches/"));
    assert!(is_denied_engine_entry("patches/x.ltx"));
    assert!(is_denied_engine_entry("Patches\\x.ltx"));
    assert!(is_denied_engine_entry("utils/"));
    assert!(is_denied_engine_entry("utils/foo.script"));
    // Name-based checks work at any depth, case-insensitively.
    assert!(is_denied_engine_entry("license.txt"));
    assert!(is_denied_engine_entry("docs/README.md"));
    assert!(is_denied_engine_entry("License.rtf"));
    // Binaries and renderers are the payload — always extracted.
    assert!(!is_denied_engine_entry("xr_3da"));
    assert!(!is_denied_engine_entry("bin/xrEngine.exe"));
    assert!(!is_denied_engine_entry("xrRender_R4.dll"));
    // Only names STARTING with license/readme are denied.
    assert!(!is_denied_engine_entry("mylicensecheck.dll"));
  }

  #[cfg(windows)]
  #[test]
  fn is_safe_path_rejects_windows_only_hazards() {
    assert!(!is_safe_path(&PathBuf::from("gamedata/mod ")));
    assert!(!is_safe_path(&PathBuf::from("gamedata/mod./file.ltx")));
    assert!(!is_safe_path(&PathBuf::from("gamedata/nul.txt")));
    assert!(!is_safe_path(&PathBuf::from("gamedata/a?b.ltx")));
  }

  #[cfg(windows)]
  #[test]
  fn the_portable_names_of_a_package() {
    // E6: what the unpack would skip or write into a device must already fail the check of the package
    for bad in [
      "gamedata/file.ltx:ads", "gamedata/CON", "gamedata/con.txt", "gamedata/trail.", "gamedata/CON .txt", "gamedata/COM0.txt",
      "gamedata/COM\u{B9}.txt", "gamedata/conin$", "gamedata/CONOUT$.log", "gamedata/ctl\u{1}.txt", "gamedata/lpt0",
    ] {
      assert!(!is_portable_path(&PathBuf::from(bad)), "{:?}", bad);
    }
    for good in ["gamedata/configs/alife.ltx", "gamedata/console.ltx", "gamedata/com10.txt", "gamedata/.hidden", "addon.ltx"] {
      assert!(is_portable_path(&PathBuf::from(good)), "{:?}", good);
    }
  }

  #[test]
  fn is_safe_path_accepts_normal_entries() {
    assert!(is_safe_path(&PathBuf::from("gamedata/configs/alife.ltx")));
    assert!(is_safe_path(&PathBuf::from("bin/xrEngine.exe")));
  }

  #[cfg(not(windows))]
  #[test]
  fn is_safe_path_is_permissive_off_windows() {
    assert!(is_safe_path(&PathBuf::from("gamedata/mod ")));
    assert!(is_safe_path(&PathBuf::from("gamedata/nul.txt")));
  }
}
