//! The author mode, the GitHub release (plans/addons_api_support/11-catalog-distribution.md §3.4, §5.2, §9 "Режим
//! автора", R18; stage K8): the packed assets of a version go to the release `v<version>` of the repo of the addon.
//!
//! The rules of the flow:
//!
//! - **A new release is a draft until every asset is uploaded and verified**, then it is published. The CI of the
//!   index never sees a draft (11 §3.4), so it never checks half a package: a release of parts uploaded one by one and
//!   checked in between would be taken as a whole package of fewer parts.
//! - **A re-run continues**: the release is found by its tag (drafts included), an asset already uploaded with the same
//!   size and sha256 (`digest` of GitHub) is skipped, a broken upload (`state` other than `uploaded`) is replaced.
//!   Packing is reproducible (`addon_author_pack`), so the same folder gives the same sha256.
//! - **A published release is never changed silently**: the CI fingerprints the checked assets and yanks the version
//!   when one of them changes (`index_build.py` `_assets_changed`; template README "Ассеты опубликованной версии не
//!   заменять"). Any change of a published release (an upload, a replacement, a removal) is refused unless the author
//!   allows it explicitly (`allow_change_published`), and the plan says what would change.
//! - In a draft, assets of another split of the same version (`<id>-<ver>.zip` against `.partN.zip`, a part beyond
//!   the new count) are removed: the CI refuses both at once and a gap in the parts.
//! - The delta of the merge is not uploaded: the CI computes it (15 §7.2).
//!
//! `ReleaseApi` is the GitHub REST API (`GitHubReleaseApi`) or a fake in the tests.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::addon_author_pack::{self as pack, PackedAsset};
use super::addon_author::Findings;

pub const ERR_AUTH: &str = "AUTHOR_ERR_AUTH";
pub const ERR_NO_TOKEN: &str = "AUTHOR_ERR_NO_TOKEN";
pub const ERR_REPO_NOT_FOUND: &str = "AUTHOR_ERR_REPO_NOT_FOUND";
pub const ERR_NO_PUSH: &str = "AUTHOR_ERR_NO_PUSH";
/// GitHub refused the token by a rule of the organization (a fine-grained token not approved or with a too long
/// lifetime, SAML SSO not authorized for a classic token) — not a missing role in the repo.
pub const ERR_TOKEN_POLICY: &str = "AUTHOR_ERR_TOKEN_POLICY";
pub const ERR_BAD_REPO: &str = "AUTHOR_ERR_BAD_REPO";
pub const ERR_REPO_NAME: &str = "AUTHOR_ERR_REPO_NAME";
pub const ERR_NETWORK: &str = "AUTHOR_ERR_NETWORK";
pub const ERR_GITHUB: &str = "AUTHOR_ERR_GITHUB";
pub const ERR_PUBLISHED_CHANGE: &str = "AUTHOR_ERR_PUBLISHED_CHANGE";
pub const ERR_UPLOAD_MISMATCH: &str = "AUTHOR_ERR_UPLOAD_MISMATCH";
pub const ERR_LOCAL_CHANGED: &str = "AUTHOR_ERR_LOCAL_CHANGED";
pub const ERR_CANCELLED: &str = pack::ERR_CANCELLED;

const STATE_UPLOADED: &str = "uploaded";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishError {
  pub code: &'static str,
  pub detail: String,
}

impl std::fmt::Display for PublishError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    if self.detail.is_empty() { write!(f, "{}", self.code) } else { write!(f, "{}: {}", self.code, self.detail) }
  }
}

pub fn perr(code: &'static str, detail: impl Into<String>) -> PublishError {
  PublishError { code, detail: detail.into() }
}

// ---------------------------------------------------------------------------------------------------------------------
// The remote side

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAsset {
  pub id: u64,
  pub name: String,
  pub size: u64,
  /// `uploaded`; anything else is an upload that did not finish.
  pub state: String,
  /// sha256 (hex, lower case) of the uploaded bytes; `None` for assets older than the `digest` field of GitHub.
  pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRelease {
  pub id: u64,
  pub tag: String,
  pub draft: bool,
  pub prerelease: bool,
  pub url: String,
  pub assets: Vec<RemoteAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
  pub full_name: String,
  pub default_branch: String,
  pub private: bool,
  /// The token may create releases (push, maintain or admin).
  pub can_push: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewRelease {
  pub tag: String,
  pub name: String,
  pub body: String,
  pub draft: bool,
  pub prerelease: bool,
  /// The commit (or branch) the tag of a new release is made at (`None` — the default branch of GitHub). The workshop
  /// passes the commit of the card it has just pushed (plans/addon_workshop/plan.md D2, §8.6).
  pub target_commitish: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleasePatch {
  pub draft: bool,
  pub prerelease: bool,
  /// `None` keeps the notes of the release: empty notes of this run never wipe what the author wrote on GitHub.
  pub body: Option<String>,
}

pub type UploadProgress<'a> = &'a (dyn Fn(u64, u64) + Send + Sync);

#[async_trait]
pub trait ReleaseApi: Send + Sync {
  async fn repo(&self, owner: &str, repo: &str) -> Result<RepoInfo, PublishError>;
  /// The release of `tag`, drafts included (`releases/tags/<tag>` does not show drafts).
  async fn find_release(&self, owner: &str, repo: &str, tag: &str) -> Result<Option<RemoteRelease>, PublishError>;
  async fn create_release(&self, owner: &str, repo: &str, new: &NewRelease) -> Result<RemoteRelease, PublishError>;
  async fn update_release(&self, owner: &str, repo: &str, id: u64, patch: &ReleasePatch) -> Result<RemoteRelease, PublishError>;
  async fn delete_asset(&self, owner: &str, repo: &str, asset_id: u64) -> Result<(), PublishError>;
  #[allow(clippy::too_many_arguments)]
  async fn upload_asset(
    &self,
    owner: &str,
    repo: &str,
    release_id: u64,
    name: &str,
    path: &Path,
    size: u64,
    progress: UploadProgress<'_>,
    cancel: &AtomicBool,
  ) -> Result<RemoteAsset, PublishError>;
}

// ---------------------------------------------------------------------------------------------------------------------
// The repo of the addon

/// `owner/repo`, `https://github.com/owner/repo(.git)(/...)` -> (owner, repo).
pub fn parse_repo(text: &str) -> Option<(String, String)> {
  let text = text.trim();
  let rest = text
    .strip_prefix("https://github.com/")
    .or_else(|| text.strip_prefix("http://github.com/"))
    .or_else(|| text.strip_prefix("github.com/"))
    .unwrap_or(text);
  let mut parts = rest.trim_end_matches('/').split('/');
  let owner = parts.next()?.to_string();
  let repo = parts.next()?.trim_end_matches(".git").to_string();
  if text == rest && parts.next().is_some() {
    return None; // "a/b/c" without the host is not a repo
  }
  let owner_ok = !owner.is_empty() && owner.len() <= 39 && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !owner.starts_with('-');
  let repo_ok = !repo.is_empty() && repo.len() <= 100 && repo.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && repo != "." && repo != "..";
  (owner_ok && repo_ok).then_some((owner, repo))
}

// ---------------------------------------------------------------------------------------------------------------------
// The plan

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishOptions {
  /// Leave the release a draft (the author publishes it on GitHub himself).
  #[serde(default)]
  pub keep_draft: bool,
  #[serde(default)]
  pub prerelease: bool,
  /// The notes of the release: the changelog of the version (markdown); a first line with `breaks-saves` marks a
  /// version that breaks the saves (template README §4).
  #[serde(default)]
  pub notes: String,
  /// Allow changes of a release already published (uploads, replacements, removals of package assets). The CI yanks
  /// a checked version whose assets change.
  #[serde(default)]
  pub allow_change_published: bool,
  /// The commit the tag of a new release points to (the commit of the card the workshop pushed); `None` — the default
  /// branch. A release that exists already keeps its tag.
  #[serde(default, alias = "target_commitish", skip_serializing_if = "Option::is_none")]
  pub target_commitish: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReleaseAction {
  /// No release of the tag: a draft is created.
  Create,
  /// A draft of the tag exists: it is filled.
  Draft,
  /// The release of the tag is published already.
  Published,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AssetAction {
  Upload,
  /// The same size and sha256 is there already.
  Skip,
  /// Another file of that name is there (or a broken upload): it is removed and uploaded again.
  Replace,
  /// A package asset of another split of this version: removed.
  Delete,
  /// Another file of that name in a published release (or a removal there) — not done without
  /// `allow_change_published`.
  Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetStep {
  pub name: String,
  pub action: AssetAction,
  pub local_size: Option<u64>,
  pub remote_size: Option<u64>,
  /// Why (`same`, `missing`, `differs`, `broken`, `unverifiable`, `stale`).
  pub reason: String,
  #[serde(skip)]
  pub remote_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishPlan {
  pub tag: String,
  pub release: ReleaseAction,
  pub release_url: String,
  #[serde(skip)]
  pub release_id: Option<u64>,
  pub steps: Vec<AssetStep>,
  /// Other assets of the release (left as they are).
  pub other_assets: Vec<String>,
  /// The release is made public at the end (a draft and `keep_draft` off).
  pub will_publish: bool,
  /// Bytes to upload.
  pub upload_bytes: u64,
  /// Why the plan cannot run (`AUTHOR_ERR_*`), "" — it can.
  pub blocked: String,
  /// Nothing to upload, remove or publish: the version is published already as packed.
  pub up_to_date: bool,
  /// The beta flag of the existing release (`None` — no release yet). A published release keeps its flag: the run
  /// changes it only for a draft, so the view warns when the beta option differs from it.
  pub release_prerelease: Option<bool>,
}

fn same_asset(remote: &RemoteAsset, local: &PackedAsset) -> Option<bool> {
  if remote.size != local.size {
    return Some(false);
  }
  remote.sha256.as_ref().map(|s| s.eq_ignore_ascii_case(&local.sha256))
}

/// What publishing `local` into `remote` (the release of the tag, if any) does. Pure: the tests drive it directly.
pub fn plan(remote: Option<&RemoteRelease>, local: &[PackedAsset], id: &str, version: &str, opts: &PublishOptions) -> PublishPlan {
  let tag = super::addon_author::tag_of(version);
  let release = match remote {
    None => ReleaseAction::Create,
    Some(r) if r.draft => ReleaseAction::Draft,
    Some(_) => ReleaseAction::Published,
  };
  let published = release == ReleaseAction::Published;
  let mut steps = Vec::new();
  for asset in local {
    let found = remote.and_then(|r| r.assets.iter().find(|a| a.name == asset.name));
    let (action, reason) = match found {
      None => (AssetAction::Upload, "missing"),
      Some(a) if a.state != STATE_UPLOADED => (AssetAction::Replace, "broken"),
      Some(a) => match same_asset(a, asset) {
        Some(true) => (AssetAction::Skip, "same"),
        Some(false) => (AssetAction::Replace, "differs"),
        None => (AssetAction::Replace, "unverifiable"),
      },
    };
    // A published release: a broken upload was never checked (the CI could not download it), but it is still a change
    // of the release; the author decides.
    let action = if published && action != AssetAction::Skip && !opts.allow_change_published && action != AssetAction::Upload {
      AssetAction::Conflict
    } else {
      action
    };
    steps.push(AssetStep {
      name: asset.name.clone(),
      action,
      local_size: Some(asset.size),
      remote_size: found.map(|a| a.size),
      reason: reason.to_string(),
      remote_id: found.map(|a| a.id),
    });
  }
  let mut other_assets = Vec::new();
  if let Some(r) = remote {
    let whole = format!("{}-{}.zip", id, version);
    let part_prefix = format!("{}-{}.part", id, version);
    for a in &r.assets {
      if local.iter().any(|l| l.name == a.name) {
        continue;
      }
      let package_asset = a.name == whole || (a.name.starts_with(&part_prefix) && a.name.ends_with(".zip"));
      if package_asset {
        let action = if published && !opts.allow_change_published { AssetAction::Conflict } else { AssetAction::Delete };
        steps.push(AssetStep { name: a.name.clone(), action, local_size: None, remote_size: Some(a.size), reason: "stale".into(), remote_id: Some(a.id) });
      } else {
        other_assets.push(a.name.clone());
      }
    }
  }
  let changes_published = published && steps.iter().any(|s| s.action != AssetAction::Skip);
  let blocked = if steps.iter().any(|s| s.action == AssetAction::Conflict) || (changes_published && !opts.allow_change_published) {
    ERR_PUBLISHED_CHANGE.to_string()
  } else {
    String::new()
  };
  let will_publish = release != ReleaseAction::Published && !opts.keep_draft;
  let upload_bytes = steps.iter().filter(|s| matches!(s.action, AssetAction::Upload | AssetAction::Replace)).filter_map(|s| s.local_size).sum();
  let up_to_date = published && steps.iter().all(|s| s.action == AssetAction::Skip);
  PublishPlan {
    tag,
    release,
    release_url: remote.map(|r| r.url.clone()).unwrap_or_default(),
    release_id: remote.map(|r| r.id),
    steps,
    other_assets,
    will_publish,
    upload_bytes,
    blocked,
    up_to_date,
    release_prerelease: remote.map(|r| r.prerelease),
  }
}

// ---------------------------------------------------------------------------------------------------------------------
// The run

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishProgress {
  /// `release` | `delete` | `upload` | `verify` | `publish`
  pub stage: &'static str,
  pub asset: String,
  pub done: u64,
  pub total: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishReport {
  pub tag: String,
  pub release_url: String,
  pub created: bool,
  pub uploaded: Vec<String>,
  pub skipped: Vec<String>,
  pub replaced: Vec<String>,
  pub deleted: Vec<String>,
  pub published: bool,
  pub draft: bool,
}

/// What `publish` needs.
pub struct PublishInput<'a> {
  pub owner: &'a str,
  pub repo: &'a str,
  pub id: &'a str,
  pub version: &'a str,
  pub assets: &'a [PackedAsset],
  pub options: &'a PublishOptions,
}

/// Checks the repo before anything is uploaded: it exists for the token, the token may push, its name is the id.
pub async fn check_repo(api: &dyn ReleaseApi, owner: &str, repo: &str, id: &str) -> Result<RepoInfo, PublishError> {
  if !repo.eq_ignore_ascii_case(id) {
    return Err(perr(ERR_REPO_NAME, format!("the repo is {}, the addon id is {} (id = repo name, 11 R7)", repo, id)));
  }
  let info = api.repo(owner, repo).await?;
  // The CI compares the id with the name of the repo as GitHub spells it
  let real_name = info.full_name.rsplit('/').next().unwrap_or("");
  if real_name != id {
    return Err(perr(ERR_REPO_NAME, format!("the repo is {}, the addon id is {} (id = repo name, 11 R7)", info.full_name, id)));
  }
  if !info.can_push {
    return Err(perr(ERR_NO_PUSH, info.full_name.clone()));
  }
  Ok(info)
}

/// The local assets are what `pack` wrote: their sizes did not change since (a re-pack in between, an edit by hand).
pub fn check_local(assets: &[PackedAsset]) -> Result<(), PublishError> {
  for a in assets {
    let size = std::fs::metadata(&a.path).map(|m| m.len()).map_err(|e| perr(ERR_LOCAL_CHANGED, format!("{}: {}", a.name, e)))?;
    if size != a.size {
      return Err(perr(ERR_LOCAL_CHANGED, format!("{}: {} bytes, packed {}", a.name, size, a.size)));
    }
  }
  Ok(())
}

/// The plan against the current state of the repo.
pub async fn make_plan(api: &dyn ReleaseApi, input: &PublishInput<'_>) -> Result<PublishPlan, PublishError> {
  let tag = super::addon_author::tag_of(input.version);
  let remote = api.find_release(input.owner, input.repo, &tag).await?;
  Ok(plan(remote.as_ref(), input.assets, input.id, input.version, input.options))
}

/// Publishes the packed assets (see the module doc). Safe to run again after any failure.
pub async fn publish(api: &dyn ReleaseApi, input: &PublishInput<'_>, progress: &(dyn Fn(PublishProgress) + Send + Sync), cancel: &AtomicBool) -> Result<PublishReport, PublishError> {
  check_local(input.assets)?;
  let mut f = Findings::default();
  let names: Vec<String> = input.assets.iter().map(|a| a.name.clone()).collect();
  pack::classify_assets(&names, input.id, input.version, &mut f);
  if f.errors() > 0 {
    return Err(perr(pack::ERR_CHECK, f.0.iter().map(|x| x.message.clone()).collect::<Vec<_>>().join("; ")));
  }
  let tag = super::addon_author::tag_of(input.version);
  let remote = api.find_release(input.owner, input.repo, &tag).await?;
  let the_plan = plan(remote.as_ref(), input.assets, input.id, input.version, input.options);
  if !the_plan.blocked.is_empty() {
    let names = the_plan.steps.iter().filter(|s| s.action != AssetAction::Skip).map(|s| s.name.clone()).collect::<Vec<_>>().join(", ");
    return Err(perr(ERR_PUBLISHED_CHANGE, names));
  }
  let mut report = PublishReport { tag: tag.clone(), ..Default::default() };

  progress(PublishProgress { stage: "release", asset: String::new(), done: 0, total: 0 });
  let mut release = match remote {
    Some(r) => r,
    None => {
      let new = NewRelease {
        tag: tag.clone(),
        name: input.version.to_string(),
        body: input.options.notes.clone(),
        draft: true,
        prerelease: input.options.prerelease,
        target_commitish: input.options.target_commitish.clone().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()),
      };
      report.created = true;
      api.create_release(input.owner, input.repo, &new).await?
    }
  };
  report.release_url = release.url.clone();

  for step in &the_plan.steps {
    if cancel.load(Ordering::Relaxed) {
      return Err(perr(ERR_CANCELLED, ""));
    }
    match step.action {
      AssetAction::Skip => report.skipped.push(step.name.clone()),
      AssetAction::Delete | AssetAction::Replace => {
        if let Some(id) = step.remote_id {
          progress(PublishProgress { stage: "delete", asset: step.name.clone(), done: 0, total: 0 });
          api.delete_asset(input.owner, input.repo, id).await?;
        }
        if step.action == AssetAction::Delete {
          report.deleted.push(step.name.clone());
        }
      }
      AssetAction::Upload => {}
      AssetAction::Conflict => return Err(perr(ERR_PUBLISHED_CHANGE, step.name.clone())),
    }
  }
  // Uploads in the order of the parts (part1 with addon.ltx first)
  for step in the_plan.steps.iter().filter(|s| matches!(s.action, AssetAction::Upload | AssetAction::Replace)) {
    if cancel.load(Ordering::Relaxed) {
      return Err(perr(ERR_CANCELLED, ""));
    }
    let local = input.assets.iter().find(|a| a.name == step.name).expect("a step of a local asset");
    let name = local.name.clone();
    let cb = move |done: u64, total: u64| progress(PublishProgress { stage: "upload", asset: name.clone(), done, total });
    let uploaded = api
      .upload_asset(input.owner, input.repo, release.id, &local.name, Path::new(&local.path), local.size, &cb, cancel)
      .await?;
    if uploaded.size != local.size || uploaded.sha256.as_ref().is_some_and(|s| !s.eq_ignore_ascii_case(&local.sha256)) {
      // Not left behind: the next run would see "differs" anyway, a published release would take a wrong file
      let _ = api.delete_asset(input.owner, input.repo, uploaded.id).await;
      return Err(perr(ERR_UPLOAD_MISMATCH, format!("{}: GitHub has {} bytes {}", local.name, uploaded.size, uploaded.sha256.unwrap_or_default())));
    }
    if step.action == AssetAction::Replace { report.replaced.push(local.name.clone()) } else { report.uploaded.push(local.name.clone()) }
  }

  // Verify what the release holds now, then publish
  progress(PublishProgress { stage: "verify", asset: String::new(), done: 0, total: input.assets.len() as u64 });
  let now = api.find_release(input.owner, input.repo, &tag).await?.ok_or_else(|| perr(ERR_GITHUB, format!("the release {} is gone", tag)))?;
  for local in input.assets {
    let ok = now.assets.iter().find(|a| a.name == local.name).is_some_and(|a| a.state == STATE_UPLOADED && same_asset(a, local) != Some(false));
    if !ok {
      return Err(perr(ERR_UPLOAD_MISMATCH, local.name.clone()));
    }
  }
  release = now;
  if release.draft && !input.options.keep_draft {
    progress(PublishProgress { stage: "publish", asset: String::new(), done: 0, total: 0 });
    let patch = ReleasePatch { draft: false, prerelease: input.options.prerelease, body: notes_patch(&input.options.notes) };
    release = api.update_release(input.owner, input.repo, release.id, &patch).await?;
    report.published = true;
  } else if release.draft && !report.created {
    // A kept draft: its notes and the beta flag follow this run
    let patch = ReleasePatch { draft: true, prerelease: input.options.prerelease, body: notes_patch(&input.options.notes) };
    release = api.update_release(input.owner, input.repo, release.id, &patch).await?;
  }
  report.draft = release.draft;
  report.release_url = release.url.clone();
  Ok(report)
}

fn notes_patch(notes: &str) -> Option<String> {
  (!notes.trim().is_empty()).then(|| notes.to_string())
}

// ---------------------------------------------------------------------------------------------------------------------
// GitHub REST

#[derive(Deserialize)]
struct GhPermissions {
  #[serde(default)]
  admin: bool,
  #[serde(default)]
  maintain: bool,
  #[serde(default)]
  push: bool,
}

#[derive(Deserialize)]
struct GhRepo {
  full_name: String,
  #[serde(default)]
  default_branch: String,
  #[serde(default)]
  private: bool,
  permissions: Option<GhPermissions>,
}

#[derive(Deserialize)]
struct GhAsset {
  id: u64,
  name: String,
  size: u64,
  #[serde(default)]
  state: String,
  #[serde(default)]
  digest: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
  id: u64,
  tag_name: String,
  #[serde(default)]
  draft: bool,
  #[serde(default)]
  prerelease: bool,
  #[serde(default)]
  html_url: String,
  #[serde(default)]
  assets: Vec<GhAsset>,
}

impl From<GhAsset> for RemoteAsset {
  fn from(a: GhAsset) -> Self {
    let sha256 = a.digest.and_then(|d| d.strip_prefix("sha256:").map(str::to_lowercase));
    RemoteAsset { id: a.id, name: a.name, size: a.size, state: a.state, sha256 }
  }
}

impl From<GhRelease> for RemoteRelease {
  fn from(r: GhRelease) -> Self {
    RemoteRelease { id: r.id, tag: r.tag_name, draft: r.draft, prerelease: r.prerelease, url: r.html_url, assets: r.assets.into_iter().map(Into::into).collect() }
  }
}

pub struct GitHubReleaseApi {
  client: reqwest::Client,
  upload_client: reqwest::Client,
  token: String,
  api: String,
  uploads: String,
}

const MAX_RELEASE_PAGES: u32 = 20;
const IDEMPOTENT_RETRIES: u32 = 2;

impl GitHubReleaseApi {
  pub fn new(token: String) -> Result<Self, PublishError> {
    let agent = format!("GW-Launcher/{}", env!("CARGO_PKG_VERSION"));
    let client = reqwest::Client::builder()
      .user_agent(agent.clone())
      .connect_timeout(std::time::Duration::from_secs(30))
      .timeout(std::time::Duration::from_secs(120))
      .build()
      .map_err(|e| perr(ERR_NETWORK, e.to_string()))?;
    // An upload of up to 2 GiB has no total timeout; a stalled connection is cut by the read timeout
    let upload_client = reqwest::Client::builder()
      .user_agent(agent)
      .connect_timeout(std::time::Duration::from_secs(30))
      .read_timeout(std::time::Duration::from_secs(300))
      .build()
      .map_err(|e| perr(ERR_NETWORK, e.to_string()))?;
    Ok(Self { client, upload_client, token, api: "https://api.github.com".into(), uploads: "https://uploads.github.com".into() })
  }

  fn req(&self, client: &reqwest::Client, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
    client
      .request(method, url)
      .bearer_auth(&self.token)
      .header("Accept", "application/vnd.github+json")
      .header("X-GitHub-Api-Version", "2022-11-28")
  }

  async fn send(&self, rb: reqwest::RequestBuilder, what: &str) -> Result<reqwest::Response, PublishError> {
    let resp = rb.send().await.map_err(|e| perr(ERR_NETWORK, format!("{}: {}", what, e)))?;
    if resp.status().is_success() {
      return Ok(resp);
    }
    Err(status_error(resp, what).await)
  }

  async fn get(&self, url: &str, what: &str) -> Result<reqwest::Response, PublishError> {
    let resp = self.send_idempotent(self.req(&self.client, reqwest::Method::GET, url), what, false).await?;
    resp.ok_or_else(|| perr(ERR_GITHUB, what.to_string()))
  }

  /// A read (GET) or a removal (DELETE) — safe to repeat: a network error or a 5xx of GitHub is retried twice.
  /// Creating a release, publishing it and uploads are not retried here: a re-run of the publication continues them.
  async fn send_idempotent(&self, mut rb: reqwest::RequestBuilder, what: &str, ok_404: bool) -> Result<Option<reqwest::Response>, PublishError> {
    let mut attempt = 0u32;
    loop {
      let retry = rb.try_clone();
      let result = rb.send().await;
      let transient = match &result {
        Err(_) => true,
        Ok(resp) => resp.status().is_server_error(),
      };
      match (transient, retry) {
        (true, Some(next)) if attempt < IDEMPOTENT_RETRIES => {
          attempt += 1;
          tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
          rb = next;
          continue;
        }
        _ => {}
      }
      let resp = result.map_err(|e| perr(ERR_NETWORK, format!("{}: {}", what, e)))?;
      if resp.status().is_success() {
        return Ok(Some(resp));
      }
      if ok_404 && resp.status().as_u16() == 404 {
        return Ok(None);
      }
      return Err(status_error(resp, what).await);
    }
  }
}

async fn status_error(resp: reqwest::Response, what: &str) -> PublishError {
  let status = resp.status().as_u16();
  let body = resp.text().await.unwrap_or_default();
  let body: String = body.chars().take(300).collect::<String>().replace(['\r', '\n'], " ");
  let detail = format!("{}: HTTP {} {}", what, status, body);
  perr(status_code(status, &body), detail)
}

/// The error code of a refused request of GitHub (`body` — the start of its answer). A 403 is not always a missing role:
/// the rate limit and the rules of the organization for tokens (approval and lifetime of a fine-grained token, SAML SSO
/// of a classic one) have codes of their own, so the view can say what to do.
pub fn status_code(status: u16, body: &str) -> &'static str {
  let low = body.to_ascii_lowercase();
  let org_rule = low.contains("saml")
    || (low.contains("organization") && (low.contains("personal access token") || low.contains("lifetime")));
  match status {
    401 => ERR_AUTH,
    403 if low.contains("rate limit") => ERR_GITHUB,
    403 if org_rule => ERR_TOKEN_POLICY,
    403 => ERR_NO_PUSH,
    404 => ERR_REPO_NOT_FOUND,
    _ => ERR_GITHUB,
  }
}

/// The body of `POST /repos/{owner}/{repo}/releases`: `target_commitish` only when it is given.
pub fn create_release_body(new: &NewRelease) -> serde_json::Value {
  let mut body = serde_json::json!({ "tag_name": new.tag, "name": new.name, "body": new.body, "draft": new.draft, "prerelease": new.prerelease });
  if let Some(target) = &new.target_commitish {
    body["target_commitish"] = serde_json::Value::String(target.clone());
  }
  body
}

async fn json<T: serde::de::DeserializeOwned>(resp: reqwest::Response, what: &str) -> Result<T, PublishError> {
  resp.json::<T>().await.map_err(|e| perr(ERR_GITHUB, format!("{}: {}", what, e)))
}

#[async_trait]
impl ReleaseApi for GitHubReleaseApi {
  async fn repo(&self, owner: &str, repo: &str) -> Result<RepoInfo, PublishError> {
    let url = format!("{}/repos/{}/{}", self.api, owner, repo);
    let resp = self.get(&url, "repo").await?;
    let r: GhRepo = json(resp, "repo").await?;
    let can_push = r.permissions.is_some_and(|p| p.push || p.maintain || p.admin);
    Ok(RepoInfo { full_name: r.full_name, default_branch: r.default_branch, private: r.private, can_push })
  }

  async fn find_release(&self, owner: &str, repo: &str, tag: &str) -> Result<Option<RemoteRelease>, PublishError> {
    for page in 1..=MAX_RELEASE_PAGES {
      let url = format!("{}/repos/{}/{}/releases?per_page=100&page={}", self.api, owner, repo, page);
      let resp = self.get(&url, "releases").await?;
      let list: Vec<GhRelease> = json(resp, "releases").await?;
      let count = list.len();
      if let Some(r) = list.into_iter().find(|r| r.tag_name == tag) {
        return Ok(Some(r.into()));
      }
      if count < 100 {
        break;
      }
    }
    Ok(None)
  }

  async fn create_release(&self, owner: &str, repo: &str, new: &NewRelease) -> Result<RemoteRelease, PublishError> {
    let url = format!("{}/repos/{}/{}/releases", self.api, owner, repo);
    let body = create_release_body(new);
    let resp = self.send(self.req(&self.client, reqwest::Method::POST, &url).json(&body), "create release").await?;
    Ok(json::<GhRelease>(resp, "create release").await?.into())
  }

  async fn update_release(&self, owner: &str, repo: &str, id: u64, patch: &ReleasePatch) -> Result<RemoteRelease, PublishError> {
    let url = format!("{}/repos/{}/{}/releases/{}", self.api, owner, repo, id);
    let mut body = serde_json::json!({ "draft": patch.draft, "prerelease": patch.prerelease });
    if let Some(notes) = &patch.body {
      body["body"] = serde_json::Value::String(notes.clone());
    }
    let resp = self.send(self.req(&self.client, reqwest::Method::PATCH, &url).json(&body), "update release").await?;
    Ok(json::<GhRelease>(resp, "update release").await?.into())
  }

  async fn delete_asset(&self, owner: &str, repo: &str, asset_id: u64) -> Result<(), PublishError> {
    let url = format!("{}/repos/{}/{}/releases/assets/{}", self.api, owner, repo, asset_id);
    // 404: removed already (a repeated removal)
    self.send_idempotent(self.req(&self.client, reqwest::Method::DELETE, &url), "delete asset", true).await.map(|_| ())
  }

  async fn upload_asset(
    &self,
    owner: &str,
    repo: &str,
    release_id: u64,
    name: &str,
    path: &Path,
    size: u64,
    progress: UploadProgress<'_>,
    cancel: &AtomicBool,
  ) -> Result<RemoteAsset, PublishError> {
    use futures_util::StreamExt;
    let url = format!("{}/repos/{}/{}/releases/{}/assets?name={}", self.uploads, owner, repo, release_id, urlencoding::encode(name));
    let file = tokio::fs::File::open(path).await.map_err(|e| perr(ERR_LOCAL_CHANGED, format!("{}: {}", name, e)))?;
    // The body stream outlives this borrow of `progress` and `cancel`: it reports through a channel instead
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_body = stop.clone();
    let mut sent = 0u64;
    let stream = tokio_util::io::ReaderStream::with_capacity(file, 1 << 20).map(move |chunk| {
      if stop_body.load(Ordering::Relaxed) {
        return Err(std::io::Error::other("cancelled"));
      }
      if let Ok(bytes) = &chunk {
        sent += bytes.len() as u64;
        let _ = tx.send(sent);
      }
      chunk
    });
    let request = self
      .req(&self.upload_client, reqwest::Method::POST, &url)
      .header("Content-Type", "application/zip")
      .header("Content-Length", size.to_string())
      .body(reqwest::Body::wrap_stream(stream))
      .send();
    tokio::pin!(request);
    let mut last = std::time::Instant::now();
    // The cancel is seen also when no chunk moves: a stalled connection, or the whole body sent and GitHub still
    // answering. Dropping the request closes the connection; a re-run replaces what GitHub kept of it
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
    let resp = loop {
      tokio::select! {
        r = &mut request => break r,
        Some(done) = rx.recv() => {
          if last.elapsed().as_millis() >= 250 || done == size {
            last = std::time::Instant::now();
            progress(done, size);
          }
        }
        _ = tick.tick() => {
          if cancel.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            return Err(perr(ERR_CANCELLED, ""));
          }
        }
      }
    };
    if cancel.load(Ordering::Relaxed) {
      return Err(perr(ERR_CANCELLED, ""));
    }
    let resp = resp.map_err(|e| perr(ERR_NETWORK, format!("upload {}: {}", name, e)))?;
    if !resp.status().is_success() {
      return Err(status_error(resp, &format!("upload {}", name)).await);
    }
    progress(size, size);
    Ok(json::<GhAsset>(resp, "upload").await?.into())
  }
}
