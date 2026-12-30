use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::providers::ApiClient::ApiClient::ApiClient;
use crate::utils::paths::get_file_name;
use anyhow::{Context, Result};
use futures_util::stream::StreamExt;
use std::io::SeekFrom;
use tokio::fs::OpenOptions;
use tokio::io::AsyncSeekExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast::Receiver;

pub type NetSpeedCallback = Box<dyn Fn(&str, &str, u64, u64, f64) + Send + Sync>;

/// Result of a single file download attempt.
/// `Completed`   — file fully downloaded, `.part` removed.
/// `Interrupted` — cancelled by the user / shutdown; `.part` saved, must NOT be treated as success.
/// `ShortRead`   — the stream ended early WITHOUT a cancel signal (server closed
///                 the connection, transient network hiccup); `.part` saved.
///                 Callers must treat this as a network error (retry with
///                 backoff), not as a pause — otherwise a flaky connection
///                 masquerades as the user hitting Stop (plan bug fix).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadOutcome {
  Completed,
  Interrupted,
  ShortRead,
  /// The stream does not line up with the bytes on disk: a `.part` offset that
  /// outlived its payload, or a server answering 206 from somewhere other than
  /// the requested offset. Seeking anyway would leave a hole of zeros inside a
  /// correctly sized archive — invisible for a release whose manifest carries
  /// no sha256. The partial file and its sidecar are dropped before returning,
  /// so the caller only has to retry.
  RestartRequired,
}

pub struct ServiceFiles {
  callback: Arc<NetSpeedCallback>,
}

impl ServiceFiles {
  pub fn new<F>(callback: F) -> Self
  where
    F: Fn(&str, &str, u64, u64, f64) + Send + Sync + 'static,
  {
    Self {
      callback: Arc::new(Box::new(callback)),
    }
  }

  pub async fn get_launcher_bg(&self, api_client: &ApiClient) -> Result<Vec<u8>> {
    let api = api_client.current_provider()?;

    api.get_launcher_bg().await
  }

  pub async fn download_blob_to_file(
    &self,
    api_client: &ApiClient,
    release_name: &str,
    direct_url: &str,
    total_bytes: &u64,
    output_path: impl AsRef<Path>,
    seek: &Option<u64>,
    mut rx: Receiver<()>,
  ) -> Result<DownloadOutcome> {
    let api = api_client.current_provider()?;
    let response = tokio::select! {
      biased;
      Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) = rx.recv() => return Ok(DownloadOutcome::Interrupted),
      result = crate::providers::Gitlab::rate_limit::during_install(api.get_blob_by_url_stream(direct_url, seek)) => result?,
    };
    self.write_stream(response, release_name, total_bytes, output_path.as_ref(), *seek, rx).await
  }

  async fn write_stream(
    &self,
    (mut stream, stream_start): crate::providers::dto::BlobStreamWithOffset,
    release_name: &str,
    total_bytes: &u64,
    output_path: &Path,
    seek: Option<u64>,
    mut rx: Receiver<()>,
  ) -> Result<DownloadOutcome> {
    let file_name = get_file_name(&output_path).ok_or_else(|| anyhow::anyhow!("download path has no file name"))?;
    if let (Some(dir), Some(name)) = (output_path.parent(), output_path.file_name()) {
      crate::utils::paths::check_install_path(dir, Path::new(name))?;
    }
    let part_file_path = format!(
      "{}.part",
      output_path.to_str()
        .ok_or_else(|| anyhow::anyhow!("download path is not valid UTF-8"))?
    );

    // Open the target file for writing. When the server ignored the Range
    // header (stream_start == 0 despite a requested resume offset) the body
    // starts from byte 0, so any stale partial bytes must be truncated —
    // appending at the old offset would corrupt the file.
    let requested_offset = seek.unwrap_or(0);

    // The resume offset comes from the `.part` sidecar, which is only a hint:
    // it can outlive the payload (cancelled run, antivirus quarantine, a
    // re-started download that never went through the resume triage). Seeking
    // past the real end of the file makes the OS zero-fill the gap, so the
    // archive ends up the right SIZE but full of holes — and a release whose
    // manifest carries no sha256 has nothing left to catch that: verification
    // passes, unpacking fails, and the file is marked terminally broken.
    //
    let on_disk_len = tokio::fs::metadata(&output_path).await.map(|m| m.len()).unwrap_or(0);
    if stream_start != 0 && stream_start != requested_offset && requested_offset <= on_disk_len {
      // A bad 206 does not invalidate the bytes already saved. Reject it
      // before opening the file and charge a normal no-progress attempt.
      anyhow::bail!("wrong range for '{}': requested {}, received {}", file_name, requested_offset, stream_start);
    }
    if stream_start > on_disk_len || (stream_start != 0 && stream_start != requested_offset) {
      // The bytes between what is on disk and where the stream begins are not
      // coming, so this attempt cannot produce a valid file. Throw the partial
      // payload and the stale offset away and let the caller retry — that
      // attempt will ask for the whole file.
      log::warn!(
        "Restarting {} from scratch: stream starts at {} but the file on disk holds {} bytes (requested offset {})",
        file_name,
        stream_start,
        on_disk_len,
        requested_offset
      );
      let _ = tokio::fs::remove_file(&output_path).await;
      let _ = tokio::fs::remove_file(&part_file_path).await;
      return Ok(DownloadOutcome::RestartRequired);
    }

    if requested_offset > 0 {
      log::info!("Resume '{}': requested={}, server offset={}, on disk={}, total={}", file_name, requested_offset, stream_start, on_disk_len, total_bytes);
    }
    let restart_from_zero = requested_offset > 0 && stream_start == 0;
    let mut file = if restart_from_zero || stream_start == 0 {
      // Truncate when starting from the beginning — a stale leftover tail from
      // a previous partial download would cause a redundant full re-download.
      if restart_from_zero {
        log::warn!(
          "Download restart from byte 0 for {}: server ignored the Range request (requested offset {})",
          file_name,
          requested_offset
        );
      }
      OpenOptions::new().write(true).create(true).truncate(true).open(&output_path).await?
    } else {
      OpenOptions::new().write(true).open(output_path).await?
    };

    let mut downloaded: u64 = 0;
    if stream_start > 0 {
      if file.metadata().await?.len() < stream_start {
        anyhow::bail!("partial file was truncated during resume");
      }
      file.set_len(stream_start).await?;
      file.seek(SeekFrom::Start(stream_start)).await?;
      downloaded = stream_start;
    }
    if restart_from_zero {
      // Drop the stale resume point right away: a crash mid-restart must not
      // resurrect the old (now invalid) offset from the .part sidecar file.
      Self::save_part_file(&part_file_path, 0).await?;
    }

    let start_time = Instant::now();
    // Persist the .part resume point often enough to survive abrupt kills…
    const PART_SAVE_INTERVAL: Duration = Duration::from_millis(250);
    // …but emit progress at ~2 Hz: the frontend rebuilds per-file progress
    // state on every event, so 10 events/s per active file froze the UI on
    // manifests with thousands of files.
    const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(500);
    let mut last_part_save = Instant::now();
    let mut last_emit = Instant::now();

    loop {
      let next = tokio::select! {
        biased;
        Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) = rx.recv() => {
          Self::persist_resume_point(&mut file, &part_file_path, downloaded).await?;
          (self.callback)(release_name, &file_name, downloaded, *total_bytes, 0.0);
          return Ok(DownloadOutcome::Interrupted);
        }
        next = stream.next() => next,
      };
      let Some(chunk) = next else { break };
      let chunk = match chunk {
        Ok(chunk) => chunk,
        Err(e) => {
          Self::persist_resume_point(&mut file, &part_file_path, downloaded).await?;
          (self.callback)(release_name, &file_name, downloaded, *total_bytes, 0.0);
          return Err(e.context("Error reading download stream"));
        }
      };
      let chunk_len = chunk.len() as u64;
      if chunk_len > total_bytes.saturating_sub(downloaded) {
        drop(file);
        let _ = tokio::fs::remove_file(output_path).await;
        let _ = tokio::fs::remove_file(&part_file_path).await;
        anyhow::bail!("response for '{}' exceeds {} bytes", file_name, total_bytes);
      }

      if let Err(e) = file.write_all(&chunk).await {
        // A failed write can be partial. Keep only the previously accepted
        // bytes actually on disk. If the disk cannot hold the sidecar, its
        // previous atomic checkpoint is still valid.
        if file.flush().await.is_ok() && file.sync_data().await.is_ok() {
          if let Ok(meta) = file.metadata().await {
            let _ = Self::save_part_file(&part_file_path, downloaded.min(meta.len())).await;
          }
        }
        return Err(e).context("Failed to write chunk to file");
      }
      downloaded += chunk_len;

      let now = Instant::now();
      if now.duration_since(last_part_save) >= PART_SAVE_INTERVAL {
        // Persist progress periodically so an abrupt process kill keeps the resume point.
        Self::persist_resume_point(&mut file, &part_file_path, downloaded).await?;
        last_part_save = now;
      }

      if now.duration_since(last_emit) >= PROGRESS_EMIT_INTERVAL {
        let elapsed = now.duration_since(start_time).as_secs_f64();
        let speed = if elapsed > 0.0 {
          (downloaded - stream_start) as f64 / elapsed
        } else {
          0.0
        };

        (self.callback)(release_name, &file_name, downloaded, total_bytes.clone(), speed);
        last_emit = now;
      }
    }

    // Stream ended without cancel — must have the full payload, otherwise this
    // is a short read (server closed the connection early) and must be
    // retried as a network error, not treated as a pause.
    if downloaded < *total_bytes {
      log::warn!(
        "Download short-read for {}: got {} of {} bytes; keeping .part for resume",
        file_name,
        downloaded,
        total_bytes
      );
      Self::persist_resume_point(&mut file, &part_file_path, downloaded).await?;
      (self.callback)(release_name, &file_name, downloaded, total_bytes.clone(), 0.0);
      return Ok(DownloadOutcome::ShortRead);
    }

    file.flush().await?;
    file.sync_data().await?;

    // Download finished successfully — remove `.part`.
    let _ = tokio::fs::remove_file(&part_file_path).await;

    (self.callback)(release_name, &file_name, downloaded, total_bytes.clone(), 0.0);
    Ok(DownloadOutcome::Completed)
  }

  // Persist the current downloaded byte count into a `.part` sidecar file.
  pub(crate) async fn save_part_file(path: &str, downloaded: u64) -> Result<()> {
    // Write number as string — robust and easy to debug.
    // Keep the previous offset until the new one is complete and durable.
    let pending = Path::new(path).with_file_name(format!(".gw-{}.tmp", uuid::Uuid::new_v4()));
    let _cleanup = scopeguard::guard(&pending, |p| { let _ = std::fs::remove_file(p); });
    let mut file = OpenOptions::new().write(true).create_new(true).open(&pending).await?;
    file.write_all(downloaded.to_string().as_bytes()).await?;
    // The sidecar is the resume point: if it survives a power loss while its
    // own content is still in the page cache, the next attempt resumes from a
    // byte count that was never recorded. `sync_all` on a ~10-byte file is
    // cheap and runs at most once per PART_SAVE_INTERVAL.
    file.flush().await?;
    file.sync_all().await?;
    drop(file);
    tokio::fs::rename(&pending, path).await?;
    scopeguard::ScopeGuard::into_inner(_cleanup);
    Ok(())
  }

  /// Flush the payload to the platter and only then record the resume point.
  /// The sidecar must never claim bytes the file does not hold: a `.part` ahead
  /// of its payload resumes into a hole of zeros, which a release without
  /// sha256 has nothing left to catch.
  ///
  /// `sync_data` (not `sync_all`, and NOT per chunk — only when the sidecar is
  /// rewritten) keeps the cost off the hot write path.
  async fn persist_resume_point(file: &mut tokio::fs::File, part_file_path: &str, downloaded: u64) -> Result<()> {
    file.flush().await?;
    file.sync_data().await?;
    Self::save_part_file(part_file_path, downloaded).await
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use bytes::Bytes;
  use crate::providers::dto::BlobStreamWithOffset;
  use futures_util::stream;
  use std::fs;

  fn chunks(start: u64, data: Vec<Result<Bytes>>) -> BlobStreamWithOffset {
    (Box::new(stream::iter(data)), start)
  }

  #[tokio::test]
  async fn a_broken_stream_resumes_verifies_and_extracts_a_zstd_archive() {
    use std::io::Write;
    use crate::service::download_worker::{verify_downloaded_file, VerifyResult};
    let root = std::env::temp_dir().join(format!("gw-данные-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let path = root.join("data1.zip");
    let part = root.join("data1.zip.part");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let data = b"some game data".repeat(100_000);
    let rel = "gamedata/тест/level.bin";
    zip.start_file(rel, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Zstd)).unwrap();
    zip.write_all(&data).unwrap();
    let bytes = Bytes::from(zip.finish().unwrap().into_inner());
    let len = bytes.len() as u64;
    let split = bytes.len() / 2;
    let svc = ServiceFiles::new(|_, _, _, _, _| {});
    let (tx, rx) = tokio::sync::broadcast::channel(1);
    let broken = chunks(0, vec![Ok(bytes.slice(..split)), Err(anyhow::anyhow!("connection reset"))]);
    assert!(svc.write_stream(broken, "v", &len, &path, None, rx).await.is_err());
    assert_eq!(fs::read_to_string(&part).unwrap(), split.to_string());
    let rest = chunks(split as u64, vec![Ok(bytes.slice(split..))]);
    assert_eq!(svc.write_stream(rest, "v", &len, &path, Some(split as u64), tx.subscribe()).await.unwrap(), DownloadOutcome::Completed);
    assert!(!part.exists());
    use sha2::{Digest, Sha256};
    let sha = format!("{:x}", Sha256::digest(&bytes));
    assert!(matches!(verify_downloaded_file(&path, len, Some(&sha)).await.unwrap(), VerifyResult::Ok));
    assert!(matches!(verify_downloaded_file(&path, len, Some("bad")).await.unwrap(), VerifyResult::HashMismatch { .. }));
    let unpack = crate::service::unpack::ServiceUnpacker::new(|_, _, _, _| {});
    unpack.extract_zip("v", "data1.zip", &path, &root.join("game"), false).unwrap();
    assert_eq!(fs::read(root.join("game").join(rel)).unwrap(), data);
    fs::remove_dir_all(&root).unwrap();
  }

  #[tokio::test]
  async fn short_response_ignored_range_wrong_offset_and_oversize() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let path = root.join("data1.zip");
    let svc = ServiceFiles::new(|_, _, _, _, _| {});
    let (tx, rx) = tokio::sync::broadcast::channel(1);
    let short = chunks(0, vec![Ok(Bytes::from("12"))]);
    assert_eq!(svc.write_stream(short, "v", &4, &path, None, rx).await.unwrap(), DownloadOutcome::ShortRead);
    let full = chunks(0, vec![Ok(Bytes::from("abcd"))]);
    assert_eq!(svc.write_stream(full, "v", &4, &path, Some(2), tx.subscribe()).await.unwrap(), DownloadOutcome::Completed);
    assert_eq!(fs::read(&path).unwrap(), b"abcd");
    fs::write(&path, b"ab").unwrap();
    ServiceFiles::save_part_file(&format!("{}.part", path.display()), 2).await.unwrap();
    assert!(svc.write_stream(chunks(1, vec![]), "v", &4, &path, Some(2), tx.subscribe()).await.is_err());
    assert_eq!(fs::read(&path).unwrap(), b"ab");
    assert_eq!(fs::read_to_string(format!("{}.part", path.display())).unwrap(), "2");
    assert_eq!(svc.write_stream(chunks(3, vec![]), "v", &4, &path, Some(3), tx.subscribe()).await.unwrap(), DownloadOutcome::RestartRequired);
    assert!(!path.exists());
    let long = chunks(0, vec![Ok(Bytes::from("12345"))]);
    assert!(svc.write_stream(long, "v", &4, &path, None, tx.subscribe()).await.is_err());
    assert!(!path.exists());
    fs::remove_dir_all(root).unwrap();
  }

  #[tokio::test]
  async fn frequent_disconnects_and_a_bad_checksum_require_only_one_clean_redownload() {
    use crate::service::download_worker::{discard_corrupt, read_part_offset, verify_downloaded_file, VerifyResult};
    use sha2::{Digest, Sha256};
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    scopeguard::defer! { let _ = fs::remove_dir_all(&root); }
    let file = root.join("data6.zip");
    let part = root.join("data6.zip.part");
    let body = Bytes::from((0..256 * 1024).map(|i| (i % 251) as u8).collect::<Vec<_>>());
    let sha = format!("{:x}", Sha256::digest(&body));
    let len = body.len() as u64;
    let (tx, _) = tokio::sync::broadcast::channel(1);
    let svc = ServiceFiles::new(|_, _, _, _, _| {});
    let mut offset = 0;
    for i in 0..16 {
      let end = offset + 8191 + i;
      let mut packets = vec![Ok(body.slice(offset as usize..end as usize))];
      if i % 2 == 0 {
        packets.push(Err(anyhow::anyhow!("connection reset")));
      }
      let result = svc.write_stream(chunks(offset, packets), "test", &len, &file, Some(offset), tx.subscribe()).await;
      if i % 2 == 0 {
        assert!(result.is_err());
      } else {
        assert_eq!(result.unwrap(), DownloadOutcome::ShortRead);
      }
      offset = read_part_offset(part.to_str().unwrap()).await;
      assert_eq!(offset, end);
      assert_eq!(fs::read(&file).unwrap(), &body[..offset as usize]);
    }
    let mut tail = body.slice(offset as usize..).to_vec();
    tail[12] ^= 1;
    let response = chunks(offset, vec![Ok(tail.into())]);
    assert_eq!(svc.write_stream(response, "test", &len, &file, Some(offset), tx.subscribe()).await.unwrap(), DownloadOutcome::Completed);
    assert!(matches!(verify_downloaded_file(&file, len, Some(&sha)).await.unwrap(), VerifyResult::HashMismatch { .. }));
    discard_corrupt(&file, &part).await.unwrap();
    assert!(!part.exists() && !file.exists());
    let clean = chunks(0, vec![Ok(body)]);
    assert_eq!(svc.write_stream(clean, "test", &len, &file, None, tx.subscribe()).await.unwrap(), DownloadOutcome::Completed);
    assert!(matches!(verify_downloaded_file(&file, len, Some(&sha)).await.unwrap(), VerifyResult::Ok));
  }

  #[tokio::test]
  async fn http_resume_obeys_content_range_and_preserves_a_valid_prefix() {
    use tokio::io::AsyncReadExt;
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let path = root.join("data1.zip");
    fs::write(&path, b"abc").unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/data1.zip", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
      for range in ["", "Content-Range: bytes 3-5/6\r\n"] {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = vec![];
        while !req.ends_with(b"\r\n\r\n") && req.len() < 8192 {
          req.push(socket.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&req).to_lowercase().contains("range: bytes=3-"));
        let head = format!("HTTP/1.1 206 Partial Content\r\n{range}Content-Length: 3\r\nConnection: close\r\n\r\ndef");
        socket.write_all(head.as_bytes()).await.unwrap();
      }
    });
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
    let request = || client.get(&url).header("Range", "bytes=3-").send();
    let invalid = request().await.unwrap();
    assert!(crate::utils::parse_strings::stream_offset(&invalid).is_err());
    let response = request().await.unwrap();
    let offset = crate::utils::parse_strings::stream_offset(&response).unwrap();
    let body = Box::new(response.bytes_stream().map(|r| r.map_err(anyhow::Error::from)));
    let svc = ServiceFiles::new(|_, _, _, _, _| {});
    let (_tx, rx) = tokio::sync::broadcast::channel(1);
    let status = svc.write_stream((body, offset), "v", &6, &path, Some(3), rx).await.unwrap();
    assert_eq!(status, DownloadOutcome::Completed);
    assert_eq!(fs::read(path).unwrap(), b"abcdef");
    server.await.unwrap();
    fs::remove_dir_all(root).unwrap();
  }

  #[tokio::test]
  async fn cancel_wakes_a_stalled_stream() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let path = root.join("data1.zip");
    let svc = ServiceFiles::new(|_, _, _, _, _| {});
    let (tx, rx) = tokio::sync::broadcast::channel(1);
    let task = svc.write_stream((Box::new(stream::pending()), 0), "v", &5, &path, None, rx);
    tx.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), task).await.unwrap().unwrap();
    assert_eq!(result, DownloadOutcome::Interrupted);
    assert_eq!(fs::read_to_string(root.join("data1.zip.part")).unwrap(), "0");
    fs::remove_dir_all(root).unwrap();
  }
}
