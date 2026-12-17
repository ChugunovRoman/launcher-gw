//! Addons not from a catalog (plans/addons_api_support/11-catalog-distribution.md §8.7, stage K7):
//! - **from a `.zip` file**: the pipeline of §8.3 without the network — the checks of a package of the catalog
//!   (`check_package`: safe paths, no symbolic links, no name twice by letter case; `addon.ltx` the engine reads,
//!   its `id` and `version` the same after the unpack), `.staging`, the swap through `.trash`, the marker
//!   `.gw_addon.json` with `source = zip`;
//! - **from a folder, copied** into `addons\<id>` the same way, the marker `source = local`;
//! - **a folder of development, linked**: no copy and no marker (§8.2), the section `[addon.<id>]` gets
//!   `path = <the folder>` (relative to the game when inside it). The launcher never deletes it: "remove" only drops
//!   the section (`remove_addon`: a folder outside `addons\` or without the launcher's marker stays).
//!
//! All of them are `trust = local` (§8.6): their plugins load only with the consent of the player (E5). The guard
//! `ADDONS_ERR_GAME_TOO_OLD` (§8.2), the `conflicts` of the manifests in both directions and the compatibility of §6
//! are checked as for the catalog. An install of the launcher of the same id (`index`, `zip`, `local`) is replaced only
//! when the player confirms it (`replace`); an official addon (`ADDONS_ERR_FIRST_PARTY`) or a folder of the player
//! without a marker (`ADDONS_ERR_LOCAL_EXISTS`) never is.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::addon_catalog::{self as cat, Compat};
use super::addon_install::{
  self as inst, AResult, AddonError, AddonWarning, AddonsContext, InstallReport, LoadedCatalog, Marker, ProgressEvent, ProgressFn,
  StepAction, StepResult, ERR_CONFLICT, ERR_FIRST_PARTY, ERR_ID_TAKEN, ERR_INCOMPATIBLE, ERR_IO, ERR_LOCAL_EXISTS, ERR_PACKAGE,
  ERR_RESERVED_ID, KEY_PATH, MARKER_FILE, MARKER_SCHEMA, SOURCE_INDEX, STAGING_DIR, TRUST_FIRST_PARTY,
};
use super::addon_slots::{self, ManifestInfo};
use super::addons_ltx;

/// Marker `source` of an install from a `.zip` file (§8.2).
pub const SOURCE_ZIP: &str = "zip";
/// Marker `source` of a folder copied into `addons\` (§8.7).
pub const SOURCE_LOCAL: &str = "local";
/// The installs of the launcher an install from a file may replace (with `replace`).
const REPLACEABLE: [&str; 3] = [SOURCE_INDEX, SOURCE_ZIP, SOURCE_LOCAL];
/// The folder of the probes of [`zip_manifest`] in the temporary folder of the system.
const PROBE_DIR: &str = "gw-launcher-addon-probe";
/// The biggest `addon.ltx` read out of an archive (the validator of the catalog allows 64 KB).
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalKind {
  /// A `.zip` file, unpacked into `addons\<id>` (marker `source = zip`).
  Zip,
  /// A folder, copied into `addons\<id>` (marker `source = local`).
  Folder,
  /// A folder of development, linked by `path` (no copy, no marker).
  Link,
}

/// What an install of the launcher of the same id the new one replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Replaced {
  pub version: Option<String>,
  /// The marker `source`: `index` | `zip` | `local`.
  pub source: String,
  pub catalog: Option<String>,
}

/// The dialog of an install from a file or a folder: what it is and what it does.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPlan {
  /// `link` also for a folder the player picked inside the game's `addons\` (it is an addon of the game already: it is
  /// only put into the list, never copied).
  pub kind: LocalKind,
  pub path: String,
  pub id: String,
  pub version: String,
  pub type_name: String,
  /// zip: the folder of the archive the addon is in (`""` — its root; `MyMod-main/` — the one folder of a GitHub zip).
  pub root: String,
  pub files: u64,
  /// The unpacked size (zip: as the archive declares it; the unpack stops over it).
  pub unpacked_size: u64,
  pub compat: Compat,
  pub has_plugin: bool,
  /// The launcher's install of this id the install replaces: the player confirms it (`replace`).
  pub replaces: Option<Replaced>,
  /// The version the catalog would install for this id (§8.7: "offer the version from there").
  pub catalog_version: Option<String>,
  pub warnings: Vec<AddonWarning>,
}

#[derive(Debug, Clone)]
pub struct LocalRequest {
  pub kind: LocalKind,
  pub path: PathBuf,
  /// Replace the launcher's install of the same id ([`LocalPlan::replaces`]).
  pub replace: bool,
  /// The id the player saw in the plan: the file changed since — refused.
  pub expected_id: Option<String>,
}

/// The source of an addon: the archive, or a folder on disk.
enum Probe {
  Zip { root: String },
  Dir { dir: PathBuf },
}

fn package_error(path: &Path, detail: impl std::fmt::Display) -> AddonError {
  AddonError::new(ERR_PACKAGE, format!("{}: {}", path.display(), detail))
}

/// The folder of the archive with `addon.ltx`: its root, else the one top folder every entry is in (a zip of a GitHub
/// repo: `MyMod-main/addon.ltx`). `Err` — neither.
fn zip_root(names: &[String]) -> Result<String, String> {
  if names.iter().any(|n| n == inst::MANIFEST) {
    return Ok(String::new());
  }
  let tops: std::collections::BTreeSet<&str> = names.iter().filter_map(|n| n.split('/').next()).filter(|t| !t.is_empty()).collect();
  if tops.len() == 1 {
    let top = *tops.iter().next().expect("one top");
    let root = format!("{}/", top);
    if names.iter().all(|n| n.starts_with(&root) || n == top) && names.iter().any(|n| *n == format!("{}{}", root, inst::MANIFEST)) {
      return Ok(root);
    }
  }
  Err(format!("no {} at the root of the archive or in its one top folder", inst::MANIFEST))
}

/// The manifest of an archive: `addon.ltx` of `root`, read through a probe folder (the reader of the launcher reads
/// folders) in the temporary folder of the system — never in `addons\.staging`: planning runs without the lock of the
/// operations, and an operation that starts meanwhile deletes `.staging` whole (`recover_interrupted`, E8).
fn zip_manifest(zip: &mut zip::ZipArchive<std::fs::File>, root: &str, path: &Path) -> AResult<ManifestInfo> {
  let mut entry = zip.by_name(&format!("{}{}", root, inst::MANIFEST)).map_err(|e| package_error(path, e))?;
  if entry.size() > MAX_MANIFEST_BYTES {
    return Err(package_error(path, format!("{} is {} bytes", inst::MANIFEST, entry.size())));
  }
  let mut bytes = Vec::new();
  entry
    .by_ref()
    .take(MAX_MANIFEST_BYTES + 1)
    .read_to_end(&mut bytes)
    .map_err(|e| package_error(path, e))?;
  let probe_root = std::env::temp_dir().join(PROBE_DIR);
  let probe = probe_root.join(format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()));
  std::fs::create_dir_all(&probe).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", probe.display(), e)))?;
  let result = std::fs::write(probe.join(inst::MANIFEST), &bytes)
    .map_err(|e| AddonError::new(ERR_IO, e.to_string()))
    .and_then(|_| addon_slots::read_manifest_info(&probe).map_err(|e| package_error(path, e)));
  let _ = std::fs::remove_dir_all(&probe);
  inst::remove_dir_if_empty(&probe_root);
  result
}

/// The files of a folder to copy: no `.git`, no marker of the launcher; a symbolic link is refused (as in a package).
fn folder_files(dir: &Path) -> AResult<(u64, u64)> {
  let (mut count, mut size) = (0u64, 0u64);
  let walker = walkdir::WalkDir::new(dir).follow_links(false).into_iter().filter_entry(|e| e.depth() == 0 || e.file_name() != ".git");
  for entry in walker {
    let entry = entry.map_err(|e| package_error(dir, e))?;
    if entry.path_is_symlink() {
      return Err(package_error(dir, format!("symbolic link '{}'", entry.path().display())));
    }
    if entry.file_type().is_file() && !(entry.depth() == 1 && entry.file_name() == MARKER_FILE) {
      count += 1;
      size += entry.metadata().map(|m| m.len()).unwrap_or(0);
    }
  }
  Ok((count, size))
}

/// The folder a link writes as `path`: relative to the game root when inside it (the engine resolves it from there),
/// else absolute. `;` and `//` start a comment of the ltx of the engine: such a path cannot be written.
fn link_path_value(ctx: &AddonsContext, dir: &Path) -> AResult<String> {
  let text = match dir.strip_prefix(&ctx.paths.game_root) {
    // `$name$rest` is an alias of fsgame.ltx for the engine (LauncherEntryFolder): such a folder goes absolute
    Ok(rel) if !rel.as_os_str().is_empty() && !rel.to_string_lossy().starts_with('$') => rel.to_string_lossy().into_owned(),
    _ => dir.to_string_lossy().into_owned(),
  };
  if text.contains(';') || text.contains("//") || text.contains('\n') || text.contains('\r') {
    return Err(package_error(dir, "the path has ';' or '//' (a comment of addons.ltx): rename the folder"));
  }
  Ok(text)
}

/// The kind as it goes: a folder inside the game's `addons\` is linked (listed) whatever the player picked.
fn effective_kind(ctx: &AddonsContext, kind: LocalKind, path: &Path) -> AResult<LocalKind> {
  if kind == LocalKind::Zip {
    return Ok(kind);
  }
  let addons = &ctx.paths.addons_dir;
  if let Some(parent) = path.parent() {
    if inst::same_path(parent, addons) {
      let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
      if name.starts_with('.') {
        return Err(package_error(path, "a folder of the launcher (.staging, .trash): not an addon"));
      }
      return Ok(LocalKind::Link);
    }
  }
  // Inside `.staging`, `.trash` or another addon of the game: the launcher moves and deletes those
  let (Ok(full), Ok(base)) = (std::fs::canonicalize(path), std::fs::canonicalize(addons)) else { return Ok(kind) };
  if full.starts_with(&base) {
    return Err(package_error(path, "a folder inside the addons folder of the game: pick the addon folder itself"));
  }
  // The game folder or one above it: a copy would walk into its own `.staging`, a link would mount the whole game
  if base.starts_with(&full) {
    return Err(package_error(path, "the folder holds the addons folder of the game: pick the addon folder itself"));
  }
  Ok(kind)
}

/// The conflicts of the manifests (§8.3 step 1, as the planner of the catalog): its own `conflicts` against the
/// enabled addons, and theirs against it.
fn check_conflicts(installed: &inst::Installation, m: &ManifestInfo) -> AResult<()> {
  for c in cat::parse_depends(&m.conflicts).map_err(|e| AddonError::new(ERR_PACKAGE, format!("{}: conflicts: {}", m.id, e)))? {
    if let Some(a) = installed.addons.iter().find(|a| a.enabled && a.id == c.id && a.id != m.id && c.accepts(a.version().unwrap_or_default())) {
      return Err(AddonError::new(ERR_CONFLICT, format!("{} {} conflicts with {} ({})", m.id, m.version, a.id, c.text)));
    }
  }
  for a in installed.addons.iter().filter(|a| a.enabled && a.id != m.id) {
    let theirs = a.manifest.as_ref().and_then(|x| cat::parse_depends(&x.conflicts).ok()).unwrap_or_default();
    if let Some(c) = theirs.iter().find(|c| c.id == m.id && c.accepts(&m.version)) {
      return Err(AddonError::new(ERR_CONFLICT, format!("{} conflicts with {} {} ({})", a.id, m.id, m.version, c.text)));
    }
  }
  Ok(())
}

fn probe(kind: LocalKind, path: &Path) -> AResult<(Probe, ManifestInfo, u64, u64)> {
  match kind {
    LocalKind::Zip => {
      if !path.is_file() {
        return Err(package_error(path, "not a file"));
      }
      // The rules of a package of the catalog: safe paths, no links, no name twice by letter case
      inst::check_package(&[path.to_path_buf()], 0).map_err(|e| package_error(path, e))?;
      let file = std::fs::File::open(path).map_err(|e| package_error(path, e))?;
      let mut zip = zip::ZipArchive::new(file).map_err(|e| package_error(path, e))?;
      let mut names = Vec::with_capacity(zip.len());
      let (mut files, mut size) = (0u64, 0u64);
      for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| package_error(path, e))?;
        let name = entry.enclosed_name().map(|n| n.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if !entry.is_dir() {
          files += 1;
          size = size.saturating_add(entry.size());
        }
        names.push(name.trim_end_matches('/').to_string());
      }
      let root = zip_root(&names).map_err(|e| package_error(path, e))?;
      let manifest = zip_manifest(&mut zip, &root, path)?;
      Ok((Probe::Zip { root }, manifest, files, size))
    }
    LocalKind::Folder | LocalKind::Link => {
      if !path.is_dir() {
        return Err(package_error(path, "not a folder"));
      }
      let manifest = addon_slots::read_manifest_info(path).map_err(|e| package_error(path, e))?;
      let (files, size) = folder_files(path)?;
      Ok((Probe::Dir { dir: path.to_path_buf() }, manifest, files, size))
    }
  }
}

fn check_local_id(ctx: &AddonsContext, id: &str) -> AResult<()> {
  if cat::is_service_id(id) {
    // `core` names the base in the rules and the slots of addons.ltx; the others are the service repos of a catalog
    return Err(AddonError::new(ERR_RESERVED_ID, id));
  }
  if ctx.is_first_party_id(id) {
    return Err(AddonError::new(ERR_FIRST_PARTY, id));
  }
  Ok(())
}

/// The Addons API can block a local install. Game releases only warn so a developer can test on any release.
fn check_api(ctx: &AddonsContext, m: &ManifestInfo) -> AResult<Compat> {
  let api = inst::manifest_api_compat(m, ctx.engine_api);
  if !api.installable() {
    return Err(AddonError::new(ERR_INCOMPATIBLE, format!("{} {}: {:?}", m.id, m.version, api)));
  }
  Ok(api)
}

/// Retarget an existing development folder. Preserve the section, its order, consent and enabled state,
/// and leave every dependent alone. All checks precede the single atomic write.
pub fn relocate_link(ctx: &AddonsContext, id: &str, old_dir: &Path, new_dir: &Path) -> AResult<()> {
  effective_kind(ctx, LocalKind::Link, new_dir)?;
  let value = link_path_value(ctx, new_dir)?;
  // Walk the tree before locking. Re-read the identity of the folder alongside the current list.
  folder_files(new_dir)?;
  let _list = addons_ltx::lock_list();
  let (text, installed) = inst::checked_link(ctx, id, old_dir)?;
  let m = addon_slots::read_manifest_info(new_dir).map_err(|e| package_error(new_dir, e))?;
  if m.id != id {
    return Err(AddonError::new(inst::ERR_LINK_CHANGED, id));
  }
  check_local_id(ctx, id)?;
  check_api(ctx, &m)?;

  if let Some(other) = installed.addons.iter().find(|a| a.id != id && inst::same_path(&a.dir, new_dir)) {
    return Err(AddonError::new(ERR_ID_TAKEN, &other.id));
  }
  check_conflicts(&installed, &m)?;
  let out = inst::upsert(Some(&text), id, &[(KEY_PATH, value)]);
  inst::write_list_text(ctx, Some(&text), &out)?;
  Ok(())
}

/// What an install from `req.path` would do (the dialog of §8.7). Refused: `ADDONS_ERR_GAME_TOO_OLD`, a broken list,
/// a bad package (`ADDONS_ERR_PACKAGE`), an official id (`ADDONS_ERR_FIRST_PARTY`), a folder of the player with this id
/// (`ADDONS_ERR_LOCAL_EXISTS`), another major of the Addons API (`ADDONS_ERR_INCOMPATIBLE`), `conflicts`
/// (`ADDONS_ERR_CONFLICT`).
pub fn plan_local(ctx: &AddonsContext, catalog: Option<&LoadedCatalog>, kind: LocalKind, path: &Path) -> AResult<LocalPlan> {
  inst::ensure_first_party_known(ctx)?;
  inst::read_list_text(ctx)?;
  let kind = effective_kind(ctx, kind, path)?;
  let (probe, m, files, unpacked_size) = probe(kind, path)?;
  let id = m.id.clone();
  check_local_id(ctx, &id)?;
  let installed = inst::scan(ctx);
  let revoked: Vec<String> = catalog.map(|c| c.index.revoked_sha256.clone()).unwrap_or_default();
  let mut replaces = None;
  match kind {
    LocalKind::Zip | LocalKind::Folder => {
      let target = ctx.paths.addons_dir.join(&id);
      if let Some(a) = installed.find(&id) {
        let own = a.in_addons_dir
          && inst::same_path(&a.dir, &target)
          && a.marker.as_ref().is_some_and(|mk| mk.id == id && REPLACEABLE.contains(&mk.source.as_str()));
        if !own {
          let code = if inst::trust_of(ctx, a, &revoked) == TRUST_FIRST_PARTY { ERR_FIRST_PARTY } else { ERR_LOCAL_EXISTS };
          return Err(AddonError::new(code, format!("{}: {}", id, a.dir.display())));
        }
        let mk = a.marker.as_ref().expect("own");
        replaces = Some(Replaced {
          version: a.version().map(str::to_string),
          source: mk.source.clone(),
          catalog: Some(mk.catalog.clone()).filter(|c| !c.is_empty()),
        });
      } else if std::fs::symlink_metadata(&target).is_ok() {
        // A folder of that name with another id (or none): never replaced
        return Err(AddonError::new(ERR_LOCAL_EXISTS, format!("{}: {}", id, target.display())));
      }
    }
    LocalKind::Link => {
      if let Some(a) = installed.find(&id) {
        if !inst::same_path(&a.dir, path) {
          // G7: the launcher's own install of the id (from a catalog, a zip, a copied folder) may give way to the folder
          // of development — the player confirms it (`replace`); an official addon never, another linked folder or a
          // folder of the player is no install of the launcher (`ADDONS_ERR_ID_TAKEN`, not "not from the catalog")
          let target = ctx.paths.addons_dir.join(&id);
          let own = a.in_addons_dir
            && inst::same_path(&a.dir, &target)
            && a.marker.as_ref().is_some_and(|mk| mk.id == id && REPLACEABLE.contains(&mk.source.as_str()));
          if inst::trust_of(ctx, a, &revoked) == TRUST_FIRST_PARTY {
            return Err(AddonError::new(ERR_FIRST_PARTY, format!("{}: {}", id, a.dir.display())));
          }
          if !own {
            return Err(AddonError::new(ERR_ID_TAKEN, format!("{}: {}", id, a.dir.display())));
          }
          let mk = a.marker.as_ref().expect("own");
          replaces = Some(Replaced {
            version: a.version().map(str::to_string),
            source: mk.source.clone(),
            catalog: Some(mk.catalog.clone()).filter(|c| !c.is_empty()),
          });
        }
      }
      if let Probe::Dir { dir } = &probe {
        if !inst::same_path(dir.parent().unwrap_or(dir), &ctx.paths.addons_dir) {
          link_path_value(ctx, dir)?;
        }
      }
    }
  }
  let api = check_api(ctx, &m)?;
  let compat = inst::manifest_compat(&m, ctx.engine_api, ctx.game_release.as_ref());
  check_conflicts(&installed, &m)?;

  let mut warnings = Vec::new();
  match api {
    Compat::Unknown => warnings.push(AddonWarning::new("compatUnknown", &id, m.version.clone())),
    Compat::EngineUnknown => warnings.push(AddonWarning::new("engineApiUnknown", &id, m.version.clone())),
    _ => {}
  }
  match cat::games_compat(&m.games, ctx.game_release.as_ref()) {
    Some(Compat::NoGame) => warnings.push(AddonWarning::new("noGame", &id, m.version.clone())),
    Some(Compat::OtherGame) => warnings.push(AddonWarning::new("otherGame", &id, m.games.clone())),
    Some(Compat::GameUnknown) => warnings.push(AddonWarning::new("gameUnknown", &id, m.games.clone())),
    _ => {}
  }
  let missing: Vec<String> = cat::parse_depends(&m.depends)
    .unwrap_or_default()
    .into_iter()
    .filter(|d| !installed.find(&d.id).is_some_and(|a| a.enabled && d.accepts(a.version().unwrap_or_default())))
    .map(|d| d.text)
    .collect();
  if !missing.is_empty() {
    warnings.push(AddonWarning::new("missingDependencies", &id, missing.join(", ")));
  }
  if m.has_plugin {
    warnings.push(AddonWarning::new("localPlugin", &id, m.plugin_name.clone()));
  }
  let catalog_version = catalog.and_then(|c| {
    let entry = c.index.find(&id)?;
    inst::recommended_version(&c.index, entry, None, ctx.engine_api, ctx.game_release.as_ref(), ctx.allow_beta).map(|v| v.v.clone())
  });
  if let Some(v) = &catalog_version {
    warnings.push(AddonWarning::new("inCatalog", &id, v.clone()));
  }
  if let Some(r) = &replaces {
    warnings.push(AddonWarning::new("replacesInstall", &id, format!("{} {}", r.source, r.version.clone().unwrap_or_default())));
  }
  Ok(LocalPlan {
    kind,
    path: path.to_string_lossy().into_owned(),
    root: match &probe {
      Probe::Zip { root } => root.clone(),
      Probe::Dir { .. } => String::new(),
    },
    id,
    version: m.version.clone(),
    type_name: m.type_name.clone(),
    files,
    unpacked_size,
    compat,
    has_plugin: m.has_plugin,
    replaces,
    catalog_version,
    warnings,
  })
}

/// Copies `from` into `to` (a new folder): files and folders, no `.git`, no marker of the launcher.
fn copy_folder(from: &Path, to: &Path) -> AResult<()> {
  let walker = walkdir::WalkDir::new(from).follow_links(false).into_iter().filter_entry(|e| e.depth() == 0 || e.file_name() != ".git");
  for entry in walker {
    let entry = entry.map_err(|e| package_error(from, e))?;
    let rel = entry.path().strip_prefix(from).map_err(|e| package_error(from, e))?;
    if entry.path_is_symlink() {
      return Err(package_error(from, format!("symbolic link '{}'", entry.path().display())));
    }
    if rel.as_os_str().is_empty() || (entry.depth() == 1 && entry.file_name() == MARKER_FILE) {
      continue;
    }
    let dest = to.join(rel);
    let io = |e: std::io::Error| AddonError::new(ERR_IO, format!("{} -> {}: {}", entry.path().display(), dest.display(), e));
    if entry.file_type().is_dir() {
      std::fs::create_dir_all(&dest).map_err(io)?;
    } else {
      if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
      }
      std::fs::copy(entry.path(), &dest).map_err(io)?;
    }
  }
  Ok(())
}

fn action_of(new: &str, old: Option<&str>) -> StepAction {
  match old {
    None => StepAction::Install,
    Some(old) => match cat::cmp_versions(new, old) {
      std::cmp::Ordering::Greater => StepAction::Update,
      std::cmp::Ordering::Less => StepAction::Downgrade,
      std::cmp::Ordering::Equal => StepAction::Reinstall,
    },
  }
}

/// Installs from a file or a folder ([`plan_local`] again first: the file may have changed since the dialog). The addon
/// is enabled. Blocking (unpacking, copying): the caller runs it off the async runtime, holding the lock of the
/// operations.
pub fn install_local(ctx: &AddonsContext, catalog: Option<&LoadedCatalog>, req: &LocalRequest, progress: ProgressFn<'_>) -> AResult<InstallReport> {
  let plan = plan_local(ctx, catalog, req.kind, &req.path)?;
  if req.expected_id.as_deref().is_some_and(|e| e != plan.id) {
    return Err(package_error(&req.path, format!("the addon is '{}' now, the dialog showed '{}'", plan.id, req.expected_id.clone().unwrap_or_default())));
  }
  if let Some(r) = &plan.replaces {
    if !req.replace {
      return Err(AddonError::new(ERR_LOCAL_EXISTS, format!("{}: installed ({} {})", plan.id, r.source, r.version.clone().unwrap_or_default())));
    }
  }
  let revoked: Vec<String> = catalog.map(|c| c.index.revoked_sha256.clone()).unwrap_or_default();
  let id = plan.id.clone();
  let event = |stage: &'static str, done: u64, total: u64| {
    progress(ProgressEvent { id: id.clone(), version: plan.version.clone(), stage, file: String::new(), done, total })
  };
  let mut warnings: Vec<AddonWarning> = plan.warnings.iter().filter(|w| w.code() == "missingDependencies").cloned().collect();
  // `set_enabled` warns of the missing dependencies again and of a local plugin waiting for the consent
  let enable = |warnings: &mut Vec<AddonWarning>| -> AResult<()> {
    let more = inst::set_enabled(ctx, &id, true, &revoked)?;
    warnings.extend(more.into_iter().filter(|w| w.code() != "missingDependencies"));
    Ok(())
  };
  let action = action_of(&plan.version, plan.replaces.as_ref().and_then(|r| r.version.as_deref()));

  if plan.kind == LocalKind::Link {
    event("install", 0, 1);
    let dir = PathBuf::from(&plan.path);
    let inside = inst::same_path(dir.parent().unwrap_or(&dir), &ctx.paths.addons_dir);
    // Inside addons\ the section of an unlisted folder gets its `path` from put_into_list — not when it replaces the
    // launcher's install: the listed section of the id would keep naming the retired addons\<id> (G7)
    let value = if inside && plan.replaces.is_none() { None } else { Some(link_path_value(ctx, &dir)?) };
    // G7: the launcher's install of the id goes first (confirmed above), so the section points to the folder
    let retired = match &plan.replaces {
      Some(_) => Some(inst::retire_install(ctx, &id, &REPLACEABLE)?),
      None => None,
    };
    let listed = match (&value, &retired) {
      (Some(value), _) => inst::put_into_list_with(ctx, &id, true, &revoked, &[(KEY_PATH, value.clone())]),
      // Inside addons\ under another folder name: `path` of that folder (put_into_list writes it)
      (None, Some(_)) => inst::put_into_list(ctx, &id, true, &revoked),
      (None, None) => Ok(()),
    };
    if let Err(e) = listed {
      if let Some(place) = &retired {
        inst::put_back_retired(ctx, &id, place);
      }
      return Err(e);
    }
    if let Some(place) = &retired {
      warnings.extend(inst::drop_retired(ctx, &id, place));
    }
    enable(&mut warnings)?;
    log::info!("addons: {} {} linked from {:?}", id, plan.version, dir);
    event("install", 1, 1);
    return Ok(InstallReport { done: vec![StepResult { id, version: plan.version, action }], warnings });
  }

  inst::check_space(ctx, plan.unpacked_size)?;
  let staging_root = ctx.paths.addons_dir.join(STAGING_DIR);
  let work = staging_root.join(format!("{}-{}", id, if plan.kind == LocalKind::Zip { SOURCE_ZIP } else { SOURCE_LOCAL }));
  let _ = std::fs::remove_dir_all(&work);
  std::fs::create_dir_all(&work).map_err(|e| AddonError::new(ERR_IO, format!("{}: {}", work.display(), e)))?;
  let result = stage_and_swap(ctx, &plan, req, &work, &event);
  if work.exists() {
    let _ = std::fs::remove_dir_all(&work);
  }
  inst::remove_dir_if_empty(&staging_root);
  warnings.extend(result?);
  inst::put_into_list(ctx, &id, true, &revoked)?;
  // A folder that replaced another install of the id is enabled too (its section kept `enabled`)
  enable(&mut warnings)?;
  log::info!("addons: {} {} installed from {} ({:?})", id, plan.version, plan.path, plan.kind);
  Ok(InstallReport { done: vec![StepResult { id, version: plan.version, action }], warnings })
}

fn stage_and_swap(ctx: &AddonsContext, plan: &LocalPlan, req: &LocalRequest, work: &Path, event: &dyn Fn(&'static str, u64, u64)) -> AResult<Vec<AddonWarning>> {
  let (addon_dir, source, assets) = match plan.kind {
    LocalKind::Zip => {
      event("extract", 0, 1);
      let name = req.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
      let unpacker = super::unpack::ServiceUnpacker::new(|_: &str, _: &str, _: usize, _: usize| {});
      // The bytes actually unpacked may not pass what the archive declares (the free space was checked for it)
      unpacker
        .extract_zip_capped(&plan.id, &name, &req.path, work, plan.unpacked_size)
        .map_err(|e| package_error(&req.path, e))?;
      let sha256 = crate::utils::hash::sha256_file(&req.path, None, None)
        .map_err(|e| AddonError::new(ERR_IO, format!("{}: {:#}", req.path.display(), e)))?
        .to_ascii_lowercase();
      let dir = work.join(plan.root.trim_end_matches('/'));
      (dir, SOURCE_ZIP, vec![inst::MarkerAsset { name, sha256 }])
    }
    _ => {
      event("extract", 0, 1);
      let dir = work.join("addon");
      std::fs::create_dir_all(&dir).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
      copy_folder(&req.path, &dir)?;
      (dir, SOURCE_LOCAL, Vec::new())
    }
  };
  // The unpacked copy is what goes in: its manifest must still be the one of the dialog (§8.3 step 4)
  let m = addon_slots::read_manifest_info(&addon_dir).map_err(|e| package_error(&req.path, e))?;
  if m.id != plan.id || m.version != plan.version {
    return Err(package_error(&req.path, format!("the package is {} {}, the dialog showed {} {}", m.id, m.version, plan.id, plan.version)));
  }
  let marker = Marker {
    schema: MARKER_SCHEMA,
    id: plan.id.clone(),
    source: source.to_string(),
    catalog: String::new(),
    catalog_url: String::new(),
    repo: String::new(),
    version: plan.version.clone(),
    installed_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    pinned: false,
    assets,
    files: inst::walk_files(&addon_dir),
    location: inst::marker_location(ctx, &plan.id),
  };
  let json = serde_json::to_vec_pretty(&marker).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  std::fs::write(addon_dir.join(MARKER_FILE), json).map_err(|e| AddonError::new(ERR_IO, e.to_string()))?;
  event("install", 0, 1);
  inst::swap_into_place_by(ctx, &plan.id, &addon_dir, &REPLACEABLE)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_root_of_an_archive() {
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(zip_root(&names(&["addon.ltx", "gamedata/x.ltx"])).unwrap(), "");
    assert_eq!(zip_root(&names(&["MyMod-main", "MyMod-main/addon.ltx", "MyMod-main/gamedata/x.ltx"])).unwrap(), "MyMod-main/");
    assert!(zip_root(&names(&["MyMod-main/addon.ltx", "other.txt"])).is_err());
    assert!(zip_root(&names(&["a/addon.ltx", "b/addon.ltx"])).is_err());
    assert!(zip_root(&names(&["a/b/addon.ltx"])).is_err());
  }
}
