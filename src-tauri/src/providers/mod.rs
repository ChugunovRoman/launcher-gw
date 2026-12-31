pub mod ApiClient;
pub mod ApiProvider;
pub mod Github;
pub mod Gitlab;
pub mod dto;

// Keep the same stall protection when a provider rebuilds its client after
// loading credentials. File requests extend only the total deadline.
fn provider_client(headers: reqwest::header::HeaderMap) -> reqwest::Result<reqwest::Client> {
  use std::time::Duration;
  let builder = reqwest::Client::builder();
  #[cfg(test)]
  let builder = builder.no_proxy();
  builder.default_headers(headers)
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

// A response header timeout starts before the request body finishes streaming.
// Bound idle time instead, including the wait for the final server response.
async fn send_asset(
  method: reqwest::Method, url: &str, token: &str, size: u64,
  stream: Box<dyn futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send + Unpin>,
) -> anyhow::Result<()> {
  use futures_util::StreamExt;
  use std::time::Duration;
  let idle = Duration::from_secs(crate::consts::HTTP_REQUEST_TIMEOUT_SECS);
  let client = reqwest::Client::builder()
    .user_agent("GlobalWar-Launcher")
    .connect_timeout(Duration::from_secs(crate::consts::HTTP_CONNECT_TIMEOUT_SECS))
    .timeout(Duration::from_secs(crate::consts::DOWNLOAD_TOTAL_TIMEOUT_SECS));
  #[cfg(test)]
  let client = if url.starts_with("http://127.0.0.1:") { client.no_proxy() } else { client };
  let client = client.build()?;
  let (tx, mut rx) = tokio::sync::watch::channel(());
  let stream = stream.inspect(move |_| { tx.send_replace(()); });
  let mut request = client.request(method, url);
  if !token.is_empty() { request = request.bearer_auth(token); }
  let send = request.header("Content-Type", "application/octet-stream")
    .header("Content-Length", size).body(reqwest::Body::wrap_stream(stream)).send();
  tokio::pin!(send);
  loop {
    tokio::select! {
      result = &mut send => { result?.error_for_status()?; return Ok(()); }
      Ok(()) = rx.changed() => {}
      _ = tokio::time::sleep(idle) => anyhow::bail!("Upload stalled"),
    }
  }
}

#[tokio::test]
async fn asset_stream_survives_slow_response_and_reports_disconnect() {
  use std::io::{BufRead, BufReader, Read, Write};
  let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
  let url = format!("http://{}/asset", server.local_addr().unwrap());
  let task = std::thread::spawn(move || {
    for verb in ["POST", "POST", "PUT"] {
      let (socket, _) = server.accept().unwrap();
      let mut input = BufReader::new(socket);
      let mut line = String::new();
      input.read_line(&mut line).unwrap();
      assert!(line.starts_with(verb));
      loop {
        line.clear();
        assert_ne!(input.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" { break; }
      }
      let mut bytes = [0; 7];
      input.read_exact(&mut bytes).unwrap();
      assert_eq!(&bytes, b"archive");
      if verb == "PUT" {
        std::thread::sleep(std::time::Duration::from_millis(50));
        input.get_mut().write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n").unwrap();
      }
    }
  });
  for method in [reqwest::Method::POST, reqwest::Method::POST, reqwest::Method::PUT] {
    let body = Box::new(futures_util::stream::iter([Ok(bytes::Bytes::from_static(b"archive"))]));
    let result = send_asset(method.clone(), &url, "", 7, body).await;
    assert_eq!(result.is_ok(), method == reqwest::Method::PUT, "{result:?}");
  }
  task.join().unwrap();
}

// Only for developer reads. Release metadata can contain arbitrary URLs.
// Never give a foreign origin the selected provider's default credentials.
pub(crate) fn owns_provider_url(id: &str, url: &str) -> bool {
  let Ok(url) = reqwest::Url::parse(url) else { return false };
  if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
    return false;
  }
  match (id, url.host_str()) {
    (crate::consts::GITHUB_PID, Some("api.github.com")) => url.path().starts_with("/repos/"),
    (crate::consts::GITHUB_PID, Some("github.com" | "raw.githubusercontent.com")) => {
      url.path().starts_with("/Global-War-Releases/") || url.path().starts_with("/ChugunovRoman/")
    }
    (crate::consts::GITLAB_PID, Some("gitlab.com")) => url.path().starts_with("/api/v4/"),
    _ => false,
  }
}

pub(crate) fn dev_http(api: &(dyn ApiProvider::ApiProvider + Send + Sync), url: &str) -> reqwest::Client {
  if owns_provider_url(api.id(), url) {
    api.provider_http()
  } else {
    crate::utils::http_cache::SHARED_CLIENT.clone()
  }
}

#[cfg(test)]
mod developer_requests {
  use super::*;
  use super::ApiProvider::ApiProvider;
  use std::sync::Arc;

  #[test]
  fn credentials_are_scoped_to_the_matching_service() {
    use crate::consts::{GITHUB_PID, GITLAB_PID};
    let github = "https://api.github.com/repos/ChugunovRoman/xray-16/releases?per_page=30";
    let gitlab = "https://gitlab.com/api/v4/projects/42/repository/files/manifest.json/raw";
    assert!(owns_provider_url(GITHUB_PID, github));
    assert!(owns_provider_url(GITLAB_PID, gitlab));
    assert!(!owns_provider_url(GITLAB_PID, github));
    assert!(!owns_provider_url(GITHUB_PID, gitlab));
    for url in [
      "http://api.github.com/repos/a", "https://api.github.com.evil.example/repos/a",
      "https://api.github.com@evil.example/repos/a", "https://api.github.com:8443/repos/a",
      "https://github.com/unrelated/repo", "https://release-assets.githubusercontent.com/files/a",
    ] {
      assert!(!owns_provider_url(GITHUB_PID, url));
    }
  }

  #[tokio::test]
  async fn github_reads_use_the_saved_token_with_gitlab_selected() {
    use crate::consts::{GITHUB_PID, GITLAB_PID};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut client = ApiClient::ApiClient::ApiClient::new(Arc::new(|_| {}));
    let gh = Github::Github::Github::new(crate::consts::GITHUB_API_HOST, false, Arc::new(|_| {})).unwrap();
    let gl = Gitlab::Gitlab::Gitlab::new(crate::consts::GITLAB_API_HOST, true, Arc::new(|_| {})).unwrap();
    gl.set_token("fake-gl".into()).unwrap();
    client.register_provider(gh);
    client.register_provider(gl);
    client.set_current_provider(GITLAB_PID).unwrap();
    let github = client.get_provider(GITHUB_PID).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dest = format!("http://{}/", listener.local_addr().unwrap());
    for (provider, url, token) in [
      (github, "https://api.github.com/repos/a/tags", ""),
      (github, "https://api.github.com/repos/a/releases", "fake-gh"),
      (client.current_provider().unwrap(), "https://gitlab.com/api/v4/projects/42", "fake-gl"),
    ] {
      provider.set_token(token.into()).unwrap();
      // Only a local listener ever receives the synthetic credentials.
      let http = dev_http(provider, url);
      let request = http.get(&dest).send();
      let serve = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let headers = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await.unwrap();
        headers
      };
      let (response, headers) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(request, serve)
      }).await.unwrap();
      response.unwrap();
      let auth = headers.lines().find(|line| line.starts_with("authorization:"));
      assert_eq!(auth.map(str::to_owned), (!token.is_empty()).then(|| format!("authorization: bearer {token}")));
    }
  }
}
