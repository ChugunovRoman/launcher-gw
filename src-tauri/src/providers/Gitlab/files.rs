use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use std::collections::HashMap;

use crate::{
  consts::{REPO_LAUNCGER_ID, CACHE_TTL_RAW_FILE_SECS},
  providers::{
    Gitlab::{Gitlab::Gitlab, issues::*, models::*},
    dto::{BlobStreamWithOffset, Manifest, TreeItem},
  },
  utils::http_cache,
};

pub async fn __get_file_raw(s: &Gitlab, project_id: &str, file_path: &str) -> Result<Vec<u8>> {
  let url = format!("{}/projects/{}/repository/files/{}/raw?ref=master", s.host, project_id, file_path);
  let cached = s.get_cached(&url, Duration::from_secs(CACHE_TTL_RAW_FILE_SECS)).await?;
  Ok(cached.bytes)
}

pub async fn __get_blob_stream(
  s: &Gitlab,
  project_id: &str,
  blob_sha: &str,
  seek: &Option<u64>,
) -> Result<BlobStreamWithOffset> {
  let url = format!("{}/projects/{}/repository/blobs/{}/raw", s.host, project_id, blob_sha);

  __get_blob_by_url_stream(s, &url, seek).await
}
pub async fn __get_blob_direct_url(s: &Gitlab, project_id: &str, blob_sha: &str) -> String {
  let url = format!("{}/projects/{}/repository/blobs/{}/raw", s.host, project_id, blob_sha);

  url
}

pub async fn __get_blob_by_url_stream(s: &Gitlab, url: &str, seek: &Option<u64>) -> Result<BlobStreamWithOffset> {
  crate::utils::paths::assert_download_url_allowed(url)?;

  // Only ask for a Range when there is a real resume offset.
  let resume_from = seek.filter(|bytes| *bytes > 0);

  // Lift the client's 120 s TOTAL deadline for this request: it covers the
  // response body, so it cut every game-file download off at two minutes no
  // matter how healthy the connection was. Stalls are caught by the client's
  // read timeout (gap between chunks); this ceiling is only a backstop.
  let download_timeout = std::time::Duration::from_secs(crate::consts::DOWNLOAD_TOTAL_TIMEOUT_SECS);

  let response = match resume_from {
    Some(bytes) => s
      .get(url)
      .timeout(download_timeout)
      .header("Range", format!("bytes={}-", bytes))
      .send()
      .await
      .context("Failed to send blob download request")?,
    None => s
      .get(url)
      .timeout(download_timeout)
      .send()
      .await
      .context("Failed to send blob download request")?,
  };

  crate::utils::paths::assert_download_url_allowed(response.url().as_str())?;

  if !response.status().is_success() {
    let status = response.status();
    let body = response.text().await.unwrap_or_else(|_| "<failed to read response body>".to_string());
    bail!("__get_blob_by_url_stream, Error API GitLab: {} – {}", status, body);
  }

  // A server may ignore the Range header and answer 200 with the FULL body.
  // Appending that body at the resume offset would corrupt the file, so report
  // the real stream start and let the caller restart from scratch when needed.
  let stream_start = if let Some(bytes) = resume_from {
    if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
      response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(crate::utils::parse_strings::parse_content_range_start)
        .unwrap_or(bytes)
    } else {
      log::warn!(
        "__get_blob_by_url_stream: server ignored Range (status {}), stream starts at 0",
        response.status()
      );
      0
    }
  } else {
    0
  };

  Ok((
    Box::new(response.bytes_stream().map(|res| res.context("Error reading chunk from response stream"))),
    stream_start,
  ))
}

pub async fn __tree(s: &Gitlab, repo_id: &str, search_params: HashMap<String, String>) -> Result<Vec<TreeItem>> {
  let params = search_params.iter().map(|v| format!("{}={}", v.0, v.1)).collect::<Vec<_>>().join("&");
  let mut url = format!("{}/projects/{}/repository/tree", s.host, repo_id);

  if search_params.len() > 0 {
    url = format!("{}?{}", &url, &params);
  }

  let resp = s
    .get(&url)
    .send()
    .await
    .with_context(|| format!("Failed to fetch file list of repository {} tree, params: {:?}", &repo_id, &params))?;

  if !resp.status().is_success() {
    let status = resp.status();
    let body = resp.text().await?;
    bail!("GitLab API error ({}): {} url: {}", status, body, url);
  }

  let items: Vec<TreeItemGitlab> = resp
    .json()
    .await
    .with_context(|| format!("Failed to parse JSON while get file liest, repo: {}, params: {}", &repo_id, &params))?;

  let common: Vec<TreeItem> = items
    .iter()
    .map(|item| TreeItem {
      id: item.id.clone(),
      project_id: repo_id.to_string(),
      name: item.name.clone(),
      path: item.path.clone(),
      item_type: item.item_type.clone(),
    })
    .collect();

  Ok(common)
}

pub async fn __get_full_tree(s: &Gitlab, repo_id: &str) -> Result<Vec<TreeItem>> {
  let mut all_files = Vec::new();
  let mut page: u16 = 1;

  loop {
    let search_params = HashMap::from([("page".to_owned(), page.to_string()), ("per_page".to_owned(), "100".to_owned())]);

    let items = __tree(s, repo_id, search_params)
      .await
      .with_context(|| format!("Failed to fetch page {} of repository tree", page))?;

    if items.is_empty() {
      break;
    }

    all_files.extend(items);

    page += 1;
  }

  Ok(all_files)
}

pub async fn __load_manifest(s: &Gitlab) -> Result<()> {
  let max_size = { crate::utils::locks::lock(&s.manifest).max_size.clone() };

  if max_size > 0 {
    return Ok(());
  }

  // let search_params = HashMap::from([("in".to_owned(), "title".to_owned()), ("search".to_owned(), "mainfest.json".to_owned())]);
  // let issue = __find_issue(s, &REPO_LAUNCGER_ID.to_string(), search_params).await?;

  // if issue.len() == 0 {
  //   bail!("Issue mainfest.json NOT FOUND!")
  // }

  let str = "{\"root_id\": 122475050,\"max_size\": 10200547328}".to_owned();
  let manifest: Manifest = serde_json::from_str(&str)?;
  // let manifest: Manifest = serde_json::from_str(&issue[0].description)?;

  *crate::utils::locks::lock(&s.manifest) = manifest;

  Ok(())
}

pub async fn __get_launcher_bg(s: &Gitlab) -> Result<Vec<u8>> {
  __get_file_raw(s, &REPO_LAUNCGER_ID.to_string(), "data%2Fbg%2Fbg.jpg").await
}

pub async fn __get_file_content_size(s: &Gitlab, direct_url: &str) -> Result<u64> {
  let resp = s
    .head(direct_url)
    .send()
    .await
    .context("Failed to send request to GitLab (__get_file_content_size)")?;

  if !resp.status().is_success() {
    let status = resp.status();
    let body = resp.text().await.unwrap_or_else(|_| "No body".to_string());
    bail!("__get_file_content_size, GitLab API error {}: {} url: {}", status, body, direct_url);
  }

  let mut size: u64 = 0;
  if let Some(header) = resp.headers().get("content-length") {
    size = header.to_str()?.parse()?;
  };

  Ok(size)
}

pub async fn __add_file_to_repo(s: &Gitlab, repo_id: &str, file_name: &str, content: &str, commmit_msg: &str, branch: &str) -> Result<()> {
  let url = format!("{}/projects/{}/repository/files/{}", s.host, repo_id, file_name);
  let data = AddFileContentBodyGitlab {
    content: content.to_string(),
    commit_message: commmit_msg.to_string(),
    branch: branch.to_string(),
  };

  // GitLab Files API: POST = create, PUT = update.
  // Try POST first; if the file already exists (400), fall back to PUT.
  let resp = s
    .post(&url)
    .json(&data)
    .send()
    .await
    .context("Failed to send request to Gitlab (__add_file_to_repo POST)")?;

  if resp.status().is_success() {
    return Ok(());
  }

  let post_status = resp.status();
  let post_body = resp.text().await.unwrap_or_else(|_| "No body".to_string());

  // 400 "file already exists" — retry with PUT.
  if post_status == reqwest::StatusCode::BAD_REQUEST {
    log::debug!("__add_file_to_repo: POST returned 400 (file exists), retrying with PUT");
    let resp_put = s
      .put(&url)
      .json(&data)
      .send()
      .await
      .context("Failed to send request to Gitlab (__add_file_to_repo PUT)")?;

    if resp_put.status().is_success() {
      return Ok(());
    }

    let put_status = resp_put.status();
    let put_body = resp_put.text().await.unwrap_or_else(|_| "No body".to_string());
    bail!(
      "__add_file_to_repo, Gitlab API error (POST {}: {} then PUT {}: {}), url: {}",
      post_status, post_body, put_status, put_body, url,
    );
  }

  bail!("__add_file_to_repo, Gitlab API error {}: {} data: {:?} url: {}", post_status, post_body, data, url);
}

/// A binary file (an image of the version media / news): the Files API with `encoding: base64`; the path is
/// URL-encoded (`media%2Fgw%2Fa.webp`). POST creates, a 400 "already exists" falls back to PUT.
pub async fn __add_binary_file_to_repo(s: &Gitlab, repo_id: &str, file_path: &str, content: &[u8], commmit_msg: &str, branch: &str) -> Result<()> {
  let url = format!("{}/projects/{}/repository/files/{}", s.host, repo_id, encode_file_path(file_path));
  let data = AddFileContentBodyGitlabBase64 {
    content: base64::engine::general_purpose::STANDARD.encode(content),
    commit_message: commmit_msg.to_string(),
    branch: branch.to_string(),
    encoding: "base64".to_string(),
  };
  let resp = s.post(&url).json(&data).send().await.context("Failed to send request to Gitlab (__add_binary_file_to_repo POST)")?;
  if resp.status().is_success() {
    return Ok(());
  }
  let post_status = resp.status();
  let post_body = resp.text().await.unwrap_or_else(|_| "No body".to_string());
  if post_status == reqwest::StatusCode::BAD_REQUEST {
    let resp_put = s.put(&url).json(&data).send().await.context("Failed to send request to Gitlab (__add_binary_file_to_repo PUT)")?;
    if resp_put.status().is_success() {
      return Ok(());
    }
    let put_status = resp_put.status();
    let put_body = resp_put.text().await.unwrap_or_else(|_| "No body".to_string());
    bail!("__add_binary_file_to_repo, Gitlab API error (POST {}: {} then PUT {}: {}), url: {}", post_status, post_body, put_status, put_body, url);
  }
  bail!("__add_binary_file_to_repo, Gitlab API error {}: {} url: {}", post_status, post_body, url)
}

/// Does `file_path` exist on `branch` (Files API HEAD: 200 / 404).
pub async fn __repo_file_exists(s: &Gitlab, repo_id: &str, file_path: &str, branch: &str) -> Result<bool> {
  let url = format!("{}/projects/{}/repository/files/{}?ref={}", s.host, repo_id, encode_file_path(file_path), branch);
  let resp = s.head(&url).send().await.context("Failed to send request to Gitlab (__repo_file_exists)")?;
  match resp.status() {
    st if st.is_success() => Ok(true),
    reqwest::StatusCode::NOT_FOUND => Ok(false),
    st => bail!("__repo_file_exists, Gitlab API error {} url: {}", st, url),
  }
}

/// A file of a repo through the Files API (`/raw`): consistent right after a write.
pub async fn __read_repo_file(s: &Gitlab, repo_id: &str, file_path: &str, branch: &str) -> Result<Option<Vec<u8>>> {
  let url = format!("{}/projects/{}/repository/files/{}/raw?ref={}", s.host, repo_id, encode_file_path(file_path), branch);
  let resp = s.get(&url).send().await.context("Failed to send request to Gitlab (__read_repo_file)")?;
  match resp.status() {
    st if st.is_success() => Ok(Some(resp.bytes().await.context("__read_repo_file: body")?.to_vec())),
    reqwest::StatusCode::NOT_FOUND => Ok(None),
    st => bail!("__read_repo_file, Gitlab API error {} url: {}", st, url),
  }
}

/// A repo path for the Files API: `/` and the characters a URL path cannot hold are percent-encoded.
fn encode_file_path(path: &str) -> String {
  path
    .bytes()
    .map(|b| match b {
      b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
      _ => format!("%{:02X}", b),
    })
    .collect()
}

pub async fn __upload_release_file(
  s: &Gitlab,
  url: &str,
  content_length: u64,
  stream: Box<dyn Stream<Item = std::io::Result<Bytes>> + Send + Unpin>,
) -> Result<()> {
  let response = s
    .put(url)
    .body(reqwest::Body::wrap_stream(stream))
    .header("Content-Length", content_length.to_string())
    .send()
    .await?;

  if response.status().is_success() {
    Ok(())
  } else {
    Err(anyhow::anyhow!("Upload failed, url: {}: {}", url, response.status()))
  }
}
