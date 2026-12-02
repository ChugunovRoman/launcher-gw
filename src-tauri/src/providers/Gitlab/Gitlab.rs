use std::{
  collections::HashMap,
  sync::{Arc, Mutex},
  time::{Duration, Instant},
};

use anyhow::Result;
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::Stream;
use reqwest::{
  Client,
  header::{AUTHORIZATION, HeaderMap, HeaderValue},
};

use crate::{
  consts::{GITLAB_PID, REPO_LAUNCGER_ID},
  providers::{
    ApiProvider::ApiProvider,
    Gitlab::{files::*, group::*, issues::*, launcher::*, release::*, repo::*},
    dto::{Issue, *},
  },
  service::main::LogCallback,
  utils::http_cache,
};
use rand_agents::user_agent;

#[derive(Clone)]
pub struct Gitlab {
  pub host: String,
  pub client: Arc<Mutex<Client>>,
  pub suppot_subgroups: bool,

  pub status: Arc<Mutex<ProviderStatus>>,
  pub manifest: Arc<Mutex<Manifest>>,

  pub logger: LogCallback,

  token: Arc<Mutex<String>>,
}

impl Gitlab {
  pub fn new(h: &str, suppot_subgroups: bool, logger: LogCallback) -> Result<Self> {
    let ua = user_agent();
    log::info!("Start init Gitlab client with User-Agent: {}", &ua);

    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
      reqwest::header::USER_AGENT,
      reqwest::header::HeaderValue::from_str(&ua)?,
    );
    let client = Client::builder()
      .default_headers(headers)
      // Without timeouts a silently dropping network (captive portal,
      // firewall) leaves the request pending forever, and the startup
      // task holds the Service lock while it waits.
      .connect_timeout(std::time::Duration::from_secs(crate::consts::HTTP_CONNECT_TIMEOUT_SECS))
      .timeout(std::time::Duration::from_secs(crate::consts::HTTP_REQUEST_TIMEOUT_SECS))
      // `timeout` above is a TOTAL deadline that includes the response body,
      // which is wrong for a multi-GB download; the per-request override in
      // `__get_blob_by_url_stream` lifts it. This one bounds a dead connection
      // instead: it caps the gap BETWEEN reads and resets on every chunk.
      .read_timeout(std::time::Duration::from_secs(crate::consts::HTTP_READ_TIMEOUT_SECS))
      .build()?;

    Ok(Self {
      host: h.to_string(),
      client: Arc::new(Mutex::new(client)),
      status: Arc::new(Mutex::new(ProviderStatus {
        available: false,
        latency_ms: None,
      })),
      suppot_subgroups,
      manifest: Arc::new(Mutex::new(Manifest { root_id: None, max_size: 0 })),
      token: Arc::new(Mutex::new("".to_owned())),
      logger,
    })
  }

  pub fn get_client(&self) -> Client {
    crate::utils::locks::lock(&self.client).clone()
  }
  pub fn get(&self, url: &str) -> reqwest::RequestBuilder {
    self.get_client().get(url)
  }
  pub fn post(&self, url: &str) -> reqwest::RequestBuilder {
    self.get_client().post(url)
  }
  pub fn put(&self, url: &str) -> reqwest::RequestBuilder {
    self.get_client().put(url)
  }
  pub fn delete(&self, url: &str) -> reqwest::RequestBuilder {
    self.get_client().delete(url)
  }
  pub fn head(&self, url: &str) -> reqwest::RequestBuilder {
    self.get_client().head(url)
  }

  /// GET with ETag disk cache (same semantics as Github::get_cached).
  pub async fn get_cached(
    &self,
    url: &str,
    ttl: Duration,
  ) -> anyhow::Result<http_cache::CachedBody> {
    let client = self.get_client();
    http_cache::fetch(&client, url, ttl).await
  }
}

#[async_trait]
impl ApiProvider for Gitlab {
  fn set_token(&self, token: String) -> Result<()> {
    *crate::utils::locks::lock(&self.token) = token.clone();

    let ua = user_agent();
    let mut headers = HeaderMap::new();
    headers.insert(reqwest::header::USER_AGENT, HeaderValue::from_str(&ua)?);
    if !token.is_empty() {
      let auth_value = HeaderValue::from_str(&format!("Bearer {}", token)).or_else(|_| HeaderValue::from_str(&format!("PRIVATE-TOKEN {}", token)))?;
      headers.insert(AUTHORIZATION, auth_value);
    }

    *crate::utils::locks::lock(&self.client) = Client::builder()
      .default_headers(headers)
      // Without timeouts a silently dropping network (captive portal,
      // firewall) leaves the request pending forever, and the startup
      // task holds the Service lock while it waits.
      .connect_timeout(std::time::Duration::from_secs(15))
      .timeout(std::time::Duration::from_secs(120))
      .build()?;

    Ok(())
  }
  fn get_token(&self) -> String {
    crate::utils::locks::lock(&self.token).clone()
  }

  fn id(&self) -> &'static str {
    GITLAB_PID
  }
  async fn ping(&self) -> ProviderStatus {
    // GitLab does not have a bg.jpg in the launcher repo, so we use the
    // projects API (unlike GitHub which pings via a raw file to avoid the
    // API rate limit).  GitLab's anonymous rate limit is more generous.
    let url = format!("{}/projects/{}", &self.host, REPO_LAUNCGER_ID);
    log::info!("Start PING provider: {}, url: {}", self.id(), &url);

    let start = Instant::now();
    let res = self
      .get(&url)
      .timeout(Duration::from_secs(10))
      .send()
      .await;

    let elapsed = start.elapsed();
    let latency_ms = elapsed.as_millis() as u64;
    let available = match &res {
      Ok(r) => r.status().is_success(),
      Err(_) => false,
    };
    let status_str = match &res {
      Ok(r) => format!("{}", r.status()),
      Err(e) => format!("error: {}", e),
    };

    log::info!("PING provider {} result, status: {}, ms: {}", self.id(), status_str, &latency_ms);

    let new_status = ProviderStatus {
      available,
      latency_ms: if available { Some(latency_ms) } else { None },
    };

    *crate::utils::locks::lock(&self.status) = new_status.clone();
    new_status
  }
  fn status(&self) -> ProviderStatus {
    crate::utils::locks::lock(&self.status).clone()
  }
  fn is_available(&self) -> bool {
    self.status().available
  }
  fn is_suppot_subgroups(&self) -> bool {
    self.suppot_subgroups
  }

  async fn load_manifest(&self) -> Result<()> {
    __load_manifest(self).await
  }
  fn get_manifest(&self) -> Result<Manifest> {
    let manifest = crate::utils::locks::lock(&self.manifest).clone();

    Ok(Manifest {
      root_id: if manifest.root_id.is_some() {
        Some(manifest.root_id.unwrap())
      } else {
        None
      },
      max_size: manifest.max_size,
    })
  }

  fn get_asset_url(&self) -> String {
    format!("{}/projects/<PROJECT_ID>/packages/generic/<NAME_SPACE>/<VERSION>/<FILE_NAME>", self.host)
  }

  // Files API
  async fn get_file_content_size(&self, direct_url: &str) -> Result<u64> {
    __get_file_content_size(self, direct_url).await
  }
  async fn get_launcher_bg(&self) -> Result<Vec<u8>> {
    __get_launcher_bg(self).await
  }
  fn launcher_bg_url(&self) -> String {
    format!(
      "{}/projects/{}/repository/files/data%2Fbg%2Fbg.jpg/raw?ref=master",
      self.host, crate::consts::REPO_LAUNCGER_ID,
    )
  }
  async fn get_file_raw(&self, project_id: &str, file_path: &str) -> Result<Vec<u8>> {
    __get_file_raw(self, project_id, file_path).await
  }
  async fn get_blob_stream(
    &self,
    project_id: &str,
    blob_sha: &str,
    seek: &Option<u64>,
  ) -> Result<BlobStreamWithOffset> {
    __get_blob_stream(self, project_id, blob_sha, seek).await
  }
  async fn get_blob_direct_url(&self, project_id: &str, blob_sha: &str) -> String {
    __get_blob_direct_url(self, project_id, blob_sha).await
  }
  async fn get_blob_by_url_stream(&self, link: &str, seek: &Option<u64>) -> Result<BlobStreamWithOffset> {
    __get_blob_by_url_stream(self, link, seek).await
  }
  async fn tree(&self, repo_id: &str, search_params: HashMap<String, String>) -> Result<Vec<TreeItem>> {
    __tree(self, repo_id, search_params).await
  }
  async fn get_full_tree(&self, repo_id: String) -> Result<Vec<TreeItem>> {
    __get_full_tree(self, &repo_id).await
  }
  async fn add_file_to_repo(&self, repo_id: &str, file_name: &str, content: &str, commmit_msg: &str, branch: &str) -> Result<()> {
    __add_file_to_repo(self, repo_id, file_name, content, commmit_msg, branch).await
  }
  async fn add_binary_file_to_repo(&self, repo_id: &str, file_path: &str, content: &[u8], commmit_msg: &str, branch: &str) -> Result<()> {
    __add_binary_file_to_repo(self, repo_id, file_path, content, commmit_msg, branch).await
  }
  async fn repo_file_exists(&self, repo_id: &str, file_path: &str, branch: &str) -> Result<bool> {
    __repo_file_exists(self, repo_id, file_path, branch).await
  }
  async fn read_repo_file(&self, repo_id: &str, file_path: &str, branch: &str) -> Result<Option<Vec<u8>>> {
    __read_repo_file(self, repo_id, file_path, branch).await
  }
  async fn upload_release_file(
    &self,
    url: &str,
    content_length: u64,
    stream: Box<dyn Stream<Item = std::io::Result<Bytes>> + Send + Unpin>,
  ) -> Result<()> {
    __upload_release_file(self, url, content_length, stream).await
  }

  async fn create_tag(&self, repo_id: &str, tag_name: &str, branch: &str) -> Result<()> {
    __create_tag(self, repo_id, tag_name, branch).await
  }

  async fn create_release(&self, repo_id: &str, tag_name: &str, assets: Vec<CreateReleaseAsset>) -> Result<CreateReleaseResponse> {
    __create_release(self, repo_id, tag_name, assets).await
  }
  async fn ensure_release_asset_links(&self, project_id: &str, tag_name: &str, assets: &[CreateReleaseAsset]) -> Result<()> {
    __ensure_release_asset_links(self, project_id, tag_name, assets).await
  }

  async fn get_release_assets_sha256(&self, project_id: &str, tag_name: &str) -> Result<Vec<AssetSha256>> {
    __get_release_assets_sha256(self, project_id, tag_name).await
  }

  async fn delete_release_asset(&self, project_id: &str, tag_name: &str, file_name: &str) -> Result<()> {
    __delete_release_asset(self, project_id, tag_name, file_name).await
  }

  // Issues API
  async fn find_issue(&self, repo_id: &str, search_params: HashMap<String, String>) -> Result<Vec<Issue>> {
    __find_issue(self, repo_id, search_params).await
  }

  // Repo API
  async fn create_repo(&self, name: &str, description: &str, parent_id: &str) -> Result<CreateRepoResponse> {
    __create_repo(self, name, parent_id).await
  }

  // Groups API
  async fn create_group(&self, name: &str, parent_id: &u32) -> Result<CreategGroupResponse> {
    __create_group(self, name, parent_id).await
  }

  // Release
  async fn get_launcher_latest_release(&self, owner: &str, project_id: &str) -> Result<ReleaseGit> {
    __get_launcher_latest_release(self, owner, project_id).await
  }
  async fn get_releases(&self, cashed: bool) -> Result<Vec<Release>> {
    __get_releases(self, cashed).await
  }
  async fn set_release_visibility(&self, release_id: &str, visibility: bool) -> Result<()> {
    __set_release_visibility(self, release_id, visibility).await
  }
  async fn get_release_repos_by_name(&self, release_id: &str) -> Result<Vec<Project>> {
    __get_release_repos_by_name(self, release_id).await
  }
  async fn get_updates_repos_by_name(&self, release_name: &str) -> Result<Vec<Project>> {
    __get_updates_repos_by_name(self, release_name).await
  }
  async fn get_engine_repos_by_name(&self, release_name: &str) -> Result<Vec<Project>> {
    __get_engine_repos_by_name(self, release_name).await
  }
  async fn get_repo_releases(&self, project_id: &str) -> Result<Vec<RepoReleaseInfo>> {
    __get_repo_releases(self, project_id).await
  }
  async fn is_repo_public(&self, project_id: &str) -> Result<bool> {
    __is_repo_public(self, project_id).await
  }
  async fn set_repo_public(&self, project_id: &str, public: bool) -> Result<()> {
    __set_repo_public(self, project_id, public).await
  }

  fn clone_box(&self) -> Box<dyn ApiProvider + Send + Sync> {
    Box::new(self.clone())
  }
}
