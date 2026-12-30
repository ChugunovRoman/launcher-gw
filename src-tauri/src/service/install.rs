//! Directories of a single game download. Never recursively remove a path
//! selected by the player or borrowed from an old progress record.
use crate::configs::AppConfig::VersionProgress;
use crate::utils::paths::{assert_creatable_directory, safe_download_join};
use std::{
  fs,
  path::{Path, PathBuf},
};

const OWNER: &str = ".gw-install";

pub(crate) fn prepare(install: &Path, downloads: &Path, repair: bool) -> Result<PathBuf, String> {
  if !install.is_absolute() || !downloads.is_absolute() {
    return Err("Invalid installation or download path".into());
  }
  if !repair {
    fs::create_dir_all(install).map_err(|e| e.to_string())?;
    assert_creatable_directory(install)?;
    if fs::read_dir(install).map_err(|e| e.to_string())?.next().is_some() {
      return Err("INSTALL_DIR_NOT_EMPTY".into());
    }
  }
  let id = uuid::Uuid::new_v4().to_string();
  let dir = downloads.join(format!(".gw-download-{}", id));
  fs::create_dir_all(downloads).map_err(|e| e.to_string())?;
  fs::create_dir(&dir).map_err(|e| e.to_string())?;
  if !repair {
    use std::io::Write;
    let marker = install.join(OWNER);
    if let Err(e) = fs::File::create_new(&marker).and_then(|mut f| f.write_all(id.as_bytes())) {
      let _ = fs::remove_dir(&dir);
      return Err(e.to_string());
    }
    if let Err(e) = fs::create_dir(install.join(format!(".gw-stage-{}", id))) {
      let _ = fs::remove_file(marker);
      let _ = fs::remove_dir(&dir);
      return Err(e.to_string());
    }
  }
  Ok(dir)
}

fn session_id(dir: &Path) -> Option<&str> {
  let id = dir.file_name()?.to_str()?.strip_prefix(".gw-download-")?;
  uuid::Uuid::parse_str(id).ok().map(|_| id)
}

pub(crate) fn managed_install(dir: &Path) -> bool {
  fs::read_to_string(dir.join(OWNER)).is_ok_and(|s| uuid::Uuid::parse_str(&s).is_ok())
}

pub(crate) fn cleanup_downloads(version: &VersionProgress) -> std::io::Result<()> {
  if version.publishing.is_some() {
    if let Ok(stage) = work_path(version) {
      if stage != Path::new(&version.installed_path) {
        let _ = fs::remove_dir(stage);
      }
    }
  }
  let dir = Path::new(&version.download_path);
  // A legacy directory may be the game itself or a shared Downloads folder.
  if session_id(dir).is_none() || !dir.try_exists()? {
    return Ok(());
  }
  if let (Some(parent), Some(leaf)) = (dir.parent(), dir.file_name()) {
    crate::utils::paths::check_install_path(parent, Path::new(leaf))?;
  }
  for f in version.files.values() {
    for name in [&f.name, &format!("{}.part", f.name)] {
      if let Ok(path) = safe_download_join(dir, name) {
        match fs::remove_file(path) {
          Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
          _ => {}
        }
      }
    }
  }
  // An unrelated file added since the download started must survive.
  let _ = fs::remove_dir(dir);
  Ok(())
}

/// Fresh installs unpack out of sight until every part and the engine
/// have passed verification. Repair and legacy sessions keep their own layout.
pub(crate) fn work_path(version: &VersionProgress) -> Result<PathBuf, String> {
  let root = PathBuf::from(&version.installed_path);
  let Some(id) = session_id(Path::new(&version.download_path)).filter(|_| !version.repair) else {
    return Ok(root);
  };
  if !fs::read_to_string(root.join(OWNER)).is_ok_and(|s| s == id) {
    return Err("INSTALL_SESSION_MISSING".into());
  }
  let stage = format!(".gw-stage-{}", id);
  crate::utils::paths::check_install_path(&root, Path::new(&stage)).map_err(|e| e.to_string())?;
  if root.join(&stage).is_dir() {
    Ok(root.join(stage))
  } else {
    Err("INSTALL_SESSION_MISSING".into())
  }
}

pub(crate) fn publication_plan(version: &VersionProgress) -> Result<Option<Vec<String>>, String> {
  let stage = work_path(version)?;
  let dest = Path::new(&version.installed_path);
  if stage == dest {
    return Ok(None);
  }
  let mut names = Vec::new();
  for entry in fs::read_dir(&stage).map_err(|e| e.to_string())? {
    let name = entry
      .map_err(|e| e.to_string())?
      .file_name()
      .into_string()
      .map_err(|_| "invalid installation entry")?;
    let path = safe_download_join(dest, &name)?;
    if reserved(Path::new(&name)) || path.try_exists().map_err(|e| e.to_string())? {
      return Err(format!("INSTALL_DIR_NOT_EMPTY: {}", path.display()));
    }
    names.push(name);
  }
  if names.is_empty() {
    return Err("INSTALL_SESSION_MISSING".into());
  }
  Ok(Some(names))
}

/// Replay only the recorded moves. Never overwrite an entry that the player
/// created during download, and never accept a file missing from both places.
pub(crate) fn publish(version: &VersionProgress) -> Result<(), String> {
  let Some(names) = &version.publishing else { return Ok(()) };
  let stage = work_path(version)?;
  let dest = Path::new(&version.installed_path);
  if stage == dest || names.is_empty() {
    return Err("INSTALL_SESSION_MISSING".into());
  }
  for name in names {
    let from = safe_download_join(&stage, name)?;
    let to = safe_download_join(dest, name)?;
    if reserved(Path::new(name)) {
      return Err("INSTALL_SESSION_MISSING".into());
    }
    for parent in [&*stage, dest] {
      crate::utils::paths::check_install_path(parent, Path::new(name)).map_err(|e| e.to_string())?;
    }
    match (from.try_exists().map_err(|e| e.to_string())?, to.try_exists().map_err(|e| e.to_string())?) {
      (false, true) => continue,
      (false, false) => return Err("INSTALL_SESSION_MISSING".into()),
      (true, true) => return Err(format!("INSTALL_DIR_NOT_EMPTY: {}", to.display())),
      (true, false) => fs::rename(from, to).map_err(|e| e.to_string())?,
    }
  }
  Ok(())
}

pub(crate) fn cleanup_cancelled(version: &VersionProgress) -> Result<(), String> {
  if version.repair || version.is_downloaded {
    return Ok(());
  }
  let dir = Path::new(&version.installed_path);
  let Some(id) = session_id(Path::new(&version.download_path)) else {
    return Ok(());
  };
  if !fs::read_to_string(dir.join(OWNER)).is_ok_and(|s| s == id) {
    return Ok(());
  }
  assert_creatable_directory(dir)?;
  let stage = dir.join(format!(".gw-stage-{}", id));
  if stage.try_exists().map_err(|e| e.to_string())? {
    fs::remove_dir_all(stage).map_err(|e| e.to_string())?;
    fs::remove_file(dir.join(OWNER)).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir(dir);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn publish_keeps_user_files_and_supports_a_shared_volume() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let dir = prepare(&root, &root, false).unwrap();
    let mut v: VersionProgress = serde_json::from_str("{}").unwrap();
    v.download_path = dir.to_string_lossy().into_owned();
    v.installed_path = root.to_string_lossy().into_owned();
    let stage = work_path(&v).unwrap();
    assert!(publication_plan(&v).is_err());
    fs::write(stage.join("file"), b"new").unwrap();
    fs::write(root.join("file"), b"personal").unwrap();
    assert!(publication_plan(&v).is_err());
    assert_eq!(fs::read(root.join("file")).unwrap(), b"personal");
    fs::rename(root.join("file"), root.join("keep")).unwrap();
    fs::write(stage.join("moved"), b"done").unwrap();
    v.publishing = publication_plan(&v).unwrap();
    fs::rename(stage.join("moved"), root.join("moved")).unwrap();
    let v: VersionProgress = serde_json::from_slice(&serde_json::to_vec(&v).unwrap()).unwrap();
    publish(&v).unwrap();
    publish(&v).unwrap();
    cleanup_downloads(&v).unwrap();
    assert!(!stage.exists() && !dir.exists());
    assert_eq!(fs::read(root.join("file")).unwrap(), b"new");
    assert_eq!(fs::read(root.join("keep")).unwrap(), b"personal");
    fs::remove_dir_all(root).unwrap();
  }

  #[test]
  fn shared_folder_is_never_cleared() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let user = root.join("data0.zip");
    fs::write(&user, b"personal").unwrap();
    assert!(prepare(&root, &root, false).is_err());
    let game = root.join("game");
    let temp = prepare(&game, &root, false).unwrap();
    let mut v: VersionProgress = serde_json::from_str("{}").unwrap();
    v.download_path = temp.to_string_lossy().into_owned();
    v.installed_path = game.to_string_lossy().into_owned();
    fs::write(temp.join("other"), b"keep").unwrap();
    cleanup_downloads(&v).unwrap();
    assert!(temp.join("other").exists());
    v.repair = true;
    cleanup_cancelled(&v).unwrap();
    assert!(game.exists());
    v.repair = false;
    fs::write(game.join("saves"), b"keep").unwrap();
    let stage = work_path(&v).unwrap();
    fs::write(stage.join("partial"), b"partial").unwrap();
    cleanup_cancelled(&v).unwrap();
    assert!(!stage.exists());
    assert_eq!(fs::read(game.join("saves")).unwrap(), b"keep");
    v.installed_path = root.to_string_lossy().into_owned();
    v.download_path = v.installed_path.clone();
    cleanup_cancelled(&v).unwrap();
    cleanup_downloads(&v).unwrap();
    assert_eq!(fs::read(user).unwrap(), b"personal");
    fs::remove_dir_all(root).unwrap();
  }
}

/// Apply prepared files on one volume. Keep originals until the last move
/// (the patch marker) succeeds. Failed rollback leaves its backup for recovery.
pub(crate) fn apply_staged(
  root: &Path, stage: &Path, deleted: &[String], marker: &Path, manifest: &Path, saves_confirmed: bool,
) -> anyhow::Result<()> {
  use crate::utils::paths::{assert_relative_target, check_install_path};
  use anyhow::{Context, ensure};
  let mut files = Vec::new();
  for item in walkdir::WalkDir::new(stage) {
    let entry = item?;
    if entry.file_type().is_dir() {
      continue;
    }
    ensure!(entry.file_type().is_file(), "invalid staged entry: {:?}", entry.path());
    let rel = entry.path().strip_prefix(stage)?;
    assert_relative_target(&rel.to_string_lossy()).map_err(anyhow::Error::msg)?;
    ensure!(!reserved(rel) || rel == manifest, "reserved patch path: {:?}", rel);
    if rel != marker {
      files.push(rel.to_owned());
    }
  }
  files.sort();
  let mut changes: Vec<_> = files.into_iter().map(|p| (p, true)).collect();
  for path in deleted {
    assert_relative_target(path).map_err(anyhow::Error::msg)?;
    let rel = PathBuf::from(path.replace('\\', "/"));
    ensure!(!reserved(&rel) && rel != marker, "invalid patch deletion: {:?}", rel);
    changes.push((rel, false));
  }
  changes.push((marker.to_owned(), true));

  let mut plan = Vec::new();
  let mut unique = std::collections::HashSet::new();
  // Legacy manifests can omit breaks_saves even when a ZIP contains
  // level.spawn. Check the actual writes and deletions before the journal
  // or the first live file changes. A retry can reuse the verified ZIPs.
  let save_markers = (!saves_confirmed).then(crate::utils::patch_collect::build_save_breaking_set);
  for (rel, add) in changes {
    if save_markers.as_ref().is_some_and(|set| set.is_match(&rel)) {
      anyhow::bail!("PATCH_SAVE_CONFIRMATION_REQUIRED");
    }
    check_install_path(root, &rel)?;
    let dest = root.join(&rel);
    let existed = dest.try_exists()?;
    ensure!(!existed || dest.is_file(), "expected a file: {:?}", dest);
    let key = if cfg!(windows) {
      rel.to_string_lossy().to_lowercase()
    } else {
      rel.to_string_lossy().into_owned()
    };
    ensure!(unique.insert(key), "duplicate patch target: {:?}", rel);
    plan.push(Change { rel, add, existed });
  }
  let backup = root.join(format!(".gw-rollback-{}", uuid::Uuid::new_v4()));
  fs::create_dir(&backup)?;
  // Make the complete mapping durable before moving the first live file.
  // Removing the journal commits the swap, including the marker.
  let pending = backup.join("pending");
  let journal = backup.join("undo.json");
  {
    let mut f = fs::File::create_new(&pending)?;
    serde_json::to_writer(&mut f, &plan)?;
    f.sync_all()?;
  }
  fs::rename(&pending, &journal)?;
  let result = (|| -> anyhow::Result<()> {
    for (i, change) in plan.iter().enumerate() {
      let dest = root.join(&change.rel);
      if change.existed {
        fs::rename(&dest, backup.join(i.to_string())).with_context(|| format!("back up {:?}", dest))?;
      }
      if change.add {
        fs::create_dir_all(dest.parent().unwrap())?;
        if !change.existed {
          // A separate flag distinguishes a new file from a change we never reached.
          fs::File::create_new(backup.join(format!("{}.new", i)))?;
        }
        fs::rename(stage.join(&change.rel), &dest).with_context(|| format!("install {:?}", dest))?;
      }
    }
    fs::remove_file(&journal)?;
    Ok(())
  })();
  if let Err(e) = result {
    if let Err(back) = rollback(root, &backup, &plan) {
      return Err(e.context(format!("rollback in {:?} failed: {:#}", backup, back)));
    }
    return Err(e);
  }
  if let Err(e) = fs::remove_dir_all(&backup) {
    log::warn!("remove patch backup {:?}: {}", backup, e);
  }
  Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Change {
  rel: PathBuf,
  add: bool,
  existed: bool,
}

fn rollback(root: &Path, backup: &Path, plan: &[Change]) -> anyhow::Result<()> {
  let mut errors = Vec::new();
  for (i, change) in plan.iter().enumerate().rev() {
    crate::utils::paths::assert_relative_target(&change.rel.to_string_lossy()).map_err(anyhow::Error::msg)?;
    crate::utils::paths::check_install_path(root, &change.rel)?;
    let dest = root.join(&change.rel);
    let old = backup.join(i.to_string());
    let new = backup.join(format!("{}.new", i));
    if change.existed && old.try_exists()? {
      if let Err(e) = crate::service::unpack::replace_file(&old, &dest) {
        errors.push(e.to_string());
      }
    } else if !change.existed && new.try_exists()? {
      if let Err(e) = fs::remove_file(&dest) {
        if e.kind() != std::io::ErrorKind::NotFound {
          errors.push(format!("remove {:?}: {}", dest, e));
          continue;
        }
      }
      fs::remove_file(new)?;
    }
  }
  anyhow::ensure!(errors.is_empty(), "{}", errors.join(", "));
  fs::remove_file(backup.join("undo.json"))?;
  let _ = fs::remove_dir(backup);
  Ok(())
}

/// Also runs after process termination. Replay is idempotent: a restored
/// original no longer has a numbered backup.
pub(crate) fn recover_patches(root: &Path) -> anyhow::Result<()> {
  if !root.is_dir() || !root.is_absolute() {
    return Ok(());
  }
  for entry in fs::read_dir(root)? {
    let entry = entry?;
    let name = entry.file_name();
    let Some(id) = name.to_str().and_then(|n| n.strip_prefix(".gw-rollback-")) else {
      continue;
    };
    if uuid::Uuid::parse_str(id).is_err() {
      continue;
    }
    let backup = entry.path();
    crate::utils::paths::check_install_path(root, &Path::new(&name).join("undo.json"))?;
    let journal = backup.join("undo.json");
    if journal.try_exists()? {
      let plan: Vec<Change> = serde_json::from_slice(&fs::read(&journal)?)?;
      log::warn!("Restoring interrupted patch in {:?}", root);
      rollback(root, &backup, &plan)?;
    }
  }
  Ok(())
}

pub(crate) fn reserved(path: &Path) -> bool {
  let first = path.iter().next().unwrap_or_default().to_string_lossy().to_lowercase();
  first == ".patches"
    || first == OWNER
    || first == ".gw-unpack.tmp"
    || first.starts_with(".gw-stage-")
    || first.starts_with(".gw-patch-")
    || first.starts_with(".gw-download-")
    || first.starts_with(".gw-rollback-")
}

#[test]
fn legacy_patch_checks_actual_writes_and_deletions_before_touching_game() {
  let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
  let stage = root.join("stage");
  let marker = Path::new("marker");
  let spawn = Path::new("GameData/levels/jupiter/level.spawn");
  fs::create_dir_all(stage.join(spawn.parent().unwrap())).unwrap();
  scopeguard::defer! { let _ = fs::remove_dir_all(&root); }
  fs::write(root.join("a"), b"original").unwrap();
  fs::write(stage.join("a"), b"update").unwrap();
  fs::write(stage.join(marker), b"done").unwrap();
  let apply = |deleted: &[String], confirmed| apply_staged(&root, &stage, deleted, marker, Path::new("manifest.json"), confirmed);
  assert_eq!(apply(&[r"gamedata\spawns\all.spawn".into()], false).unwrap_err().to_string(), "PATCH_SAVE_CONFIRMATION_REQUIRED");
  fs::write(stage.join(spawn), b"new").unwrap();
  assert_eq!(apply(&[], false).unwrap_err().to_string(), "PATCH_SAVE_CONFIRMATION_REQUIRED");
  assert_eq!(fs::read(root.join("a")).unwrap(), b"original");
  assert!(!root.join(marker).exists() && !root.join(spawn).exists());
  apply(&[], true).unwrap();
  assert_eq!(fs::read(root.join(spawn)).unwrap(), b"new");
  assert!(root.join(marker).exists());
}

#[test]
fn patch_commit_restores_changed_and_deleted_files_if_marker_fails() {
  let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
  let stage = root.join("stage");
  fs::create_dir_all(&stage).unwrap();
  fs::write(root.join("x"), b"original").unwrap();
  fs::write(root.join("a..b"), b"old").unwrap();
  fs::write(stage.join("x"), b"update").unwrap();
  fs::write(stage.join("y"), b"new").unwrap();
  let marker = Path::new("patch.json");
  assert!(apply_staged(&root, &stage, &["a..b".into()], marker, Path::new("manifest.json"), false).is_err());
  assert_eq!(fs::read(root.join("x")).unwrap(), b"original");
  assert_eq!(fs::read(root.join("a..b")).unwrap(), b"old");
  assert!(!root.join("y").exists());
  fs::write(stage.join("x"), b"update").unwrap();
  fs::write(stage.join(marker), b"ok").unwrap();
  apply_staged(&root, &stage, &["a..b".into()], marker, Path::new("manifest.json"), false).unwrap();
  assert_eq!(fs::read(root.join("x")).unwrap(), b"update");
  assert!(!root.join("a..b").exists());
  assert!(root.join(marker).exists());
  fs::remove_dir_all(root).unwrap();
}

#[test]
fn recover_interrupted_patch_after_restart() {
  let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
  let backup = root.join(format!(".gw-rollback-{}", uuid::Uuid::new_v4()));
  fs::create_dir_all(&backup).unwrap();
  let changes = vec![
    Change {
      rel: "existing".into(),
      add: true,
      existed: true,
    },
    Change {
      rel: "added".into(),
      add: true,
      existed: false,
    },
    Change {
      rel: "untouched".into(),
      add: true,
      existed: true,
    },
  ];
  fs::write(backup.join("undo.json"), serde_json::to_vec(&changes).unwrap()).unwrap();
  fs::write(backup.join("0"), b"original").unwrap();
  fs::write(backup.join("1.new"), b"").unwrap();
  fs::write(root.join("existing"), b"new").unwrap();
  fs::write(root.join("added"), b"new").unwrap();
  fs::write(root.join("untouched"), b"old").unwrap();
  recover_patches(&root).unwrap();
  recover_patches(&root).unwrap();
  assert_eq!(fs::read(root.join("existing")).unwrap(), b"original");
  assert!(!root.join("added").exists());
  assert_eq!(fs::read(root.join("untouched")).unwrap(), b"old");
  assert!(!backup.exists());
  fs::remove_dir_all(root).unwrap();
}
