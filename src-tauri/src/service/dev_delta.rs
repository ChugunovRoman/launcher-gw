//! A Dev release is still a complete set of independent ZIPs. Its signed-off
//! manifest also pins this table of individual Zstd frames. No previous
//! release or patch chain has to remain online.
use std::{collections::{HashMap, HashSet}, fs, io::{BufReader, Read, Write}, path::Path};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use crate::{handlers::dto::{ManifestFileKind as Kind, ReleaseManifest, ReleaseManifestFile},
  providers::dto::ReleaseAssetGit, service::archive_index, utils::{hash::sha256_file, paths}};

pub(crate) const MAP: &str = "data-dev-v1.zst";
const MAX_TABLE: u64 = 256 << 20;
#[derive(Clone, Serialize, Deserialize)]
struct Frame {
  path: String,
  size: u64,
  sha256: String,
  start: u64,
  len: u64,
  mode: u32,
}
#[derive(Serialize, Deserialize)]
struct Part {
  name: String,
  digest: String,
  frames: Vec<Frame>,
}

pub(crate) fn create(dir: &Path, manifest: &mut ReleaseManifest, hashes: Vec<String>, limit: u64) -> Result<()> {
  let mut hashes = hashes.into_iter();
  let mut parts = Vec::new();
  for file in manifest.files.iter().filter(|f| f.kind == Kind::Zip) {
    let mut zip = zip::ZipArchive::new(BufReader::new(fs::File::open(dir.join(&file.name))?))?;
    let mut frames = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
      let f = zip.by_index_raw(i)?;
      ensure!(f.compression() == zip::CompressionMethod::Zstd && !f.is_dir() && !f.is_symlink(), "unsupported Dev ZIP member");
      frames.push(Frame { path: f.name().replace('\\', "/"), size: f.size(), sha256: hashes.next().context("missing file hash")?,
        start: f.data_start(), len: f.compressed_size(), mode: f.unix_mode().unwrap_or(0o644) & 0o777 });
    }
    parts.push(Part { name: file.name.clone(), digest: file.sha256.clone().context("missing archive hash")?, frames });
  }
  ensure!(hashes.next().is_none(), "extra file hashes");
  let table = serde_json::to_vec(&parts)?;
  ensure!(table.len() as u64 <= MAX_TABLE, "Dev file table too large");
  let path = dir.join(MAP);
  let mut output = fs::File::create_new(&path)?;
  zstd::stream::copy_encode(&table[..], &mut output, 5)?;
  output.flush()?;
  let size = output.metadata()?.len();
  ensure!(size <= limit, "Dev file table exceeds archive limit");
  manifest.files.push(ReleaseManifestFile { name: MAP.into(), kind: Kind::Raw, size,
    target: Some(MAP.into()), sha256: Some(sha256_file(&path, None, None)?) });
  manifest.compressed_size += size;
  manifest.total_size += size;
  manifest.total_files_count += 1;
  Ok(())
}

fn key(path: &str) -> String {
  if cfg!(windows) { path.to_lowercase() } else { path.to_owned() }
}

fn load(path: &Path, manifest: &ReleaseManifest) -> Result<Vec<Part>> {
  let mut bytes = Vec::new();
  let mut decoder = zstd::Decoder::new(fs::File::open(path)?)?;
  decoder.window_log_max(27)?;
  decoder.take(MAX_TABLE + 1).read_to_end(&mut bytes)?;
  ensure!(bytes.len() as u64 <= MAX_TABLE, "oversized Dev file table");
  let parts: Vec<Part> = serde_json::from_slice(&bytes)?;
  let mut targets = HashSet::new();
  let mut zips = HashMap::new();
  let mut size = 0u64;
  for file in &manifest.files {
    if file.kind == Kind::Zip {
      zips.insert(&file.name, file);
    } else if file.kind == Kind::Raw {
      targets.insert(key(file.target.as_ref().unwrap_or(&file.name)));
      size = size.checked_add(file.size).context("raw size overflow")?;
    }
  }
  for part in &parts {
    let file = zips.remove(&part.name).context("unexpected Dev archive")?;
    ensure!(file.sha256.as_deref() == Some(&part.digest) && !part.frames.is_empty(), "wrong Dev archive");
    let mut end = 0;
    for frame in &part.frames {
      paths::assert_relative_target(&frame.path).map_err(anyhow::Error::msg)?;
      ensure!(!frame.path.contains('\\') && !super::install::reserved(Path::new(&frame.path))
        && targets.insert(key(&frame.path)), "invalid Dev target");
      ensure!(frame.start >= end && frame.len > 0 && super::addon_catalog::is_sha256(&frame.sha256), "invalid Dev frame");
      end = frame.start.checked_add(frame.len).context("frame overflow")?;
      ensure!(end <= file.size, "frame outside archive");
      size = size.checked_add(frame.size).context("size overflow")?;
    }
  }
  ensure!(zips.is_empty() && targets.len() == manifest.total_files_count as usize && size == manifest.total_size, "incomplete Dev file table");
  Ok(parts)
}

#[derive(Default)]
pub(crate) struct Applied {
  pub completed: HashSet<String>,
  pub retained: HashSet<String>,
  pub transferred: u64,
}

fn matches_local(game: &Path, frame: &Frame) -> Result<bool> {
  let rel = Path::new(&frame.path);
  paths::check_install_path(game, rel)?;
  let file = game.join(rel);
  let Ok(meta) = file.metadata() else { return Ok(false) };
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o111 != frame.mode & 0o111 { return Ok(false); }
  }
  Ok(meta.is_file() && meta.len() == frame.size && sha256_file(&file, None, None)? == frame.sha256)
}

fn allowed(url: &str) -> Result<()> {
  #[cfg(test)]
  if url.starts_with("http://127.0.0.1:") { return Ok(()); }
  paths::assert_download_url_allowed(url)
}

// Refuse 200 (ignored Range) before consuming the body. The caller can then
// use the resumable, SHA-256 verified whole-archive downloader for this part.
async fn fetch(asset: &ReleaseAssetGit, start: u64, end: u64, dest: &Path) -> Result<bool> {
  use tokio::io::AsyncWriteExt;
  allowed(&asset.download_link)?;
  let request = crate::utils::http_cache::SHARED_CLIENT.get(&asset.download_link)
    .header("Accept-Encoding", "identity").header("Cache-Control", "no-cache, no-transform")
    .header("Range", format!("bytes={start}-{}", end - 1));
  let mut response = crate::providers::Gitlab::rate_limit::send_read(request).await?;
  allowed(response.url().as_str())?;
  if response.status() == 200 || response.status() == 416 { return Ok(false); }
  response.error_for_status_ref().map_err(reqwest::Error::without_url)?;
  let expected = format!("bytes {start}-{}/{}", end - 1, asset.size);
  ensure!(response.status() == 206 && response.headers().get("content-range").is_some_and(|v| v == expected.as_str()), "wrong Dev byte range");
  let mut output = tokio::io::BufWriter::new(tokio::fs::File::create(dest).await?);
  let mut left = end - start;
  while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
    left = left.checked_sub(chunk.len() as u64).context("excess Dev bytes")?;
    output.write_all(&chunk).await?;
  }
  output.flush().await?;
  ensure!(left == 0, "short Dev range");
  Ok(true)
}

fn unpack_range(input: &Path, stage: &Path, frames: &[Frame]) -> Result<()> {
  use std::io::{Seek, SeekFrom};
  let mut file = BufReader::new(fs::File::open(input)?);
  for frame in frames {
    file.seek(SeekFrom::Start(frame.start - frames[0].start))?;
    let mut decoder = zstd::Decoder::new((&mut file).take(frame.len))?;
    decoder.window_log_max(27)?;
    let dest = stage.join(&frame.path);
    fs::create_dir_all(dest.parent().unwrap())?;
    let mut out = fs::File::create(&dest)?;
    let n = std::io::copy(&mut decoder.take(frame.size.saturating_add(1)), &mut out)?;
    ensure!(n == frame.size && sha256_file(&dest, None, None)? == frame.sha256, "Dev checksum: {}", frame.path);
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      out.set_permissions(fs::Permissions::from_mode(frame.mode & 0o777))?;
    }
  }
  Ok(())
}

fn groups(changed: &[Frame]) -> Vec<&[Frame]> {
  let mut groups = vec![];
  let mut first = 0;
  for i in 1..changed.len() {
    let last = &changed[i - 1];
    // Merge adjacent ZIP entries across short local headers only.
    if changed[i].start - (last.start + last.len) > 256 || changed[i].start + changed[i].len - changed[first].start > 16 << 20 {
      groups.push(&changed[first..i]);
      first = i;
    }
  }
  if first < changed.len() { groups.push(&changed[first..]); }
  groups
}

pub(crate) async fn prepare(
  game: &Path, stage: &Path, table: &Path, index: &Path, manifest: &ReleaseManifest, assets: &[ReleaseAssetGit],
  cancel: &mut broadcast::Receiver<()>, report: impl Fn(&str, u64),
) -> Result<Applied> {
  let (path, m) = (table.to_owned(), manifest.clone());
  let parts = tokio::task::spawn_blocking(move || load(&path, &m)).await??;
  let mut result = Applied::default();
  let scratch = stage.with_file_name(format!(".gw-range-{}", uuid::Uuid::new_v4()));
  let _clean = scopeguard::guard(&scratch, |p| { let _ = fs::remove_file(p); });
  for part in parts {
    let asset = assets.iter().find(|f| f.name == part.name).context("missing Dev part")?;
    report(&part.name, result.transferred);
    let root = game.to_owned();
    let mut stop = cancel.resubscribe();
    let (part, changed, retained) = tokio::task::spawn_blocking(move || -> Result<_> {
      let mut changed = Vec::new();
      let mut retained = Vec::new();
      for (i, frame) in part.frames.iter().enumerate() {
        ensure!(matches!(stop.try_recv(), Err(broadcast::error::TryRecvError::Empty)), "USER_CANCELLED");
        if matches_local(&root, frame)? { retained.push(key(&frame.path)); } else { changed.push(i); }
      }
      Ok((part, changed, retained))
    }).await??;
    ensure!(matches!(cancel.try_recv(), Err(broadcast::error::TryRecvError::Empty)), "USER_CANCELLED");
    let changed: Vec<_> = changed.into_iter().map(|i| part.frames[i].clone()).collect();
    if changed.iter().map(|f| f.len).sum::<u64>() >= asset.size.saturating_mul(9) / 10 { continue; }
    let mut fallback = false;
    for group in groups(&changed) {
      let start = group[0].start;
      let last = group.last().unwrap();
      let end = last.start + last.len;
      for attempt in 0..3 {
        let request = crate::providers::Gitlab::rate_limit::during_install(fetch(asset, start, end, &scratch));
        let reply = tokio::select! {
          biased;
          _ = cancel.recv() => anyhow::bail!("USER_CANCELLED"),
          r = request => r,
        };
        let decoded = match reply {
          Ok(false) => { fallback = true; break; }
          Ok(true) => {
            result.transferred += end - start;
            let (src, dest, files) = (scratch.clone(), stage.to_owned(), group.to_vec());
            tokio::task::spawn_blocking(move || unpack_range(&src, &dest, &files)).await?
          }
          Err(e) => Err(e),
        };
        match decoded {
          Ok(()) => break,
          Err(e) if attempt == 2 => {
            log::warn!("Dev range failed for {}: {e}; using verified archive", part.name);
            fallback = true;
          }
          Err(_) => tokio::select! {
            _ = cancel.recv() => anyhow::bail!("USER_CANCELLED"),
            _ = tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)) => {}
          },
        }
      }
      if fallback { break; }
    }
    if fallback {
      for frame in changed {
        let dest = stage.join(frame.path);
        if dest.is_file() { fs::remove_file(dest)?; }
      }
      continue;
    }
    let members: Vec<_> = part.frames.into_iter().map(|f| archive_index::Member { path: f.path, size: f.size, sha256: f.sha256 }).collect();
    archive_index::record(index, &part.digest, &members)?;
    result.completed.insert(part.name);
    result.retained.extend(retained);
  }
  Ok(result)
}

#[cfg(test)]
mod tests {
  use super::*;
  use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};
  use crate::providers::dto::ReleasePlatform;

  // Serve real ZIP byte ranges, including an optional server ignoring Range.
  async fn serve(dir: &Path, manifest: &ReleaseManifest, ranges: bool) -> (Vec<ReleaseAssetGit>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let assets = manifest.files.iter().map(|f| ReleaseAssetGit {
      name: f.name.clone(), size: f.size, platform: ReleasePlatform::Windows,
      download_link: format!("{host}/{}", f.name),
    }).collect();
    let dir = dir.to_owned();
    let worker = tokio::spawn(async move {
      use std::io::{Seek, SeekFrom};
      loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = vec![];
        while !bytes.ends_with(b"\r\n\r\n") {
          bytes.push(socket.read_u8().await.unwrap());
        }
        let request = String::from_utf8(bytes).unwrap().to_lowercase();
        let name = request.split_whitespace().nth(1).unwrap().trim_start_matches('/');
        assert!(name.starts_with("data") && !name.contains(['/', '\\']));
        let mut f = fs::File::open(dir.join(name)).unwrap();
        let total = f.metadata().unwrap().len();
        let mut response = Vec::new();
        let header = if ranges && name != MAP {
          let range = request.lines().find_map(|s| s.strip_prefix("range: bytes=")).unwrap();
          let (start, end) = range.split_once('-').unwrap();
          let (a, b) = (start.parse::<u64>().unwrap(), end.parse::<u64>().unwrap());
          assert!(b < total && b - a < 64 << 20);
          f.seek(SeekFrom::Start(a)).unwrap();
          f.take(b - a + 1).read_to_end(&mut response).unwrap();
          format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{total}")
        } else {
          f.read_to_end(&mut response).unwrap();
          "200 OK".into()
        };
        socket.write_all(format!("HTTP/1.1 {header}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", response.len()).as_bytes()).await.unwrap();
        let _ = socket.write_all(&response).await;
      }
    });
    (assets, worker)
  }

  #[tokio::test]
  async fn only_changed_frames_and_fallback_for_ignored_range() -> Result<()> {
    use sha2::{Digest, Sha256};
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let _guard = scopeguard::guard(&root, |p| { let _ = fs::remove_dir_all(p); });
    let game = root.join("game");
    let stage = root.join("stage");
    fs::create_dir_all(&game)?;
    fs::create_dir(&stage)?;
    let path = root.join("data1.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
    let mut hashes = Vec::new();
    let mut m = ReleaseManifest::default();
    for (name, value) in [("same", "keep"), ("changed", "updated"), ("added", "new")] {
      zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Zstd))?;
      zip.write_all(value.as_bytes())?;
      hashes.push(format!("{:x}", Sha256::digest(value.as_bytes())));
      m.total_files_count += 1;
      m.total_size += value.len() as u64;
    }
    drop(zip.finish()?);
    m.compressed_size = path.metadata()?.len();
    m.files.push(ReleaseManifestFile { name: "data1.zip".into(), kind: Kind::Zip, target: None,
      size: m.compressed_size, sha256: Some(sha256_file(&path, None, None)?) });
    create(&root, &mut m, hashes, 1 << 20)?;
    fs::write(game.join("same"), "keep")?;
    fs::write(game.join("changed"), "corrupt")?;
    let (_tx, mut rx) = broadcast::channel(1);
    for ranges in [false, true] {
      let (assets, server) = serve(&root, &m, ranges).await;
      let plan = prepare(&game, &stage, &root.join(MAP), &root, &m, &assets, &mut rx, |_,_| {}).await?;
      server.abort();
      assert_eq!(plan.completed.contains("data1.zip"), ranges);
      assert_eq!(stage.join("added").exists(), ranges);
      assert!(!stage.join("same").exists());
      if ranges {
        assert_eq!(fs::read(stage.join("changed"))?, b"updated");
        assert_eq!(fs::read(stage.join("added"))?, b"new");
        assert_eq!(fs::read(game.join("changed"))?, b"corrupt");
        assert!(plan.retained.contains("same"));
        assert!(plan.transferred < m.files[0].size);
      }
    }
    m.total_size += 1;
    assert!(load(&root.join(MAP), &m).is_err());
    Ok(())
  }
}
