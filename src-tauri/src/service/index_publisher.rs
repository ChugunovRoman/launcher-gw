// Writer: rebuild the static release index and commit it to the index repo.
//
// Per-provider: the writer publishes an index for the *currently selected*
// provider.  Dev loads a release on GitHub → GitHub index is updated; then
// switches to GitLab, loads the same release → GitLab index is updated.
// Each index contains provider-specific download URLs so players never
// cross providers.
//
// Called after every successful full upload or patch upload (best-effort:
// errors are logged but never abort the finished upload).
// Also exposed as a manual "Re-publish index" button in the Releases view.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use serde_json;

use crate::{
  consts::*,
  handlers::dto::{ReleaseManifest, ReleaseManifestFile},
  providers::{
    ApiProvider::ApiProvider,
    dto::{AssetSha256, Project, RepoReleaseAsset},
  },
  service::index::*,
};

/// Global lock serializing index publish + commit operations. Prevents two
/// parallel finals from racing and corrupting the remote index (422).
static PUBLISH_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> = std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

// Keep the logical names read by older launchers. Immutable, revision-specific
// URLs let a cached index finish the old download while a new one is staged.
pub(crate) fn revision_prefix(hash: &str) -> String { format!("rev-{hash}-") }

pub(crate) async fn live_index(api: &(dyn ApiProvider + Send + Sync)) -> Result<ReleaseIndex> {
  let repo = super::index_media::index_repo_id(api.id())?;
  let bytes = api.read_repo_file(&repo, "index.json", DEFAULT_BRANCH).await?.context("Missing release index")?;
  Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) fn patch_digest(patch: &IndexPatch) -> Result<&str> {
  patch.assets.iter().find(|f| f.name == MANIFEST_NAME).and_then(|f| f.sha256.as_deref())
    .filter(|s| super::addon_catalog::is_sha256(s)).context("Patch has no verified manifest")
}

pub(crate) fn active_prefix(patch: &IndexPatch) -> Option<String> {
  let prefix = revision_prefix(patch_digest(patch).ok()?);
  let name = url_file_name(patch.manifest.as_deref()?)?;
  (name == format!("{prefix}{MANIFEST_NAME}")).then_some(prefix)
}

fn select_revision(assets: &mut Vec<RepoReleaseAsset>, prefix: &str) {
  assets.retain_mut(|a| {
    if let Some(name) = a.name.strip_prefix(prefix) {
      a.name = name.to_string();
      true
    } else { false }
  });
}

pub(crate) async fn switch_patch_revision(
  api: &(dyn ApiProvider + Send + Sync), project: &str, target: &crate::utils::patch_collect::Rebuild, digest: &str,
) -> Result<()> {
  let _guard = PUBLISH_LOCK.lock().await;
  let mut index = live_index(api).await?;
  let release = index.releases.iter_mut().find(|r| r.name == target.release).context("Release missing")?;
  let patch = release.patches.iter_mut().find(|p| p.tag == target.tag).context("Patch missing")?;
  let current = patch_digest(patch)?;
  anyhow::ensure!(patch.base_patch == target.previous && (current == target.original_hash || current == digest), "PATCH_REBUILD_STALE");
  let prefix = revision_prefix(digest);
  if current == digest && active_prefix(patch).as_ref() == Some(&prefix) { return Ok(()); }
  crate::utils::http_cache::invalidate_urls_containing("/releases").await;
  let mut assets = api.get_repo_releases(project).await?.into_iter().find(|r| r.tag_name == target.tag)
    .context("Missing patch release")?.assets;
  select_revision(&mut assets, &prefix);
  let (m, proof) = checked_patch(api, project, &target.tag, &assets).await?;
  anyhow::ensure!(proof.sha256.as_deref() == Some(digest) && m.base_patch == patch.base_patch
    && m.engine.as_ref().map(|e| &e.version) == target.engine.as_ref(), "PATCH_REBUILD_STALE");
  patch.assets = assets.iter().map(|a| -> Result<IndexAsset> {
    let mut row = IndexAsset { name: a.name.clone(), url: a.download_link.clone(), size: proof.size.unwrap_or_default(),
      sha256: proof.sha256.clone(), kind: Default::default(), target: None };
    if a.name != MANIFEST_NAME {
      let f = m.files.iter().find(|f| f.name == a.name).context("Unexpected revision file")?;
      row.size = f.size;
      row.sha256 = f.sha256.clone();
      row.kind = f.kind;
      row.target = f.target.clone();
    }
    Ok(row)
  }).collect::<Result<_>>()?;
  patch.manifest = assets.iter().find(|a| a.name == MANIFEST_NAME).map(|a| a.download_link.clone());
  anyhow::ensure!(active_prefix(patch) == Some(prefix), "Unexpected patch revision URL");
  patch.updated_fields = m.updated_fields;
  patch.breaks_saves = m.breaks_saves;
  patch.first_party_addons = m.first_party_addons;
  patch.first_party_plugins = m.first_party_plugins;
  commit_index_json_inner(api, &serde_json::to_string_pretty(&index)?, false).await?;
  let confirmed = live_index(api).await?;
  let active = confirmed.releases.iter().find(|r| r.name == target.release)
    .and_then(|r| r.patches.iter().find(|p| p.tag == target.tag)).and_then(active_prefix);
  anyhow::ensure!(active == Some(revision_prefix(digest)), "PATCH_REBUILD_STALE");
  Ok(())
}

/// Collect the release index JSON from live API data (no commit).
/// Used for preview in the UI before the dev confirms the commit.
pub async fn collect_index(github: &(dyn ApiProvider + Send + Sync), api: &(dyn ApiProvider + Send + Sync)) -> Result<String> {
  ensure_previous_index_readable(api).await?;
  let index = collect_release_index(github, api).await?;
  let index = merge_existing_dev_managed_fields(api, index).await?;
  serde_json::to_string_pretty(&index).context("index: serialize")
}

/// The whole publish pipeline degrades SILENTLY when the previously published
/// index cannot be read: `presets` and `users` are hand-edited fields that live
/// only in that file and would be republished empty, the per-release carry-over
/// has nothing to fall back on, and the anti-collapse guard is skipped.  A
/// transient 503 on the raw CDN, an expired stale cache or a schema bump is
/// enough to trigger all three at once, so refuse to continue instead.
///
/// The very first publish (no index.json yet) legitimately has nothing to read —
/// use the forced re-publish for that one-off bootstrap.
async fn ensure_previous_index_readable(api: &(dyn ApiProvider + Send + Sync)) -> Result<()> {
  crate::service::index::load_dev_index(api).await.map(|_| ()).map_err(|e| {
    anyhow::anyhow!(
      "index: refusing to publish — the currently published index could not be read ({}). Publishing now would wipe the hand-edited presets/users and skip the safety checks. Retry when the index is reachable, or use the forced re-publish if there is no index yet.",
      e
    )
  })
}

/// Commit a previously collected index JSON string to the provider's index repo.
/// Commit index JSON to the provider's repo. Serialized by PUBLISH_LOCK so
/// that two parallel commits (auto-publish + manual) cannot race.
pub async fn commit_index_json(api: &(dyn ApiProvider + Send + Sync), json: &str) -> Result<()> {
  let _guard = PUBLISH_LOCK.lock().await;
  commit_index_json_inner(api, json, false).await
}

/// Inner implementation — called by both `commit_index_json` (under lock) and
/// `publish_index` (which holds the lock itself).
///
/// `force` skips the "no release may disappear" guard. Without the parameter
/// the guard fired even for `publish_index(force = true)`, which made the
/// forced re-publish (the only way to drop a deliberately deleted release from
/// the index) fail forever.
async fn commit_index_json_inner(api: &(dyn ApiProvider + Send + Sync), json: &str, force: bool) -> Result<()> {
  // The JSON can come straight from the hand-editable preview textarea.  A
  // single typo published here breaks index loading for EVERY player (they
  // fall back to the raw API and hit the anonymous rate limit), so validate
  // before the commit rather than after the damage.
  let parsed: ReleaseIndex = serde_json::from_str(json).context("index: refusing to commit malformed index JSON")?;
  for release in &parsed.releases {
    check_chain(&release.patches)?;
  }
  if parsed.schema > INDEX_SCHEMA_VERSION {
    bail!(
      "index: refusing to commit, schema {} is newer than this launcher supports ({})",
      parsed.schema, INDEX_SCHEMA_VERSION
    );
  }

  // Safety check: refuse to commit if any release from the previously published
  // index would disappear (same guard as publish_index). Skipped on a forced
  // re-publish — that path exists precisely to drop a deleted release.
  if !force {
    if let Ok(old_index) = crate::service::index::load_dev_index(api).await {
      let new_names: std::collections::HashSet<String> =
        parsed.releases.iter().map(|r| normalize_release_name(&r.name)).collect();
      let lost: Vec<&str> = old_index
        .releases
        .iter()
        .filter(|r| !crate::service::get_release::is_infrastructure_release(&r.name, &r.path))
        .filter(|r| !new_names.contains(&normalize_release_name(&r.name)))
        .map(|r| r.name.as_str())
        .collect();
      if !lost.is_empty() {
        bail!(
          "index safety: {:?} present in the previous index but missing in the edited JSON — refusing to commit",
          lost
        );
      }
    }
  }

  let is_gitlab = api.is_suppot_subgroups();
  if is_gitlab {
    if GITLAB_INDEX_PROJECT_ID == 0 {
      bail!("GITLAB_INDEX_PROJECT_ID = 0, GitLab index not configured");
    }
    api
      .add_file_to_repo(
        &GITLAB_INDEX_PROJECT_ID.to_string(),
        "index.json",
        json,
        "Update release index",
        DEFAULT_BRANCH,
      )
      .await
      .context("index: add_file_to_repo (GitLab)")?;
  } else {
    api
      .add_file_to_repo(INDEX_REPO_NAME, "index.json", json, "Update release index", DEFAULT_BRANCH)
      .await
      .context("index: add_file_to_repo (GitHub)")?;
  }

  // Reflect the just-committed content in the local disk cache immediately.
  // Without this, a `load_index` call within the next INDEX_CACHE_TTL_SECS
  // (e.g. another publish_index right after a manual commit_index) would see
  // the OLD cached body and silently overwrite the fields that were just
  // hand-edited and committed (`presets`, `users`) — the origin's raw-file
  // CDN can also lag a push by a few seconds, so even a forced re-fetch is
  // not reliable immediately after commit. Failure here is non-fatal: the
  // remote commit already succeeded, and the cache will simply revalidate
  // normally after TTL expiry.
  match crate::service::index::index_raw_url(api.id()) {
    Ok(url) => {
      if let Err(e) = crate::utils::http_cache::store(&url, json.as_bytes()).await {
        log::warn!("commit_index_json: failed to refresh local cache for '{}': {}", url, e);
      }
    }
    Err(e) => log::warn!("commit_index_json: cannot resolve index URL to refresh cache: {}", e),
  }

  Ok(())
}

/// Release names are compared in a normalized form: a repo whose description
/// was cleared yields the dash form ("Global-War-Dev") while the published
/// index holds the description form ("Global War Dev"), and a carry-over
/// lookup on the raw name would miss exactly when it is needed most.
fn normalize_release_name(name: &str) -> String {
  name.replace('-', " ").to_lowercase()
}

/// Last path segment of a download URL, without the query string — the file
/// name a provider stores the asset under.
fn url_file_name(url: &str) -> Option<&str> {
  url.split(['?', '#']).next()?.rsplit('/').next().filter(|s| !s.is_empty())
}

/// Collect the release index from live API data (no network commit).
async fn collect_release_index(github: &(dyn ApiProvider + Send + Sync), api: &(dyn ApiProvider + Send + Sync)) -> Result<ReleaseIndex> {
  // Providers' release listings (and the patch manifests read below) are
  // cached on disk for CACHE_TTL_RELEASE_SECS. The index is published right
  // after a release is created, so building it from a listing minutes old
  // would silently omit that release — and the publish overwrites the index,
  // so the omission is what players get. Always start from live data.
  crate::utils::http_cache::invalidate_urls_containing("/releases").await;

  let is_gitlab = api.is_suppot_subgroups();

  // Load the existing published index so we can carry over entries that fail
  // to collect this time (C5: don't lose releases on transient errors).
  // A stale raw/CDN index can point to the original files after a revision
  // switch. Read the branch itself when deciding which generation is live.
  let old_index: Option<ReleaseIndex> = live_index(api).await.ok();
  let old_entries_by_name: std::collections::HashMap<String, ReleaseIndexEntry> = old_index
    .as_ref()
    .map(|idx| idx.releases.iter().map(|e| (normalize_release_name(&e.name), e.clone())).collect())
    .unwrap_or_default();

  // ---- Launcher (self-update) ----
  let launcher_project_id = if is_gitlab {
    REPO_LAUNCGER_ID_2.to_string()
  } else {
    GITHUB_LAUNCHER_REPO_NAME.to_string()
  };
  let launcher_owner = if is_gitlab { "" } else { MAIN_DEVELOPER_NAME };

  let launcher_release = api
    .get_launcher_latest_release(launcher_owner, &launcher_project_id)
    .await
    .context("index: get_launcher_latest_release")?;

  let bg_etag = fetch_bg_etag(api, &api.launcher_bg_url()).await;

  // Server-side SHA-256 of the launcher binaries: the self-update replaces the
  // RUNNING executable, so the player must be able to verify the bytes, not
  // just their length. A provider that cannot report the digest is not fatal —
  // the index then carries None and the launcher falls back to the size check.
  let launcher_sha_by_name: HashMap<String, String> = match api
    .get_release_assets_sha256(&launcher_project_id, &launcher_release.version)
    .await
  {
    Ok(list) => list.into_iter().filter_map(|a| a.sha256.map(|sha| (a.name, sha))).collect(),
    Err(e) => {
      log::warn!(
        "index: get_release_assets_sha256('{}', '{}') failed, launcher assets go without sha256: {}",
        &launcher_project_id,
        &launcher_release.version,
        e
      );
      HashMap::new()
    }
  };

  let launcher_index = LauncherIndex {
    version: launcher_release.version.clone(),
    assets: launcher_release
      .assets
      .iter()
      // Publish only recognized launcher binaries: old clients pick the
      // update asset by the leniently classified platform field, so a stray
      // file (checksum, archive) must not end up in `launcher.assets`.
      .filter(|a| crate::providers::dto::ReleasePlatform::from_launcher_name(&a.name).is_some())
      .map(|a| IndexLauncherAsset {
        name: a.name.clone(),
        platform: format!("{:?}", a.platform).to_lowercase(),
        size: a.size,
        url: a.download_link.clone(),
        // GitHub names the asset after the file; GitLab names the release link
        // ("Windows") while the package file keeps the real file name, so the
        // last URL segment is tried as well.
        sha256: launcher_sha_by_name
          .get(&a.name)
          .or_else(|| url_file_name(&a.download_link).and_then(|n| launcher_sha_by_name.get(n)))
          .cloned(),
      })
      .collect(),
    bg_etag,
  };

  // ---- Game releases ----
  let releases_raw = api.get_releases(false).await.context("index: get_releases")?;

  let mut release_entries: Vec<ReleaseIndexEntry> = Vec::new();
  // Addons API version of every engine build seen in this run (K1/E1).
  let mut api_by_engine: HashMap<String, Option<String>> = HashMap::new();

  for release in &releases_raw {
    // Use release.name (original description with spaces) for API lookups,
    // not release.path (where spaces are replaced with dashes).
    let repos = match api.get_release_repos_by_name(&release.name).await {
      Ok(r) => r,
      Err(e) => {
        log::warn!("index: get_release_repos_by_name('{}') failed: {}", &release.name, e);
        // Carry over the old entry instead of losing the release.
        if let Some(old) = old_entries_by_name.get(&normalize_release_name(&release.name)) {
          log::info!("index: carrying over old entry for '{}'", &release.name);
          release_entries.push(old.clone());
        }
        continue;
      }
    };

    let main_repo = repos.iter().find(|r| is_main_repo(&r.name));

    let Some(main) = main_repo else {
      log::warn!("index: no main_1 repo for release '{}': {}", &release.name, {
        let names: Vec<&str> = repos.iter().map(|r| r.name.as_str()).collect();
        format!("{:?}", names)
      });
      if let Some(old) = old_entries_by_name.get(&normalize_release_name(&release.name)) {
        log::info!("index: carrying over old entry for '{}'", &release.name);
        release_entries.push(old.clone());
      }
      continue;
    };

    let project_id = project_id_for_api(api, main);

    let latest = match api
      .get_launcher_latest_release(if is_gitlab { "" } else { GITHUB_ORG }, &project_id)
      .await
    {
      Ok(r) => r,
      Err(e) => {
        log::warn!("index: get_launcher_latest_release('{}') failed: {}", &project_id, e);
        if let Some(old) = old_entries_by_name.get(&normalize_release_name(&release.name)) {
          log::info!("index: carrying over old entry for '{}'", &release.name);
          release_entries.push(old.clone());
        }
        continue;
      }
    };

    let rolling = super::pack_snapshot::dev_channel(&release.name) && super::pack_snapshot::dev_build(&latest.version);
    let mut manifest_url = manifest_url_for(api, main);
    if rolling {
      manifest_url = manifest_url.replace("ref=master", &format!("ref={}", latest.version))
        .replace("/raw/master/", &format!("/raw/{}/", latest.version));
    }

    // Extract size fields + exe_path from the release manifest (CDN, not rate-limited).
    let mut manifest_info = extract_manifest_info(api, &manifest_url).await;
    if rolling && manifest_info.as_ref().and_then(|m| m.snapshot_tag.as_ref()) != Some(&latest.version) {
      manifest_info = None;
    }
    if let Some(m) = &mut manifest_info {
      let checked = api.get_release_assets_sha256(&project_id, &latest.version).await
        .and_then(|remote| verify_assets(&mut m.files, &remote));
      if let Err(e) = checked {
        log::warn!("index: inconsistent package '{}': {:#}", release.name, e);
        manifest_info = None;
      }
    }
    if manifest_info.is_none() {
      log::warn!("index: cannot verify manifest for '{}', keeping previous entry", &release.name);
      if let Some(old) = old_entries_by_name.get(&normalize_release_name(&release.name)) {
        release_entries.push(old.clone());
      }
      continue;
    }

    // Manifest entries by file name — propagate sha256/kind/target into the
    // index assets so players verify downloads without fetching the manifest.
    let manifest_files: HashMap<&str, &ReleaseManifestFile> = manifest_info
      .as_ref()
      .map(|m| m.files.iter().map(|f| (f.name.as_str(), f)).collect())
      .unwrap_or_default();

    let payloads = match super::get_release::validated_assets(&latest.assets, manifest_info.as_ref()) {
      Ok(files) => files,
      Err(e) => {
        log::warn!("index: incomplete release '{}': {}", release.name, e);
        if let Some(old) = old_entries_by_name.get(&normalize_release_name(&release.name)) {
          release_entries.push(old.clone());
        }
        continue;
      }
    };
    let assets: Vec<IndexAsset> = payloads
      .iter()
      .map(|a| {
        let mf = manifest_files.get(a.name.as_str()).copied();
        IndexAsset {
          name: a.name.clone(),
          size: a.size,
          url: a.download_link.clone(),
          sha256: mf.and_then(|f| f.sha256.clone()),
          kind: mf.map(|f| f.kind).unwrap_or_default(),
          target: mf.and_then(|f| f.target.clone()),
        }
      })
      .collect();

    // ---- Patches (updates repos) ----
    // GitLab expects numeric group id, GitHub expects release name.
    let updates_key = if is_gitlab { release.id.to_string() } else { release.name.clone() };
    // C5 (patch chain): track whether ANY step of the patch collection failed.
    // Publishing a truncated chain would silently hide already-released
    // patches from every player, and the anti-collapse guard below only
    // counts releases, not patches.
    let mut patches_incomplete = false;
    let snapshot_tag = manifest_info.as_ref().and_then(|m| m.snapshot_tag.clone());
    let updates_repos = match api.get_updates_repos_by_name(&updates_key).await {
      Ok(r) => r,
      Err(e) => {
        log::warn!("index: get_updates_repos_by_name('{}') failed, skipping patches: {}", &updates_key, e);
        patches_incomplete = true;
        Vec::new()
      }
    };

    let mut patches: Vec<IndexPatch> = Vec::new();
    // Patches pinning the same engine build share one engine_1 lookup.
    let mut engine_by_version: HashMap<String, Option<EngineIndex>> = HashMap::new();
    for updates_repo in &updates_repos {
      let updates_project_id = project_id_for_api(api, updates_repo);
      let repo_releases = match api.get_repo_releases(&updates_project_id).await {
        Ok(r) => r,
        Err(e) => {
          log::warn!("index: get_repo_releases('{}') failed, skipping: {}", &updates_project_id, e);
          patches_incomplete = true;
          continue;
        }
      };

      for mut rr in repo_releases {
        if old_index.is_none() && rr.assets.iter().any(|a| a.name.starts_with("rev-") && a.name.ends_with("-manifest.json")) {
          bail!("Cannot determine the active revision of {}", rr.tag_name);
        }
        if let Some(prefix) = old_entries_by_name.get(&normalize_release_name(&release.name))
          .and_then(|r| r.patches.iter().find(|p| p.tag == rr.tag_name)).and_then(active_prefix) {
          select_revision(&mut rr.assets, &prefix);
        }
        let mut manifest_asset_url: Option<String> = None;
        let mut patch_assets: Vec<IndexAsset> = rr
          .assets
          .iter()
          .map(|a| {
            if a.name == MANIFEST_NAME {
              manifest_asset_url = Some(a.download_link.clone());
            }
            IndexAsset {
              name: a.name.clone(),
              size: a.size.unwrap_or(0),
              url: a.download_link.clone(),
              sha256: a.sha256.clone(),
              kind: Default::default(),
              target: None,
            }
          })
          .collect();

        // Fetch the full patch manifest (CDN, not rate-limited): base_patch
        // for the chain order + per-file sha256/kind/target for the assets.
        let (patch_manifest, manifest_asset) = match checked_patch(api, &updates_project_id, &rr.tag_name, &rr.assets).await {
          Ok(m) => m,
          Err(e) => {
            log::warn!("index: cannot verify patch '{}': {:#}", rr.tag_name, e);
            patches_incomplete = true;
            continue;
          }
        };
        if super::pack_snapshot::dev_channel(&release.name) {
          if rolling && !dev_patch_matches_base(&patch_manifest, &latest.version) {
            continue;
          }
          if !rolling && patch_manifest.base_release_tag.as_deref().is_some_and(super::pack_snapshot::dev_build) {
            continue;
          }
        }
        let base_patch = patch_manifest.base_patch.clone();
        let updated_fields = patch_manifest.updated_fields.clone();
        let breaks_saves = patch_manifest.breaks_saves;
        patch_assets.retain(|a| a.name == MANIFEST_NAME || patch_manifest.files.iter().any(|f| f.name == a.name));
        for asset in &mut patch_assets {
          if asset.name == MANIFEST_NAME {
            asset.size = manifest_asset.size.unwrap_or_default();
            asset.sha256 = manifest_asset.sha256.clone();
          } else if let Some(mf) = patch_manifest.files.iter().find(|f| f.name == asset.name) {
            asset.size = mf.size;
            asset.sha256 = mf.sha256.clone();
            asset.kind = mf.kind;
            asset.target = mf.target.clone();
          }
        }

        // Engine pin of the patch (plan §4.9): the player downloads exactly
        // this build on install, so its artifacts must be in the index — the
        // release-level `engine` section only covers the main manifest pin.
        let old_patch_engine = old_entries_by_name
          .get(&normalize_release_name(&release.name))
          .and_then(|old| old.patches.iter().find(|p| p.tag == rr.tag_name))
          .and_then(|p| p.engine.as_ref());
        let old_patch = old_entries_by_name
          .get(&normalize_release_name(&release.name))
          .and_then(|old| old.patches.iter().find(|p| p.tag == rr.tag_name));
        let first_party_addons = patch_manifest.first_party_addons.clone();
        let first_party_plugins = patch_manifest.first_party_plugins.clone();
        let engine = match patch_manifest.engine.as_ref() {
          Some(pin) if !pin.version.is_empty() => match engine_by_version.get(&pin.version) {
            Some(cached) => cached.clone(),
            None => match resolve_engine_index(api, &updates_key, &pin.version).await {
              Ok(index) => {
                // Only a successful lookup is shared: after a transient
                // failure the next patch with the same pin tries again.
                engine_by_version.insert(pin.version.clone(), index.clone());
                index
              }
              Err(e) => {
                log::warn!("index: engine resolution of patch '{}' failed: {:#}", &rr.tag_name, e);
                carry_over_engine(old_patch_engine, Some(&pin.version))
              }
            },
          },
          _ => None,
        };
        let engine = with_api_version(github, engine, old_patch_engine, &mut api_by_engine).await;

        // Publish date of the patch (stage 9 A2); an empty date from the API
        // keeps the published one.
        let published_at = Some(rr.release_date().to_string())
          .filter(|d| !d.is_empty())
          .or_else(|| old_patch.and_then(|p| p.published_at.clone()));

        patches.push(IndexPatch {
          tag: rr.tag_name,
          base_patch,
          notes: rr.body,
          manifest: manifest_asset_url,
          assets: patch_assets,
          updated_fields,
          breaks_saves,
          engine,
          first_party_addons,
          first_party_plugins,
          published_at,
        });
      }
    }

    // Order patches by chain (base -> newest) so that the player UI can
    // mark the first uninstalled patch as "next" in install order. The
    // provider APIs return releases newest-first, which would otherwise
    // invert the chain and mislead the user.
    let patches = order_patches_by_chain(patches);

    // Carry over the previously published chain when this run could not read
    // it in full. Merge old and new patches by tag (union) so that a genuine
    // new patch is never lost and stale entries are not kept.
    let patches = if patches_incomplete {
      match old_entries_by_name.get(&normalize_release_name(&release.name))
        .filter(|old| !rolling || old.rolling_tag() == Some(latest.version.as_str()))
      {
        Some(old) => {
          let mut by_tag: std::collections::HashMap<String, IndexPatch> = std::collections::HashMap::new();
          for p in old.patches.iter().cloned() {
            by_tag.insert(p.tag.clone(), p);
          }
          // New (freshly collected) patches take precedence over old ones.
          for p in patches {
            by_tag.insert(p.tag.clone(), p);
          }
          let mut merged: Vec<IndexPatch> = by_tag.into_values().collect();
          merged = order_patches_by_chain(merged);
          log::warn!(
            "index: patch collection for '{}' was incomplete, merged with previously published ({} total)",
            &release.name,
            merged.len()
          );
          merged
        }
        _ => patches,
      }
    } else {
      patches
    };

    check_chain(&patches).with_context(|| format!("invalid patch chain for {}", release.name))?;

    // ---- Engine artifacts (the release's engine_1 repo, plan §4.3) ----
    // Filled only when the main manifest pins an engine version. Legacy
    // releases (no pin) and releases whose engine_1 has no release for the
    // pinned version keep `engine: None`.
    let old_engine = old_entries_by_name
      .get(&normalize_release_name(&release.name))
      .and_then(|old| old.engine.as_ref());
    let engine = match manifest_info.as_ref().map(|m| m.engine.as_ref()) {
      Some(Some(pin)) if !pin.version.is_empty() => match resolve_engine_index(api, &updates_key, &pin.version).await {
        Ok(index) => index,
        Err(e) => {
          // Transient API failure: keep whatever was published for this
          // release (same pin only) instead of dropping the engine section
          // for every player.
          log::warn!("index: engine resolution for '{}' failed: {:#}", &release.name, e);
          carry_over_engine(old_engine, Some(&pin.version))
        }
      },
      // Unreadable manifest (CDN hiccup): the pin is unknown, keep the
      // published section rather than erasing it.
      None => {
        if old_engine.is_some() {
          log::warn!("index: manifest of '{}' is unreadable, keeping the published engine section", &release.name);
        }
        carry_over_engine(old_engine, None)
      }
      // The manifest pins no engine (legacy release).
      Some(_) => None,
    };
    let engine = with_api_version(github, engine, old_engine, &mut api_by_engine).await;
    let old_release = old_entries_by_name.get(&normalize_release_name(&release.name));
    let first_party_addons = official_ids_for_base(manifest_info.as_ref(), old_release, &latest.version, &manifest_url, &patches);
    // Hashes of the official plugin libraries (11 §8.6): the launcher writes
    // them as `plugin_sha256`; same carry-over as the ids
    let first_party_plugins = match manifest_info.as_ref() {
      Some(m) => m.first_party_plugins.clone(),
      None => old_release.and_then(|old| old.first_party_plugins.clone()),
    };

    // Release date (stage 9 A2): kept from the published entry while the tag
    // is the same, else read from the main repo releases (one API call).
    let published_at = match old_release.filter(|old| old.rolling_tag().unwrap_or(&old.tag) == latest.version).and_then(|old| old.published_at.clone()) {
      Some(date) => Some(date),
      None => match api.get_repo_releases(&project_id).await {
        Ok(list) => list
          .iter()
          .find(|r| r.tag_name == latest.version)
          .or_else(|| list.iter().max_by(|a, b| a.release_date().cmp(b.release_date())))
          .map(|r| r.release_date().to_string())
          .filter(|d| !d.is_empty()),
        Err(e) => {
          log::warn!("index: release date of '{}' is not read: {}", &release.name, e);
          old_release.and_then(|old| old.published_at.clone())
        }
      },
    };

    release_entries.push(ReleaseIndexEntry {
      snapshot_tag,
      name: release.name.clone(),
      path: release.path.clone(),
      tag: if rolling { "Global-War-Dev".into() } else { latest.version.clone() },
      exe_path: manifest_info.as_ref().and_then(|m| m.exe_path.clone()),
      manifest: manifest_url,
      assets,
      patches,
      engine,
      total_files_count: manifest_info.as_ref().map(|m| m.total_files_count).unwrap_or(0),
      total_size: manifest_info.as_ref().map(|m| m.total_size).unwrap_or(0),
      compressed_size: manifest_info.as_ref().map(|m| super::get_release::compressed_bytes(&m.files, m.compressed_size)).unwrap_or(0),
      first_party_addons,
      first_party_plugins,
      published_at,
    });
  }

  Ok(ReleaseIndex {
    schema: INDEX_SCHEMA_VERSION,
    generated_at: chrono::Utc::now().to_rfc3339(),
    launcher: launcher_index,
    presets: Vec::new(),
    users: HashMap::new(),
    releases: release_entries,
  })
}

async fn merge_existing_dev_managed_fields(api: &(dyn ApiProvider + Send + Sync), index: ReleaseIndex) -> Result<ReleaseIndex> {
  let existing = crate::service::index::load_dev_index(api).await.ok();
  Ok(apply_dev_managed_fields(index, existing))
}

/// Pure merge step, split out of `merge_existing_dev_managed_fields` so it is
/// testable without a mock `ApiProvider` (the trait has 30+ methods) or any
/// network/cache I/O: copy the dev-managed fields (`presets`, `users`) from
/// the previously published index onto a freshly collected one. A freshly
/// collected index always starts with these fields empty (see
/// `collect_release_index`) — without this step, every publish would wipe
/// out presets/user flags that are edited by hand via the raw JSON preview.
fn apply_dev_managed_fields(mut index: ReleaseIndex, existing: Option<ReleaseIndex>) -> ReleaseIndex {
  if let Some(existing_index) = existing {
    index.presets = existing_index.presets;
    index.users = existing_index.users;
  }
  index
}

/// Rebuild `index.json` from live API data and commit it to the provider's
/// index repo.  Errors are returned but callers should treat them as
/// non-fatal warnings.
/// Publish the release index.  When `force` is false (normal uploads), a
/// safety check refuses to publish if the new index would have fewer releases
/// than the previous one (prevents a transient API outage from wiping
/// releases).  When `force` is true, the check is skipped — required after
/// deleting a release, otherwise the old entry would block publishing forever.
pub async fn publish_index(github: &(dyn ApiProvider + Send + Sync), api: &(dyn ApiProvider + Send + Sync), force: bool) -> Result<()> {
  publish_checked(github, api, force, None).await
}

pub(crate) async fn publish_checked(
  github: &(dyn ApiProvider + Send + Sync), api: &(dyn ApiProvider + Send + Sync), force: bool, expected: Option<(&str, &str, &ReleaseManifest)>,
) -> Result<()> {
  publish_with_validation(github, api, force, |index| {
    if let Some((name, tag, manifest)) = expected {
      let entry = index.releases.iter().find(|r| r.name == name && r.rolling_tag().unwrap_or(&r.tag) == tag)
        .context("uploaded release not found in the rebuilt index")?;
      anyhow::ensure!(
        entry.snapshot_tag == manifest.snapshot_tag && entry.total_files_count == manifest.total_files_count && entry.total_size == manifest.total_size
          && entry.compressed_size == manifest.compressed_size && entry.exe_path == manifest.exe_path
          && entry.assets.len() == manifest.files.len() && manifest.files.iter().all(|f|
        entry.assets.iter().any(|a| a.name == f.name && a.size == f.size && a.kind == f.kind && a.target == f.target &&
          f.sha256.as_ref().is_none_or(|hash| a.sha256.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(hash))))),
        "index: uploaded package does not match the live release");
    }

    Ok(())
  }).await
}

pub(crate) async fn publish_dev_patch(
  github: &(dyn ApiProvider + Send + Sync), api: &(dyn ApiProvider + Send + Sync), name: &str, base: &str, tag: &str, sha: &str,
) -> Result<()> {
  publish_with_validation(github, api, false, |index| validate_dev_patch(index, name, base, tag, sha)).await
}

fn validate_dev_patch(index: &ReleaseIndex, name: &str, base: &str, tag: &str, sha: &str) -> Result<()> {
  anyhow::ensure!(super::pack_snapshot::dev_channel(name), "Expected Dev release");
  let entry = index.releases.iter().find(|r| r.name == name && r.rolling_tag().unwrap_or(&r.tag) == base)
    .context("Dev patch base not found in the rebuilt index")?;
  // The legacy channel's current patch is separate from the tag of its full
  // release. Check the patch row and the uploaded manifest SHA independently.
  let patch = entry.patches.iter().find(|patch| patch.tag == tag)
    .context("Uploaded Dev patch not found in the rebuilt index")?;
  anyhow::ensure!(patch.manifest.is_some() && patch.assets.iter().any(|asset| {
    asset.name == MANIFEST_NAME && asset.sha256.as_ref().is_some_and(|hash| hash.eq_ignore_ascii_case(sha))
  }), "The indexed Dev patch manifest does not match the upload");
  Ok(())
}

async fn publish_with_validation(
  github: &(dyn ApiProvider + Send + Sync), api: &(dyn ApiProvider + Send + Sync), force: bool, validate: impl FnOnce(&ReleaseIndex) -> Result<()> + Send,
) -> Result<()> {
  let _guard = PUBLISH_LOCK.lock().await;
  log::info!("Publishing release index (provider: {}, force={})...", api.id(), force);
  if !force {
    ensure_previous_index_readable(api).await?;
  }
  let index = collect_release_index(github, api).await?;
  validate(&index)?;

  // Safety check: refuse to publish if any release of the previously published
  // index would disappear (unless force=true, e.g. after a deliberate
  // deletion).  Compares NAME SETS, not counts: dropping release A while a new
  // release B appears keeps the count equal and would slip through.
  if !force {
    if let Ok(old_index) = crate::service::index::load_dev_index(api).await {
      let new_names: std::collections::HashSet<String> =
        index.releases.iter().map(|r| normalize_release_name(&r.name)).collect();
      let lost: Vec<&str> = old_index
        .releases
        .iter()
        // An older index may still contain the infrastructure `index` repo
        // (it used to leak into the release list).  Keeping it in the
        // comparison would make every future publish fail forever.
        .filter(|r| !crate::service::get_release::is_infrastructure_release(&r.name, &r.path))
        .filter(|r| !new_names.contains(&normalize_release_name(&r.name)))
        .map(|r| r.name.as_str())
        .collect();
      if !lost.is_empty() {
        anyhow::bail!(
          "index safety: {:?} present in the previous index but missing now — refusing to publish (use the forced re-publish if the release was deleted on purpose)",
          lost
        );
      }
    }
  }

  let index = merge_existing_dev_managed_fields(api, index).await?;
  let content = serde_json::to_string_pretty(&index).context("index: serialize")?;
  commit_index_json_inner(api, &content, force).await?;
  log::info!("Release index published for '{}' ({} releases)", api.id(), index.releases.len());
  Ok(())
}

/// Build the manifest URL for a main repo, provider-specific.
fn manifest_url_for(api: &(dyn ApiProvider + Send + Sync), main: &Project) -> String {
  if api.is_suppot_subgroups() {
    return format!(
      "{}/projects/{}/repository/files/{}/raw?ref=master",
      GITLAB_API_HOST, main.id, MANIFEST_NAME,
    );
  }

  format!("{}/{}/{}/raw/master/{}", GITHUB_HOST, GITHUB_ORG, main.name, MANIFEST_NAME,)
}

// Release links alone do not prove the upload exists. In particular GitLab
// creates every link before the very first generic-package PUT.
fn verify_assets(files: &mut [ReleaseManifestFile], remote: &[AssetSha256]) -> Result<()> {
  for f in files.iter_mut().filter(|f| f.name != MANIFEST_NAME) {
    let a = remote.iter().find(|a| a.name == f.name).with_context(|| format!("missing asset {}", f.name))?;
    if let Some(size) = a.size {
      anyhow::ensure!(size > 0 && (f.size == 0 || f.size == size), "size mismatch: {}", f.name);
      f.size = size;
    }
    if let Some(sha) = &a.sha256 {
      anyhow::ensure!(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()), "invalid SHA-256: {}", f.name);
      anyhow::ensure!(f.sha256.as_ref().is_none_or(|s| s.eq_ignore_ascii_case(sha)), "SHA-256 mismatch: {}", f.name);
      f.sha256 = Some(sha.clone());
    }
    anyhow::ensure!(f.size > 0, "missing size: {}", f.name);
  }
  Ok(())
}

pub(crate) fn dev_patch_matches_base(manifest: &ReleaseManifest, build: &str) -> bool {
  manifest.base_release_tag.as_deref() == Some(build)
}

pub(crate) async fn checked_patch(
  api: &(dyn ApiProvider + Send + Sync), project: &str, tag: &str, assets: &[RepoReleaseAsset],
) -> Result<(ReleaseManifest, AssetSha256)> {
  let manifest = assets.iter().find(|a| a.name == MANIFEST_NAME).context("missing manifest.json")?;
  let remote = if api.is_suppot_subgroups() {
    let mut inventory = api.get_release_assets_sha256(project, tag).await?;
    if let Some(name) = url_file_name(&manifest.download_link)
      && let Some(prefix) = name.strip_suffix(MANIFEST_NAME).filter(|p| p.starts_with("rev-")) {
      inventory.retain_mut(|a| {
        if let Some(logical) = a.name.strip_prefix(prefix) {
          a.name = logical.to_string();
          true
        } else { false }
      });
    }
    inventory
  } else {
    assets.iter().map(|a| AssetSha256 { name: a.name.clone(), size: a.size, sha256: a.sha256.clone() }).collect()
  };
  let reference = remote.iter().find(|a| a.name == MANIFEST_NAME).context("missing uploaded manifest")?;
  let body = crate::utils::http_cache::fetch_force(&crate::providers::dev_http(api, &manifest.download_link), &manifest.download_link).await?;
  anyhow::ensure!(!matches!(body.source, crate::utils::http_cache::CacheSource::StaleFallback), "stale patch manifest");
  let size = body.bytes.len() as u64;
  let digest = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&body.bytes));
  anyhow::ensure!(reference.size.is_none_or(|n| n == size), "patch manifest size mismatch");
  if let Some(hash) = &reference.sha256 {
    anyhow::ensure!(digest.eq_ignore_ascii_case(hash), "patch manifest SHA-256 mismatch");
  }
  let mut m: ReleaseManifest = serde_json::from_slice(&body.bytes)?;
  anyhow::ensure!(m.patch_name.as_deref().is_none_or(|s| s.is_empty() || s == tag), "wrong patch tag");
  crate::handlers::patch_install::reconcile_patch_metadata(&mut m, assets, reference.sha256.is_some())?;
  verify_assets(&mut m.files, &remote)?;
  let listed: Vec<_> = assets.iter().filter(|a| a.name != MANIFEST_NAME && (a.name.starts_with("data")
    || m.files.iter().any(|f| f.name == a.name))).map(|a| crate::providers::dto::ReleaseAssetGit {
    name: a.name.clone(), size: a.size.unwrap_or_default(), download_link: a.download_link.clone(),
    platform: crate::providers::dto::ReleasePlatform::Windows,
  }).collect();
  super::get_release::validated_assets(&listed, Some(&m)).map_err(anyhow::Error::msg)?;
  Ok((m, AssetSha256 { name: MANIFEST_NAME.into(), size: Some(size), sha256: Some(digest) }))
}

fn check_chain(patches: &[IndexPatch]) -> Result<()> {
  let mut previous = "";
  let mut seen = std::collections::HashSet::new();
  for p in patches {
    anyhow::ensure!(!p.tag.is_empty() && seen.insert(&p.tag) && p.base_patch.as_deref().unwrap_or("") == previous,
      "index: missing, duplicate or out-of-order patch before '{}'", p.tag);
    previous = &p.tag;
  }
  Ok(())
}

/// Choose the correct `project_id` argument for provider API calls.
/// Github uses repo name (String), Gitlab uses numeric id.
fn project_id_for_api(api: &(dyn ApiProvider + Send + Sync), project: &Project) -> String {
  if api.is_suppot_subgroups() {
    project.id.to_string()
  } else {
    project.name.clone()
  }
}

/// Resolve the `engine` section of one release: the assets of the `engine_1`
/// release `engine_version` (= xray-16 tag, plan §4.3). `Ok(None)` when the
/// release has no engine_1 repo or no release for that version (legacy
/// layouts) — only API failures surface as `Err`.
///
/// `engine_key` follows the `get_engine_repos_by_name` convention, the same
/// key as `get_updates_repos_by_name`: on GitLab-like providers
/// (`is_suppot_subgroups()`) the numeric id of the release group
/// (`Release::id`), on GitHub the release name (`Release::name`, the repo
/// description — not the dashed path).
///
/// Also the client-side fallback when the published index has no engine
/// section for the wanted version.
pub(crate) async fn resolve_engine_index(
  api: &(dyn ApiProvider + Send + Sync),
  engine_key: &str,
  engine_version: &str,
) -> Result<Option<EngineIndex>> {
  let engine_repos = api.get_engine_repos_by_name(engine_key).await.context("index: get_engine_repos_by_name")?;
  let Some(engine_repo) = engine_repos.first() else {
    return Ok(None);
  };
  let project_id = project_id_for_api(api, engine_repo);

  let repo_releases = api.get_repo_releases(&project_id).await.context("index: get_repo_releases (engine_1)")?;
  let Some(release) = repo_releases.into_iter().find(|r| r.tag_name == engine_version) else {
    log::warn!("index: engine release '{}' not found in '{}'", engine_version, project_id);
    return Ok(None);
  };

  // Server-side state of the assets: sha256 + size (GitLab release links
  // carry no size, it comes from the package files) and, above all, which
  // files were really uploaded — GitLab links can point at a file whose
  // upload never finished.
  let uploaded: Option<HashMap<String, AssetSha256>> = match api.get_release_assets_sha256(&project_id, engine_version).await {
    Ok(list) => Some(list.into_iter().map(|a| (a.name.clone(), a)).collect()),
    Err(e) => {
      log::warn!(
        "index: get_release_assets_sha256('{}', '{}') failed, engine assets go without sha256: {:#}",
        &project_id,
        engine_version,
        e
      );
      None
    }
  };

  Ok(Some(EngineIndex {
    version: engine_version.to_string(),
    assets: build_engine_assets(&release.assets, uploaded.as_ref()),
    api_version: None,
  }))
}

/// `gwp_api.h` of the xray-16 source at an engine tag (raw, no API quota).
fn gwp_api_header_url(engine_version: &str) -> String {
  format!(
    "https://raw.githubusercontent.com/{}/{}/src/xrAddonHost/include/gwp/gwp_api.h",
    XRAY16_GITHUB_REPO,
    urlencoding::encode(engine_version)
  )
}

/// The Addons API version of an engine build: `GWP_API_VERSION_*` of its
/// `gwp_api.h` at the tag (K1/E1, plans/addons_api_support/11-catalog-distribution.md
/// §6), once per build and run. None — no header at that tag (an engine before
/// the addon host) or not reachable.
async fn engine_api_version(github: &(dyn ApiProvider + Send + Sync), engine_version: &str, cache: &mut HashMap<String, Option<String>>) -> Option<String> {
  if let Some(known) = cache.get(engine_version) {
    return known.clone();
  }
  let url = gwp_api_header_url(engine_version);
  let found = match crate::utils::http_cache::fetch(
    &crate::providers::dev_http(github, &url),
    &url,
    std::time::Duration::from_secs(CACHE_TTL_RAW_FILE_SECS),
  )
  .await
  {
    Ok(body) => crate::service::addon_catalog::parse_gwp_api_header(&String::from_utf8_lossy(&body.bytes)),
    Err(e) => {
      log::warn!("index: no Addons API version for engine '{}' ({}): {:#}", engine_version, url, e);
      None
    }
  };
  if found.is_none() {
    log::warn!("index: engine '{}' has no GWP_API_VERSION in {}", engine_version, url);
  }
  cache.insert(engine_version.to_string(), found.clone());
  found
}

/// `engine` with its `api_version` (K1): read from the header, else what was
/// published for the same build.
async fn with_api_version(
  github: &(dyn ApiProvider + Send + Sync),
  engine: Option<EngineIndex>,
  old: Option<&EngineIndex>,
  cache: &mut HashMap<String, Option<String>>,
) -> Option<EngineIndex> {
  let mut engine = engine?;
  if engine.api_version.is_none() {
    engine.api_version = match engine_api_version(github, &engine.version, cache).await {
      Some(api) => Some(api),
      None => old.filter(|o| o.version == engine.version).and_then(|o| o.api_version.clone()),
    };
  }
  Some(engine)
}

/// Engine assets of one `engine_1` release for the index (pure step of
/// `resolve_engine_index`, testable without a provider):
/// - only canonical artifact names (platform fields are parsed from them);
/// - when the server-side list is known (`uploaded`), only assets present in
///   it: a link/asset without an uploaded file would hand players a 404;
/// - one asset per platform tuple: a synonym name (`x64`, `Release`) and the
///   canonical one would both unpack into the same directory, so the asset
///   under the canonical name wins, otherwise the first listed one.
fn build_engine_assets(listed: &[RepoReleaseAsset], uploaded: Option<&HashMap<String, AssetSha256>>) -> Vec<EngineAsset> {
  let mut by_key: HashMap<String, EngineAsset> = HashMap::new();
  for a in listed {
    let Some(id) = crate::utils::engine::parse_engine_asset_name(&a.name) else {
      continue;
    };
    let remote = match uploaded {
      Some(map) => match map.get(&a.name) {
        Some(r) => Some(r),
        None => {
          log::warn!("index: engine asset '{}' is listed but not uploaded, skipped", &a.name);
          continue;
        }
      },
      None => None,
    };
    let canonical = canonical_engine_asset_name(&id);
    if let Some(existing) = by_key.get(&canonical) {
      if existing.name == canonical || a.name != canonical {
        log::warn!("index: engine asset '{}' duplicates '{}', skipped", &a.name, &existing.name);
        continue;
      }
      log::warn!("index: engine asset '{}' replaces its synonym '{}'", &a.name, &existing.name);
    }
    by_key.insert(
      canonical,
      EngineAsset {
        name: a.name.clone(),
        size: a.size.or_else(|| remote.and_then(|r| r.size)).unwrap_or(0),
        url: a.download_link.clone(),
        sha256: remote.and_then(|r| r.sha256.clone()),
        os: id.os,
        distro: id.distro,
        arch: id.arch,
        edition: id.edition.to_string(),
        symbols: id.symbols,
      },
    );
  }
  let mut assets: Vec<EngineAsset> = by_key.into_values().collect();
  assets.sort_by(|a, b| a.name.cmp(&b.name));
  assets
}

// A readable legacy manifest can omit the official list. Preserve a repair
// only for the same base, never across a rolling replacement.
fn official_ids_for_base(
  manifest: Option<&ReleaseManifest>, old: Option<&ReleaseIndexEntry>, tag: &str, url: &str, patches: &[IndexPatch],
) -> Vec<String> {
  manifest
    .map(|m| &m.first_party_addons)
    .filter(|ids| !ids.is_empty())
    .or_else(|| {
      old.filter(|e| e.rolling_tag().unwrap_or(&e.tag) == tag && e.manifest == url)
        .map(|e| &e.first_party_addons)
        .filter(|ids| !ids.is_empty())
    })
    .or_else(|| super::addon_install::dev_addon_migration(tag, patches).map(|p| &p.first_party_addons))
    .cloned()
    .unwrap_or_default()
}

#[test]
fn legacy_official_ids_survive_index_regeneration_only_for_the_same_base() {
  let old: ReleaseIndexEntry = serde_json::from_str(
    r#"{"name":"GW","path":"gw","tag":"Global-War-Dev","manifest":"m","first_party_addons":["gw_release"]}"#,
  ).unwrap();
  let mut m = ReleaseManifest::default();
  assert_eq!(official_ids_for_base(Some(&m), Some(&old), &old.tag, "m", &[]), ["gw_release"]);
  assert!(official_ids_for_base(Some(&m), Some(&old), "new", "m", &[]).is_empty());
  assert!(official_ids_for_base(None, Some(&old), &old.tag, "other", &[]).is_empty());
  m.first_party_addons = vec!["gw_npc".into()];
  assert_eq!(official_ids_for_base(Some(&m), Some(&old), &old.tag, "m", &[]), ["gw_npc"]);
}

/// Engine section to publish when the fresh resolution is unusable: the
/// previously published section, but only for the same engine version when
/// the pin is known (`expected_version`) — carrying a section of another
/// version over would install the wrong engine. `None` = pin unknown
/// (unreadable manifest), the old section is kept as is.
fn carry_over_engine(old: Option<&EngineIndex>, expected_version: Option<&str>) -> Option<EngineIndex> {
  old.filter(|e| expected_version.is_none_or(|v| e.version == v)).cloned()
}

/// Download a release manifest (raw URL) and extract size fields + exe_path.
/// On error the publisher keeps the previous verified release entry.
async fn extract_manifest_info(api: &(dyn ApiProvider + Send + Sync), manifest_url: &str) -> Option<ReleaseManifest> {
  // Always revalidate (ETag, usually a 304): the main manifest carries the
  // engine pin, and a pin changed minutes ago must reach the index.
  let cached = crate::utils::http_cache::fetch_force(&crate::providers::dev_http(api, manifest_url), manifest_url).await.ok()?;
  if matches!(cached.source, crate::utils::http_cache::CacheSource::StaleFallback) { return None; }
  serde_json::from_slice(&cached.bytes).ok()
}

/// HEAD the launcher bg URL to capture its current ETag for the index.
async fn fetch_bg_etag(api: &(dyn ApiProvider + Send + Sync), bg_url: &str) -> Option<String> {
  let resp = crate::providers::dev_http(api, bg_url).head(bg_url).send().await.ok()?;
  resp
    .headers()
    .get(reqwest::header::ETAG)
    .and_then(|v| v.to_str().ok())
    .map(|s| s.to_string())
}

fn is_main_repo(name: &str) -> bool {
  super::get_release::is_main_repo(name)
}

/// Order patches from base to newest following the `base_patch` chain.
///
/// Each patch's `base_patch` points to the tag of the patch it builds upon.
/// The root patch has `base_patch = None` (or points to a tag not present in
/// the set). Provider APIs return releases newest-first, so without this the
/// first uninstalled patch in the list would be the newest one — which the
/// player cannot install until the chain leading to it is applied.
///
/// Unresolvable / cyclic leftovers keep their original relative order appended
/// after the resolved chain, so a corrupt entry never drops a patch silently.
pub(crate) fn order_patches_by_chain(patches: Vec<IndexPatch>) -> Vec<IndexPatch> {
  use std::collections::HashMap;

  if patches.len() <= 1 {
    return patches;
  }

  let tags: HashMap<&str, usize> = patches.iter().enumerate().map(|(i, p)| (p.tag.as_str(), i)).collect();

  // Find all roots: patches whose base_patch is None or references a tag
  // that is not in the set (e.g. base was the game release itself).
  let mut root_indices: Vec<usize> = Vec::new();
  for (i, p) in patches.iter().enumerate() {
    let is_root = match p.base_patch.as_deref() {
      None => true,
      Some(base) => !tags.contains_key(base),
    };
    if is_root {
      root_indices.push(i);
    }
  }

  // Build child-by-base index: base_tag -> patch index.
  let mut child_by_base: HashMap<&str, usize> = HashMap::new();
  for (i, p) in patches.iter().enumerate() {
    if let Some(base) = p.base_patch.as_deref() {
      // Only link when the base is in the set (avoid stealing the root).
      if tags.contains_key(base) {
        child_by_base.insert(base, i);
      }
    }
  }

  if root_indices.is_empty() {
    // No identifiable root (every patch references another in a cycle) —
    // leave the provider's order as-is rather than guessing.
    return patches;
  }

  let mut ordered: Vec<IndexPatch> = Vec::with_capacity(patches.len());
  let mut used = vec![false; patches.len()];

  // Walk each chain from its root; unlinked patches are appended at the end.
  for start in root_indices {
    let mut cursor = Some(start);
    while let Some(idx) = cursor {
      if used[idx] {
        break; // cycle guard
      }
      used[idx] = true;
      ordered.push(patches[idx].clone());
      cursor = child_by_base.get(patches[idx].tag.as_str()).copied();
    }
  }

  // Append any patches that did not link into a resolved chain (broken
  // base_patch references, duplicates, etc.) in their original order.
  for (i, p) in patches.iter().enumerate() {
    if !used[i] {
      ordered.push(p.clone());
    }
  }

  ordered
}

#[cfg(test)]
mod publication_tests {
  use super::*;

  #[test]
  fn index_rejects_missing_or_replaced_archives() {
    let mut file = ReleaseManifestFile {
      name: "data1.zip".into(), size: 12, sha256: Some("a".repeat(64)),
      kind: crate::handlers::dto::ManifestFileKind::Zip, target: None,
    };
    let files = std::slice::from_mut(&mut file);
    let mut remote = AssetSha256 { name: "data1.zip".into(), size: Some(12), sha256: Some("A".repeat(64)) };
    verify_assets(files, std::slice::from_ref(&remote)).unwrap();
    assert!(verify_assets(files, &[]).is_err());
    remote.size = Some(13);
    assert!(verify_assets(files, std::slice::from_ref(&remote)).is_err());
    remote.size = Some(12);
    remote.sha256 = Some("b".repeat(64));
    assert!(verify_assets(files, &[remote]).is_err());
  }

  #[test]
  fn check_the_complete_chain_before_committing_the_index() {
    let patch = |tag: &str, base: Option<&str>| -> IndexPatch {
      serde_json::from_value(serde_json::json!({"tag":tag, "base_patch":base})).unwrap()
    };
    check_chain(&[patch("p1", None), patch("p2", Some("p1"))]).unwrap();
    assert!(check_chain(&[patch("p2", Some("p1"))]).is_err());
    assert!(check_chain(&[patch("p1", None), patch("p1", Some("p1"))]).is_err());
    assert!(check_chain(&[patch("p1", None), patch("p2", None)]).is_err());
  }
}

#[cfg(test)]
mod dev_managed_fields_tests {
  use super::*;
  use std::collections::HashMap;

  fn empty_index() -> ReleaseIndex {
    ReleaseIndex {
      schema: INDEX_SCHEMA_VERSION,
      generated_at: chrono::Utc::now().to_rfc3339(),
      launcher: LauncherIndex {
        version: "0.0.0".to_string(),
        assets: vec![],
        bg_etag: None,
      },
      presets: Vec::new(),
      users: HashMap::new(),
      releases: Vec::new(),
    }
  }

  #[test]
  fn copies_presets_and_users_from_existing_index() {
    let fresh = empty_index();

    let mut existing = empty_index();
    existing.presets.push(IndexPreset {
      id: "hardcore".to_string(),
      options: HashMap::new(),
      alife: HashMap::new(),
    });
    existing.users.insert(
      "6e0ead30-48de-4421-99db-cc8b381ad0b3".to_string(),
      IndexUserData {
        flags: vec!["allowPackMod".to_string()],
      },
    );

    let merged = apply_dev_managed_fields(fresh, Some(existing));

    assert_eq!(merged.presets.len(), 1);
    assert_eq!(merged.presets[0].id, "hardcore");
    assert_eq!(merged.users.len(), 1);
    assert_eq!(
      merged.users.get("6e0ead30-48de-4421-99db-cc8b381ad0b3").unwrap().flags,
      vec!["allowPackMod".to_string()]
    );
  }

  #[test]
  fn keeps_fields_empty_when_no_existing_index() {
    // First-ever publish (or the existing index could not be loaded): a
    // freshly collected index already has empty presets/users, and there is
    // nothing to merge in — must not panic or fabricate data.
    let fresh = empty_index();
    let merged = apply_dev_managed_fields(fresh, None);

    assert!(merged.presets.is_empty());
    assert!(merged.users.is_empty());
  }

  #[test]
  fn fresh_fields_are_fully_replaced_not_merged() {
    // A freshly collected index that (hypothetically) already carried some
    // presets/users of its own must still end up with EXACTLY the existing
    // index's fields, not a union — dev-managed fields are a copy, not a merge.
    let mut fresh = empty_index();
    fresh.presets.push(IndexPreset {
      id: "stale-preset".to_string(),
      options: HashMap::new(),
      alife: HashMap::new(),
    });

    let existing = empty_index();
    let merged = apply_dev_managed_fields(fresh, Some(existing));

    assert!(merged.presets.is_empty());
  }
}

#[cfg(test)]
mod engine_section_tests {
  use super::*;

  fn listed(name: &str) -> RepoReleaseAsset {
    RepoReleaseAsset {
      name: name.to_string(),
      size: Some(10),
      sha256: None,
      download_link: format!("https://x/{}", name),
    }
  }

  #[test]
  fn revision_selection_keeps_logical_names_and_ignores_staged_files() {
    let digest = "a".repeat(64);
    let prefix = revision_prefix(&digest);
    let manifest = format!("https://github.com/Global-War-Releases/x/releases/download/v1/{prefix}manifest.json");
    let mut row: IndexPatch = serde_json::from_value(serde_json::json!({
      "tag":"v1","manifest":manifest,"assets":[{"name":"manifest.json","size":10,"url":manifest,"sha256":digest}]
    })).unwrap();
    assert_eq!(active_prefix(&row), Some(prefix.clone()));
    row.manifest = Some("https://x/manifest.json".into());
    assert_eq!(active_prefix(&row), None);
    let mut assets = vec![listed("manifest.json"), listed("data1.zip"),
      listed(&format!("{prefix}manifest.json")), listed(&format!("{prefix}data1.zip")), listed("rev-other-data1.zip")];
    select_revision(&mut assets, &prefix);
    assert_eq!(assets.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["manifest.json", "data1.zip"]);
    assert!(assets[1].download_link.ends_with(&format!("{prefix}data1.zip")));
  }

  fn uploaded(names: &[&str]) -> HashMap<String, AssetSha256> {
    names
      .iter()
      .map(|n| {
        (
          n.to_string(),
          AssetSha256 {
            name: n.to_string(),
            size: Some(10),
            sha256: Some(format!("sha-{}", n)),
          },
        )
      })
      .collect()
  }

  fn engine(version: &str) -> EngineIndex {
    EngineIndex { version: version.to_string(), assets: Vec::new(), api_version: None }
  }

  #[test]
  fn carry_over_keeps_old_section_when_pin_is_unknown() {
    let old = engine("1.0");
    assert_eq!(carry_over_engine(Some(&old), None).map(|e| e.version), Some("1.0".to_string()));
    assert!(carry_over_engine(None, None).is_none());
  }

  #[test]
  fn carry_over_requires_the_same_version_when_pin_is_known() {
    let old = engine("1.0");
    assert_eq!(carry_over_engine(Some(&old), Some("1.0")).map(|e| e.version), Some("1.0".to_string()));
    // The manifest moved to another engine build: the old section must not
    // be published under the new pin.
    assert!(carry_over_engine(Some(&old), Some("2.0")).is_none());
  }

  #[test]
  fn engine_assets_dedup_prefers_canonical_name() {
    let assets = build_engine_assets(
      &[
        listed("engine-windows-x64-Release.zip"),
        listed("engine-windows-amd64-release.zip"),
        listed("symbols-linux-ubuntu-x86_64-debug.zip"),
        listed("readme.txt"),
      ],
      None,
    );
    let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["engine-windows-amd64-release.zip", "symbols-linux-ubuntu-x86_64-debug.zip"]);
    assert_eq!(assets[1].arch, "amd64");
    assert_eq!(assets[1].distro.as_deref(), Some("ubuntu"));
    assert!(assets[1].symbols);
  }

  #[test]
  fn engine_assets_dedup_keeps_first_synonym_without_canonical() {
    let assets = build_engine_assets(
      &[listed("engine-windows-x64-Release.zip"), listed("engine-windows-x86_64-release.zip")],
      None,
    );
    let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["engine-windows-x64-Release.zip"]);
  }

  #[test]
  fn engine_assets_skip_files_not_uploaded() {
    let up = uploaded(&["engine-windows-amd64-release.zip"]);
    let assets = build_engine_assets(
      &[listed("engine-windows-amd64-release.zip"), listed("engine-windows-amd64-debug.zip")],
      Some(&up),
    );
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0].name, "engine-windows-amd64-release.zip");
    assert_eq!(assets[0].sha256.as_deref(), Some("sha-engine-windows-amd64-release.zip"));
  }

  #[test]
  fn canonical_name_is_rebuilt_from_parsed_fields() {
    let id = crate::utils::engine::parse_engine_asset_name("symbols-linux-fedora-aarch64-Debug.zip").unwrap();
    assert_eq!(canonical_engine_asset_name(&id), "symbols-linux-fedora-arm64-debug.zip");
    let id = crate::utils::engine::parse_engine_asset_name("engine-windows-x64-Release.zip").unwrap();
    assert_eq!(canonical_engine_asset_name(&id), "engine-windows-amd64-release.zip");
  }
}

#[cfg(test)]
mod dev_patch_tests {
  use super::*;

  #[test]
  fn dev_checks_the_full_build_even_for_a_patch_with_no_predecessor() {
    let current = "2026.01.01-Dev.120002000";
    let mut manifest = ReleaseManifest::default();
    assert!(!dev_patch_matches_base(&manifest, current));
    manifest.base_release_tag = Some("Global-War-Dev".into());
    assert!(!dev_patch_matches_base(&manifest, current));
    manifest.base_release_tag = Some("2026.01.01-Dev.120001000".into());
    assert!(!dev_patch_matches_base(&manifest, current));
    manifest.base_release_tag = Some(current.into());
    assert!(dev_patch_matches_base(&manifest, current));
  }

  #[test]
  fn dev_publication_requires_patch_row_and_manifest_for_the_selected_base() {
    let name = "Global War Dev";
    let tag = "0.5.5-patch6";
    let sha = "a".repeat(64);
    let mut index: ReleaseIndex = serde_json::from_value(serde_json::json!({
      "schema": 1, "generated_at": "", "launcher": {"version": "", "assets": []},
      "releases": [{
        "name": name, "path": "global-war-dev", "tag": "Global-War-Dev", "manifest": "manifest",
        "patches": [
          {"tag": "0.5.5-patch5"},
          {"tag": tag, "manifest": "patch manifest", "base_patch": "0.5.5-patch5", "assets": [
            {"name": MANIFEST_NAME, "size": 1, "url": "patch manifest", "sha256": sha}
          ]}
        ]
      }]
    })).unwrap();
    assert!(validate_dev_patch(&index, name, "Global-War-Dev", tag, &sha).is_ok());
    assert!(validate_dev_patch(&index, name, "0.5.5-patch5", tag, &sha).is_err());
    assert!(validate_dev_patch(&index, name, "Global-War-Dev", tag, &"b".repeat(64)).is_err());

    let build = "2026.01.01-Dev.120002000";
    index.releases[0].snapshot_tag = Some(build.into());
    assert!(validate_dev_patch(&index, name, "Global-War-Dev", tag, &sha).is_err());
    index.releases[0].patches.remove(0);
    index.releases[0].patches[0].base_patch = None;
    assert!(validate_dev_patch(&index, name, build, tag, &sha).is_ok());
    assert!(validate_dev_patch(&index, name, build, "missing-patch", &sha).is_err());
  }
}
