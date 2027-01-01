//! Patch collection from game git repositories, with a folder fallback.
//!
//! Port of the reference script `patch/_collect_gw_diff.py` with improvements:
//! walks the root and its registered submodules recursively under the
//! selected game folder, diffs the latest tag reachable from HEAD against HEAD
//! (committed changes only, workdir/staged changes are ignored) and:
//!   - Added / Modified / Renamed(new side) / Copied / Typechange files are
//!     copied into a `patches` folder next to the launcher exe, preserving
//!     their relative paths;
//!   - Deleted files (and the old side of renames) are collected into a
//!     `deleted_files` list which later lands in the patch manifest.json.
//!
//! The "latest reachable tag" rule covers both the first patch after a full
//! release (tag of the full release) and subsequent patches (tag created by
//! the launcher when the previous patch was uploaded).
//!
//! When the selected folder has no root repository, collection switches to **folder mode** and copies
//! every file under the folder instead — for prepared patch trees such as
//! `patch/0.5.5-patch5/`. Exclude patterns and save-breaking markers still
//! apply; `deleted_files`, `base_tag` and the faction-editor fragment stay
//! empty because there is no git baseline to diff against.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const PATCH_SOURCE: &str = ".gw-patch-source.json";

/// Data a tree of changed files cannot express. Travels with a collected
/// folder, including after a restart or a copy to another build machine.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct PatchSource {
  pub base_tag: Option<String>,
  pub deleted_files: Vec<String>,
  pub commits: BTreeMap<String, String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rebuild: Option<Rebuild>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Rebuild {
  pub release: String,
  pub tag: String,
  pub previous: Option<String>,
  pub base: String,
  pub original_hash: String,
  pub engine: Option<String>,
  pub snapshot: bool,
}

impl PatchSource {
  pub fn load(dir: &Path) -> Result<Option<Self>> {
    crate::utils::paths::check_install_path(dir, Path::new(PATCH_SOURCE))?;
    let path = dir.join(PATCH_SOURCE);
    if !path.try_exists()? { return Ok(None); }
    Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
  }

  fn save(&self, dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join(PATCH_SOURCE), serde_json::to_vec_pretty(self)?)?;
    Ok(())
  }
}
use uuid::Uuid;

use crate::consts::{FE_DEFAULT_CONFIG_REL_PATH, FE_PATCH_FRAGMENT_STAGING};
use crate::handlers::dto::{CollectStage, PatchCollectProgress};
use crate::service::faction_patch::{self, FePatchFragment};

/// How the patch was collected: git tag..HEAD diffs, or a plain folder copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectMode {
  /// The source directory is a Git checkout.
  Git,
  /// Prepared tree, excluding nested checkouts.
  Folder,
}

/// Per-repository outcome of the collection.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoPatchStatus {
  /// Repo had changes tag..HEAD, files were copied.
  Collected,
  /// Repo has no tags at all — cannot determine the diff base.
  NoTags,
  /// HEAD equals the base tag — nothing changed since the tag.
  NoChanges,
  /// git error while reading the repo.
  Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoPatchReport {
  /// Path relative to the selected source dir, "" for the root repo.
  pub repo_rel_path: String,
  /// The tag used as the diff base ("" when unknown).
  pub base_tag: String,
  pub status: RepoPatchStatus,
  pub changed: u32,
  pub deleted: u32,
  /// Error/warning message when present.
  pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PatchCollectResult {
  /// Folder with the copied patch files (`patches/` next to the launcher exe,
  /// relative layout preserved).
  pub patch_dir: String,
  /// Git (tag..HEAD) or folder (every file) collection.
  pub collect_mode: CollectMode,
  /// Files to delete when applying the patch, `/`-separated, relative to the game root.
  pub deleted_files: Vec<String>,
  /// Base tag of the root repo — used as base_release_tag in the patch manifest.
  pub base_tag: Option<String>,
  pub repos: Vec<RepoPatchReport>,
  pub changed: u32,
  pub deleted: u32,
  /// Distinct faction-editor props whose values changed in the mod's
  /// reference config since the base tag. Shown to the developer for review
  /// before upload; empty when the patch changes no settings.
  pub fe_updated_fields: Vec<String>,
  /// How many `(section, key)` pairs the settings fragment carries.
  pub fe_fragment_entries: u32,
  /// True when the diff touches spawn/level files — old save games stop
  /// working after installing such a patch.
  pub breaks_saves: bool,
  /// Paths (relative to the game root, `/`-separated) that tripped the
  /// save-breaking markers, both changed and deleted. Kept for the developer
  /// UI; the manifest carries only the boolean.
  pub save_breaking_files: Vec<String>,
}

/// A prepared folder may contain unrelated checkouts. They cannot establish
/// a Git baseline for the selected folder.
pub fn detect_collect_mode(source_dir: &Path) -> CollectMode {
  if source_dir.join(".git").exists() { CollectMode::Git } else { CollectMode::Folder }
}

/// Follow only initialized submodules declared by the immediate parent
/// with a gitlink in HEAD. Never discover repositories by scanning game files.
fn find_git_roots(base: &Path) -> Result<Vec<PathBuf>> {
  if !base.join(".git").try_exists()? { return Ok(Vec::new()); }
  let mut roots = vec![base.to_path_buf()];
  let mut i = 0;
  while i < roots.len() {
    let dir = roots[i].clone();
    i += 1;
    let repo = git2::Repository::open(&dir)?;
    if repo.is_empty()? { continue; }
    for module in repo.submodules()? {
      if module.head_id().is_none() || module.url().is_none() { continue; }
      let rel = module.path();
      crate::utils::paths::check_install_path(&dir, rel)?;
      let child = dir.join(rel);
      if child.join(".git").try_exists()? { roots.push(child); }
    }
  }

  // Fewer path components first: the main repo before its nested repos.
  roots.sort_by(|a, b| a.components().count().cmp(&b.components().count()).then_with(|| a.cmp(b)));
  Ok(roots)
}

// Walk children before parents. Commit timestamps can tie or move backwards,
// in particular when tags are created in quick succession by automation.
fn latest_reachable_tag<'repo>(
  repo: &'repo git2::Repository,
  head: &git2::Commit<'repo>,
  prefer_dev: bool,
) -> Result<Option<(String, git2::Commit<'repo>)>> {
  let mut tags = BTreeMap::new();
  for name in repo.tag_names(None)?.iter().flatten() {
    // Dev tags must not advance the baseline of stable patches.
    if !prefer_dev && crate::service::pack_snapshot::dev_build(name) { continue; }
    let target = repo.find_reference(&format!("refs/tags/{}", name))?.peel(git2::ObjectType::Any)?;
    if target.as_commit().is_some() {
      let old = tags.entry(target.id()).or_insert_with(|| name.to_owned());
      if prefer_dev && crate::service::pack_snapshot::dev_build(name)
        && (!crate::service::pack_snapshot::dev_build(old) || name > old.as_str()) {
        *old = name.to_owned();
      }
    }
  }
  if prefer_dev && tags.values().any(|tag| crate::service::pack_snapshot::dev_build(tag)) {
    let candidate = tags.iter().filter(|(_,tag)| crate::service::pack_snapshot::dev_build(tag))
      .filter(|(id,_)| **id == head.id() || repo.graph_descendant_of(head.id(), **id).unwrap_or(false))
      .max_by_key(|(_,tag)| *tag);
    if let Some((id, tag)) = candidate { return Ok(Some((tag.clone(), repo.find_commit(*id)?))); }
  }
  if !tags.is_empty() {
    let mut walk = repo.revwalk()?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
    walk.push(head.id())?;
    for id in walk {
      let id = id?;
      if let Some(name) = tags.remove(&id) {
        return Ok(Some((name, repo.find_commit(id)?)));
      }
    }
  }
  Ok(None)
}

/// Use the same repository discovery, reachable tag and committed trees
/// as collect_repo. These paths only group a full Dev build into parts.
/// The verified file table remains authoritative for skipped builds, deletes,
/// untracked engine files and worktree changes.
pub(crate) fn dev_changes(source: &Path, commits: &mut BTreeMap<String, String>) -> Result<std::collections::HashSet<PathBuf>> {
  let mut changed = std::collections::HashSet::new();
  for root in find_git_roots(source)? {
    let repo = match git2::Repository::open(&root) {
      Ok(repo) => repo,
      Err(e) if root.join(".git").is_file() && e.code() == git2::ErrorCode::NotFound => {
        // A game copied without the parent .git can retain submodule pointers.
        // Its files still participate in the hash comparison.
        log::warn!("Dev: detached submodule copy {:?}: {e}", root);
        continue;
      }
      Err(e) => return Err(e.into()),
    };
    if repo.is_empty()? { continue; }
    let head = repo.head()?.peel_to_commit()?;
    commits.insert(to_rel_slash(root.strip_prefix(source)?), head.id().to_string());
    let Some((tag, base)) = latest_reachable_tag(&repo, &head, true)? else { continue };
    let diff = repo.diff_tree_to_tree(Some(&base.tree()?), Some(&head.tree()?), None)?;
    log::info!("Dev changes {:?}: {}..{} ({} entries)", root, tag, head.id(), diff.deltas().len());
    for delta in diff.deltas() {
      if matches!(delta.status(), git2::Delta::Added | git2::Delta::Modified | git2::Delta::Typechange)
        && let Some(path) = delta.new_file().path() {
        changed.insert(root.strip_prefix(source)?.join(path));
      }
    }
  }
  Ok(changed)
}

fn to_rel_slash(path: &Path) -> String {
  path.to_string_lossy().replace('\\', "/")
}

/// Outcome of tagging a single game repository.
#[derive(Debug, Clone, Serialize)]
pub struct RepoTagReport {
  /// Path relative to the game source dir, "" for the root repo.
  pub repo_rel_path: String,
  /// Tag created locally on HEAD.
  pub tagged: bool,
  /// Tag pushed to origin (via system `git`).
  pub pushed: bool,
  /// Not tagged: no commits since the repo's latest tag, so the patch has
  /// nothing from it and its diff base stays on that tag.
  pub skipped: bool,
  pub message: Option<String>,
}

/// Creates `tag_name` on HEAD of every CHANGED repo under `source_dir` and
/// pushes it to origin. This anchors the "state at patch N" so the next
/// collect diffs from this tag. A repo whose HEAD tree equals its latest
/// reachable tag is skipped: the collector diffs each repo from its own
/// latest reachable tag, so leaving an unchanged repo on an older tag keeps
/// the next diff empty just the same. Repos without any tag are still tagged
/// (it gives them a base). Errors are collected into per-repo reports and
/// never abort the whole run.
///
/// `on_repo` is called with each report as soon as its repo is processed
/// (live progress for the UI); it runs on the calling thread.
pub(crate) fn tag_game_repos(source_dir: &Path, tag_name: &str, commits: &BTreeMap<String, String>, on_repo: &dyn Fn(&RepoTagReport)) -> Vec<RepoTagReport> {
  let mut reports = Vec::new();
  // Older .gw-patch-source.json files can still list removed level packs.
  let roots = match find_git_roots(source_dir) {
    Ok(roots) => roots.into_iter().collect::<std::collections::HashSet<_>>(),
    Err(e) => {
      log::error!("Cannot check registered patch repositories: {e}");
      return reports;
    }
  };

  for (rel, commit) in commits {
    let repo_dir = if rel.is_empty() {
      source_dir.to_path_buf()
    } else {
      if crate::utils::paths::assert_relative_target(rel).is_err()
        || crate::utils::paths::check_install_path(source_dir, Path::new(rel)).is_err()
      {
        log::warn!("Invalid repository path in patch source: {:?}", rel);
        continue;
      }
      source_dir.join(rel)
    };
    if !roots.contains(&repo_dir) {
      log::warn!("Skipping unregistered patch repository: {rel}");
      continue;
    }
    let report = tag_game_repo(&repo_dir, source_dir, tag_name, commit);
    on_repo(&report);
    reports.push(report);
  }

  reports
}

pub(crate) use tag_game_repos as tag_dev_repos;

/// Tags and pushes a single repository of [`tag_game_repos`].
fn tag_game_repo(repo_dir: &Path, source_dir: &Path, tag_name: &str, commit: &str) -> RepoTagReport {
  let repo_rel_path = repo_dir
    .strip_prefix(source_dir)
    .map(|p| p.to_string_lossy().into_owned())
    .unwrap_or_default();

  let mut report = RepoTagReport {
    repo_rel_path,
    tagged: false,
    pushed: false,
    skipped: false,
    message: None,
  };

  let repo = match git2::Repository::open(repo_dir) {
    Ok(repo) => repo,
    Err(e) => {
      report.message = Some(format!("cannot open repository: {}", e));
      return report;
    }
  };

  // The working copy may have advanced during packing or upload.
  let head = match git2::Oid::from_str(commit).and_then(|oid| repo.find_commit(oid)) {
    Ok(c) => c,
    Err(e) => {
      report.message = Some(format!("cannot resolve collected commit: {}", e));
      return report;
    }
  };
  let reference = format!("refs/tags/{}", tag_name);
  let already_tagged = match repo.find_reference(&reference) {
    Ok(r) if r.peel_to_commit().is_ok_and(|c| c.id() == head.id()) => true,
    Ok(_) => {
      report.message = Some(format!("tag '{}' points to a different commit", tag_name));
      return report;
    }
    Err(_) => false,
  };

  // Already tagged (e.g. retry after a failed push) — skip creation.
  if already_tagged {
    report.message = Some("tag already exists".to_string());
  } else {
    // Prefer the committer identity from git config, fall back to a fixed one.
    let signature = repo
      .signature()
      .or_else(|_| git2::Signature::now("GW Launcher", "launcher@globalwar.local"));
    let signature = match signature {
      Ok(s) => s,
      Err(e) => {
        report.message = Some(format!("cannot build signature: {}", e));
        return report;
      }
    };

    let msg = format!("Patch {}", tag_name);
    if let Err(e) = repo.tag(tag_name, head.as_object(), &signature, &msg, false) {
      report.message = Some(format!("cannot create tag: {}", e));
      return report;
    }
    report.tagged = true;
  }

  // Push via the system git binary — it reuses the developer's stored
  // credentials (credential manager / ssh agent) without extra setup.
  let push = std::process::Command::new("git")
    .arg("-C")
    .arg(repo_dir)
    .args(["push", "origin", &reference])
    .output();

  match push {
    Ok(out) if out.status.success() => {
      report.pushed = true;
    }
    Ok(out) => {
      let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
      report.message = Some(format!("git push failed: {}", stderr));
    }
    Err(e) => {
      report.message = Some(format!("cannot run git: {}", e));
    }
  }

  report
}

/// Base dir for collected patches: a `patches` folder next to the launcher exe.
fn patch_dir_root() -> Result<PathBuf> {
  let exe_dir = std::env::current_exe()
    .context("cannot resolve launcher exe path")?
    .parent()
    .context("launcher exe has no parent dir")?
    .to_path_buf();
  let root = exe_dir.join("patches");
  fs::create_dir_all(&root).context("create patches dir")?;
  Ok(root)
}

/// GlobSet of the save-breaking path markers (`consts::SAVE_BREAKING_GLOBS`),
/// case-insensitive like the exclude masks: the game tree on Windows may carry
/// `Gamedata/` or `gamedata/` spellings.
pub(crate) fn build_save_breaking_set() -> GlobSet {
  let mut builder = GlobSetBuilder::new();
  for pat in crate::consts::SAVE_BREAKING_GLOBS {
    builder.add(
      GlobBuilder::new(pat)
        .case_insensitive(true)
        .build()
        .unwrap_or_else(|e| panic!("invalid save-breaking pattern '{}': {}", pat, e)),
    );
  }
  builder.build().unwrap_or_else(|e| panic!("cannot build save-breaking glob set: {}", e))
}

/// Records `rel` (already `/`-separated) when it matches a save-breaking
/// marker. Keeps the list deduplicated — a rename can trip both delta sides.
fn note_save_breaking(set: &GlobSet, rel_slash: &str, hits: &mut Vec<String>) {
  if set.is_match(rel_slash) && !hits.iter().any(|h| h.eq_ignore_ascii_case(rel_slash)) {
    hits.push(rel_slash.to_string());
  }
}

/// Save-breaking re-scan of a patch upload folder. `upload_patch` cannot trust
/// the collector's verdict alone: the folder may have been collected in an
/// earlier session or edited by hand. Walks the folder and the delete list
/// against the same markers. Cheap — patch folders are small, and the packer
/// reads these files right after anyway.
pub fn scan_save_breaking(patch_dir: &Path, deleted_files: &[String]) -> Vec<String> {
  let set = build_save_breaking_set();
  let mut hits: Vec<String> = Vec::new();

  for entry in walkdir::WalkDir::new(patch_dir)
    .follow_links(false)
    .into_iter()
    .filter_entry(|e| e.file_name() != crate::consts::PATCH_ARCHIVE_DIR)
    .filter_map(|e| e.ok())
  {
    if !entry.file_type().is_file() {
      continue;
    }
    if let Ok(rel) = entry.path().strip_prefix(patch_dir) {
      note_save_breaking(&set, &to_rel_slash(rel), &mut hits);
    }
  }

  for rel in deleted_files {
    note_save_breaking(&set, rel, &mut hits);
  }

  hits
}

/// Collects the patch for every repo under `source_dir`.
///
/// `exclude_patterns` are glob patterns (relative to `source_dir`) for files
/// that should be skipped during collection (e.g. caches, logs, build artifacts).
/// Builds the exclusion `GlobSet` for patch collection.
///
/// Matching is case-insensitive, exactly like the packer
/// (`handlers/compress.rs`): on Windows `Logs/` and `logs/` are the same
/// directory, and case-sensitive masks let logs and user dirs into the patch
/// (item 71). Returns `None` when there is nothing to exclude.
fn build_exclude_set(exclude_patterns: &[String]) -> Result<Option<GlobSet>> {
  // The masks of every packing of the launcher (`.git`, caches, dev artifacts — `utils::exclude`) stay, whatever the
  // view sent: a patch of the repo checkout never carries the repo or a cache either.
  let patterns = crate::utils::exclude::game_patterns(exclude_patterns);

  let mut builder = GlobSetBuilder::new();
  for pat in &patterns {
    builder.add(
      GlobBuilder::new(pat)
        .case_insensitive(true)
        .build()
        .with_context(|| format!("invalid exclude pattern: '{}'", pat))?,
    );
  }

  Ok(Some(builder.build().context("failed to build exclude glob set")?))
}

/// Minimum interval between two `Copy` progress reports of [`collect_patch`].
const COLLECT_COPY_PROGRESS_THROTTLE_MS: u128 = 200;

/// `on_progress` gets live progress for the UI (`patch-collect-progress`):
/// once the repos are found (`Scan`), before each repo diff (`Diff`), while
/// files are copied (`Copy`, throttled), when the faction-editor fragment is
/// staged (`FeFragment`) and at the end (`Done`). It runs on the calling thread.
pub fn collect_patch(source_dir: PathBuf, exclude_patterns: Vec<String>, on_progress: &dyn Fn(PatchCollectProgress)) -> Result<PatchCollectResult> {
  collect_from(source_dir, exclude_patterns, on_progress, None, None)
}

pub(crate) fn collect_dev_patch(source_dir: PathBuf, exclude_patterns: Vec<String>, on_progress: &dyn Fn(PatchCollectProgress), expected_tag: &str) -> Result<PatchCollectResult> {
  anyhow::ensure!(crate::service::pack_snapshot::dev_build(expected_tag) || expected_tag == LEGACY_TIP, "STALE_DEV_BUILD");
  collect_from(source_dir, exclude_patterns, on_progress, Some(expected_tag), None)
}

pub(crate) fn collect_dev_patch_offline(source_dir: PathBuf, exclude_patterns: Vec<String>, on_progress: &dyn Fn(PatchCollectProgress)) -> Result<PatchCollectResult> {
  if let Ok(repo) = git2::Repository::open(&source_dir) {
    let head = repo.head()?.peel_to_commit()?;
    if let Some((tag, base)) = latest_reachable_tag(&repo, &head, true)? {
      if crate::service::pack_snapshot::dev_build(&tag) {
        return collect_dev_patch(source_dir, exclude_patterns, on_progress, &tag);
      }
      if base.id().to_string() == LEGACY_ROOT {
        return collect_dev_patch(source_dir, exclude_patterns, on_progress, LEGACY_TIP);
      }
    }
  }
  collect_from(source_dir, exclude_patterns, on_progress, Some(""), None)
}

// Both published 0.5.5-patch5 archives contain exactly one script and no
// deletions. There is no matching tag. Its file matches this Git blob, but
// the commit containing it includes five OTHER changes not in the release.
// Build the exact baseline in memory; never move tags or edit the Git index.
const LEGACY_TIP: &str = "0.5.5-patch5";
const LEGACY_ROOT: &str = "9531ba51018a52d5361571e8fe9e5d019f912d28";

fn legacy_commit(source: &Path, rel: &Path) -> Result<Option<git2::Oid>> {
  if rel.as_os_str().is_empty() { return Ok(Some(git2::Oid::from_str(LEGACY_ROOT)?)); }
  // Gitlinks only exist in the immediate parent repository. In particular
  // gamedata/textures and gamedata/levels/* are not in the root tree.
  let parent = rel.ancestors().skip(1).find(|p| source.join(p).join(".git").exists())
    .context("missing parent repository")?;
  let Some(commit) = legacy_commit(source, parent)? else { return Ok(None); };
  let owner = git2::Repository::open(source.join(parent))?;
  let tree = owner.find_commit(commit)?.tree()?;
  match tree.get_path(rel.strip_prefix(parent)?) {
    Ok(link) if link.kind() == Some(git2::ObjectType::Commit) => Ok(Some(link.id())),
    Ok(_) => anyhow::bail!("invalid legacy submodule: {}", rel.display()),
    Err(e) if e.code() == git2::ErrorCode::NotFound => Ok(None),
    Err(e) => Err(e.into()),
  }
}

fn legacy_diff<'r>(repo: &'r git2::Repository, source: &Path, rel: &Path, head: &git2::Tree) -> Result<git2::Diff<'r>> {
  let Some(commit) = legacy_commit(source, rel)? else {
    return Ok(repo.diff_tree_to_tree(None, Some(head), None)?);
  };
  let tree = repo.find_commit(commit)?.tree()?;
  if rel != Path::new("gamedata") { return Ok(repo.diff_tree_to_tree(Some(&tree), Some(head), None)?); }
  let mut index = git2::Index::new()?;
  index.read_tree(&tree)?;
  let mut file = index.get_path(Path::new("scripts/ui_mm_opt_main.script"), 0).context("legacy script missing")?;
  file.id = git2::Oid::from_str("c8e0bc04941dce19c59122df99d5d8172903ffc0")?;
  repo.find_blob(file.id)?;
  index.add(&file)?;
  Ok(repo.diff_tree_to_index(Some(head), Some(&index), Some(git2::DiffOptions::new().reverse(true)))?)
}

pub(crate) fn rebuild_patch(
  source: PathBuf, exclude: Vec<String>, progress: &dyn Fn(PatchCollectProgress), target: Rebuild,
) -> Result<PatchCollectResult> {
  anyhow::ensure!(source.join(".git").exists(), "PATCH_REBUILD_GIT_REQUIRED");
  let base = target.previous.as_deref().unwrap_or(&target.base).to_string();
  collect_from(source, exclude, progress, Some(&base), Some(target))
}

fn collect_from(
  source_dir: PathBuf,
  exclude_patterns: Vec<String>,
  on_progress: &dyn Fn(PatchCollectProgress),
  expected_tag: Option<&str>,
  rebuild: Option<Rebuild>,
) -> Result<PatchCollectResult> {
  if !source_dir.is_dir() {
    bail!("source dir does not exist: {:?}", source_dir);
  }

  // Build a GlobSet for fast matching of excluded paths.
  // Use the original game layout for exclusions. A partial Git diff may
  // not contain the SDK markers that the full packer uses for discovery.
  let masks = crate::handlers::compress::package_patterns(&source_dir, &exclude_patterns);
  let exclude_set = build_exclude_set(&masks)?;
  let save_breaking_set = build_save_breaking_set();

  let patch_dir = patch_dir_root()?.join(format!("gw-patch-{}", Uuid::new_v4()));

  if fs::canonicalize(patch_dir.parent().unwrap())?.starts_with(fs::canonicalize(&source_dir)?) {
    bail!("Cannot collect a patch inside its source");
  }
  let mut saved = PatchSource { rebuild, ..Default::default() };
  let mut result = PatchCollectResult {
    patch_dir: patch_dir.to_string_lossy().into_owned(),
    collect_mode: CollectMode::Git,
    deleted_files: Vec::new(),
    base_tag: None,
    repos: Vec::new(),
    changed: 0,
    deleted: 0,
    fe_updated_fields: Vec::new(),
    fe_fragment_entries: 0,
    breaks_saves: false,
    save_breaking_files: Vec::new(),
  };
  let mut fe_fragment: Option<FePatchFragment> = None;

  let repo_dirs = find_git_roots(&source_dir)?;
  if repo_dirs.is_empty() {
    // No root checkout: this is a prepared patch tree.
    result.collect_mode = CollectMode::Folder;
    collect_folder_patch(
      &source_dir,
      &patch_dir,
      exclude_set.as_ref(),
      &save_breaking_set,
      &mut result,
      on_progress,
    )?;
    if let Some(source) = PatchSource::load(&source_dir)? {
      result.base_tag = source.base_tag.clone();
      result.deleted_files = source.deleted_files.clone();
      result.deleted = result.deleted_files.len() as u32;
      result.save_breaking_files = scan_save_breaking(&patch_dir, &result.deleted_files);
      result.breaks_saves = !result.save_breaking_files.is_empty();
      source.save(&patch_dir)?;
    }
    log::info!(
      "collect_patch done (folder): changed: {}, deleted: {}, breaks_saves: {}, patch_dir: {:?}",
      result.changed,
      result.deleted,
      result.breaks_saves,
      result.patch_dir
    );
    return Ok(result);
  }

  result.collect_mode = CollectMode::Git;
  let repos_total = repo_dirs.len() as u32;
  // Totals over the repos finished so far; the current repo adds on top.
  let mut files_done_before: u32 = 0;
  let mut files_total_before: u32 = 0;
  let progress = |stage: CollectStage, repo: Option<String>, repos_done: u32, files_done: u32, files_total: u32| {
    on_progress(PatchCollectProgress {
      stage,
      repo,
      repos_done,
      repos_total,
      files_done,
      files_total,
    })
  };
  progress(CollectStage::Scan, None, 0, 0, 0);

  for (repo_index, repo_dir) in repo_dirs.iter().enumerate() {
    let repo_label = repo_progress_label(repo_dir, &source_dir);
    let repos_done = repo_index as u32;
    progress(CollectStage::Diff, Some(repo_label.clone()), repos_done, files_done_before, files_total_before);

    let last_copy_emit = std::cell::Cell::new(std::time::Instant::now());
    let on_file = |copied: u32, deltas: u32| {
      if last_copy_emit.get().elapsed().as_millis() < COLLECT_COPY_PROGRESS_THROTTLE_MS {
        return;
      }
      last_copy_emit.set(std::time::Instant::now());
      progress(
        CollectStage::Copy,
        Some(repo_label.clone()),
        repos_done,
        files_done_before + copied,
        files_total_before + deltas,
      );
    };

    let (report, repo_deltas) = collect_repo(
      repo_dir,
      &source_dir,
      &patch_dir,
      &mut result.deleted_files,
      &mut saved.commits,
      expected_tag,
      saved.rebuild.as_ref().map(|r| r.tag.as_str()),
      exclude_set.as_ref(),
      &mut fe_fragment,
      &save_breaking_set,
      &mut result.save_breaking_files,
      &on_file,
    );
    if matches!(report.status, RepoPatchStatus::Error) {
      bail!("Patch collection failed for '{}': {}", repo_dir.display(), report.message.as_deref().unwrap_or_default());
    }
    files_done_before += report.changed;
    files_total_before += repo_deltas;
    log::debug!(
      "collect_patch repo {:?}: status={:?} changed={} deleted={}",
      report.repo_rel_path,
      report.status,
      report.changed,
      report.deleted
    );

    // base_release_tag for the patch manifest comes from the root repo.
    if report.repo_rel_path.is_empty() && !report.base_tag.is_empty() {
      result.base_tag = Some(report.base_tag.clone());
    }

    result.changed += report.changed;
    result.deleted += report.deleted;
    result.repos.push(report);
  }

  result.breaks_saves = !result.save_breaking_files.is_empty();
  if result.breaks_saves {
    log::warn!(
      "collect_patch: patch breaks existing saves, markers: {}",
      result.save_breaking_files.join(", ")
    );
  }

  if let Some(tag) = expected_tag.filter(|s| !s.is_empty()) { result.base_tag = Some(tag.to_owned()); }

  // Stage the faction-editor settings fragment inside the patch folder. It
  // travels as an ordinary patch file and unpacks straight into the player's
  // `appdata/patches`, where it stays as the record of what this patch
  // changed. The patch tag is not known yet, so it is written under the
  // staging name. The packer renders the selected fields in memory.
  if let Some(fragment) = fe_fragment.as_ref().filter(|f| !f.is_empty()) {
    progress(CollectStage::FeFragment, None, repos_total, files_done_before, files_total_before);
    let dir = crate::utils::patch_markers::patches_dir(&patch_dir);
    fs::create_dir_all(&dir).with_context(|| format!("create {:?}", dir))?;
    let path = dir.join(FE_PATCH_FRAGMENT_STAGING);
    fs::write(&path, faction_patch::render_fragment(fragment)).with_context(|| format!("write {:?}", path))?;
    result.fe_updated_fields = fragment.fields.clone();
    result.fe_fragment_entries = fragment.edits.len() as u32;
    log::info!(
      "collect_patch: faction editor settings fragment: {} prop(s), {} value(s)",
      result.fe_updated_fields.len(),
      result.fe_fragment_entries
    );
  }

  log::info!(
    "collect_patch done: repos: {}, changed: {}, deleted: {}, breaks_saves: {}, patch_dir: {:?}",
    result.repos.len(),
    result.changed,
    result.deleted,
    result.breaks_saves,
    result.patch_dir
  );
  result.deleted_files.sort();
  saved.base_tag = result.base_tag.clone();
  saved.deleted_files = result.deleted_files.clone();
  if result.changed > 0 || result.deleted > 0 || result.fe_fragment_entries > 0 {
    saved.save(&patch_dir)?;
  }
  progress(CollectStage::Done, None, repos_total, files_done_before, files_total_before);

  Ok(result)
}

/// Repo name shown in the collect progress: the path relative to the source
/// dir, or the source folder name for the root repo.
fn repo_progress_label(repo_dir: &Path, source_dir: &Path) -> String {
  let rel = repo_dir.strip_prefix(source_dir).map(to_rel_slash).unwrap_or_default();
  if !rel.is_empty() {
    return rel;
  }
  source_dir
    .file_name()
    .map(|n| n.to_string_lossy().into_owned())
    .unwrap_or_else(|| to_rel_slash(source_dir))
}

/// Copies every file under `source_dir` into `patch_dir` (folder collect mode).
///
/// Relative paths are preserved, exclude patterns match against them the same
/// way as in [`collect_repo`], and save-breaking markers are applied. There is
/// no git baseline, so `deleted_files`, `base_tag` and the faction-editor
/// fragment stay empty. Progress is `Scan` → `Copy` (throttled) → `Done`.
fn collect_folder_patch(
  source_dir: &Path,
  patch_dir: &Path,
  exclude_set: Option<&GlobSet>,
  save_breaking_set: &GlobSet,
  result: &mut PatchCollectResult,
  on_progress: &dyn Fn(PatchCollectProgress),
) -> Result<()> {
  let folder_label = repo_progress_label(source_dir, source_dir);
  let progress = |stage: CollectStage, files_done: u32, files_total: u32| {
    on_progress(PatchCollectProgress {
      stage,
      repo: Some(folder_label.clone()),
      repos_done: 0,
      repos_total: 1,
      files_done,
      files_total,
    })
  };

  progress(CollectStage::Scan, 0, 0);

  let mut files = Vec::new();
  for entry in walkdir::WalkDir::new(source_dir).follow_links(false).sort_by_file_name().into_iter()
    .filter_entry(|e| e.file_name() != ".git"
      && (e.depth() == 0 || !e.file_type().is_dir() || !e.path().join(".git").exists())
      && (e.depth() != 1 || e.file_name() != crate::consts::PATCH_ARCHIVE_DIR)) {
    let entry = entry?;
    let rel = entry.path().strip_prefix(source_dir)?;
    if rel.as_os_str().is_empty() || crate::service::install::reserved(rel) { continue; }
    // A prepared folder may carry an already finalized settings fragment.
    let fragment = rel.parent() == Some(crate::utils::patch_markers::patches_dir(Path::new("")).as_path())
      && rel.to_string_lossy().ends_with(crate::consts::FE_PATCH_FRAGMENT_SUFFIX);
    if !fragment && excluded(exclude_set, rel) { continue; }
    if crate::utils::paths::linked_metadata(&entry.metadata()?) { bail!("Linked patch path: {:?}", rel); }
    if entry.file_type().is_file() { files.push(rel.to_owned()); }
  }
  let files_total = files.len() as u32;
  let mut copied: u32 = 0;
  let last_copy_emit = std::cell::Cell::new(std::time::Instant::now());
  for rel in files {
    note_save_breaking(save_breaking_set, &to_rel_slash(&rel), &mut result.save_breaking_files);

    let dest = patch_dir.join(&rel);
    if let Some(parent) = dest.parent() {
      fs::create_dir_all(parent).with_context(|| format!("create {:?}", parent))?;
    }
    fs::copy(source_dir.join(&rel), &dest).with_context(|| format!("copy {:?}", rel))?;

    copied += 1;
    if last_copy_emit.get().elapsed().as_millis() >= COLLECT_COPY_PROGRESS_THROTTLE_MS {
      last_copy_emit.set(std::time::Instant::now());
      progress(CollectStage::Copy, copied, files_total);
    }
  }
  progress(CollectStage::Copy, copied, files_total);

  result.changed = copied;
  result.deleted = 0;
  result.breaks_saves = !result.save_breaking_files.is_empty();
  if result.breaks_saves {
    log::warn!(
      "collect_patch (folder): patch breaks existing saves, markers: {}",
      result.save_breaking_files.join(", ")
    );
  }

  result.repos.push(RepoPatchReport {
    repo_rel_path: String::new(),
    base_tag: String::new(),
    status: if copied == 0 {
      RepoPatchStatus::NoChanges
    } else {
      RepoPatchStatus::Collected
    },
    changed: copied,
    deleted: 0,
    message: if copied == 0 {
      Some(if exclude_set.is_some() {
        "no files to collect (empty folder or all excluded)".to_string()
      } else {
        "no files to collect".to_string()
      })
    } else {
      None
    },
  });

  progress(CollectStage::Done, copied, files_total);
  Ok(())
}

/// Diff the two committed versions of `faction_editor_default_config.ltx` a
/// delta points at.
///
/// Blobs come from git, not the working tree, so uncommitted edits never leak
/// into a patch — the same rule the rest of the collection follows.
fn diff_fe_default_config(repo: &git2::Repository, delta: &git2::DiffDelta<'_>) -> Result<FePatchFragment> {
  let old_blob = repo.find_blob(delta.old_file().id()).context("read the previous reference config")?;
  let new_blob = repo.find_blob(delta.new_file().id()).context("read the new reference config")?;

  // Tags older than the editor's UTF-8 switch hold a cp1251 config; the
  // decoder falls back so a patch based on one of those still diffs.
  let old_text = faction_patch::decode_config_text(old_blob.content());
  let new_text = faction_patch::decode_config_text(new_blob.content());

  Ok(faction_patch::diff_configs(&old_text, &new_text))
}

fn excluded(set: Option<&GlobSet>, rel: &Path) -> bool {
  crate::service::install::reserved(rel)
    || set.is_some_and(|s| {
      // A file of the addons SDK ships over the mask that matches it (`*.txt` of the defaults drops every
      // CMakeLists.txt of the SDK — `utils::exclude::shipped_addon_sdk`); a masked folder above it still cuts.
      rel.ancestors().any(|p| s.is_match(p) && !crate::utils::exclude::shipped_addon_sdk(p))
    })
}

fn stage_plugin_bins(root: &Path, patch: &Path, tree: &git2::Tree, diff: &git2::Diff, masks: Option<&GlobSet>) -> Result<u32> {
  use crate::handlers::compress::{PLUGIN_ARCHS, PLUGIN_PLATFORMS};
  let mut folders = std::collections::BTreeSet::new();
  for delta in diff.deltas() {
    if let Some(path) = delta.new_file().path() {
      let mut parts = path.iter();
      if let (Some(folder), Some(item)) = (parts.next(), parts.next())
        && (item == "src" || item == "addon.ltx") {
        folders.insert(PathBuf::from(folder));
      }
    }
  }
  let mut count = 0;
  for folder in folders {
    let descriptor = folder.join("addon.ltx");
    if tree.get_path(&descriptor).is_err() || excluded(masks, &Path::new("addons").join(&descriptor)) { continue; }
    crate::utils::paths::check_install_path(root, &descriptor)?;
    if root.join(&folder).join(crate::service::addon_install::MARKER_FILE).exists() { continue; }
    let bin = root.join(&folder).join("bin");
    if !bin.exists() { continue; }
    crate::utils::paths::check_install_path(root, &folder.join("bin"))?;
    for entry in walkdir::WalkDir::new(&bin).min_depth(3).max_depth(3).follow_links(false) {
      let entry = entry?;
      if !entry.file_type().is_file() { continue; }
      let path = entry.path();
      let parts: Vec<_> = path.strip_prefix(&bin)?.iter().map(|s| s.to_string_lossy()).collect();
      if !PLUGIN_ARCHS.iter().any(|a| parts[1].eq_ignore_ascii_case(a))
        || !PLUGIN_PLATFORMS.iter().any(|(os, ext)| parts[0].eq_ignore_ascii_case(os)
          && path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))) { continue; }
      let source = path.strip_prefix(root)?;
      let rel = Path::new("addons").join(source);
      if tree.get_path(source).is_ok() || excluded(masks, &rel) { continue; }
      crate::utils::paths::check_install_path(root, source)?;
      let dest = patch.join(&rel);
      fs::create_dir_all(dest.parent().unwrap())?;
      fs::copy(path, dest)?;
      count += 1;
    }
  }
  Ok(count)
}

/// Collects tag..HEAD changes of a single repository into the patch folder.
/// Files matching `exclude_set` (relative to `source_dir`) are silently skipped.
///
/// Returns the report and the number of diff deltas of the repo (0 when no
/// diff was made). `on_file(copied, deltas)` is called after every copied file.
#[allow(clippy::too_many_arguments)]
fn collect_repo(
  repo_dir: &Path,
  source_dir: &Path,
  patch_dir: &Path,
  deleted_files: &mut Vec<String>,
  commits: &mut BTreeMap<String, String>,
  expected_tag: Option<&str>,
  rebuild_tag: Option<&str>,
  exclude_set: Option<&GlobSet>,
  fe_fragment: &mut Option<FePatchFragment>,
  save_breaking_set: &GlobSet,
  save_breaking_files: &mut Vec<String>,
  on_file: &dyn Fn(u32, u32),
) -> (RepoPatchReport, u32) {
  let rel_prefix = repo_dir
    .strip_prefix(source_dir)
    .map(|p| p.to_path_buf())
    .unwrap_or_else(|_| PathBuf::new());
  let rel_prefix_str = rel_prefix.to_string_lossy().into_owned();

  let mut report = RepoPatchReport {
    repo_rel_path: rel_prefix_str.clone(),
    base_tag: String::new(),
    status: RepoPatchStatus::Collected,
    changed: 0,
    deleted: 0,
    message: None,
  };

  let repo = match git2::Repository::open(repo_dir) {
    Ok(repo) => repo,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot open repository: {}", e));
      return (report, 0);
    }
  };

  let tip = match rebuild_tag {
    Some(tag) => repo.find_reference(&format!("refs/tags/{tag}")),
    None => repo.head(),
  };
  let head = match tip.and_then(|r| r.peel_to_commit()) {
    Ok(commit) => commit,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot resolve {}: {}", rebuild_tag.unwrap_or("HEAD"), e));
      return (report, 0);
    }
  };

  if expected_tag.is_some() {
    commits.insert(to_rel_slash(&rel_prefix), head.id().to_string());
  }
  let legacy = expected_tag == Some(LEGACY_TIP) && repo.find_reference(&format!("refs/tags/{LEGACY_TIP}")).is_err();
  let base = if legacy {
    Ok(None)
  } else if let Some(tag) = expected_tag.filter(|s| !s.is_empty()) {
    repo.find_reference(&format!("refs/tags/{tag}")).and_then(|r| r.peel_to_commit())
      .map(|commit| Some((tag.to_owned(), commit)))
      .with_context(|| format!("missing Dev tag {tag} in {}", repo_dir.display()))
  } else {
    latest_reachable_tag(&repo, &head, expected_tag.is_some())
  };
  let (tag_name, base_tree) = match base {
    Ok(Some((tag, commit))) => (tag, Some(commit.tree())),
    Ok(None) if legacy => (LEGACY_TIP.to_string(), None),
    Ok(None) => {
      report.status = RepoPatchStatus::NoTags;
      return (report, 0);
    }
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot resolve base tag: {e:#}"));
      return (report, 0);
    }
  };
  report.base_tag = tag_name.clone();

  let head_tree = match head.tree() {
    Ok(tree) => tree,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot read HEAD tree: {}", e));
      return (report, 0);
    }
  };

  let comparison = match base_tree {
    None => legacy_diff(&repo, source_dir, &rel_prefix, &head_tree),
    Some(tree) => tree.and_then(|tree| repo.diff_tree_to_tree(Some(&tree), Some(&head_tree), None)).map_err(Into::into),
  };
  let diff = match comparison {
    Ok(diff) => diff,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("diff failed ({}..HEAD): {}", tag_name, e));
      return (report, 0);
    }
  };

  // The official plugin repository tracks sources but ignores compiled
  // libraries. Include runtime binaries for changed plugin descriptors or
  // sources only. A Git-tracked binary always wins over a local build.
  if expected_tag.is_some() && rel_prefix == Path::new("addons") {
    match stage_plugin_bins(repo_dir, patch_dir, &head_tree, &diff, exclude_set) {
      Ok(count) => report.changed += count,
      Err(e) => {
        report.status = RepoPatchStatus::Error;
        report.message = Some(format!("Dev plugin binaries: {e:#}"));
        return (report, 0);
      }
    }
  }
  let deltas_total = diff.deltas().len() as u32;
  for delta in diff.deltas() {
    let status = delta.status();

    // Old side: deleted files and the old path of renames go to the delete list.
    if matches!(status, git2::Delta::Deleted | git2::Delta::Renamed) {
      if delta.old_file().mode() == git2::FileMode::Commit { continue; }
      if let Some(old_path) = delta.old_file().path() {
        let rel = rel_prefix.join(old_path);
        // Skip files matching exclude patterns.
        if excluded(exclude_set, &rel) {
          continue;
        }
        // A deleted level/spawn file breaks saves exactly like a changed one.
        note_save_breaking(save_breaking_set, &to_rel_slash(&rel), save_breaking_files);
        deleted_files.push(to_rel_slash(&rel));
        report.deleted += 1;
      }
    }

    // New side: copy the committed file content into the patch folder.
    if matches!(
      status,
      git2::Delta::Added
        | git2::Delta::Modified
        | git2::Delta::Renamed
        | git2::Delta::Copied
        | git2::Delta::Typechange
    ) {
      if let Some(new_path) = delta.new_file().path() {
        let rel = rel_prefix.join(new_path);

        if delta.new_file().mode() == git2::FileMode::Commit || excluded(exclude_set, &rel) { continue; }
        // The mod's reference faction-editor config additionally produces the
        // settings fragment. Only a Modified delta can: on Added there is no
        // previous version to diff against, and shipping the whole reference
        // config as "changes" would overwrite every balance prop the player
        // ever tuned.
        if to_rel_slash(&rel) == FE_DEFAULT_CONFIG_REL_PATH && status == git2::Delta::Modified {
          match diff_fe_default_config(&repo, &delta) {
            Ok(fragment) => {
              log::info!("collect_patch: faction editor diff gave {} value(s)", fragment.edits.len());
              *fe_fragment = Some(fragment);
            }
            Err(e) => {
              log::warn!("collect_patch: cannot diff {}: {}", FE_DEFAULT_CONFIG_REL_PATH, e);
              report
                .message
                .get_or_insert_with(|| format!("faction editor settings were not collected: {}", e));
            }
          }
        }

        // Use the object from this exact diff. A dirty checkout (or a
        // missing worktree file) must not change the package silently.
        if delta.new_file().mode() == git2::FileMode::Link {
          report.status = RepoPatchStatus::Error;
          report.message = Some(format!("Linked patch file: {:?}", rel));
          return (report, deltas_total);
        }
        let blob = match repo.find_blob(delta.new_file().id()) {
          Ok(blob) => blob,
          Err(e) => {
            report.status = RepoPatchStatus::Error;
            report.message = Some(format!("Cannot read {:?}: {}", rel, e));
            return (report, deltas_total);
          }
        };
        note_save_breaking(save_breaking_set, &to_rel_slash(&rel), save_breaking_files);

        let dest = patch_dir.join(&rel);
        if let Some(parent) = dest.parent() {
          if let Err(e) = fs::create_dir_all(parent).context("create patch subfolder") {
            report.status = RepoPatchStatus::Error;
            report.message = Some(format!("cannot create {:?}: {}", parent, e));
            return (report, deltas_total);
          }
        }
        let write_file = || -> Result<()> {
          if blob.content().starts_with(b"version https://git-lfs.github.com/spec/v1\n") {
            // A Git LFS pointer is not the game asset. Accept only the
            // materialized bytes with the object id from this commit.
            let oid = std::str::from_utf8(blob.content())?.lines().find_map(|s| s.strip_prefix("oid sha256:"))
              .context("missing Git LFS object id")?;
            anyhow::ensure!(crate::service::addon_catalog::is_sha256(oid), "invalid Git LFS object id");
            let cached = repo.commondir().join("lfs/objects").join(&oid[..2]).join(&oid[2..4]).join(oid);
            if cached.is_file() {
              fs::copy(cached, &dest)?;
            } else {
              crate::utils::paths::check_install_path(repo_dir, new_path)?;
              fs::copy(repo_dir.join(new_path), &dest)?;
            }
            anyhow::ensure!(crate::utils::hash::sha256_file(&dest, None, None)? == oid, "Git LFS content missing or changed");
          } else {
            fs::write(&dest, blob.content())?;
          }
          #[cfg(unix)]
          if delta.new_file().mode() == git2::FileMode::BlobExecutable {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))?;
          }
          Ok(())
        };
        if let Err(e) = write_file() {
          report.status = RepoPatchStatus::Error;
          report.message = Some(format!("cannot collect {:?}: {}", rel, e));
          return (report, deltas_total);
        }

        report.changed += 1;
        on_file(report.changed, deltas_total);
      }
    }
  }

  // Nothing changed after all (e.g. only mode changes) — treat as no changes.
  if report.changed == 0 && report.deleted == 0 {
    report.status = RepoPatchStatus::NoChanges;
  } else {
    commits.insert(to_rel_slash(&rel_prefix), head.id().to_string());
  }

  (report, deltas_total)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn patch_walks_registered_children_only_and_rechecks_saved_paths_before_tagging() {
    fn checkout(dir: &Path, child: Option<&str>) -> git2::Oid {
      let repo = git2::Repository::init(dir).unwrap();
      let author = git2::Signature::now("Test", "test@example.org").unwrap();
      let mut index = repo.index().unwrap();
      fs::write(dir.join("data.txt"), "test").unwrap();
      index.add_path(Path::new("data.txt")).unwrap();
      if let Some(path) = child {
        fs::write(dir.join(".gitmodules"), format!("[submodule \"child\"]\n path = {path}\n url = ../child.git\n")).unwrap();
        index.add_path(Path::new(".gitmodules")).unwrap();
        index.add_path(Path::new(path)).unwrap();
      }
      index.write().unwrap();
      let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
      repo.commit(Some("HEAD"), &author, &author, "init", &tree, &[]).unwrap()
    }
    let root = temp_root("registered");
    scopeguard::defer! { let _ = fs::remove_dir_all(&root); };
    let data = root.join("gamedata");
    let level = data.join("levels/l06_rostok");
    let foreign = data.join("levels/rostok");
    let old = checkout(&foreign, None);
    checkout(&level, None);
    checkout(&data, Some("levels/l06_rostok"));
    checkout(&root, Some("gamedata"));
    assert_eq!(find_git_roots(&root).unwrap(), [root.clone(), data, level]);
    let saved = BTreeMap::from([("gamedata/levels/rostok".to_string(), old.to_string())]);
    assert!(tag_game_repos(&root, "test-tag", &saved, &|_| panic!()).is_empty());
    assert!(git2::Repository::open(foreign).unwrap().find_reference("refs/tags/test-tag").is_err());
  }

  #[test]
  fn git_collection_uses_the_nearest_tag_and_committed_content_after_restart() {
    let root = temp_root("git_source");
    scopeguard::defer! { let _ = fs::remove_dir_all(&root); };
    let repo = git2::Repository::init(&root).unwrap();
    let author = git2::Signature::new("Test", "test@example.org", &git2::Time::new(1_700_000_000, 0)).unwrap();
    let commit = |name: &str, parent: Option<&git2::Commit>| {
      let mut tree = repo.treebuilder(None).unwrap();
      tree.insert(name, repo.blob(name.as_bytes()).unwrap(), 0o100644).unwrap();
      let tree = repo.find_tree(tree.write().unwrap()).unwrap();
      let id = repo.commit(Some("HEAD"), &author, &author, name, &tree, &parent.into_iter().collect::<Vec<_>>()).unwrap();
      repo.find_commit(id).unwrap()
    };
    let first = commit("first.ltx", None);
    repo.tag_lightweight("v1", first.as_object(), false).unwrap();
    let base = commit("removed.ltx", Some(&first));
    repo.tag("v2", base.as_object(), &author, "base", false).unwrap();
    let head = commit("changed.ltx", Some(&base));
    let dev = "2026.12.31-Dev.120000001";
    repo.tag_lightweight(dev, first.as_object(), false).unwrap();
    // Dev uses the published tag even in the presence of a newer stable tag.
    for build in [collect_dev_patch(root.clone(), vec![], &|_| {}, dev),
                  collect_dev_patch_offline(root.clone(), vec![], &|_| {})] {
      let result = build.unwrap();
      let stage = PathBuf::from(result.patch_dir);
      scopeguard::defer! { let _ = fs::remove_dir_all(&stage); };
      assert_eq!(result.base_tag.as_deref(), Some(dev));
      assert_eq!(result.deleted_files, ["first.ltx"]);
      assert_eq!(fs::read(stage.join("changed.ltx")).unwrap(), b"changed.ltx");
    }
    assert!(collect_dev_patch(root.clone(), vec![], &|_| {}, "2026.12.31-Dev.120000002").is_err());
    fs::write(root.join("changed.ltx"), b"dirty").unwrap();
    let collected = collect_patch(root.clone(), vec![], &|_| {}).unwrap();
    let dir = PathBuf::from(&collected.patch_dir);
    scopeguard::defer! { let _ = fs::remove_dir_all(&dir); };
    assert_eq!(fs::read(dir.join("changed.ltx")).unwrap(), b"changed.ltx");
    let saved = PatchSource::load(&dir).unwrap().unwrap();
    assert_eq!(saved.base_tag.as_deref(), Some("v2"));
    assert_eq!(saved.deleted_files, ["removed.ltx"]);
    assert_eq!(saved.commits[""], head.id().to_string());
    let reopened = collect_patch(dir.clone(), vec![], &|_| {}).unwrap();
    let copy = PathBuf::from(&reopened.patch_dir);
    scopeguard::defer! { let _ = fs::remove_dir_all(&copy); };
    assert_eq!(reopened.deleted_files, saved.deleted_files);
    assert_eq!(reopened.base_tag, saved.base_tag);
    assert_eq!(reopened.changed, 1);

    // Rebuild an older release after HEAD has changed. Never move a tag.
    let target = Rebuild { release: "test".into(), tag: "v2".into(), previous: Some("v1".into()),
      base: "v1".into(), original_hash: "a".repeat(64), engine: None, snapshot: false };
    let rebuilt = rebuild_patch(root.clone(), vec![], &|_| {}, target).unwrap();
    let folder = PathBuf::from(rebuilt.patch_dir);
    scopeguard::defer! { let _ = fs::remove_dir_all(&folder); };
    assert_eq!(rebuilt.deleted_files, ["first.ltx"]);
    assert_eq!(fs::read(folder.join("removed.ltx")).unwrap(), b"removed.ltx");
    assert!(!folder.join("changed.ltx").exists());
    let saved = PatchSource::load(&folder).unwrap().unwrap();
    assert_eq!(saved.commits[""], base.id().to_string());
    assert_eq!(saved.rebuild.unwrap().tag, "v2");
  }


  /// Item 71: exclusion masks must ignore letter case, otherwise `Logs/` and
  /// `_APPDATA_/` slip into the collected patch.
  #[test]
  fn exclude_masks_are_case_insensitive() {
    let set = build_exclude_set(&["appdata/**".to_owned(), "**/*.log".to_owned()])
      .expect("glob set builds")
      .expect("non-empty pattern list yields a set");

    assert!(set.is_match(Path::new("appdata/logs/x.txt")));
    assert!(set.is_match(Path::new("AppData/logs/x.txt")));
    assert!(set.is_match(Path::new("APPDATA/logs/x.txt")));
    assert!(set.is_match(Path::new("bin/openxray.log")));
    assert!(set.is_match(Path::new("bin/OpenXRay.LOG")));
    assert!(!set.is_match(Path::new("gamedata/configs/x.ltx")));
  }

  /// The masks of every packing of the launcher stay even when the view sends nothing: a patch never carries a repo
  /// checkout or a cache.
  #[test]
  fn an_empty_list_still_gets_the_default_masks() {
    let set = build_exclude_set(&[]).expect("glob set builds").expect("the defaults always yield a set");

    assert!(set.is_match(Path::new("gamedata/levels/aver/.git/config")));
    assert!(set.is_match(Path::new("appdata/logs/x.log")));
    assert!(!set.is_match(Path::new("gamedata/levels/aver/level.ltx")));
  }

  /// The addons SDK ships with a patch as it does with a release: its sources and build files win over the masks,
  /// the developer folders and the build outputs of the SDK do not.
  #[test]
  fn the_addon_sdk_passes_the_masks_of_a_patch() {
    let source = temp_root("sdk");
    fs::create_dir_all(source.join("addons")).unwrap();
    fs::write(source.join("addons/CMakeLists.txt"), b"#").unwrap();
    fs::write(source.join("addons/CMakePresets.json"), b"{}").unwrap();
    let set = build_exclude_set(&crate::handlers::compress::package_patterns(&source, &[])).unwrap();
    let ex = |rel: &str| excluded(set.as_ref(), Path::new(rel));

    for rel in [
      "addons/CMakeLists.txt",
      "addons/CMakePresets.json",
      "addons/ci/package.sh",
      "addons/cmake/GwPlugin.cmake",
      "addons/shared/gw_shared/include/gw/shared/data_bus.hpp",
      "addons/gw_npc/CMakeLists.txt",
      "addons/gw_npc/src/gw_npc.cpp",
      "addons/examples/gw_sample_hello/src/gw_sample_hello.cpp",
    ] {
      assert!(!ex(rel), "{rel} ships with the patch");
    }
    for rel in [
      "addons/tests/test_entry/addon.ltx",
      "addons/tests/test_entry/src/a.cpp",
      "addons/build/x/src/a.cpp",
      "addons/.zig/zig.exe",
      "addons/dist/gw_addons_bin.zip",
      "addons/releases/plugins.zip",
      "addons/examples/gw_sample_hello/bin/windows/x64/gw_sample_hello.dll",
      "addons/gw_npc/src/x.pdb",
    ] {
      assert!(ex(rel), "{rel} stays out of the patch");
    }
    let _ = fs::remove_dir_all(&source);
  }

  /// Every save-breaking marker must match its intended spelling and ignore
  /// case, while neighbouring level files (level.prj, other .spawn files)
  /// stay neutral — a false positive would warn on every ordinary patch.
  #[test]
  fn save_breaking_markers_match_their_files_only() {
    let set = build_save_breaking_set();

    for hits in [
      "gamedata/spawns/all.spawn",
      "gamedata/levels/l01_escape/level.ai",
      "gamedata/levels/k01_marsh/level.game",
      "gamedata/levels/zaton/level.spawn",
      "GAMEDATA/Spawns/ALL.SPAWN",
      "Gamedata/Levels/L01_Escape/Level.AI",
    ] {
      assert!(set.is_match(hits), "{} must be a save-breaking marker", hits);
    }

    for neutral in [
      "gamedata/levels/l01_escape/level.prj",
      "gamedata/levels/l01_escape/level.detail",
      "gamedata/levels/l01_escape/level.ltx",
      "gamedata/configs/creatures/m_stalker.ltx",
      "gamedata/spawns/alife.psua", // not all.spawn
      "appdata/patches/x.faction_editor_patch.ltx",
    ] {
      assert!(!set.is_match(neutral), "{} must NOT be a save-breaking marker", neutral);
    }
  }

  /// The upload-time re-scan walks the folder and the delete list: deleted
  /// markers count the same as shipped ones, and unrelated files (the pack
  /// dir of a previous upload, the fe fragment) do not.
  #[test]
  fn scan_save_breaking_covers_files_and_deletions() {
    let root = std::env::temp_dir().join(format!("gw_scan_save_breaking_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("gamedata/levels/l01_escape")).unwrap();
    fs::create_dir_all(root.join("gamedata/configs")).unwrap();
    fs::write(root.join("gamedata/levels/l01_escape/level.ai"), b"ai").unwrap();
    fs::write(root.join("gamedata/configs/weapons.ltx"), b"ltx").unwrap();

    let mut hits = scan_save_breaking(&root, &["gamedata/spawns/all.spawn".to_string()]);
    hits.sort();
    assert_eq!(
      hits,
      vec![
        "gamedata/levels/l01_escape/level.ai".to_string(),
        "gamedata/spawns/all.spawn".to_string(),
      ]
    );

    // No markers anywhere — empty result, including an empty delete list.
    fs::remove_dir_all(&root).unwrap();
    fs::create_dir_all(root.join("gamedata/configs")).unwrap();
    fs::write(root.join("gamedata/configs/weapons.ltx"), b"ltx").unwrap();
    assert!(scan_save_breaking(&root, &[]).is_empty());

    fs::remove_dir_all(&root).ok();
  }

  fn temp_root(name: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("gw_collect_mode_{}_{}_{}", name, std::process::id(), n));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
  }

  #[test]
  fn nested_checkout_does_not_turn_a_prepared_folder_into_git_mode() {
    let plain = temp_root("plain");
    fs::create_dir_all(plain.join("gamedata/scripts")).unwrap();
    assert!(matches!(detect_collect_mode(&plain), CollectMode::Folder));

    let nested = temp_root("nested");
    fs::create_dir_all(nested.join("gamedata")).unwrap();
    fs::create_dir_all(nested.join("gamedata/.git")).unwrap();
    assert!(matches!(detect_collect_mode(&nested), CollectMode::Folder));
    fs::write(nested.join("gamedata/foreign.ltx"), "skip").unwrap();
    fs::write(nested.join("keep.ltx"), "keep").unwrap();
    let result = collect_patch(nested.clone(), vec![], &|_| {}).unwrap();
    let out = PathBuf::from(&result.patch_dir);
    assert!(out.join("keep.ltx").is_file());
    assert!(!out.join("gamedata/foreign.ltx").exists());
    fs::remove_dir_all(out).unwrap();

    let _ = fs::remove_dir_all(&plain);
    let _ = fs::remove_dir_all(&nested);
  }

  /// Folder collect copies the tree with relative paths, honors exclude masks
  /// and never descends into `.git`.
  #[test]
  fn collect_folder_patch_copies_tree_and_skips_excluded() {
    let source = temp_root("src");
    let patch_dir = temp_root("dst");
    fs::create_dir_all(source.join("gamedata/scripts")).unwrap();
    fs::create_dir_all(source.join("gamedata/configs")).unwrap();
    fs::create_dir_all(source.join(".git")).unwrap();
    fs::write(source.join("gamedata/scripts/ui_mm_opt_main.script"), b"local x = 1\n").unwrap();
    fs::write(source.join("gamedata/configs/weapons.ltx"), b"[wpn]\n").unwrap();
    fs::write(source.join("gamedata/configs/debug.pdb"), b"pdb").unwrap();
    fs::write(source.join(".git/config"), b"[core]").unwrap();

    let exclude = build_exclude_set(&["**/*.pdb".to_owned()]).unwrap();
    let save_breaking = build_save_breaking_set();
    let mut result = PatchCollectResult {
      patch_dir: patch_dir.to_string_lossy().into_owned(),
      collect_mode: CollectMode::Folder,
      deleted_files: Vec::new(),
      base_tag: None,
      repos: Vec::new(),
      changed: 0,
      deleted: 0,
      fe_updated_fields: Vec::new(),
      fe_fragment_entries: 0,
      breaks_saves: false,
      save_breaking_files: Vec::new(),
    };
    let stages: std::cell::RefCell<Vec<CollectStage>> = std::cell::RefCell::new(Vec::new());
    collect_folder_patch(
      &source,
      &patch_dir,
      exclude.as_ref(),
      &save_breaking,
      &mut result,
      &|p| stages.borrow_mut().push(p.stage),
    )
    .expect("folder collect succeeds");

    assert_eq!(result.changed, 2);
    assert!(patch_dir.join("gamedata/scripts/ui_mm_opt_main.script").is_file());
    assert!(patch_dir.join("gamedata/configs/weapons.ltx").is_file());
    assert!(!patch_dir.join("gamedata/configs/debug.pdb").exists());
    assert!(!patch_dir.join(".git").exists());
    assert!(result.deleted_files.is_empty());
    assert!(result.base_tag.is_none());
    assert!(matches!(result.repos[0].status, RepoPatchStatus::Collected));

    let stages = stages.into_inner();
    assert_eq!(stages.first(), Some(&CollectStage::Scan));
    assert_eq!(stages.last(), Some(&CollectStage::Done));
    assert!(stages.contains(&CollectStage::Copy));

    let _ = fs::remove_dir_all(&source);
    let _ = fs::remove_dir_all(&patch_dir);
  }

  /// Save-breaking markers apply in folder mode exactly as in git mode.
  #[test]
  fn collect_folder_patch_flags_save_breaking_files() {
    let source = temp_root("break_src");
    let patch_dir = temp_root("break_dst");
    fs::create_dir_all(source.join("gamedata/spawns")).unwrap();
    fs::write(source.join("gamedata/spawns/all.spawn"), b"spawn").unwrap();

    let mut result = PatchCollectResult {
      patch_dir: patch_dir.to_string_lossy().into_owned(),
      collect_mode: CollectMode::Folder,
      deleted_files: Vec::new(),
      base_tag: None,
      repos: Vec::new(),
      changed: 0,
      deleted: 0,
      fe_updated_fields: Vec::new(),
      fe_fragment_entries: 0,
      breaks_saves: false,
      save_breaking_files: Vec::new(),
    };
    collect_folder_patch(
      &source,
      &patch_dir,
      None,
      &build_save_breaking_set(),
      &mut result,
      &|_| {},
    )
    .expect("folder collect succeeds");

    assert!(result.breaks_saves);
    assert_eq!(result.save_breaking_files, vec!["gamedata/spawns/all.spawn".to_string()]);

    let _ = fs::remove_dir_all(&source);
    let _ = fs::remove_dir_all(&patch_dir);
  }

  /// An empty / fully excluded folder still returns a well-formed folder result.
  #[test]
  fn collect_folder_patch_empty_after_excludes() {
    let source = temp_root("empty_src");
    let patch_dir = temp_root("empty_dst");
    fs::write(source.join("notes.txt"), b"x").unwrap();

    let exclude = build_exclude_set(&["**/*.txt".to_owned(), "*.txt".to_owned()]).unwrap();
    let mut result = PatchCollectResult {
      patch_dir: patch_dir.to_string_lossy().into_owned(),
      collect_mode: CollectMode::Folder,
      deleted_files: Vec::new(),
      base_tag: None,
      repos: Vec::new(),
      changed: 0,
      deleted: 0,
      fe_updated_fields: Vec::new(),
      fe_fragment_entries: 0,
      breaks_saves: false,
      save_breaking_files: Vec::new(),
    };
    collect_folder_patch(
      &source,
      &patch_dir,
      exclude.as_ref(),
      &build_save_breaking_set(),
      &mut result,
      &|_| {},
    )
    .expect("empty folder collect succeeds");

    assert_eq!(result.changed, 0);
    assert!(result.base_tag.is_none());
    assert!(result.deleted_files.is_empty());
    assert!(matches!(result.repos[0].status, RepoPatchStatus::NoChanges));

    let _ = fs::remove_dir_all(&source);
    let _ = fs::remove_dir_all(&patch_dir);
  }

  /// Sanity check against the prepared 0.5.5-patch5 tree (skipped when absent).
  #[test]
  fn collect_folder_patch_on_prepared_055_patch5() {
    let Ok(source) = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("../../../../patch/0.5.5-patch5")
      .canonicalize()
    else {
      // External fixture is not present on this machine/CI.
      return;
    };
    if !source.is_dir() {
      return;
    }
    assert!(matches!(detect_collect_mode(&source), CollectMode::Folder));

    let patch_dir = temp_root("e2e_dst");
    let mut result = PatchCollectResult {
      patch_dir: patch_dir.to_string_lossy().into_owned(),
      collect_mode: CollectMode::Folder,
      deleted_files: Vec::new(),
      base_tag: None,
      repos: Vec::new(),
      changed: 0,
      deleted: 0,
      fe_updated_fields: Vec::new(),
      fe_fragment_entries: 0,
      breaks_saves: false,
      save_breaking_files: Vec::new(),
    };
    collect_folder_patch(
      &source,
      &patch_dir,
      None,
      &build_save_breaking_set(),
      &mut result,
      &|_| {},
    )
    .expect("collect prepared patch");

    assert!(result.changed >= 1, "at least the settings-fix script");
    assert!(patch_dir.join("gamedata/scripts/ui_mm_opt_main.script").is_file());
    assert!(result.base_tag.is_none());
    assert!(result.deleted_files.is_empty());

    let _ = fs::remove_dir_all(&patch_dir);
  }
}
