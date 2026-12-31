use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};

use crate::{
  consts::{DEFAULT_BRANCH, GITHUB_PID, GITLAB_INDEX_PROJECT_ID, GITLAB_PID, INDEX_REPO_NAME, MANIFEST_NAME},
  handlers::dto::ReleaseManifest,
  providers::{ApiClient::ApiClient::ApiClient, ApiProvider::ApiProvider, dto::{Project, RepoReleaseInfo}},
};

use super::{
  get_release::is_main_repo,
  index::ReleaseIndex,
  index_publisher::checked_patch,
  pack_snapshot::{dev_build, dev_channel},
};

fn project_id(api: &dyn ApiProvider, project: &Project) -> String {
  if api.is_suppot_subgroups() { project.id.to_string() } else { project.name.clone() }
}

struct Mirror<'a> {
  api: &'a (dyn ApiProvider + Send + Sync),
  main: String,
  updates: Vec<Project>,
  builds: BTreeSet<String>,
  legacy: Vec<String>,
  indexed_patches: BTreeSet<String>,
}

async fn inspect<'a>(api: &'a (dyn ApiProvider + Send + Sync), current: &str) -> Result<Mirror<'a>> {
  let index_project = if api.is_suppot_subgroups() {
    GITLAB_INDEX_PROJECT_ID.to_string()
  } else {
    INDEX_REPO_NAME.to_owned()
  };
  // Read repository contents directly so a stale CDN entry cannot authorize
  // deletion. A mismatched or unavailable mirror stops the entire operation.
  let index = api.read_repo_file(&index_project, "index.json", DEFAULT_BRANCH).await?
    .context("Dev retention requires a published index")?;
  let index: ReleaseIndex = serde_json::from_slice(&index)?;
  let mut entries = index.releases.iter().filter(|entry| dev_channel(&entry.name));
  let entry = entries.next().context("Dev missing from the live index")?;
  ensure!(entries.next().is_none() && entry.rolling_tag() == Some(current),
    "The live index on {} does not point to Dev {}", api.id(), current);

  let releases = api.get_releases(false).await?;
  let mut channels = releases.iter().filter(|release| dev_channel(&release.name));
  let channel = channels.next().context("Dev channel missing")?;
  ensure!(channels.next().is_none(), "Ambiguous Dev channel");
  let repos = api.get_release_repos_by_name(&channel.name).await?;
  let mut mains = repos.iter().filter(|project| is_main_repo(&project.name));
  let main = project_id(api, mains.next().context("Dev main repository missing")?);
  ensure!(mains.next().is_none(), "Ambiguous Dev main repository");

  let history = api.get_repo_releases(&main).await?;
  let (builds, legacy) = collect_builds(api.is_suppot_subgroups(), history);
  ensure!(builds.contains(current), "Dev {} not yet visible on {}", current, api.id());

  let updates_key = if api.is_suppot_subgroups() { channel.id.to_string() } else { channel.name.clone() };
  let updates = api.get_updates_repos_by_name(&updates_key).await?;
  let indexed_patches = entry.patches.iter().map(|patch| patch.tag.clone()).collect();
  Ok(Mirror { api, main, updates, builds, legacy, indexed_patches })
}

fn collect_builds(is_gitlab: bool, history: Vec<RepoReleaseInfo>) -> (BTreeSet<String>, Vec<String>) {
  let mut builds = BTreeSet::new();
  let mut legacy = Vec::new();
  for release in history {
    if release.assets.is_empty() || (!is_gitlab && release.published_at.is_none()) {
      continue;
    }
    if dev_build(&release.tag_name) {
      builds.insert(release.tag_name);
    } else if release.tag_name.eq_ignore_ascii_case("Global-War-Dev") {
      // The exact tag used by the full release before immutable build tags.
      legacy.push(release.tag_name);
    }
  }
  (builds, legacy)
}

fn retention_floor(left: &BTreeSet<String>, right: &BTreeSet<String>, current: &str) -> Option<String> {
  // If a publish failed on one mirror in the past, keep its latest available
  // fallback on both mirrors. Once the history converges, keep two builds.
  let previous_left = left.range(..current.to_owned()).next_back()?;
  let previous_right = right.range(..current.to_owned()).next_back()?;
  Some(previous_left.min(previous_right).clone())
}

async fn verify_fallback(mirror: &Mirror<'_>, tag: &str) -> Result<Vec<u8>> {
  let manifest = mirror.api.read_repo_file(&mirror.main, MANIFEST_NAME, tag).await?
    .context("Missing fallback manifest")?;
  let release: ReleaseManifest = serde_json::from_slice(&manifest)?;
  ensure!(release.snapshot_tag.as_deref() == Some(tag) && !release.files.is_empty(), "Invalid fallback manifest");
  let remote = mirror.api.get_release_assets_sha256(&mirror.main, tag).await?;
  for file in release.files.iter().filter(|file| file.name != MANIFEST_NAME) {
    ensure!(file.sha256.as_ref().is_some_and(|expected| remote.iter().any(|asset| {
      asset.name == file.name && asset.size.is_none_or(|size| size == file.size)
        && asset.sha256.as_ref().is_some_and(|hash| hash.eq_ignore_ascii_case(expected))
    })), "Fallback {tag} on {} does not match the manifest for {}", mirror.api.id(), file.name);
  }
  Ok(manifest)
}

fn obsolete_patch_base(base: Option<&str>, floor: &str) -> bool {
  base.is_some_and(|tag| tag.eq_ignore_ascii_case("Global-War-Dev") || (dev_build(tag) && tag < floor))
}

async fn remove_old(mirror: Mirror<'_>, floor: &str, remove_patches: bool) -> Result<()> {
  let mut errors = Vec::new();
  for tag in mirror.builds.iter().filter(|tag| tag.as_str() < floor) {
    if let Err(error) = mirror.api.remove_dev_release(&mirror.main, tag).await {
      errors.push(format!("{tag}: {error:#}"));
    }
  }

  if remove_patches {
    for tag in mirror.legacy {
      if let Err(error) = mirror.api.remove_dev_release(&mirror.main, &tag).await {
        errors.push(format!("{tag}: {error:#}"));
      }
    }
    for project in mirror.updates {
      let project_id = project_id(mirror.api, &project);
      let releases = match mirror.api.get_repo_releases(&project_id).await {
        Ok(releases) => releases,
        Err(error) => {
          errors.push(format!("{}: {error:#}", project.name));
          continue;
        }
      };
      for release in releases {
        if mirror.indexed_patches.contains(&release.tag_name)
          || (!mirror.api.is_suppot_subgroups() && release.published_at.is_none())
          || !release.assets.iter().any(|asset| asset.name == crate::consts::MANIFEST_NAME)
        {
          continue;
        }
        let tag = &release.tag_name;
        // These repositories are only used by Dev, but validate a patch before
        // removal so an unrelated release placed there is left alone.
        let manifest = match checked_patch(mirror.api, &project_id, tag, &release.assets).await {
          Ok((manifest, _)) => manifest,
          Err(error) => {
            errors.push(format!("{tag}: {error:#}"));
            continue;
          }
        };
        if manifest.patch_name.as_deref() == Some(tag)
          && obsolete_patch_base(manifest.base_release_tag.as_deref(), floor)
          && let Err(error) = mirror.api.remove_dev_release(&project_id, tag).await
        {
          errors.push(format!("{tag}: {error:#}"));
        }
      }
    }
  }

  ensure!(errors.is_empty(), "{}: {}", mirror.api.id(), errors.join(" | "));
  Ok(())
}

/// Call after both uploads and index verification while holding the Dev publish lock.
pub(crate) async fn cleanup(client: &ApiClient, current: &str) -> Result<()> {
  ensure!(dev_build(current), "Invalid Dev build tag");
  let (github, gitlab) = tokio::try_join!(
    inspect(client.get_provider(GITHUB_PID)?, current),
    inspect(client.get_provider(GITLAB_PID)?, current),
  )?;

  let Some(floor) = retention_floor(&github.builds, &gitlab.builds, current) else {
    // The first rolling release still needs the legacy rollback chain.
    return Ok(());
  };
  let previous_github = github.builds.range(..current.to_owned()).next_back().unwrap();
  let previous_gitlab = gitlab.builds.range(..current.to_owned()).next_back().unwrap();
  let (fallback_github, fallback_gitlab) = tokio::try_join!(
    verify_fallback(&github, previous_github),
    verify_fallback(&gitlab, previous_gitlab),
  )?;
  let remove_patches = previous_github == previous_gitlab;
  ensure!(!remove_patches || fallback_github == fallback_gitlab, "Fallback manifests disagree between mirrors");
  let (left, right) = tokio::join!(remove_old(github, &floor, remove_patches), remove_old(gitlab, &floor, remove_patches));
  match (left, right) {
    (Err(left), Err(right)) => anyhow::bail!("{left:#} | {right:#}"),
    (Err(error), _) | (_, Err(error)) => Err(error),
    _ => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn tags(seconds: &[u8]) -> BTreeSet<String> {
    seconds.iter().map(|n| format!("2026.01.01-Dev.1200{n:02}000")).collect()
  }

  #[test]
  fn keeps_two_builds_on_both_mirrors() {
    let current = "2026.01.01-Dev.120003000";
    let both = tags(&[1, 2, 3]);
    assert_eq!(retention_floor(&both, &both, current), Some("2026.01.01-Dev.120002000".into()));
  }

  #[test]
  fn protects_previous_build_on_each_mirror_and_any_newer_build() {
    let current = "2026.01.01-Dev.120003000";
    let left = tags(&[1, 2, 3, 4]);
    let right = tags(&[1, 3]);
    assert_eq!(retention_floor(&left, &right, current), Some("2026.01.01-Dev.120001000".into()));
    assert_eq!(retention_floor(&left, &tags(&[3]), current), None);
  }

  #[test]
  fn protects_patches_of_fallback_current_newer_and_unknown_builds() {
    let floor = "2026.01.01-Dev.120002000";
    assert!(obsolete_patch_base(Some("Global-War-Dev"), floor));
    assert!(obsolete_patch_base(Some("2026.01.01-Dev.120001000"), floor));
    assert!(!obsolete_patch_base(Some(floor), floor));
    assert!(!obsolete_patch_base(Some("2026.01.01-Dev.120003000"), floor));
    assert!(!obsolete_patch_base(Some("2026.01.01-Dev.120004000"), floor));
    assert!(!obsolete_patch_base(Some("0.5.5"), floor));
    assert!(!obsolete_patch_base(None, floor));
  }
}
