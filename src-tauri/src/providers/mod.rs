pub mod ApiClient;
pub mod ApiProvider;
pub mod Github;
pub mod Gitlab;
pub mod dto;

// Keep the same stall protection when a provider rebuilds its client after
// loading credentials. File requests extend only the total deadline.
fn provider_client(headers: reqwest::header::HeaderMap) -> reqwest::Result<reqwest::Client> {
  use std::time::Duration;
  reqwest::Client::builder()
    .default_headers(headers)
    .connect_timeout(Duration::from_secs(crate::consts::HTTP_CONNECT_TIMEOUT_SECS))
    .timeout(Duration::from_secs(crate::consts::HTTP_REQUEST_TIMEOUT_SECS))
    .read_timeout(Duration::from_secs(crate::consts::HTTP_READ_TIMEOUT_SECS))
    .build()
}

// The byte offsets and checksums refer to the unmodified archive. Revalidate
// the cached object, including on a fresh GET after a checksum failure.
fn blob_request(get: reqwest::RequestBuilder, seek: Option<u64>) -> reqwest::RequestBuilder {
  use reqwest::header::{ACCEPT_ENCODING, CACHE_CONTROL, RANGE};
  let request = get
    .header(ACCEPT_ENCODING, "identity")
    .header(CACHE_CONTROL, "no-cache, no-transform")
    .timeout(std::time::Duration::from_secs(crate::consts::DOWNLOAD_TOTAL_TIMEOUT_SECS));
  match seek {
    Some(offset) if offset > 0 => request.header(RANGE, format!("bytes={}-", offset)),
    _ => request,
  }
}

async fn open_blob(get: reqwest::RequestBuilder, seek: Option<u64>) -> anyhow::Result<dto::BlobStreamWithOffset> {
  use anyhow::Context;
  use futures_util::StreamExt;

  // Preserve typed HTTP failures for retry decisions. The response can be an
  // arbitrary HTML document and the redirect URL can contain a signed query.
  let response = Gitlab::rate_limit::send_read(blob_request(get, seek))
    .await
    .context("Failed to send blob download request")?;
  crate::utils::paths::assert_download_url_allowed(response.url().as_str())?;
  let response = response.error_for_status().map_err(reqwest::Error::without_url)?;
  // A server can ignore Range and send the entire object starting at zero.
  let start = crate::utils::parse_strings::stream_offset(&response)?;
  let stream = response.bytes_stream().map(|res| {
    res.map_err(reqwest::Error::without_url).context("Error reading chunk from response stream")
  });
  Ok((Box::new(stream), start))
}

#[test]
fn archive_requests_revalidate_without_changing_the_byte_range() {
  let client = provider_client(Default::default()).unwrap();
  for start in [None, Some(0), Some(123)] {
    let r = blob_request(client.get("https://gitlab.com/example"), start).build().unwrap();
    assert_eq!(r.headers()["accept-encoding"], "identity");
    assert_eq!(r.headers()["cache-control"], "no-cache, no-transform");
    assert_eq!(r.headers().get("range").map(|v| v.to_str().unwrap()), start.filter(|v| *v > 0).map(|_| "bytes=123-"));
  }
}
