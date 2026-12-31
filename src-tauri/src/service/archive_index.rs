//! References for files inside verified game archives. Only the bytes that
//! passed ZIP CRC during extraction are indexed. Never learn hashes from an
//! existing game tree (it may already be modified or damaged).
use std::{collections::HashSet, fs, io::Write, path::{Path, PathBuf}};
use sha2::{Digest, Sha256};
use tauri::Manager;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Member {
  pub path: String,
  pub size: u64,
  pub sha256: String,
}

pub(crate) fn directory(app: &tauri::AppHandle) -> Option<PathBuf> {
  let config = app.path().resolve(crate::consts::BASE_DIR, tauri::path::BaseDirectory::AppConfig).ok()?;
  Some(config.parent()?.join("archive-index-v1"))
}

fn index_path(dir: &Path, digest: &str) -> Option<PathBuf> {
  (digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
    .then(|| dir.join(format!("{}.json", digest.to_ascii_lowercase())))
}

pub(crate) fn read(dir: &Path, digest: &str) -> Option<Vec<Member>> {
  let path = index_path(dir, digest)?;
  let json = fs::read(path).ok()?;
  let members: Vec<Member> = serde_json::from_slice(&json).ok()?;
  if members.is_empty() || members.iter().any(|m| {
    crate::utils::paths::assert_relative_target(&m.path).is_err()
      || crate::service::install::reserved(Path::new(&m.path))
      || m.sha256.len() != 64 || !m.sha256.bytes().all(|b| b.is_ascii_hexdigit())
  }) {
    return None;
  }
  Some(members)
}

pub(crate) struct Extraction {
  index: Option<PathBuf>,
  members: Vec<Member>,
  // During repair only the broken files owned by this exact release/patch
  // may be written. A base ZIP must never undo a later patch.
  remaining: Option<HashSet<String>>,
}

impl Extraction {
  pub fn new(dir: Option<PathBuf>, digest: Option<&str>, selection: Option<Vec<String>>) -> Self {
    let index = if selection.is_none() {
      dir.and_then(|d| index_path(&d, digest?))
    } else {
      None
    };
    Self { index, members: Vec::new(), remaining: selection.map(|paths| paths.into_iter().collect()) }
  }

  pub fn select(&mut self, rel: &str, directory: bool) -> bool {
    self.remaining.as_mut().is_none_or(|paths| !directory && paths.remove(rel))
  }

  pub fn copy(&mut self, name: &str, reader: &mut impl std::io::Read, writer: &mut fs::File) -> std::io::Result<u64> {
    if self.index.is_none() {
      return std::io::copy(reader, writer);
    }
    let mut sink = HashedFile { file: writer, hash: Sha256::new() };
    let size = std::io::copy(reader, &mut sink)?;
    self.members.push(Member { path: name.into(), size, sha256: format!("{:x}", sink.hash.finalize()) });
    Ok(size)
  }

  pub fn finish(self) -> anyhow::Result<()> {
    if let Some(paths) = self.remaining {
      anyhow::ensure!(paths.is_empty(), "{} requested files were missing from the ZIP", paths.len());
    }
    if let Some(index) = self.index {
      // The reference is auxiliary. Do not lose a successful installation if
      // the launcher profile is read-only. Readers reject incomplete files.
      if let Err(e) = write_index(&index, &self.members) {
        log::warn!("Failed to store archive index {:?}: {:#}", index, e);
      }
    }
    Ok(())
  }
}

pub(crate) fn record(dir: &Path, digest: &str, members: &[Member]) -> anyhow::Result<()> {
  let index = index_path(dir, digest).ok_or_else(|| anyhow::anyhow!("bad archive hash"))?;
  write_index(&index, members)
}

fn write_index(index: &Path, entries: &[Member]) -> anyhow::Result<()> {
  let dir = index.parent().unwrap();
  fs::create_dir_all(dir)?;
  let pending = dir.join(format!("{}.tmp", uuid::Uuid::new_v4()));
  let _cleanup = scopeguard::guard(&pending, |p| { let _ = fs::remove_file(p); });
  let mut f = fs::File::create_new(&pending)?;
  f.write_all(&serde_json::to_vec(entries)?)?;
  f.sync_all()?;
  drop(f);
  fs::rename(&pending, index)?;
  Ok(())
}

struct HashedFile<'a> {
  file: &'a mut fs::File,
  hash: Sha256,
}

impl Write for HashedFile<'_> {
  fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
    let n = self.file.write(buf)?;
    self.hash.update(&buf[..n]);
    Ok(n)
  }
  fn flush(&mut self) -> std::io::Result<()> { self.file.flush() }
}
