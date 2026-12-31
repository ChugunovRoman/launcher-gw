use std::collections::HashMap;

use anyhow::Result;
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::Stream;

use crate::providers::dto::*;

#[async_trait]
pub trait ApiProvider: Send + Sync {
  /// Уникальный идентификатор провайдера: "gitlab", "github", и т.д.
  fn id(&self) -> &'static str;

  /// Проверяет доступность сервиса (например, делает HEAD-запрос к корню API)
  async fn ping(&self) -> ProviderStatus;

  /// Возвращает текущий статус доступности (может быть кэшированным)
  fn status(&self) -> ProviderStatus;
  fn is_available(&self) -> bool;

  fn is_suppot_subgroups(&self) -> bool;

  /// Drop any in-memory map of the org's repositories so the next listing is
  /// re-read from the API.  Called together with `Service::invalidate_releases`
  /// after a release is created/uploaded — otherwise a brand-new repo stays
  /// invisible to every call that reuses the cached map.
  /// Default: no-op for providers that keep no such map.
  fn invalidate_projects_cache(&self) {}

  fn set_token(&self, token: String) -> Result<()>;
  fn get_token(&self) -> String;
  fn provider_http(&self) -> reqwest::Client;

  async fn load_manifest(&self) -> Result<()>;
  fn get_manifest(&self) -> Result<Manifest>;

  async fn get_launcher_bg(&self) -> Result<Vec<u8>>;
  async fn publish_launcher_bg(&self, bytes: &[u8]) -> Result<()>;
  fn launcher_bg_url(&self) -> String;
  async fn get_file_raw(&self, project_id: &str, file_path: &str) -> Result<Vec<u8>>;
  async fn get_blob_stream(
    &self,
    project_id: &str,
    blob_sha: &str,
    seek: &Option<u64>,
  ) -> Result<BlobStreamWithOffset>;
  async fn get_blob_direct_url(&self, project_id: &str, blob_sha: &str) -> String;
  async fn get_blob_by_url_stream(&self, link: &str, seek: &Option<u64>) -> Result<BlobStreamWithOffset>;
  async fn tree(&self, repo_id: &str, search_params: HashMap<String, String>) -> Result<Vec<TreeItem>>;
  async fn get_full_tree(&self, repo_id: String) -> Result<Vec<TreeItem>>;
  async fn get_file_content_size(&self, direct_url: &str) -> Result<u64>;
  async fn add_file_to_repo(&self, repo_id: &str, file_name: &str, content: &str, commmit_msg: &str, branch: &str) -> Result<()>;
  /// A binary file (images of the version media / news) into a repo; `file_path` is `/`-separated.
  async fn add_binary_file_to_repo(&self, repo_id: &str, file_path: &str, content: &[u8], commmit_msg: &str, branch: &str) -> Result<()>;
  /// Does `file_path` exist on `branch` of a repo (through the API, not the raw CDN which may lag).
  async fn repo_file_exists(&self, repo_id: &str, file_path: &str, branch: &str) -> Result<bool>;
  /// A file of a repo read through the API (consistent right after a write, unlike the raw CDN); None — no such file.
  async fn read_repo_file(&self, repo_id: &str, file_path: &str, branch: &str) -> Result<Option<Vec<u8>>>;
  async fn upload_release_file(
    &self,
    url: &str,
    content_length: u64,
    stream: Box<dyn Stream<Item = std::io::Result<Bytes>> + Send + Unpin>,
  ) -> Result<()>;

  async fn find_issue(&self, repo_id: &str, search_params: HashMap<String, String>) -> Result<Vec<Issue>>;

  async fn create_tag(&self, repo_id: &str, tag_name: &str, branch: &str) -> Result<()>;
  async fn create_release(&self, repo_id: &str, tag_name: &str, assets: Vec<CreateReleaseAsset>) -> Result<CreateReleaseResponse>;
  fn get_asset_url(&self) -> String;

  /// Make sure an existing release `tag_name` lists every asset of `assets`
  /// (name -> download URL). GitLab releases reference their generic-package
  /// files through release links, and links are only created together with
  /// the release — files added to an existing release (re-publish, interrupted
  /// upload) stay invisible to the release listing without this call. Only
  /// missing names are added. GitHub attaches uploaded assets to the release
  /// by itself (no-op there).
  async fn ensure_release_asset_links(&self, project_id: &str, tag_name: &str, assets: &[CreateReleaseAsset]) -> Result<()>;

  /// Server-side SHA-256 of every asset of a released tag (no download).
  /// Used to verify uploads and by the "Get SHA" developer tool.
  async fn get_release_assets_sha256(&self, project_id: &str, tag_name: &str) -> Result<Vec<AssetSha256>>;

  /// Remove only unfinished placeholders from an interrupted upload.
  async fn clear_upload_starters(&self, _project: &str, _tag: &str, _names: &[&str]) -> Result<()> { Ok(()) }

  /// Server-side SHA-256 of a single uploaded asset; Ok(None) when the
  /// provider cannot report it (verification is then skipped with a warning).
  async fn get_uploaded_asset_sha256(&self, project_id: &str, tag_name: &str, file_name: &str) -> Result<Option<String>> {
    let assets = self.get_release_assets_sha256(project_id, tag_name).await?;
    Ok(assets.into_iter().find(|a| a.name == file_name).and_then(|a| a.sha256))
  }

  /// Delete an uploaded asset from the server (used to re-upload on a hash
  /// mismatch so the old corrupted bytes are not left behind).
  /// Remove a release and its published payloads after Dev retention checks.
  async fn remove_dev_release(&self, project_id: &str, tag_name: &str) -> Result<()>;
  async fn delete_release_asset(&self, project_id: &str, tag_name: &str, file_name: &str) -> Result<()>;

  async fn get_launcher_latest_release(&self, owner: &str, project_id: &str) -> Result<ReleaseGit>;
  async fn get_releases(&self, cashed: bool) -> Result<Vec<Release>>;
  async fn set_release_visibility(&self, release_id: &str, visibility: bool) -> Result<()>;
  async fn get_release_repos_by_name(&self, release_id: &str) -> Result<Vec<Project>>;
  async fn get_updates_repos_by_name(&self, release_name: &str) -> Result<Vec<Project>>;
  /// Repos holding the engine artifacts of a game release (`engine_1`).
  /// Same argument conventions as `get_updates_repos_by_name`: GitHub takes
  /// the release name, GitLab-like providers the release group id.
  async fn get_engine_repos_by_name(&self, release_name: &str) -> Result<Vec<Project>>;
  async fn get_repo_releases(&self, project_id: &str) -> Result<Vec<RepoReleaseInfo>>;
  /// Whether a repo is public. `project_id` as in `get_repo_releases`
  /// (GitHub: repo name, GitLab: numeric project id).
  async fn is_repo_public(&self, project_id: &str) -> Result<bool>;
  /// Make one repo public or private (same `project_id` convention).
  async fn set_repo_public(&self, project_id: &str, public: bool) -> Result<()>;

  /// Upload URL template (contains `<FILE_NAME>`) for assets of a release
  /// that ALREADY exists — used to finish an interrupted upload without
  /// re-creating the release. Providers with a static asset URL template
  /// (GitLab generic packages) return `get_asset_url()`.
  async fn get_release_upload_url(&self, project_id: &str, tag_name: &str) -> Result<String> {
    let _ = (project_id, tag_name);
    Ok(self.get_asset_url())
  }

  async fn create_group(&self, name: &str, parent_id: &u32) -> Result<CreategGroupResponse>;
  async fn create_repo(&self, name: &str, description: &str, parent_id: &str) -> Result<CreateRepoResponse>;

  //
  fn clone_box(&self) -> Box<dyn ApiProvider + Send + Sync>;
}
