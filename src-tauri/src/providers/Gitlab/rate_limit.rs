//! GitLab throttles API calls and package downloads independently. Retry the
//! original read (including its Range/ETag), never a redirect or a write.
use chrono::{DateTime, Utc};
use reqwest::{Method, RequestBuilder, Response, StatusCode, header::HeaderMap};
use std::{sync::LazyLock, time::Duration};
use tokio::sync::watch;

// A permanently rate-limited endpoint must not put an install in an endless
// loop. Do not retry earlier than GitLab requested, even at the limit.
const MAX_RETRIES: u32 = 12;
const MAX_WAIT: u64 = 15 * 60;
// GitLab can return a full hour. Only user-initiated cancellable transfers
// should wait that long. Keep metadata refresh and startup bounded separately.
const INSTALL_WAIT: u64 = 65 * 60;
tokio::task_local! { static INSTALL_READ: (); }

pub(crate) async fn during_install<F: std::future::Future>(read: F) -> F::Output {
  INSTALL_READ.scope((), read).await
}

#[derive(Debug)]
pub(crate) struct RateLimitExceeded;

impl std::fmt::Display for RateLimitExceeded {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("GitLab HTTP 429: automatic retry limit reached")
  }
}

impl std::error::Error for RateLimitExceeded {}

// The UI indicator stays on until the last parallel waiter resumes or is
// cancelled. A dropped future also drops the guard below.
static WAITING: LazyLock<watch::Sender<usize>> = LazyLock::new(|| watch::channel(0).0);

pub(crate) fn subscribe() -> watch::Receiver<usize> {
  WAITING.subscribe()
}

fn retry_seconds(headers: &HeaderMap, retries: u32) -> u64 {
  let header = |key: &str| headers.get(key)?.to_str().ok().map(str::trim);
  let date = |s: &str| DateTime::parse_from_rfc2822(s).ok().map(|t| t.timestamp());
  let now = header("date").and_then(date).unwrap_or_else(|| Utc::now().timestamp());
  let until = |epoch: i64| epoch.saturating_sub(now).max(1) as u64;
  if let Some(value) = header("retry-after") {
    if let Ok(seconds) = value.parse::<u64>() {
      return seconds.max(1);
    }
    if let Some(when) = date(value) {
      return until(when);
    }
  }
  for key in ["ratelimit-reset", "x-ratelimit-reset"] {
    if let Some(epoch) = header(key).and_then(|v| v.parse::<i64>().ok()).filter(|v| *v > now) {
      return until(epoch);
    }
  }
  (5 << retries.min(4)).min(60)
}

// Shared cache and download paths also serve GitHub and third-party URLs.
pub(crate) async fn send_read(builder: RequestBuilder) -> anyhow::Result<Response> {
  let (client, request) = builder.build_split();
  let request = request.map_err(reqwest::Error::without_url)?;
  if request.url().host_str() != Some("gitlab.com") {
    return Ok(client.execute(request).await.map_err(reqwest::Error::without_url)?);
  }
  send_gitlab(client, request).await
}

pub(super) async fn send_api(builder: RequestBuilder) -> anyhow::Result<Response> {
  let (client, request) = builder.build_split();
  send_gitlab(client, request?).await
}

async fn send_gitlab(client: reqwest::Client, request: reqwest::Request) -> anyhow::Result<Response> {
  if !matches!(*request.method(), Method::GET | Method::HEAD) || request.body().is_some() {
    return Ok(client.execute(request).await.map_err(reqwest::Error::without_url)?);
  }
  let mut remaining = INSTALL_READ.try_with(|_| INSTALL_WAIT).unwrap_or(MAX_WAIT);
  for retries in 0..=MAX_RETRIES {
    let next = request.try_clone().ok_or_else(|| anyhow::anyhow!("Cannot repeat GitLab read"))?;
    let response = client.execute(next).await.map_err(reqwest::Error::without_url)?;
    if response.status() != StatusCode::TOO_MANY_REQUESTS {
      return Ok(response);
    }
    let seconds = retry_seconds(response.headers(), retries);
    drop(response);
    if retries == MAX_RETRIES || seconds > remaining {
      log::warn!("GitLab HTTP 429: requested {}s after {} retries, {}s remaining", seconds, retries, remaining);
      return Err(RateLimitExceeded.into());
    }
    remaining -= seconds;
    log::warn!("GitLab HTTP 429: retry {}/{} in {}s", retries + 1, MAX_RETRIES, seconds);
    WAITING.send_modify(|n| *n += 1);
    let _waiting = scopeguard::guard((), |_| WAITING.send_modify(|n| *n -= 1));
    tokio::time::sleep(Duration::from_secs(seconds)).await;
  }
  unreachable!()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::providers::Gitlab::{Gitlab::Gitlab, release::__get_updates_repos_by_name};
  use std::sync::Arc;
  use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

  #[test]
  fn retry_after_has_priority_and_uses_server_clock() {
    let mut headers = HeaderMap::new();
    assert_eq!((0..7).map(|i| retry_seconds(&headers, i)).collect::<Vec<_>>(), [5, 10, 20, 40, 60, 60, 60]);
    headers.insert("date", "Thu, 01 Jan 1970 00:01:00 GMT".parse().unwrap());
    headers.insert("x-ratelimit-reset", "81".parse().unwrap());
    assert_eq!(retry_seconds(&headers, 0), 21);
    headers.insert("ratelimit-reset", "100".parse().unwrap());
    headers.insert("retry-after", "invalid".parse().unwrap());
    assert_eq!(retry_seconds(&headers, 0), 40);
    headers.insert("retry-after", "Thu, 01 Jan 1970 00:02:05 GMT".parse().unwrap());
    assert_eq!(retry_seconds(&headers, 0), 65);
    headers.insert("retry-after", "0".parse().unwrap());
    assert_eq!(retry_seconds(&headers, 0), 1);
    headers.insert("retry-after", "67".parse().unwrap());
    assert_eq!(retry_seconds(&headers, 0), 67);
  }

  async fn server(responses: Vec<(&'static str, &'static str)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
      let mut requests = Vec::new();
      for (status, body) in responses {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
          assert!(bytes.len() < 16384);
          bytes.push(socket.read_u8().await.unwrap());
        }
        requests.push(String::from_utf8(bytes).unwrap());
        let reply = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        socket.write_all(reply.as_bytes()).await.unwrap();
      }
      requests
    });
    (host, task)
  }

  const LIMITED: (&str, &str) = ("429 Too Many Requests\r\nRetry-After: 1", "Rate limit exceeded");

  #[tokio::test]
  async fn gitlab_group_projects_recovers_in_place_after_two_limits() {
    let projects = r#"[{"id":85293083,"name":"updates_1","path":"updates_1","ssh_url_to_repo":""}]"#;
    let (host, task) = server(vec![LIMITED, LIMITED, ("200 OK", projects)]).await;
    let gitlab = Gitlab::new(&host, true, Arc::new(|_| {})).unwrap();
    *crate::utils::locks::lock(&gitlab.client) = reqwest::Client::builder().no_proxy().build().unwrap();
    let start = tokio::time::Instant::now();
    let result = __get_updates_repos_by_name(&gitlab, "139418034").await.unwrap();
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert_eq!(result[0].id, 85293083);
    let requests = task.await.unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|r| r.starts_with("GET /groups/139418034/projects?per_page=100&page=1 ")));
  }

  #[tokio::test]
  async fn gitlab_retry_keeps_range_etag_and_credentials() {
    let (url, task) = server(vec![LIMITED, ("206 Partial Content\r\nContent-Range: bytes 4-6/7", "end")]).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let req = crate::providers::blob_request(client.get(url).bearer_auth("test-only").header("if-none-match", "\"tag\""), Some(4));
    let response = send_api(req).await.unwrap();
    assert_eq!(crate::utils::parse_strings::stream_offset(&response).unwrap(), 4);
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"end");
    let requests = task.await.unwrap();
    assert_eq!(requests[0], requests[1]);
    for header in ["range: bytes=4-", "if-none-match: \"tag\"", "authorization: bearer test-only", "accept-encoding: identity"] {
      assert!(requests[1].to_lowercase().contains(header));
    }
  }

  #[tokio::test]
  async fn gitlab_sleep_is_cancellable_before_next_attempt() {
    let (url, task) = server(vec![("429 Too Many Requests\r\nRetry-After: 3600", "")]).await;
    let cancel = crate::handlers::start_download_version::CancelHandle::new();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = cancel.wait_for(during_install(send_api(client.get(url))));
    let stop = async {
      assert_eq!(task.await.unwrap().len(), 1);
      tokio::time::sleep(Duration::from_millis(100)).await;
      cancel.cancel();
    };
    let (result, _) = tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(request, stop) }).await.unwrap();
    assert_eq!(result.unwrap_err(), crate::consts::ERR_USER_CANCELLED);
  }

  #[tokio::test]
  async fn gitlab_retry_respects_budget_and_leaves_other_statuses_and_writes_alone() {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = server(vec![("429 Too Many Requests\r\nRetry-After: 18446744073709551615", "")]).await;
    assert!(send_api(client.get(url)).await.unwrap_err().is::<RateLimitExceeded>());
    assert_eq!(task.await.unwrap().len(), 1);
    let (url, task) = server(vec![("403 Forbidden", ""), LIMITED, LIMITED]).await;
    assert_eq!(send_api(client.get(&url)).await.unwrap().status(), 403);
    assert_eq!(send_api(client.post(&url)).await.unwrap().status(), 429);
    assert_eq!(send_read(client.get(&url)).await.unwrap().status(), 429);
    assert_eq!(task.await.unwrap().len(), 3);
  }
}
