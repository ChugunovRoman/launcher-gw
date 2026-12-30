use crate::consts::{
  ALIFE_DEFAULT_OBJECTS_PER_UPDATE, ALIFE_DEFAULT_POSITION_UPDATE_INTERVAL_MS, ALIFE_DEFAULT_PROCESS_TIME,
  ALIFE_DEFAULT_SWITCH_DISTANCE, ALIFE_KEY_OBJECTS_PER_UPDATE, ALIFE_KEY_POSITION_UPDATE_INTERVAL_MS, ALIFE_KEY_PROCESS_TIME,
  ALIFE_KEY_SWITCH_DISTANCE, ALIFE_MAX_OBJECTS_PER_UPDATE, ALIFE_MAX_POSITION_UPDATE_INTERVAL_MS, ALIFE_MAX_PROCESS_TIME,
  ALIFE_MAX_SWITCH_DISTANCE, ALIFE_MIN_OBJECTS_PER_UPDATE, ALIFE_MIN_POSITION_UPDATE_INTERVAL_MS, ALIFE_MIN_PROCESS_TIME,
  ALIFE_MIN_SWITCH_DISTANCE, BASE_DIR, CONFIG_NAME, CUSTOM_BIND_LTX, VERSIONS_DIR,
};
use crate::handlers::dto::ReleaseManifest;
use crate::logger::LogLevel;
use crate::utils::patch_markers::InstalledPatch;
use crate::utils::video::get_available_resolutions;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::path::BaseDirectory;
use tauri::Manager;
use uuid::Uuid;

/// Where a `Version` record came from (stage 9 A1). Old configs and indexes
/// have no such field and read as `Unknown`; saved installed versions are
/// migrated on load (`AppConfig::migrate_version_origins`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum VersionOrigin {
  /// From the release index / provider API (downloaded by the launcher).
  Catalog,
  /// The game the launcher sits in (install dir).
  Main,
  /// Added by the player from a local folder.
  Manual,
  /// Found by scanning the versions directory.
  Scan,
  #[default]
  #[serde(other)]
  Unknown,
}

/// Per-version stats kept by the launcher (stage 9 A3-A5). All times are
/// RFC3339 UTC strings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VersionStats {
  #[serde(default)]
  pub installed_at: Option<String>,
  #[serde(default)]
  pub last_launched_at: Option<String>,
  #[serde(default)]
  pub last_verify: Option<VerifyStat>,
}

/// Result of the last integrity check of a version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VerifyStat {
  #[serde(default)]
  pub at: String,
  #[serde(default)]
  pub ok: bool,
  #[serde(default)]
  pub total: u32,
  #[serde(default)]
  pub broken: u32,
  #[serde(default)]
  pub missing: u32,
}

/// Current UTC time as an RFC3339 string (seconds precision).
pub fn now_rfc3339() -> String {
  chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Version {
  #[serde(default)]
  pub id: u32,
  #[serde(default)]
  pub name: String,
  #[serde(default)]
  pub path: String,
  #[serde(default)]
  pub installed_path: String,
  pub engine_path: Option<String>,
  pub fsgame_path: Option<String>,
  pub userltx_path: Option<String>,
  #[serde(default)]
  pub exe_path: Option<String>,
  #[serde(default)]
  pub download_path: String,
  #[serde(default)]
  pub installed_updates: Vec<InstalledPatch>,
  #[serde(default)]
  pub is_local: bool,

  // Engine of this version (plans/launcher/engine-distribution-fixes-plan.md
  // §1.3). What is actually installed lives on disk in
  // `<engine_dir>/.gw_engine.json` (`utils::engine::EngineDirState`).
  /// Edition chosen by the player (`release`/`debug`/`mixed`/`mastergold`),
  /// written only after its engine was downloaded successfully.
  /// None = default (`release`).
  #[serde(default)]
  pub engine_edition: Option<String>,
  /// Target engine version (xray-16 release tag): the main manifest pin, then
  /// the pin of the last installed patch. Written BEFORE the download, so a
  /// failed download shows up as "engine needs an update".
  #[serde(default)]
  pub engine_pin: Option<String>,

  pub manifest: Option<ReleaseManifest>,

  /// Where this record came from (stage 9 A1).
  #[serde(default, deserialize_with = "de_or_default")]
  pub origin: VersionOrigin,
  /// Release date from the index (RFC3339), when known (stage 9 A2).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionProgress {
  #[serde(default)]
  pub repair: bool,
  /// Top-level names ready for their final move. Saved before the first
  /// rename so a restart can finish publication without touching the network.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub publishing: Option<Vec<String>>,
  #[serde(default)]
  pub id: u32,
  #[serde(default)]
  pub name: String,
  #[serde(default)]
  pub path: String,
  #[serde(default)]
  pub installed_path: String,
  #[serde(default)]
  pub download_path: String,
  #[serde(default)]
  pub files: HashMap<String, FileProgress>,
  #[serde(default)]
  pub is_downloaded: bool,
  #[serde(default)]
  pub downloaded_files_cnt: u32,
  #[serde(default)]
  pub total_file_count: u32,

  pub manifest: Option<ReleaseManifest>,
  /// Engine to install after the game files (fresh download of a release
  /// with an engine pin). None = no engine stage (legacy release, repair).
  #[serde(default)]
  pub engine: Option<crate::handlers::dto::EngineInstallRequest>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionProgressUpload {
  #[serde(default)]
  pub manifest_id: Option<String>,
  #[serde(default)]
  pub provider_id: Option<String>,
  /// Only resume an upload with the snapshot of the original manifest.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub snapshot_id: Option<String>,
  #[serde(default)]
  pub name: String,
  #[serde(default)]
  pub path: String,
  #[serde(default)]
  pub tag_name: String,
  #[serde(default)]
  pub project_id: String,
  #[serde(default)]
  pub release_id: String,
  #[serde(default)]
  pub upload_url: String,
  #[serde(default)]
  pub manifest_uploaded: bool,
  #[serde(default)]
  pub tag_created: bool,
  #[serde(default)]
  pub release_created: bool,
  #[serde(default)]
  pub uploaded_files: Vec<String>,
  #[serde(default)]
  pub total_files: u32,
  #[serde(default)]
  pub is_completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileProgress {
  pub id: String,
  pub download_link: String,
  pub name: String,
  pub is_downloaded: bool,
  /// Semantics: "post-processed" — true after unzip OR after a raw file was
  /// copied into the install dir. Kept the historic name for config compat.
  pub is_unpacked: bool,
  pub size: u64,
  pub total_size: u64,
  /// Expected SHA-256 (manifest v2); None for old manifests → size-only check.
  #[serde(default)]
  pub sha256: Option<String>,
  #[serde(default)]
  pub kind: crate::handlers::dto::ManifestFileKind,
  #[serde(default)]
  pub target: Option<String>,
  /// A repair must never unpack the entire source ZIP over a patched install.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub repair_entries: Option<Vec<String>>,
  /// Per-file network retry counter (persists across launcher restarts).
  #[serde(default)]
  pub net_retries: u32,
  /// Per-file size/hash mismatch retry counter.
  #[serde(default)]
  pub verify_retries: u32,
  /// Terminal error code (FILE_ERR_*) once retries are exhausted.
  #[serde(default)]
  pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub enum LangType {
  #[default]
  Rus = 0,
  Eng,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub enum RenderType {
  #[default]
  RendererR2 = 0,
  RendererR25,
  RendererR3,
  RendererR4,
  RendererRgl,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub enum ScopeType {
  #[default]
  Scopes2dStatic = 0,
  Scopes3d,
  Scopes2dRenderTarget,
}

/// Deserialize a value that may be unknown to THIS launcher build (e.g. the
/// user downgraded after a new enum variant was added, or hand-edited the
/// file).  Falling back to the type default keeps the rest of the config —
/// a hard error here made `load_or_create` back up and reset EVERYTHING,
/// losing installed versions, tokens and download progress.
fn de_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
  D: serde::Deserializer<'de>,
  T: serde::de::DeserializeOwned + Default,
{
  let value = serde_json::Value::deserialize(deserializer)?;
  Ok(serde_json::from_value::<T>(value).unwrap_or_default())
}

fn default_true() -> bool {
  true
}

/// `addon_sources` entry by entry (11-catalog-distribution.md §14 "K10", decision 61/2): an entry this build cannot
/// read (a field of a wrong type, no `id` or `url`, not an object) is left out with an error in the log instead of
/// emptying the whole list. [`salvage_addon_sources`] keeps such entries raw before the config is read.
fn de_addon_sources<'de, D>(deserializer: D) -> Result<Vec<AddonSource>, D::Error>
where
  D: serde::Deserializer<'de>,
{
  let value = Value::deserialize(deserializer)?;
  Ok(split_addon_sources(value).0)
}

/// The entries of `addon_sources` that read, and the raw ones that do not (logged with their content). Not a list —
/// the whole value is one broken entry; `null` — none.
pub fn split_addon_sources(value: Value) -> (Vec<AddonSource>, Vec<Value>) {
  let items = match value {
    Value::Null => return (Vec::new(), Vec::new()),
    Value::Array(items) => items,
    other => {
      log::error!("config: addon_sources is not a list, kept aside: {}", other);
      return (Vec::new(), vec![other]);
    }
  };
  let mut good = Vec::new();
  let mut broken = Vec::new();
  for (n, item) in items.into_iter().enumerate() {
    match serde_json::from_value::<AddonSource>(item.clone()) {
      Ok(source) => good.push(source),
      Err(e) => {
        log::error!("config: addon_sources[{}] is not read ({}), kept aside: {}", n, e, item);
        broken.push(item);
      }
    }
  }
  (good, broken)
}

/// Moves the entries of `addon_sources` this build cannot read to `addon_sources_broken` of the raw config (decision
/// 61/2): they are kept as they were — a save does not lose them, the tab "Sources" shows them with their error, the
/// player removes them there (or fixes the file). The same entry is kept once.
pub fn salvage_addon_sources(map: &mut serde_json::Map<String, Value>) {
  // `addon_sources_broken` edited by hand into a non-list: kept as its first entry (else `de_or_default` would drop
  // it and the next save would lose it), also when `addon_sources` itself reads
  if let Some(kept) = map.get_mut("addon_sources_broken") {
    if kept.is_null() {
      *kept = Value::Array(Vec::new());
    } else if !kept.is_array() {
      *kept = Value::Array(vec![kept.take()]);
    }
  }
  let Some(value) = map.remove("addon_sources") else { return };
  let (good, broken) = split_addon_sources(value);
  map.insert("addon_sources".to_string(), serde_json::to_value(good).unwrap_or_else(|_| Value::Array(Vec::new())));
  if broken.is_empty() {
    return;
  }
  let kept = map.entry("addon_sources_broken".to_string()).or_insert_with(|| Value::Array(Vec::new()));
  if let Value::Array(list) = kept {
    for entry in broken {
      if !list.contains(&entry) {
        list.push(entry);
      }
    }
  }
}

/// The launcher's default FPS cap. The engine's own default is 501 (uncapped).
fn default_rs_fps_limit() -> u32 {
  120
}

fn default_alife_objects_per_update() -> u32 {
  ALIFE_DEFAULT_OBJECTS_PER_UPDATE
}

fn default_alife_position_update_interval_ms() -> u32 {
  ALIFE_DEFAULT_POSITION_UPDATE_INTERVAL_MS
}

fn default_alife_process_time() -> i32 {
  ALIFE_DEFAULT_PROCESS_TIME
}

fn default_alife_switch_distance() -> f32 {
  ALIFE_DEFAULT_SWITCH_DISTANCE
}

/// A named copy of the run params saved by the player (stage 9 A13).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunPreset {
  pub name: String,
  #[serde(default)]
  pub params: RunParams,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunParams {
  #[serde(default)]
  pub cmd_params: String,
  #[serde(default)]
  pub check_spawner: bool,
  #[serde(default)]
  pub check_wait_press_any_key: bool,
  #[serde(default)]
  pub check_without_cache: bool,
  #[serde(default)]
  pub check_vsync: bool,
  // FPS cap for the rs_fps_limit cvar. 501 = no limit: the engine rejects
  // values outside [30, 501] and treats 501 as its own uncapped default.
  #[serde(default = "default_rs_fps_limit")]
  pub rs_fps_limit: u32,
  #[serde(default)]
  pub check_no_staging: bool,
  #[serde(default)]
  pub windowed_mode: bool,
  #[serde(default)]
  pub ui_debug: bool,
  #[serde(default)]
  pub checks: bool,
  #[serde(default)]
  pub debug_spawn: bool,
  #[serde(default)]
  pub vid_mode: String,
  #[serde(default, deserialize_with = "de_or_default")]
  pub render: RenderType,
  #[serde(default, deserialize_with = "de_or_default")]
  pub lang: LangType,
  #[serde(default)]
  pub fov: f64,
  #[serde(default)]
  pub hud_fov: f64,
  #[serde(default)]
  pub god_mode: bool,
  #[serde(default)]
  pub unlimited_ammo: bool,
  #[serde(default)]
  pub show_fps: bool,
  #[serde(default)]
  pub show_ids: bool,
  #[serde(default)]
  pub font_legacy: bool,
  #[serde(default, deserialize_with = "de_or_default")]
  pub scope_type: ScopeType,
  #[serde(default)]
  pub selected_preset_id: String,
  #[serde(default = "default_true")]
  pub apply_preset_on_launch: bool,
  // User-editable A-Life overrides, applied on top of the preset into alife.ltx.
  #[serde(default = "default_alife_objects_per_update")]
  pub alife_objects_per_update: u32,
  #[serde(default = "default_alife_position_update_interval_ms")]
  pub alife_position_update_interval_ms: u32,
  #[serde(default = "default_alife_process_time")]
  pub alife_process_time: i32,
  #[serde(default = "default_alife_switch_distance")]
  pub alife_switch_distance: f32,
  // Configs saved before the overrides existed (or never explicitly saved)
  // keep the preset-only behavior in alife.ltx: until this flag is set, the
  // alife values above are NOT written, so the preset stays effective.
  #[serde(default)]
  pub alife_overrides_initialized: bool,
}

impl Default for RunParams {
  fn default() -> Self {
    Self {
      cmd_params: "".to_string(),
      check_spawner: false,
      check_wait_press_any_key: true,
      check_without_cache: false,
      check_vsync: true,
      rs_fps_limit: default_rs_fps_limit(),
      check_no_staging: false,
      windowed_mode: true,
      ui_debug: false,
      checks: false,
      debug_spawn: false,
      vid_mode: "800x600 (60Hz)".to_string(),
      render: RenderType::RendererR4,
      lang: LangType::Rus,
      fov: 82.0,
      hud_fov: 0.6,
      god_mode: false,
      unlimited_ammo: false,
      show_fps: false,
      show_ids: false,
      font_legacy: false,
      scope_type: ScopeType::Scopes2dRenderTarget,
      selected_preset_id: String::new(),
      apply_preset_on_launch: true,
      alife_objects_per_update: ALIFE_DEFAULT_OBJECTS_PER_UPDATE,
      alife_position_update_interval_ms: ALIFE_DEFAULT_POSITION_UPDATE_INTERVAL_MS,
      alife_process_time: ALIFE_DEFAULT_PROCESS_TIME,
      alife_switch_distance: ALIFE_DEFAULT_SWITCH_DISTANCE,
      alife_overrides_initialized: false,
    }
  }
}

impl RunParams {
  /// (ltx key, formatted value) pairs written into the [alife] section on top
  /// of the preset. Values are clamped to the UI ranges (guards against
  /// hand-edited config.json). Formatting is kept in one place: integers
  /// as-is, `switch_distance` without a trailing ".0" — the engine writes
  /// plain "250".
  pub fn alife_pairs(&self) -> [(&'static str, String); 4] {
    [
      (
        ALIFE_KEY_OBJECTS_PER_UPDATE,
        self
          .alife_objects_per_update
          .clamp(ALIFE_MIN_OBJECTS_PER_UPDATE, ALIFE_MAX_OBJECTS_PER_UPDATE)
          .to_string(),
      ),
      (
        ALIFE_KEY_POSITION_UPDATE_INTERVAL_MS,
        self
          .alife_position_update_interval_ms
          .clamp(ALIFE_MIN_POSITION_UPDATE_INTERVAL_MS, ALIFE_MAX_POSITION_UPDATE_INTERVAL_MS)
          .to_string(),
      ),
      (
        ALIFE_KEY_PROCESS_TIME,
        self
          .alife_process_time
          .clamp(ALIFE_MIN_PROCESS_TIME, ALIFE_MAX_PROCESS_TIME)
          .to_string(),
      ),
      (
        ALIFE_KEY_SWITCH_DISTANCE,
        self
          .alife_switch_distance
          .clamp(ALIFE_MIN_SWITCH_DISTANCE, ALIFE_MAX_SWITCH_DISTANCE)
          .to_string(),
      ),
    ]
  }
}

/// A third-party addon catalog the player added (plans/addons_api_support/
/// 11-catalog-distribution.md §7.2, stage K10): `index.json` at `url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddonSource {
  /// `source.id` of its index (`[a-z0-9-]{1,64}`); the markers of the
  /// addons installed from it name it.
  pub id: String,
  /// The address of its `index.json` (HTTPS).
  pub url: String,
  /// Off: its addons are not shown and not updated (reversible, §7.3).
  #[serde(default = "default_true")]
  pub enabled: bool,
  /// The place among the third-party sources (the official one is first).
  #[serde(default)]
  pub order: u32,
  #[serde(default)]
  pub added_at: String,
  /// `source.name` of the index the last time it was read (language -> text).
  #[serde(default)]
  pub name_cache: std::collections::BTreeMap<String, String>,
}

/// How the addon of the workshop is published (plans/addon_workshop/plan.md D1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkshopMode {
  /// No repo yet.
  #[default]
  None,
  /// The official catalog: the request, then the repo the bot creates (`Global-War-Addons/<id>`).
  Official,
  /// A repo of the author's own GitHub account, made by the launcher.
  Own,
  /// An existing repo the author linked.
  Existing,
}

/// One addon of the workshop (plans/addon_workshop/impl.md §1). The folder is the source of truth: the name, the
/// version and the type are read from its `addon.ltx`, the card from `catalog/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopEntry {
  /// The folder of the addon.
  pub path: String,
  /// The id when the addon was added.
  pub id: String,
  #[serde(default, deserialize_with = "de_or_default")]
  pub mode: WorkshopMode,
  /// `owner/name` of the repo.
  #[serde(default)]
  pub repo: Option<String>,
  /// The number of the "new addon" request in the index of the official catalog.
  #[serde(default)]
  pub issue: Option<u64>,
  /// The version of the built-in template the service files come from.
  #[serde(default)]
  pub template_version: Option<u32>,
  /// "Own GitHub": `owner/index` of the author's own catalog.
  #[serde(default)]
  pub own_index_repo: Option<String>,
}

/// The workshop of the author ("Мастерская", plans/addon_workshop).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopConfig {
  /// The folder of the addons (new addons are created in it).
  #[serde(default)]
  pub root: Option<String>,
  #[serde(default, deserialize_with = "de_workshop_entries")]
  pub addons: Vec<WorkshopEntry>,
}

/// `workshop.addons` entry by entry: one entry this build cannot read (no `path` or `id`, a wrong type) is left out
/// with an error in the log instead of emptying the whole list (and the next save erasing it).
fn de_workshop_entries<'de, D>(deserializer: D) -> Result<Vec<WorkshopEntry>, D::Error>
where
  D: serde::Deserializer<'de>,
{
  let items = match Value::deserialize(deserializer)? {
    Value::Array(items) => items,
    Value::Null => return Ok(Vec::new()),
    other => {
      log::error!("config: workshop.addons is not a list, dropped: {}", other);
      return Ok(Vec::new());
    }
  };
  Ok(
    items
      .into_iter()
      .filter_map(|item| match serde_json::from_value::<WorkshopEntry>(item.clone()) {
        Ok(entry) => Some(entry),
        Err(e) => {
          log::error!("config: a workshop entry is not read ({}), dropped: {}", e, item);
          None
        }
      })
      .collect(),
  )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
  /// Legacy field kept only to read old configs; forced to -1 on load.
  /// The live game process is tracked via `tracked_game`. Remove in 1-2 releases.
  #[serde(default)]
  pub latest_pid: i64,
  #[serde(default)]
  pub first_run: bool,
  #[serde(default)]
  pub install_path: String,
  #[serde(default)]
  pub default_installed_path: String,
  #[serde(default)]
  pub default_download_path: String,
  #[serde(default)]
  pub client_uuid: String,
  #[serde(default)]
  pub vid_modes: Vec<String>,
  #[serde(default)]
  pub vid_mode_latest: String,
  #[serde(default)]
  pub log_level: LogLevel,
  #[serde(default)]
  pub lang: String,
  #[serde(default)]
  pub run_params: RunParams,

  #[serde(default)]
  pub selected_provider_id: Option<String>,
  #[serde(default)]
  pub selected_version: Option<String>,
  #[serde(default)]
  pub selected_profile: Option<String>,
  /// None = legacy configs: apply iff `selected_profile` is Some.
  #[serde(default)]
  pub apply_key_profile: Option<bool>,
  #[serde(default)]
  pub installed_versions: HashMap<String, Version>,
  #[serde(default)]
  pub progress_download: HashMap<String, VersionProgress>,
  #[serde(default)]
  pub progress_upload: Option<VersionProgressUpload>,

  #[serde(default)]
  pub pack_source_dir: String,
  #[serde(default)]
  pub pack_target_dir: String,
  #[serde(default)]
  pub unpack_source_dir: String,
  #[serde(default)]
  pub unpack_target_dir: String,

  #[serde(default)]
  pub patch_source_dir: String,
  #[serde(default)]
  pub patch_upload_dir: String,
  /// User-customizable glob patterns for files to exclude when collecting a patch.
  /// Empty = frontend will supply defaults from DEFAULT_EXCLUDE_PATTERNS constant.
  #[serde(default)]
  pub patch_exclude_patterns: Vec<String>,

  #[serde(default)]
  pub versions: Vec<Version>,

  /// The provider id that `versions` was loaded from.  Used by the frontend
  /// to decide whether the cached versions are still valid after a provider
  /// switch (C7: one slot for all providers).
  #[serde(default)]
  pub versions_provider_id: Option<String>,

  #[serde(default)]
  pub choosed_version_path: Option<String>,

  #[serde(default)]
  pub tokens: HashMap<String, String>,

  /// ETag of the launcher background image (bg.jpg) served to the player.
  /// Compared with `index.launcher.bg_etag` — if they match the bg is read
  /// from disk with zero network requests.
  #[serde(default)]
  pub bg_etag: Option<String>,
  #[serde(default)]
  pub hide_max_perf_preset_warning: bool,

  /// Game process tracked by the launcher (pid + start_time + exe), restored
  /// on startup so "In game" survives a launcher restart while the game runs.
  #[serde(default)]
  pub tracked_game: Option<crate::service::game_tracker::TrackedGame>,

  /// Author name remembered from the last faction editor settings bundle
  /// export/save, offered as the default for the next one.
  #[serde(default)]
  pub faction_bundle_author: Option<String>,

  /// Game version the "Faction editor" screen reads settings from and applies
  /// them to. Deliberately independent of `selected_version` (the version to
  /// launch): a player can edit one install while playing another.
  #[serde(default)]
  pub faction_settings_version: Option<String>,

  /// Addon catalog (plans/addons_api_support/11-catalog-distribution.md §8.9):
  /// offer pre-release versions of addons ("Показывать бета-версии").
  #[serde(default)]
  pub addons_show_beta: bool,
  /// LRU limit of the cache of downloaded addon archives, MB (§8.1).
  /// None = the default (`addon_install::DEFAULT_CACHE_LIMIT_MB`).
  #[serde(default)]
  pub addons_cache_limit_mb: Option<u64>,
  /// `gw_merge` of the prediction of the merge of conflicting addon files
  /// (stage K7); None = beside the engine (`<engine bin>\gw_merge.exe`).
  #[serde(default)]
  pub addons_gw_merge_path: Option<String>,
  /// Third-party addon catalogs (11 §7.2, stage K10), global for every
  /// install. The official one is built in and never stored here.
  /// Read entry by entry: an entry that does not read is left out, not the list ([`de_addon_sources`]).
  #[serde(default, deserialize_with = "de_addon_sources")]
  pub addon_sources: Vec<AddonSource>,
  /// The entries of `addon_sources` this build could not read, raw (decision 61/2, [`salvage_addon_sources`]): kept
  /// so a save does not lose them; the tab "Sources" shows them with their error and removes them.
  #[serde(default, deserialize_with = "de_or_default", skip_serializing_if = "Vec::is_empty")]
  pub addon_sources_broken: Vec<Value>,

  /// Per-version stats keyed by the version name (stage 9 A3-A5): install
  /// date, last launch, last integrity check.
  #[serde(default, deserialize_with = "de_or_default")]
  pub version_stats: HashMap<String, VersionStats>,
  /// "Don't remind until the next patch" of the startup check (stage 9 A8):
  /// version -> signature of the patch set the player snoozed.
  #[serde(default, deserialize_with = "de_or_default")]
  pub startup_snooze: HashMap<String, String>,
  /// Ids of the project news the player has seen (stage 9 §1.2: the "new" badge). Bounded, newest last.
  #[serde(default, deserialize_with = "de_or_default")]
  pub news_seen: Vec<String>,
  /// The player's own presets of the run params page (stage 9 A13), in the order they were saved.
  #[serde(default, deserialize_with = "de_or_default")]
  pub run_presets: Vec<RunPreset>,
  /// Scale of the launcher UI (the webview zoom: every element and the text), `UI_SCALE_MIN..=UI_SCALE_MAX`.
  #[serde(default = "default_ui_scale", deserialize_with = "de_ui_scale")]
  pub ui_scale: f64,
  /// Game folders the player removed from the launcher keeping the files: the scan of `default_installed_path` skips
  /// them, adding the folder by hand again takes it off the list.
  #[serde(default, deserialize_with = "de_or_default")]
  pub hidden_version_paths: Vec<String>,
  /// The workshop of the author (plans/addon_workshop/impl.md §1): the folder of the addons and the list.
  #[serde(default, deserialize_with = "de_or_default")]
  pub workshop: WorkshopConfig,

  // SKIPED PROPS
  #[serde(skip)]
  pub path: String,
}

impl Default for AppConfig {
  fn default() -> Self {
    let install_path = Self::get_path();
    let modes = get_available_resolutions().unwrap_or_else(|_| vec!["800x600 (60Hz)".to_string()]);
    let max_mode = modes.first().cloned().unwrap_or_else(|| "800x600 (60Hz)".to_string());

    let mut run_params = RunParams::default();
    run_params.vid_mode = max_mode.clone();

    Self {
      latest_pid: -1,
      first_run: true,
      install_path: install_path.clone(),
      default_installed_path: Path::new(&install_path).join(VERSIONS_DIR).to_string_lossy().to_string(),
      default_download_path: Path::new(&install_path).join(VERSIONS_DIR).to_string_lossy().to_string(),
      client_uuid: Uuid::new_v4().to_string(),
      vid_modes: modes,
      vid_mode_latest: max_mode,
      log_level: LogLevel::Debug,
      lang: "ru".to_string(),
      run_params,
      path: "".to_string(),
      pack_source_dir: "".to_string(),
      pack_target_dir: "".to_string(),
      unpack_source_dir: "".to_string(),
      unpack_target_dir: "".to_string(),
      patch_source_dir: "".to_string(),
      patch_upload_dir: "".to_string(),
      patch_exclude_patterns: vec![],
      installed_versions: HashMap::new(),
      selected_provider_id: None,
      selected_version: None,
      selected_profile: Some(CUSTOM_BIND_LTX.to_owned()),
      apply_key_profile: Some(true),
      versions: vec![],
      versions_provider_id: None,
      progress_download: HashMap::new(),
      tokens: HashMap::new(),
      bg_etag: None,
      hide_max_perf_preset_warning: false,
      tracked_game: None,
      progress_upload: None,
      choosed_version_path: None,
      faction_bundle_author: None,
      faction_settings_version: None,
      addons_show_beta: false,
      addons_cache_limit_mb: None,
      addons_gw_merge_path: None,
      addon_sources: Vec::new(),
      addon_sources_broken: Vec::new(),
      version_stats: HashMap::new(),
      startup_snooze: HashMap::new(),
      news_seen: Vec::new(),
      run_presets: Vec::new(),
      ui_scale: default_ui_scale(),
      hidden_version_paths: Vec::new(),
      workshop: WorkshopConfig::default(),
    }
  }
}

/// Range of `AppConfig::ui_scale`.
pub const UI_SCALE_MIN: f64 = 0.5;
pub const UI_SCALE_MAX: f64 = 1.5;

fn default_ui_scale() -> f64 {
  1.0
}

/// A stored or requested UI scale brought into range and rounded to 1 %; what is not a finite number is 1.0.
pub fn clamp_ui_scale(v: f64) -> f64 {
  if !v.is_finite() {
    return default_ui_scale();
  }
  (v.clamp(UI_SCALE_MIN, UI_SCALE_MAX) * 100.0).round() / 100.0
}

/// A broken `ui_scale` (not a number, out of range) never fails the whole config.
fn de_ui_scale<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
  let v = Value::deserialize(d)?;
  Ok(v.as_f64().map(clamp_ui_scale).unwrap_or_else(default_ui_scale))
}

impl AppConfig {
  pub fn should_apply_key_profile(&self) -> bool {
    self.apply_key_profile.unwrap_or(self.selected_profile.is_some())
  }

  /// Key in `installed_versions` of the version known as `name`: the map key
  /// itself, else the entry whose `name`, `path` or `installed_path` matches.
  /// HashMap iteration order is arbitrary, so several matches resolve to the
  /// smallest key — the same entry every time.
  pub fn installed_key(&self, name: &str) -> Option<String> {
    if self.installed_versions.contains_key(name) {
      return Some(name.to_string());
    }
    self
      .installed_versions
      .iter()
      .filter(|(_, v)| v.name == name || v.path == name || v.installed_path == name)
      .map(|(k, _)| k)
      .min()
      .cloned()
  }

  /// Installed version known as `name` (see `installed_key`).
  pub fn installed_version(&self, name: &str) -> Option<&Version> {
    self.installed_key(name).and_then(|k| self.installed_versions.get(&k))
  }

  /// Mutable installed version known as `name` (see `installed_key`).
  pub fn installed_version_mut(&mut self, name: &str) -> Option<&mut Version> {
    let key = self.installed_key(name)?;
    self.installed_versions.get_mut(&key)
  }

  /// Stats of the version `name`, created empty when missing (stage 9 A3-A5).
  pub fn stats_mut(&mut self, name: &str) -> &mut VersionStats {
    self.version_stats.entry(name.to_string()).or_default()
  }

  /// Stage 9 A1 migration: saved installed versions written before `origin`
  /// existed read as `Unknown`. One with a manifest came from the catalog,
  /// the others were added by hand (the main version is detected at runtime).
  /// Returns true when something changed.
  pub fn migrate_version_origins(&mut self) -> bool {
    let mut changed = false;
    for v in self.installed_versions.values_mut() {
      if v.origin == VersionOrigin::Unknown {
        v.origin = if v.manifest.is_some() { VersionOrigin::Catalog } else { VersionOrigin::Manual };
        changed = true;
      }
    }
    changed
  }

  /// Загружает конфиг из файла. Если файла нет — создаёт новый с first_run = true.
  pub fn load_or_create(app_handle: &tauri::AppHandle) -> Result<Self> {
    let config_dir = app_handle
      .path()
      .resolve(BASE_DIR, BaseDirectory::AppConfig)
      .context("Failed to resolve config directory")?
      .parent()
      .context("Resolved config directory path has no parent")?
      .to_path_buf();

    fs::create_dir_all(&config_dir).context("Failed to create config directory")?;

    let config_path = config_dir.join(CONFIG_NAME);
    let path = config_path
      .to_str()
      .ok_or_else(|| anyhow::anyhow!("Invalid UTF-8 in config path"))?
      .to_string();

    if !config_path.exists() {
      let mut config = AppConfig::default();
      config.first_run = true;
      config.install_path = Self::get_path();
      config.path = path;
      config.save()?;
      return Ok(config);
    }

    let content = match fs::read_to_string(&config_path) {
      Ok(c) => c,
      Err(e) => {
        // Do not overwrite a potentially good file we cannot read (permissions, lock).
        log::error!("Cannot read {} file: {:?}", CONFIG_NAME, e);
        bail!("Cannot read {}: {}. Fix permissions or restore a backup.", CONFIG_NAME, e);
      }
    };
    let mut json_value: Value = match serde_json::from_str(&content) {
      Ok(c) => c,
      Err(e) => {
        let bak_path = config_dir.join(format!("{}.bak.{}", CONFIG_NAME, chrono::Local::now().format("%Y%m%d-%H%M%S")));
        if let Err(copy_err) = fs::copy(&config_path, &bak_path) {
          log::error!(
            "Cannot parse {} ({:?}) and failed to backup to {:?}: {}",
            CONFIG_NAME,
            e,
            bak_path,
            copy_err
          );
          bail!("Cannot parse {}: {}. Backup also failed: {}", CONFIG_NAME, e, copy_err);
        }
        log::error!(
          "Cannot parse {} ({:?}); backed up to {:?} and creating a fresh default",
          CONFIG_NAME,
          e,
          bak_path
        );
        let mut config = AppConfig::default();
        config.first_run = true;
        config.install_path = Self::get_path();
        config.path = path;
        config.save()?;
        return Ok(config);
      }
    };

    let mut default = AppConfig::default();
    let default_value: Value = match serde_json::to_value(&default) {
      Ok(c) => c,
      Err(e) => {
        // Serialization of defaults must not wipe disk config.
        log::error!("Failed to serialize default config: {:?}", e);
        bail!("Failed to serialize default config: {}", e);
      }
    };

    let loaded_map = match &mut json_value {
      Value::Object(m) => m,
      _ => bail!("config.json root must be a JSON object"),
    };

    let default_map = match &default_value {
      Value::Object(m) => m,
      _ => unreachable!(),
    };

    // Merge all fields except run_params
    for (key, value) in default_map {
      if key == "run_params" {
        continue;
      }
      loaded_map.entry(key.clone()).or_insert_with(|| value.clone());
    }

    // Handle run_params merge
    if let Some(default_run_params) = default_map.get("run_params") {
      let entry = loaded_map.entry("run_params".to_string()).or_insert_with(|| default_run_params.clone());

      match entry {
        Value::Object(loaded_rp) => {
          if let Value::Object(default_rp) = default_run_params {
            for (k, v) in default_rp {
              loaded_rp.entry(k.clone()).or_insert_with(|| v.clone());
            }
          }
        }
        _ => {
          *entry = default_run_params.clone();
        }
      }
    }

    // Migrate installed_updates from Vec<String> to Vec<InstalledPatch>.
    // Old config: "installed_updates": ["0.5.5-patch1"]
    // New config:  "installed_updates": [{"name":"0.5.5-patch1", ...}]
    if let Some(versions) = json_value.get_mut("installed_versions").and_then(|v| v.as_object_mut()) {
      for (_, ver) in versions.iter_mut() {
        if let Some(updates) = ver.get_mut("installed_updates").and_then(|u| u.as_array_mut()) {
          for entry in updates.iter_mut() {
            if entry.is_string() {
              let name = entry.as_str().unwrap_or_default().to_string();
              *entry = serde_json::json!({"name": name});
            }
          }
        }
      }
    }

    // An entry of addon_sources this build cannot read is kept aside raw, the others stay (decision 61/2)
    if let Value::Object(map) = &mut json_value {
      salvage_addon_sources(map);
    }

    let mut config = match serde_json::from_value::<AppConfig>(json_value.clone()) {
      Ok(cfg) => cfg,
      Err(e) => {
        let bak_path = config_dir.join(format!("{}.bak.{}", CONFIG_NAME, chrono::Local::now().format("%Y%m%d-%H%M%S")));
        if let Err(copy_err) = fs::copy(&config_path, &bak_path) {
          log::error!("Failed to parse config.json ({}); backup to {:?} also failed: {}", e, bak_path, copy_err);
          bail!("Failed to parse config.json (outdated schema?): {}. Backup failed: {}", e, copy_err);
        }
        log::error!("Failed to parse config.json (outdated schema?): {}; backed up to {:?}", e, bak_path);

        let preserved_uuid = if let Value::Object(map) = &json_value {
          match map.get("client_uuid") {
            Some(Value::String(uuid_str)) => uuid_str.clone(),
            _ => Uuid::new_v4().to_string(),
          }
        } else {
          Uuid::new_v4().to_string()
        };

        default.first_run = false;
        default.client_uuid = preserved_uuid;
        default.install_path = Self::get_path();
        default.path = path.clone();
        default.save().context("Failed to save fallback config")?;
        default
      }
    };

    config.first_run = false;
    config.install_path = Self::get_path();
    config.path = path;

    // Refresh available resolutions on every startup — the user may have
    // switched monitors or changed display settings since the last run.
    match get_available_resolutions() {
      Ok(modes) if !modes.is_empty() => {
        // Keep the user's saved resolutions if they are still available.
        // Both values must be reconciled: `run_params.vid_mode` is the one
        // actually written to the game config on launch, so leaving it pointing
        // at a resolution the new monitor does not support made the game start
        // with an invalid mode (or the settings list show a value it does not
        // contain).
        reconcile_vid_modes(&modes, &mut config.vid_mode_latest, &mut config.run_params.vid_mode);
        config.vid_modes = modes;
      }
      probe => {
        // Keep the existing list if the resolution probe fails, but never leave
        // the resolution empty: an empty `run_params.vid_mode` is written to
        // user.ltx as a bare `vid_mode` line and the game starts in 0x0 mode.
        match probe {
          Err(e) => log::warn!("get_available_resolutions failed, keeping saved list: {}", e),
          Ok(_) => log::warn!("get_available_resolutions returned no modes, keeping saved list"),
        }
        fill_empty_vid_modes(&config.vid_modes, &mut config.vid_mode_latest, &mut config.run_params.vid_mode);
      }
    }

    // Migration: latest_pid was a bare pid that Windows pid reuse turned into
    // false "In game" state. It is no longer read anywhere; reset stale values.
    if config.latest_pid != -1 {
      log::info!("Migration: dropping legacy latest_pid {} (superseded by tracked_game)", config.latest_pid);
      config.latest_pid = -1;
    }

    // Stage 9 A1: saved installed versions get their origin.
    if config.migrate_version_origins() {
      log::info!("Migration: set the origin of installed versions");
    }

    // Sanitize: drop a progress_upload that was left as an empty object `{}`
    // (e.g. from a manual reset or an old config). An empty name means it is not
    // a real in-progress upload, so treating it as `None` keeps the UI clean.
    if let Some(ref p) = config.progress_upload {
      if p.name.is_empty() {
        config.progress_upload = None;
      }
    }

    // Best-effort: the config is already complete in memory, so a failed write
    // (read-only file, full disk, antivirus lock) must NOT abort startup — it
    // used to bubble out of tauri_setup and panic before the window appeared,
    // leaving the user with a launcher that simply does nothing.
    if let Err(e) = config.save() {
      log::error!("Failed to save merged config (continuing with the in-memory copy): {:?}", e);
    }

    Ok(config)
  }

  fn get_path() -> String {
    std::env::current_exe()
      .map(|exe| exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")))
      .unwrap_or_else(|_| PathBuf::from("."))
      .to_string_lossy()
      .into_owned()
  }

  /// Перезагружает конфиг из файла (актуализирует текущую структуру)
  pub fn reload(&mut self, app_handle: &tauri::AppHandle) -> Result<()> {
    let config_dir = app_handle
      .path()
      .resolve(CONFIG_NAME, BaseDirectory::AppConfig)
      .context("Failed to resolve config path")?
      .parent()
      .unwrap()
      .to_path_buf();

    let config_path = config_dir.join(CONFIG_NAME);
    if config_path.exists() {
      let content = fs::read_to_string(&config_path).context("Failed to read config.json during reload")?;
      let mut value: Value = serde_json::from_str(&content).context("Failed to parse config.json during reload")?;
      if let Value::Object(map) = &mut value {
        salvage_addon_sources(map);
      }
      *self = serde_json::from_value(value).context("Failed to parse config.json during reload")?;
    }
    Ok(())
  }

  /// Сохраняет текущее состояние конфига в файл
  pub fn save(&self) -> Result<()> {
    ensure!(!self.path.is_empty(), "Config path is not set");
    let json = serde_json::to_string_pretty(self).context("Failed to serialize config to JSON")?;
    // Atomic tmp+rename: config.json is rewritten very often (progress updates),
    // a hard kill mid-write must not corrupt it.
    crate::configs::atomic_write(&self.path, &json)?;
    Ok(())
  }
}

fn de_string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
where
  D: Deserializer<'de>,
{
  #[derive(Deserialize)]
  #[serde(untagged)]
  enum StringOrNumber {
    String(String),
    Number(u64),
  }

  match StringOrNumber::deserialize(deserializer)? {
    StringOrNumber::String(s) => Ok(s),
    StringOrNumber::Number(n) => Ok(n.to_string()),
  }
}

/// Reconcile the saved resolutions with the list currently reported by the OS.
///
/// Called after a monitor switch / display-settings change: any saved value
/// that is no longer offered by the hardware is replaced with the first
/// available mode. `modes` is expected to be non-empty; an empty list leaves
/// both values untouched (better a stale value than an empty one).
fn reconcile_vid_modes(modes: &[String], vid_mode_latest: &mut String, vid_mode: &mut String) {
  let Some(first) = modes.first() else { return };

  if !modes.iter().any(|m| m == vid_mode_latest) {
    log::warn!("vid_mode_latest '{}' is not available anymore, falling back to '{}'", vid_mode_latest, first);
    *vid_mode_latest = first.clone();
  }

  if !modes.iter().any(|m| m == vid_mode) {
    log::warn!("run_params.vid_mode '{}' is not available anymore, falling back to '{}'", vid_mode, first);
    *vid_mode = first.clone();
  }
}

/// Fallback when the OS resolution list is unavailable: only EMPTY values are
/// replaced with the best saved mode (`modes` is sorted best-first). Non-empty
/// values are kept — the saved list may be stale, the value may still be valid.
fn fill_empty_vid_modes(modes: &[String], vid_mode_latest: &mut String, vid_mode: &mut String) {
  let Some(first) = modes.first() else { return };

  if vid_mode_latest.trim().is_empty() {
    log::warn!("vid_mode_latest is empty, falling back to '{}'", first);
    *vid_mode_latest = first.clone();
  }

  if vid_mode.trim().is_empty() {
    log::warn!("run_params.vid_mode is empty, falling back to '{}'", first);
    *vid_mode = first.clone();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn source_json(id: &str) -> Value {
    serde_json::json!({ "id": id, "url": format!("https://example.org/{}/index.json", id) })
  }

  fn source_ids(cfg: &AppConfig) -> Vec<&str> {
    cfg.addon_sources.iter().map(|s| s.id.as_str()).collect()
  }

  #[test]
  fn a_broken_addon_source_does_not_empty_the_list() {
    // Decision 61/2: de_or_default on the whole Vec used to drop every source because of one bad entry
    // A config as written (every field has a default; AppConfig::default() asks the OS for the resolutions)
    let mut value = serde_json::json!({ "lang": "ru" });
    let empty: AppConfig = serde_json::from_value(value.clone()).unwrap();
    assert!(serde_json::to_value(&empty).unwrap().get("addon_sources_broken").is_none(), "not written while empty");
    let wrong_type = serde_json::json!({ "id": 5, "url": "https://x/index.json" });
    let no_id = serde_json::json!({ "url": "https://x/index.json", "enabled": true });
    value["addon_sources"] = serde_json::json!([source_json("a"), wrong_type, "garbage", no_id, source_json("b")]);

    // Read as is (reload of a file written by another build): the readable ones stay
    let direct: AppConfig = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(source_ids(&direct), ["a", "b"]);

    // As load_or_create reads it: the broken entries kept aside raw
    salvage_addon_sources(value.as_object_mut().unwrap());
    let cfg: AppConfig = serde_json::from_value(value).unwrap();
    assert_eq!(source_ids(&cfg), ["a", "b"]);
    assert_eq!(cfg.addon_sources_broken, [wrong_type.clone(), serde_json::json!("garbage"), no_id.clone()]);

    // Saved and read again: still there, once; an older build that wrote one back into addon_sources — kept once
    let mut saved = serde_json::to_value(&cfg).unwrap();
    assert_eq!(saved["addon_sources_broken"].as_array().unwrap().len(), 3);
    saved["addon_sources"].as_array_mut().unwrap().push(wrong_type.clone());
    salvage_addon_sources(saved.as_object_mut().unwrap());
    let again: AppConfig = serde_json::from_value(saved).unwrap();
    assert_eq!(source_ids(&again), ["a", "b"]);
    assert_eq!(again.addon_sources_broken.len(), 3);
  }

  #[test]
  fn addon_sources_of_old_and_hand_edited_configs() {
    let mut value = serde_json::json!({ "lang": "ru" });
    let map = value.as_object_mut().unwrap();
    // A config written before K10: no sources at all
    map.remove("addon_sources");
    salvage_addon_sources(map);
    let cfg: AppConfig = serde_json::from_value(value.clone()).unwrap();
    assert!(cfg.addon_sources.is_empty() && cfg.addon_sources_broken.is_empty());

    // Not a list: the whole value kept aside; null: nothing
    value["addon_sources"] = source_json("a");
    salvage_addon_sources(value.as_object_mut().unwrap());
    let cfg: AppConfig = serde_json::from_value(value.clone()).unwrap();
    assert!(cfg.addon_sources.is_empty());
    assert_eq!(cfg.addon_sources_broken, [source_json("a")]);
    // addon_sources_broken edited by hand into a non-list: kept as its first entry
    value["addon_sources_broken"] = serde_json::json!("hand-edited");
    value["addon_sources"] = serde_json::json!([1]);
    salvage_addon_sources(value.as_object_mut().unwrap());
    assert_eq!(value["addon_sources_broken"], serde_json::json!(["hand-edited", 1]));
    // ... also while every entry of addon_sources reads; null — none
    value["addon_sources_broken"] = serde_json::json!({ "hand": "edited" });
    value["addon_sources"] = serde_json::json!([]);
    salvage_addon_sources(value.as_object_mut().unwrap());
    let cfg: AppConfig = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(cfg.addon_sources_broken, [serde_json::json!({ "hand": "edited" })]);
    value["addon_sources_broken"] = Value::Null;
    salvage_addon_sources(value.as_object_mut().unwrap());
    assert_eq!(value["addon_sources_broken"], serde_json::json!([]));
    let (good, broken) = split_addon_sources(Value::Null);
    assert!(good.is_empty() && broken.is_empty());
  }

  #[test]
  fn alife_pairs_match_engine_defaults_and_format() {
    let pairs = RunParams::default().alife_pairs();

    assert_eq!(pairs[0].0, "objects_per_update");
    assert_eq!(pairs[0].1, "20");
    assert_eq!(pairs[1].0, "position_update_interval_ms");
    assert_eq!(pairs[1].1, "5000");
    assert_eq!(pairs[2].0, "process_time");
    assert_eq!(pairs[2].1, "500");
    // switch_distance must be written like the engine does: "250", not "250.0".
    assert_eq!(pairs[3].0, "switch_distance");
    assert_eq!(pairs[3].1, "250");
  }

  #[test]
  fn alife_pairs_clamp_out_of_range_values() {
    // Hand-edited config.json values must not reach alife.ltx as-is.
    let mut rp = RunParams::default();
    rp.alife_objects_per_update = 500;
    rp.alife_position_update_interval_ms = 999_999;
    rp.alife_process_time = 1;
    rp.alife_switch_distance = 6000.0;
    let pairs = rp.alife_pairs();

    assert_eq!(pairs[0].1, "100");
    assert_eq!(pairs[1].1, "10000");
    assert_eq!(pairs[2].1, "100");
    assert_eq!(pairs[3].1, "1000");
  }

  #[test]
  fn old_config_json_without_alife_fields_gets_defaults() {
    // config.json written before the alife overrides existed.
    let json = r#"{"render":"RendererR4","lang":"Rus","selected_preset_id":"balanced","apply_preset_on_launch":true}"#;
    let rp: RunParams = serde_json::from_str(json).unwrap();
    assert_eq!(rp.selected_preset_id, "balanced");
    assert_eq!(rp.alife_objects_per_update, ALIFE_DEFAULT_OBJECTS_PER_UPDATE);
    assert_eq!(rp.alife_position_update_interval_ms, ALIFE_DEFAULT_POSITION_UPDATE_INTERVAL_MS);
    assert_eq!(rp.alife_process_time, ALIFE_DEFAULT_PROCESS_TIME);
    assert_eq!(rp.alife_switch_distance, ALIFE_DEFAULT_SWITCH_DISTANCE);
    // Until the first explicit save the overrides stay inactive.
    assert!(!rp.alife_overrides_initialized);
  }

  #[test]
  fn reconcile_vid_modes_replaces_both_values_when_monitor_changed() {
    // Saved values come from the old monitor, none of them is offered anymore.
    let modes = vec!["1920x1080 (60Hz)".to_string(), "1280x720 (60Hz)".to_string()];
    let mut latest = "3440x1440 (100Hz)".to_string();
    let mut current = "2560x1080 (60Hz)".to_string();

    reconcile_vid_modes(&modes, &mut latest, &mut current);

    assert_eq!(latest, "1920x1080 (60Hz)");
    // The regression: run_params.vid_mode used to keep the unsupported value.
    assert_eq!(current, "1920x1080 (60Hz)");
  }

  #[test]
  fn reconcile_vid_modes_keeps_values_that_are_still_available() {
    let modes = vec!["1920x1080 (60Hz)".to_string(), "1280x720 (60Hz)".to_string()];
    let mut latest = "1920x1080 (60Hz)".to_string();
    let mut current = "1280x720 (60Hz)".to_string();

    reconcile_vid_modes(&modes, &mut latest, &mut current);

    assert_eq!(latest, "1920x1080 (60Hz)");
    assert_eq!(current, "1280x720 (60Hz)");
  }

  #[test]
  fn reconcile_vid_modes_fixes_only_the_missing_value() {
    let modes = vec!["1920x1080 (60Hz)".to_string(), "1280x720 (60Hz)".to_string()];
    let mut latest = "1280x720 (60Hz)".to_string();
    let mut current = "800x600 (60Hz)".to_string();

    reconcile_vid_modes(&modes, &mut latest, &mut current);

    assert_eq!(latest, "1280x720 (60Hz)");
    assert_eq!(current, "1920x1080 (60Hz)");
  }

  #[test]
  fn reconcile_vid_modes_empty_list_keeps_saved_values() {
    let modes: Vec<String> = vec![];
    let mut latest = "1920x1080 (60Hz)".to_string();
    let mut current = "1280x720 (60Hz)".to_string();

    reconcile_vid_modes(&modes, &mut latest, &mut current);

    assert_eq!(latest, "1920x1080 (60Hz)");
    assert_eq!(current, "1280x720 (60Hz)");
  }

  #[test]
  fn reconcile_vid_modes_replaces_empty_value_with_best_mode() {
    let modes = vec!["1920x1080 (60Hz)".to_string(), "1280x720 (60Hz)".to_string()];
    let mut latest = "1920x1080 (60Hz)".to_string();
    let mut current = String::new();

    reconcile_vid_modes(&modes, &mut latest, &mut current);

    assert_eq!(current, "1920x1080 (60Hz)");
  }

  #[test]
  fn fill_empty_vid_modes_fills_only_empty_values() {
    let modes = vec!["1920x1080 (60Hz)".to_string(), "1280x720 (60Hz)".to_string()];
    let mut latest = "2560x1440 (144Hz)".to_string();
    let mut current = " ".to_string();

    fill_empty_vid_modes(&modes, &mut latest, &mut current);

    // A stale saved list must not override a non-empty value.
    assert_eq!(latest, "2560x1440 (144Hz)");
    assert_eq!(current, "1920x1080 (60Hz)");
  }

  #[test]
  fn old_config_without_stage9_fields_parses_and_migrates_origins() {
    // A config written before origin / version_stats / startup_snooze.
    let json = r#"{
      "lang": "ru",
      "installed_versions": {
        "GW": {"name": "GW", "path": "GW", "installed_path": "C:/v/GW", "engine_path": null, "fsgame_path": null,
               "userltx_path": null, "manifest": {"total_files_count": 1, "total_size": 1, "compressed_size": 1, "files": []}},
        "Mine": {"name": "Mine", "path": "Mine", "installed_path": "C:/v/Mine", "engine_path": null, "fsgame_path": null,
                 "userltx_path": null, "manifest": null}
      },
      "versions": [{"name": "GW", "path": "GW", "engine_path": null, "fsgame_path": null, "userltx_path": null, "manifest": null}]
    }"#;
    let mut cfg: AppConfig = serde_json::from_str(json).unwrap();
    assert!(cfg.version_stats.is_empty());
    assert!(cfg.startup_snooze.is_empty());
    assert_eq!(cfg.versions[0].origin, VersionOrigin::Unknown);
    assert_eq!(cfg.versions[0].published_at, None);

    assert!(cfg.migrate_version_origins());
    assert_eq!(cfg.installed_versions["GW"].origin, VersionOrigin::Catalog);
    assert_eq!(cfg.installed_versions["Mine"].origin, VersionOrigin::Manual);
    assert!(!cfg.migrate_version_origins(), "second run changes nothing");
  }

  #[test]
  fn workshop_of_old_and_hand_edited_configs() {
    // A config written before the workshop: the default
    let cfg: AppConfig = serde_json::from_str(r#"{"lang": "ru"}"#).unwrap();
    assert_eq!(cfg.workshop, WorkshopConfig::default());
    // Round trip
    let mut cfg = cfg;
    cfg.workshop.root = Some("D:/GW Addons".into());
    cfg.workshop.addons.push(WorkshopEntry {
      path: "D:/GW Addons/my_addon".into(),
      id: "my_addon".into(),
      mode: WorkshopMode::Official,
      repo: Some("Global-War-Addons/my_addon".into()),
      issue: Some(12),
      template_version: Some(1),
      own_index_repo: None,
    });
    let json = serde_json::to_value(&cfg).unwrap();
    assert_eq!(json["workshop"]["addons"][0]["mode"], "official");
    let back: AppConfig = serde_json::from_value(json).unwrap();
    assert_eq!(back.workshop, cfg.workshop);
    // An entry written with only path and id; a mode of a newer build reads as none
    let cfg: AppConfig =
      serde_json::from_str(r#"{"workshop": {"root": null, "addons": [{"path": "x", "id": "a", "mode": "future"}]}}"#).unwrap();
    assert_eq!(cfg.workshop.addons[0].mode, WorkshopMode::None);
    assert_eq!(cfg.workshop.addons[0].repo, None);
    // One broken entry does not empty the list
    let cfg: AppConfig =
      serde_json::from_str(r#"{"workshop": {"addons": [{"id": "no_path"}, {"path": "y", "id": "b"}, 7]}}"#).unwrap();
    assert_eq!(cfg.workshop.addons.len(), 1);
    assert_eq!(cfg.workshop.addons[0].id, "b");
    // A broken workshop does not reset the config
    let cfg: AppConfig = serde_json::from_str(r#"{"lang": "en", "workshop": 5}"#).unwrap();
    assert_eq!(cfg.lang, "en");
    assert_eq!(cfg.workshop, WorkshopConfig::default());
  }

  #[test]
  fn ui_scale_defaults_and_is_clamped() {
    let cfg: AppConfig = serde_json::from_str(r#"{"lang": "ru"}"#).unwrap();
    assert_eq!(cfg.ui_scale, 1.0);
    for (raw, want) in [("1.25", 1.25), ("0.1", UI_SCALE_MIN), ("9", UI_SCALE_MAX), ("\"big\"", 1.0), ("null", 1.0), ("1.234", 1.23)] {
      let cfg: AppConfig = serde_json::from_str(&format!(r#"{{"lang": "ru", "ui_scale": {}}}"#, raw)).unwrap();
      assert_eq!(cfg.ui_scale, want, "{}", raw);
    }
    assert_eq!(clamp_ui_scale(f64::NAN), 1.0);
  }

  #[test]
  fn version_origin_and_stats_round_trip() {
    let v: Version = serde_json::from_str(r#"{"origin": "scan", "published_at": "2026-10-01T00:00:00Z"}"#).unwrap();
    assert_eq!(v.origin, VersionOrigin::Scan);
    // A value from a newer build reads as unknown, not as an error.
    let v2: Version = serde_json::from_str(r#"{"origin": "future"}"#).unwrap();
    assert_eq!(v2.origin, VersionOrigin::Unknown);
    let json = serde_json::to_value(&v).unwrap();
    assert_eq!(json["origin"], "scan");
    assert_eq!(json["published_at"], "2026-10-01T00:00:00Z");

    let mut cfg: AppConfig = serde_json::from_str(r#"{"lang": "ru"}"#).unwrap();
    cfg.stats_mut("GW").last_verify = Some(VerifyStat { at: now_rfc3339(), ok: false, total: 10, broken: 2, missing: 1 });
    cfg.stats_mut("GW").last_launched_at = Some("2026-10-02T10:00:00Z".to_string());
    cfg.startup_snooze.insert("GW".to_string(), "p1|p2".to_string());
    let back: AppConfig = serde_json::from_value(serde_json::to_value(&cfg).unwrap()).unwrap();
    assert_eq!(back.version_stats, cfg.version_stats);
    assert_eq!(back.startup_snooze["GW"], "p1|p2");
    // Stats written partially (an older entry) still read.
    let s: VersionStats = serde_json::from_str(r#"{"last_verify": {"at": "x"}}"#).unwrap();
    assert_eq!(s.last_verify.unwrap().total, 0);
  }
}
