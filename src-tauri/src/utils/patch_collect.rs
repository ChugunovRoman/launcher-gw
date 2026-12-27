//! Patch collection from game git repositories, with a folder fallback.
//!
//! Port of the reference script `patch/_collect_gw_diff.py` with improvements:
//! walks every git repository (main repo + nested repos/submodules) under the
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
//! When the selected folder contains no git repository at all (no root repo
//! and no nested checkout), collection switches to **folder mode** and copies
//! every file under the folder instead — for prepared patch trees such as
//! `patch/0.5.5-patch5/`. Exclude patterns and save-breaking markers still
//! apply; `deleted_files`, `base_tag` and the faction-editor fragment stay
//! empty because there is no git baseline to diff against.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Serialize;
use uuid::Uuid;

use crate::consts::{FE_DEFAULT_CONFIG_REL_PATH, FE_PATCH_FRAGMENT_STAGING};
use crate::handlers::dto::{CollectStage, PatchCollectProgress};
use crate::service::faction_patch::{self, FePatchFragment};

/// How the patch was collected: git tag..HEAD diffs, or a plain folder copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectMode {
  /// At least one git repository was found under the source dir.
  Git,
  /// No git repository at all — every file under the source dir is copied.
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

/// Collect mode implied by the source folder: git when any repository root
/// exists under it (including nested checkouts), folder otherwise.
pub fn detect_collect_mode(source_dir: &Path) -> CollectMode {
  if find_git_roots(source_dir).is_empty() {
    CollectMode::Folder
  } else {
    CollectMode::Git
  }
}

/// Finds all git repository roots under `base` (including `base` itself).
/// A repo is a directory containing a `.git` entry (dir for normal repos,
/// file for submodules). `.git` directories are never descended into.
pub(crate) fn find_git_roots(base: &Path) -> Vec<PathBuf> {
  let mut roots: Vec<PathBuf> = Vec::new();

  for entry in walkdir::WalkDir::new(base)
    .follow_links(false)
    .into_iter()
    .filter_entry(|e| e.file_name() != ".git")
    .filter_map(|e| e.ok())
  {
    if !entry.file_type().is_dir() {
      continue;
    }
    if entry.path().join(".git").exists() {
      roots.push(entry.path().to_path_buf());
    }
  }

  // Fewer path components first: the main repo before its nested repos.
  roots.sort_by_key(|p| p.components().count());
  roots
}

/// Returns the tag reachable from `head` whose target commit has the newest
/// commit time. Ties are resolved arbitrarily (first found wins).
fn latest_reachable_tag<'repo>(
  repo: &'repo git2::Repository,
  head: &git2::Commit<'repo>,
) -> Option<(String, git2::Commit<'repo>)> {
  let tags = repo.tag_names(None).ok()?;
  let mut best: Option<(i64, String, git2::Commit<'repo>)> = None;

  for name in tags.iter().flatten() {
    let ref_name = format!("refs/tags/{}", name);
    let Ok(reference) = repo.find_reference(&ref_name) else { continue };
    // Annotated tags point to a tag object — peel down to the commit.
    let Ok(tag_commit) = reference.peel_to_commit() else { continue };

    let is_reachable = tag_commit.id() == head.id()
      || repo.graph_descendant_of(head.id(), tag_commit.id()).unwrap_or(false);
    if !is_reachable {
      continue;
    }

    let time = tag_commit.time().seconds();
    match &best {
      Some((best_time, _, _)) if *best_time >= time => {}
      _ => best = Some((time, name.to_string(), tag_commit)),
    }
  }

  best.map(|(_, name, commit)| (name, commit))
}

/// Normalizes a path relative to the game root for the manifest:
/// forward slashes, lossy.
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
pub fn tag_game_repos(source_dir: &Path, tag_name: &str, on_repo: &dyn Fn(&RepoTagReport)) -> Vec<RepoTagReport> {
  let mut reports = Vec::new();

  for repo_dir in find_git_roots(source_dir) {
    let report = tag_game_repo(&repo_dir, source_dir, tag_name);
    on_repo(&report);
    reports.push(report);
  }

  reports
}

/// Tags and pushes a single repository of [`tag_game_repos`].
fn tag_game_repo(repo_dir: &Path, source_dir: &Path, tag_name: &str) -> RepoTagReport {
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

  let head = match repo.head().and_then(|r| r.peel_to_commit()) {
    Ok(commit) => commit,
    Err(e) => {
      report.message = Some(format!("cannot resolve HEAD: {}", e));
      return report;
    }
  };

  let already_tagged = repo.find_reference(&format!("refs/tags/{}", tag_name)).is_ok();

  // No changes since the latest tag (same tree — also covers reverted
  // commits): nothing of this repo is in the patch, leave it untagged.
  // Checked after `already_tagged`, so a retry after a failed push still
  // pushes the tag it created.
  if !already_tagged {
    if let Some((base_tag, base_commit)) = latest_reachable_tag(&repo, &head) {
      if base_commit.id() == head.id() || base_commit.tree_id() == head.tree_id() {
        report.skipped = true;
        report.message = Some(format!("no changes since tag '{}'", base_tag));
        return report;
      }
    }
  }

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
    .args(["push", "origin", tag_name])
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
  let patterns = crate::utils::exclude::with_defaults(exclude_patterns);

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
pub fn collect_patch(
  source_dir: PathBuf,
  exclude_patterns: Vec<String>,
  on_progress: &dyn Fn(PatchCollectProgress),
) -> Result<PatchCollectResult> {
  if !source_dir.is_dir() {
    bail!("source dir does not exist: {:?}", source_dir);
  }

  // Build a GlobSet for fast matching of excluded paths.
  let exclude_set = build_exclude_set(&exclude_patterns)?;
  let save_breaking_set = build_save_breaking_set();

  let patch_dir = patch_dir_root()?.join(format!("gw-patch-{}", Uuid::new_v4()));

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

  let repo_dirs = find_git_roots(&source_dir);
  if repo_dirs.is_empty() {
    // No git anywhere under the source dir — treat it as a prepared patch tree.
    result.collect_mode = CollectMode::Folder;
    collect_folder_patch(
      &source_dir,
      &patch_dir,
      exclude_set.as_ref(),
      &save_breaking_set,
      &mut result,
      on_progress,
    )?;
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
      exclude_set.as_ref(),
      &mut fe_fragment,
      &save_breaking_set,
      &mut result.save_breaking_files,
      &on_file,
    );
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

  // Stage the faction-editor settings fragment inside the patch folder. It
  // travels as an ordinary patch file and unpacks straight into the player's
  // `appdata/patches`, where it stays as the record of what this patch
  // changed. The patch tag is not known yet, so it is written under the
  // staging name; `upload_patch` renames it.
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

  // First pass: count files that survive the exclude filter so Copy progress
  // has a total. WalkDir order is stable enough for a second identical walk.
  let mut files_total: u32 = 0;
  for entry in walkdir::WalkDir::new(source_dir).follow_links(false).into_iter().filter_entry(|e| e.file_name() != ".git") {
    let Ok(entry) = entry else { continue };
    if !entry.file_type().is_file() {
      continue;
    }
    let rel = match entry.path().strip_prefix(source_dir) {
      Ok(p) => p.to_path_buf(),
      Err(_) => continue,
    };
    if exclude_set.map_or(false, |s| s.is_match(&rel)) {
      continue;
    }
    files_total += 1;
  }

  let mut copied: u32 = 0;
  let last_copy_emit = std::cell::Cell::new(std::time::Instant::now());
  for entry in walkdir::WalkDir::new(source_dir).follow_links(false).into_iter().filter_entry(|e| e.file_name() != ".git") {
    let Ok(entry) = entry else { continue };
    if !entry.file_type().is_file() {
      continue;
    }
    let rel = match entry.path().strip_prefix(source_dir) {
      Ok(p) => p.to_path_buf(),
      Err(_) => continue,
    };
    if exclude_set.map_or(false, |s| s.is_match(&rel)) {
      continue;
    }

    note_save_breaking(save_breaking_set, &to_rel_slash(&rel), &mut result.save_breaking_files);

    let dest = patch_dir.join(&rel);
    if let Some(parent) = dest.parent() {
      fs::create_dir_all(parent).with_context(|| format!("create {:?}", parent))?;
    }
    fs::copy(entry.path(), &dest).with_context(|| format!("copy {:?}", entry.path()))?;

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

  let head = match repo.head().and_then(|r| r.peel_to_commit()) {
    Ok(commit) => commit,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot resolve HEAD: {}", e));
      return (report, 0);
    }
  };

  let Some((tag_name, base_commit)) = latest_reachable_tag(&repo, &head) else {
    report.status = RepoPatchStatus::NoTags;
    return (report, 0);
  };
  report.base_tag = tag_name.clone();

  if base_commit.id() == head.id() {
    report.status = RepoPatchStatus::NoChanges;
    return (report, 0);
  }

  let base_tree = match base_commit.tree() {
    Ok(tree) => tree,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot read base tree of tag '{}': {}", tag_name, e));
      return (report, 0);
    }
  };
  let head_tree = match head.tree() {
    Ok(tree) => tree,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("cannot read HEAD tree: {}", e));
      return (report, 0);
    }
  };

  let diff = match repo.diff_tree_to_tree(Some(&base_tree), Some(&head_tree), None) {
    Ok(diff) => diff,
    Err(e) => {
      report.status = RepoPatchStatus::Error;
      report.message = Some(format!("diff failed ({}..HEAD): {}", tag_name, e));
      return (report, 0);
    }
  };

  let deltas_total = diff.deltas().len() as u32;
  for delta in diff.deltas() {
    let status = delta.status();

    // Old side: deleted files and the old path of renames go to the delete list.
    if matches!(status, git2::Delta::Deleted | git2::Delta::Renamed) {
      if let Some(old_path) = delta.old_file().path() {
        let rel = rel_prefix.join(old_path);
        // Skip files matching exclude patterns.
        if exclude_set.map_or(false, |s| s.is_match(&rel)) {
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

        // Skip files matching exclude patterns.
        if exclude_set.map_or(false, |s| s.is_match(&rel)) {
          continue;
        }

        // Only files that actually ship can break saves — after the exclude
        // filter and the on-disk check, same conditions as the copy below.
        let src = repo_dir.join(new_path);
        if !src.is_file() {
          // Committed but missing on disk (e.g. sparse checkout) — skip with a note.
          report
            .message
            .get_or_insert_with(|| "some files are missing on disk and were skipped".to_string());
          continue;
        }
        note_save_breaking(save_breaking_set, &to_rel_slash(&rel), save_breaking_files);

        let dest = patch_dir.join(&rel);
        if let Some(parent) = dest.parent() {
          if let Err(e) = fs::create_dir_all(parent).context("create patch subfolder") {
            report.status = RepoPatchStatus::Error;
            report.message = Some(format!("cannot create {:?}: {}", parent, e));
            return (report, deltas_total);
          }
        }
        if let Err(e) = fs::copy(&src, &dest).context("copy patch file") {
          report.status = RepoPatchStatus::Error;
          report.message = Some(format!("cannot copy {:?}: {}", src, e));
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
  }

  (report, deltas_total)
}

#[cfg(test)]
mod tests {
  use super::*;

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

  /// Folder mode engages only when no git root exists under the source dir;
  /// a nested checkout keeps git mode even if the selected folder itself
  /// is not a repository.
  #[test]
  fn detect_collect_mode_switches_only_without_any_git_root() {
    let plain = temp_root("plain");
    fs::create_dir_all(plain.join("gamedata/scripts")).unwrap();
    assert!(matches!(detect_collect_mode(&plain), CollectMode::Folder));

    let nested = temp_root("nested");
    fs::create_dir_all(nested.join("gamedata")).unwrap();
    fs::create_dir_all(nested.join("gamedata/.git")).unwrap();
    assert!(matches!(detect_collect_mode(&nested), CollectMode::Git));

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
