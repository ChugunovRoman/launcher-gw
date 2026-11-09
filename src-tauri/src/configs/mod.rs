pub mod AlifeConfig;
pub mod AppConfig;
pub mod GameConfig;
pub mod LtxLines;

pub use AppConfig::RunParams;
pub use GameConfig::{TmpLtx, UserLtx};

use anyhow::{Context, Result};

/// Writes `data` into a new file and flushes it from the cache of the OS onto the disk (`sync_all`) before the caller
/// renames it over the target: without it a power loss right after the rename can leave a target of 0 bytes (the
/// rename reached the disk, the data did not) — for `appdata\addons.ltx` the engine then loads no plugin at all.
fn write_synced(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
  use std::io::Write;
  let mut file = std::fs::File::create(path)?;
  file.write_all(data)?;
  file.sync_all()
}

/// Write a config file atomically: dump the payload into a temp file next to
/// the target, then rename over the target (mirrors the http_cache pattern).
/// A crash mid-write can then no longer leave a truncated config.json/user.ltx.
pub fn atomic_write(path: &str, data: &str) -> Result<()> {
  // Include the pid: a second launcher instance writing the same config would
  // otherwise share this exact temp file, and the interleaved writes could be
  // renamed over the real config as a corrupt mix.
  let tmp_path = format!("{}.{}.tmp", path, std::process::id());
  write_synced(std::path::Path::new(&tmp_path), data.as_bytes()).with_context(|| format!("Failed to write temp file: {}", tmp_path))?;
  if let Err(e) = std::fs::rename(&tmp_path, path) {
    // A failed replace (target read-only, locked) must not leave the temp
    // file behind next to the config.
    let _ = std::fs::remove_file(&tmp_path);
    return Err(e).with_context(|| format!("Failed to replace config file: {}", path));
  }
  Ok(())
}

/// Byte-oriented variant of `atomic_write` (needed for cp1251 files that must
/// not round-trip through lossy UTF-8 text).
pub fn atomic_write_bytes<P: AsRef<std::path::Path>>(path: P, data: &[u8]) -> Result<()> {
  let path = path.as_ref();
  let tmp_path = path.with_extension(format!("ltx.{}.tmp", std::process::id()));
  write_synced(&tmp_path, data).with_context(|| format!("Failed to write temp file: {}", tmp_path.display()))?;
  if let Err(e) = std::fs::rename(&tmp_path, path) {
    // Same as above: the rollback path of a faction-editor patch apply can hit
    // this on a read-only write copy, and must not leave `*.ltx.<pid>.tmp` in
    // gamedata/configs.
    let _ = std::fs::remove_file(&tmp_path);
    return Err(e).with_context(|| format!("Failed to replace config file: {}", path.display()));
  }
  Ok(())
}
