use std::time::Duration;

use crate::providers::ApiProvider::ApiProvider;
use crate::providers::dto::Project;
use crate::service::main::{LogCallback, Service};
use anyhow::Result;
use tokio::time::sleep;

pub trait ServiceRelease {
  async fn create_release_repos(&self, name: &str, parent_id: &u32, main_cnt: &u16, updates_cnt: &u16) -> Result<()>;
}

impl ServiceRelease for Service {
  async fn create_release_repos(&self, name: &str, parent_id: &u32, main_cnt: &u16, updates_cnt: &u16) -> Result<()> {
    let api = self.api_client.current_provider()?;

    if api.is_suppot_subgroups() {
      return __create_release_repos_gitlablike(self, name, parent_id, main_cnt, updates_cnt).await;
    } else {
      return __create_release_repos_githublike(self, name, parent_id, main_cnt, updates_cnt).await;
    }
  }
}

// inner methods

async fn __create_release_repos_gitlablike(s: &Service, name: &str, parent_id: &u32, main_cnt: &u16, updates_cnt: &u16) -> Result<()> {
  let api = s.api_client.current_provider()?;

  (s.logger)(&format!(
    "Create group for release: {} main_cnt: {} updates_cnt: {}",
    name, &main_cnt, &updates_cnt
  ));
  let release_group = api.create_group(name, parent_id).await?;
  (s.logger)(&format!("Create group for release: {} COMPLETE !", name));

  for i in 1..main_cnt.to_owned() + 1 {
    let repo_name = format!("main_{}", &i);
    (s.logger)(&format!("Create main repo for release: {} repo: {}", name, &repo_name));
    let _ = api.create_repo(&repo_name, &repo_name, &release_group.id.to_string()).await?;
    (s.logger)(&format!("Create main repo for release: {} repo: {} COMPLETE !", name, &repo_name));

    sleep(Duration::from_millis(1000)).await;
  }

  for i in 1..updates_cnt.to_owned() + 1 {
    let repo_name = format!("updates_{}", &i);
    (s.logger)(&format!("Create repo for release updates: {} repo: {}", name, &repo_name));
    let _ = api.create_repo(&repo_name, &repo_name, &release_group.id.to_string()).await?;
    (s.logger)(&format!("Create repo for release updates: {} repo: {} COMPLETE !", name, &repo_name));

    sleep(Duration::from_millis(1000)).await;
  }

  (s.logger)(&format!("Create all repos for release: {} is COMPLETED !", name));

  Ok(())
}
async fn __create_release_repos_githublike(s: &Service, name: &str, parent_id: &u32, main_cnt: &u16, updates_cnt: &u16) -> Result<()> {
  let api = s.api_client.current_provider()?;
  let code_name = crate::utils::parse_strings::WHITESPACE_RE.replace_all(name, "-").to_string();

  for i in 1..main_cnt.to_owned() + 1 {
    let repo_name = format!("{}_main_{}", &code_name, &i);
    (s.logger)(&format!("Create main repo for release: {} repo: {}", name, &repo_name));
    let _ = api.create_repo(&repo_name, &name, &parent_id.to_string()).await?;
    (s.logger)(&format!("Create main repo for release: {} repo: {} COMPLETE !", name, &repo_name));

    sleep(Duration::from_millis(1000)).await;
  }

  for i in 1..updates_cnt.to_owned() + 1 {
    let repo_name = format!("{}_updates_{}", &code_name, &i);
    (s.logger)(&format!("Create repo for release updates: {} repo: {}", name, &repo_name));
    let _ = api.create_repo(&repo_name, &name, &parent_id.to_string()).await?;
    (s.logger)(&format!("Create repo for release updates: {} repo: {} COMPLETE !", name, &repo_name));

    sleep(Duration::from_millis(1000)).await;
  }

  Ok(())
}

/// Ensure the `engine_1` repo of a game release exists (plan §4.2):
/// `<code>_engine_1` on GitHub, project `engine_1` inside the release group
/// on GitLab. Creates the repo when it is missing and returns it either way.
///
/// A free function over the provider (not a `Service` method): the caller
/// must not hold the `Service` mutex across these network calls — the UI
/// reads the release list through the same mutex.
///
/// The `main_1` repo is looked up FIRST: a typo'd or half-created release must
/// fail before anything is created, otherwise an orphan `engine_1` repo is left
/// behind that no release ever references.
pub async fn ensure_engine_repo(api: &(dyn ApiProvider + Send + Sync), logger: &LogCallback, name: &str) -> Result<Project> {
  if api.is_suppot_subgroups() {
    __ensure_engine_repo_gitlablike(api, logger, name).await
  } else {
    __ensure_engine_repo_githublike(api, logger, name).await
  }
}

/// GitLab-like: the engine repo is `engine_1` inside the existing release
/// group (the group was created together with `main_1`/`updates_1`).
async fn __ensure_engine_repo_gitlablike(api: &(dyn ApiProvider + Send + Sync), logger: &LogCallback, name: &str) -> Result<Project> {
  let releases = api.get_releases(false).await?;
  let release = releases
    .iter()
    .find(|r| r.name == name || r.path == name)
    .ok_or_else(|| anyhow::anyhow!("ensure_engine_repo: release '{}' not found", name))?;
  let group_id = release.id.to_string();
  let main_id = find_main_repo_id(api, name).await?;

  if let Some(existing) = api.get_engine_repos_by_name(&group_id).await?.into_iter().next() {
    // Also repairs a repo left private by an earlier failed sync.
    copy_main_visibility(api, logger, name, &main_id, &existing.id.to_string()).await?;
    return Ok(existing);
  }

  logger(&format!("Create engine repo for release: {} repo: engine_1", name));
  let created = api.create_repo("engine_1", "engine_1", &group_id).await?;
  api.invalidate_projects_cache();
  copy_main_visibility(api, logger, name, &main_id, &created.id.to_string()).await?;
  logger(&format!("Create engine repo for release: {} repo: engine_1 COMPLETE !", name));

  Ok(project_from_created(created))
}

/// GitHub-like: the engine repo is `<code>_engine_1` in the releases org
/// (same naming scheme as `<code>_main_1` / `<code>_updates_1`).
async fn __ensure_engine_repo_githublike(api: &(dyn ApiProvider + Send + Sync), logger: &LogCallback, name: &str) -> Result<Project> {
  let code_name = crate::utils::parse_strings::WHITESPACE_RE.replace_all(name, "-").to_string();
  let repo_name = format!("{}_engine_1", &code_name);

  // Revalidate the org repo list: the 1-hour cache would miss an engine_1
  // created by an earlier (failed) publish and create_repo would get 422.
  api.get_releases(false).await?;
  let main_id = find_main_repo_id(api, name).await?;

  if let Some(existing) = api.get_engine_repos_by_name(name).await?.into_iter().next() {
    // Also repairs a repo left private by an earlier failed sync.
    copy_main_visibility(api, logger, name, &main_id, &existing.name).await?;
    return Ok(existing);
  }

  let manifest = api.get_manifest()?;
  let parent_id = manifest
    .root_id
    .ok_or_else(|| anyhow::anyhow!("ensure_engine_repo: root_id is not set for {} provider", api.id()))?;

  logger(&format!("Create engine repo for release: {} repo: {}", name, &repo_name));
  let created = api.create_repo(&repo_name, &name, &parent_id.to_string()).await?;
  api.invalidate_projects_cache();
  copy_main_visibility(api, logger, name, &main_id, &created.name).await?;
  logger(&format!("Create engine repo for release: {} repo: {} COMPLETE !", name, &repo_name));

  Ok(project_from_created(created))
}

/// `project_id` (provider API convention) of the release's `main_1` repo.
async fn find_main_repo_id(api: &(dyn ApiProvider + Send + Sync), name: &str) -> Result<String> {
  let main = api
    .get_release_repos_by_name(name)
    .await?
    .into_iter()
    .next()
    .ok_or_else(|| anyhow::anyhow!("ensure_engine_repo: main repo of release '{}' not found", name))?;
  Ok(if api.is_suppot_subgroups() { main.id.to_string() } else { main.name })
}

/// New repos are created private; `engine_1` must follow `main_1`, otherwise
/// players of an already public release get 404 on every engine download.
/// Only ever makes the repo public: hiding a release is `set_release_visibility`'s
/// job (it covers engine_1 too). `main_id`/`engine_id` use the `project_id`
/// convention of the provider API calls.
async fn copy_main_visibility(
  api: &(dyn ApiProvider + Send + Sync),
  logger: &LogCallback,
  name: &str,
  main_id: &str,
  engine_id: &str,
) -> Result<()> {
  if api.is_repo_public(main_id).await? {
    api.set_repo_public(engine_id, true).await?;
    logger(&format!("Engine repo of release '{}' made public (same as {})", name, main_id));
  }
  Ok(())
}

fn project_from_created(created: crate::providers::dto::CreateRepoResponse) -> Project {
  Project {
    id: created.id,
    name: created.name,
    path: created.path,
    ssh_remote_url: created.ssh_url_to_repo,
    marked_for_deletion_on: None,
  }
}
