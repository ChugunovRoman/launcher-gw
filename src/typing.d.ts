declare enum LogLevel {
  Debug = "debug",
  Info = "info",
  Warn = "warn",
  Error = "error",
}

declare interface Dict<T> {
  [ket: string]: T;
}

declare interface VersionProgressUpload {
  name: string;
  path: string;
  tag_name: string;
  project_id: string;
  release_id: string;
  upload_url: string;
  manifest_uploaded: boolean;
  tag_created: boolean;
  release_created: boolean;
  uploaded_files: string[];
  total_files: number;
  is_completed: boolean;
}
declare interface DownloadProgress {
  version_name: string;
  status: string;
  file: string;
  progress: number;
  downloaded_files_cnt: number;
  total_file_count: number;
}
declare interface VersionFileDownload {
  downloadProgress: number;
  unpackProgress: number;
  downloadedFileBytes: number;
  totalFileBytes: number;
  downloadSpeed: number;
  speedValue: number;
  sfxValue: string;
  // 0 - в очереди на загрузку; 1 - загружается; 2 - распаковывается; 3 - скачан и распакован;
  // 4 - проверка хэша (verifying); 5 - ошибка (код в errorCode)
  status: number;
  errorCode?: string;
  retry?: { code: string; attempt: number; limit: number };
}
declare interface InstalledPatch {
  name: string;
  provider_id: string;
  installed_at?: string | null;
  notes?: string | null;
  /// Faction editor props this patch changes; empty when it changes none.
  fe_fields: string[];
  /// File name of the settings fragment in `appdata/patches`.
  fe_fragment?: string | null;
  /// When the player last applied those settings.
  fe_applied_at?: string | null;
}
// Stage 9 A1: where a Version record came from.
declare type VersionOrigin = "catalog" | "main" | "manual" | "scan" | "unknown";
// Stage 9 A4: result of the last integrity check of a version.
declare interface VerifyStat {
  at: string;
  ok: boolean;
  total: number;
  broken: number;
  missing: number;
}
// Stage 9 A3-A5: per-version stats (`get_version_stats`), times in RFC3339 UTC.
declare interface VersionStats {
  installed_at?: string | null;
  last_launched_at?: string | null;
  last_verify?: VerifyStat | null;
}
declare interface Version {
  id: number;
  name: string;
  path: string;
  installed_path: string;
  download_path: string;
  engine_path: string | null;
  fsgame_path: string | null;
  userltx_path: string | null;
  exe_path?: string;
  installed_updates: InstalledPatch[];
  is_local: boolean;
  // Engine choice (plans/launcher/engine-distribution-fixes-plan.md §1.3):
  // what is installed lives on disk, see `get_engine_state`.
  // Edition chosen by the player; null = default ("release").
  engine_edition?: string | null;
  // Target engine build (xray-16 tag) of the release / last installed patch.
  engine_pin?: string | null;
  manifest?: ReleaseManifest;
  // Where the record came from (stage 9 A1); absent in old data = "unknown".
  origin?: VersionOrigin;
  // Release date from the index (RFC3339, stage 9 A2).
  published_at?: string | null;
  // only js fields
  inProgress: boolean;
  isStoped: boolean;
  wasCanceled: boolean;
  downloadCurrentFile: string;
  downloadProgress: number;
  downloadedFilesCnt: number;
  totalFileCount: number;
  downloadedFileBytes: number;
  downloadSpeed: number;
  speedValue: number;
  sfxValue: string;
  status: string;
  filesProgress: Map<string, VersionFileDownload>;
}
declare interface VersionProgress {
  repair?: boolean;
  id: number;
  name: string;
  path: string;
  installed_path: string;
  download_path: string;
  files: Dict<FileProgress>;
  is_downloaded: boolean;
  downloaded_files_cnt: number;
  total_file_count: number;
  manifest?: ReleaseManifest;
}
declare interface FileProgress {
  id: string;
  download_link: string;
  name: string;
  is_downloaded: boolean;
  is_unpacked: boolean;
  size: number;
  total_size: number;
  sha256?: string | null;
  kind?: ManifestFileKind;
  target?: string | null;
  net_retries?: number;
  verify_retries?: number;
  last_error?: string | null;
}
declare interface IndexPreset {
  id: string;
  options: Dict<string>;
  alife: Dict<string>;
}
declare interface RunParams {
  cmd_params: string;
  check_spawner: boolean;
  check_wait_press_any_key: boolean;
  check_without_cache: boolean;
  check_vsync: boolean;
  // FPS cap for rs_fps_limit; 501 = no limit (the engine's sentinel).
  rs_fps_limit: number;
  check_no_staging: boolean;
  windowed_mode: boolean;
  ui_debug: boolean;
  checks: boolean;
  debug_spawn: boolean;
  vid_mode: string;
  render: string;
  lang: string;
  fov: number;
  hud_fov: number;
  god_mode: boolean;
  unlimited_ammo: boolean;
  show_fps: boolean;
  show_ids: boolean;
  font_legacy: boolean;
  scope_type: string;
  selected_preset_id: string;
  apply_preset_on_launch: boolean;
  // User-editable A-Life overrides, written on top of the preset into alife.ltx.
  alife_objects_per_update: number;
  alife_position_update_interval_ms: number;
  alife_process_time: number;
  alife_switch_distance: number;
  // Backend sets it to true on the first explicit save; false keeps
  // preset-only writes into alife.ltx.
  alife_overrides_initialized: boolean;
  [index: string]: unknown;
}
// Game process tracking (backend GameTracker).
declare interface TrackedGame {
  pid: number;
  start_time: number;
  exe_path: string | null;
  version_name: string;
  subst_drive: string | null;
}
declare interface GameStatus {
  running: boolean;
  pid: number | null;
  version_name: string | null;
}
// run_game rejects with { code, detail }; code is one of the
// app.launchError.* localization keys or "unknown".
declare interface LaunchError {
  code: string;
  detail: string;
}

declare interface UserData {
  uuid: string;
  flags: string[];
}

declare interface AppConfig {
  first_run: boolean;
  install_path: string;
  default_installed_path: string;
  default_download_path: string;
  client_uuid: string;
  vid_modes: string[];
  vid_mode_latest: string;
  log_level: LogLevel;
  lang: string;
  run_params: RunParams;
  pack_source_dir: string;
  pack_target_dir: string;
  unpack_source_dir: string;
  unpack_target_dir: string;
  patch_source_dir: string;
  patch_upload_dir: string;
  patch_exclude_patterns: string[];
  versions: Version[];
  versions_provider_id?: string | null;
  choosed_version_path?: string | null;
  selected_version?: string;
  selected_profile?: string;
  apply_key_profile?: boolean | null;
  selected_provider_id?: string;
  installed_versions: Dict<Version>;
  tokens: Dict<string>;
  hide_max_perf_preset_warning: boolean;
  progress_upload?: VersionProgressUpload;
  progress_download: Dict<VersionProgress>;
  tracked_game?: TrackedGame | null;
  bg_etag?: string | null;
  faction_bundle_author?: string | null;
  faction_settings_version?: string | null;
  /** Scale of the launcher UI (webview zoom), 0.5..1.5; 1 = 100 %. */
  ui_scale?: number;
}


declare interface UploadManifest {
  total_files_count: number;
  total_size: number;
  compressed_size: number;
}
declare type ManifestFileKind = "zip" | "raw" | "manifest";
declare interface ReleaseManifestFile {
  name: string;
  size: number;
  sha256?: string | null;
  kind?: ManifestFileKind;
  target?: string | null;
}
declare interface ReleaseManifest {
  snapshot_tag?: string;
  schema?: number;
  total_files_count: number;
  total_size: number;
  compressed_size: number;
  files: ReleaseManifestFile[];
  exe_path?: string;
  // Patch fields (present only in patch manifests from updates repos).
  patch_name?: string;
  base_patch?: string;
  base_release_tag?: string;
  deleted_files: string[];
  // Engine build (xray-16 tag) the release / patch pins; absent = no engine downloads.
  engine?: { version: string } | null;
}


declare interface ProviderStatus {
  available: boolean;
  latency_ms: number | null;
}

// StartupState: aggregate phase of all startup sub-tasks.
declare type PhaseStatus = "pending" | "ok" | "error";
declare interface Phase {
  status: PhaseStatus;
  detail?: string;
}
declare interface StartupState {
  providers: Phase;
  releases: Phase;
  user_data: Phase;
  profiles: Phase;
}

declare interface ProgressPayload {
  version_name: string;
  file_name: string;
  bytes_moved: number;
  total_bytes: number;
  percentage: number;
}

declare interface CompressProgressPayload {
  status: number;
  current_file: string;
  total_size: number;
  processed_size: number;
  percentage: number;
}

declare interface UploadProgressPayload {
  file_name: string;
  file_uploaded_size: number;
  file_total_size: number;
  total_uploaded_size: number;
  total_size: number;
  speed: number;
}

declare interface UploadFileData {
  file_uploaded_size: number;
  file_total_size: number;
  progress: number;
  speedValue: number;
  sfxValue: string;
}

// Partial update patches: git collection result (stage 1)
declare type RepoPatchStatus = "collected" | "no_tags" | "no_changes" | "error";
/// How the patch was collected: git tag..HEAD diffs, or a plain folder copy.
declare type CollectMode = "git" | "folder";
declare interface RepoPatchReport {
  repo_rel_path: string;
  base_tag: string;
  status: RepoPatchStatus;
  changed: number;
  deleted: number;
  message?: string | null;
}
// `upload_patch` takes `updatedFields: string[] | null` — `null` means this
// session has no prop selection for the folder, so everything staged ships.
declare interface PatchCollectResult {
  patch_dir: string;
  /// Git (tag..HEAD) or folder (every file under the source dir).
  collect_mode: CollectMode;
  deleted_files: string[];
  base_tag: string | null;
  repos: RepoPatchReport[];
  changed: number;
  deleted: number;
  /// Distinct faction editor props changed in the mod's reference config.
  fe_updated_fields: string[];
  /// How many (section, key) pairs the settings fragment carries.
  fe_fragment_entries: number;
  /// True when the diff touches spawn/level files — old saves break.
  breaks_saves: boolean;
  /// Marker paths that tripped the flag, shown in the developer UI.
  save_breaking_files: string[];
}

// Partial update patches: upload result (stage 2)
declare interface RepoTagReport {
  repo_rel_path: string;
  tagged: boolean;
  pushed: boolean;
  /// No changes since the repo's latest tag — not tagged.
  skipped: boolean;
  message?: string | null;
}
declare interface PatchUploadResult {
  repos: RepoTagReport[];
  warnings: string[];
}

// Partial update patches: upload status events (Rust -> front).
// Contract: plans/launcher/patch-upload-status-plan.md, stage 1.
// Stage order is fixed exactly like this.
declare type PatchUploadStage =
  | "prepare"
  | "fe_fragment"
  | "save_break_scan"
  | "packing"
  | "create_release"
  | "upload"
  | "publish_index"
  | "tag_repos";
declare type StageState = "running" | "done" | "skipped" | "warning" | "failed";
/// `patch-upload-stage`: start (running) and end of every stage.
declare interface PatchUploadStagePayload {
  patch_tag: string;
  release_name: string;
  stage: PatchUploadStage;
  state: StageState;
  message: string | null;
  code: string | null;
}
declare type PatchUploadFinishedKind = "done" | "failed" | "cancelled";
/// `patch-upload-finished`: exactly once at the end of `upload_patch`.
declare interface PatchUploadFinishedPayload {
  patch_tag: string;
  release_name: string;
  kind: PatchUploadFinishedKind;
  /// Stage the upload failed / was cancelled on; null for done.
  stage: PatchUploadStage | null;
  message: string | null;
  code: string | null;
  /// Only for done.
  result: PatchUploadResult | null;
}
/// `patch-upload-manifest`: every asset that is going to be uploaded.
declare interface PatchUploadManifestPayload {
  patch_tag: string;
  release_name: string;
  files: { name: string; size: number }[];
}
/// `patch-upload-repo-tagged`: one game repo processed by tag_game_repos.
declare interface PatchRepoTaggedPayload {
  patch_tag: string;
  release_name: string;
  report: RepoTagReport;
}
/// Routing key of the patch upload events.
declare interface PatchUploadTag {
  patch_tag: string;
  release_name: string;
}

/// `patch-upload-log`.
declare interface PatchUploadLogPayload extends PatchUploadTag {
  message: string;
}

/// `patch-upload-files-count`.
declare interface PatchFilesCountPayload extends PatchUploadTag {
  done: number;
  total: number;
}

/// `patch-upload-progress`.
declare type PatchUploadProgressPayload = UploadProgressPayload & PatchUploadTag;

/// `patch-pack-progress`.
declare type PatchPackProgressPayload = CompressProgressPayload & PatchUploadTag;

declare type PatchFileStatus = "uploading" | "waiting_server" | "verifying" | "retrying" | "done";
/// `patch-upload-file-status`: per-file sub-status on the upload stage.
declare interface PatchFileStatusPayload {
  patch_tag: string;
  release_name: string;
  file_name: string;
  status: PatchFileStatus;
}
declare type PatchCollectStage = "scan" | "diff" | "copy" | "fe_fragment" | "done";
/// `patch-collect-progress`: progress of the `collect_patch` command.
declare interface PatchCollectProgress {
  stage: PatchCollectStage;
  repo: string | null;
  repos_done: number;
  repos_total: number;
  files_done: number;
  files_total: number;
}


// 

declare interface Option {
  label: string;
  value: any;
}
declare interface KeybindingMap {
  action: string;
  key?: string;
  altkey?: string;
}

declare interface KeybindingMapData {
  key?: string;
  altkey?: string;
}
declare interface ProfileItem {
  name: string;
  keybinds: Dict<String, KeybindingMapData>;
}

// Partial update patches: check & install (stage 3)
declare interface PatchInfo {
  name: string;
  notes: string | null;
  size: number | null;
  is_next: boolean;
  /// Faction editor props this patch changes, from the release index.
  /// Empty when the index has no entry for it (API fallback path).
  updated_fields: string[];
  /// True when the patch updates level/spawn files and old saves stop
  /// working after installing it — the UI asks for confirmation first.
  breaks_saves: boolean;
  /// Publish date of the patch (RFC3339, stage 9 A2); null/absent in old indexes.
  published_at?: string | null;
}
declare interface PatchCheckResult {
  patches: PatchInfo[];
  missing: string[];
}
declare interface PatchInstallProgress {
  // `engine`: the patch pins a new engine build, `file` = that version; byte
  // progress of the step comes as `engine-download-progress`.
  stage: "download" | "unpack" | "delete" | "engine" | "done" | "error";
  version: string;
  file: string;
  file_progress: number;
  total_progress: number;
  // Engine update failure on the final `engine` / `done` events (code or text).
  error?: string | null;
}
// Result of `start_install_patch`.
declare interface PatchInstallResult {
  engine_version: string | null;
  engine_updated: boolean;
  // Engine update failed (code or text); the patch stays installed and the
  // version card offers "Update engine".
  engine_error: string | null;
}

// --- Engine editions / debug symbols (plans/launcher/engine-distribution-fixes-plan.md §2) ---
declare type EngineOpKind = "edition" | "symbols-download" | "symbols-delete" | "update" | "delete-edition";
declare interface EngineEditionOnDisk {
  edition: string;
  version: string | null;
  symbols: boolean;
  size_bytes: number;
  current: boolean;
  // `delete_engine_edition` accepts it (not current, not the flat Windows bin/).
  deletable: boolean;
}
// `get_engine_state`.
declare interface EngineState {
  // The release pins an engine build (else no engine block).
  supported: boolean;
  edition: string;
  target_version: string | null;
  installed_version: string | null;
  // No engine of the chosen edition on disk, or another build than the target.
  needs_update: boolean;
  symbols: boolean;
  editions_on_disk: EngineEditionOnDisk[];
  busy: EngineOpKind | null;
}
// `engine-download-progress`: byte progress of engine / symbols artifacts.
declare interface EngineDownloadProgress {
  version_name: string;
  file: string;
  // 0-based index of `file` among `file_count` artifacts of this run.
  file_index: number;
  file_count: number;
  // download: bytes received / artifact size; extract: entries done / total.
  bytes: number;
  total_bytes: number;
  stage: "download" | "extract";
}
// `detect_engine_version`.
declare interface EngineDetection {
  commit: string | null;
  version: string | null;
  // `engine_1` of the release has a release with tag `version`.
  published: boolean;
}
// Engine pin warning (`PackResult.engineWarnings`; `patch-upload-stage` code + message).
declare interface EngineWarning {
  code: string;
  message: string;
}

// Integrity check of an installed version (raw files only).
declare interface VerifyReport {
  checked: number;
  ok: number;
  missing: string[];
  size_mismatch: string[];
  hash_mismatch: string[];
  skipped_no_hash: number;
  // Engine entries not matching `.gw_engine.json` of the current edition
  // (repaired by `repair_engine`, never passed to `start_repair_version`).
  engine_files: string[];
  // The current edition's engine is missing or another build than the pin.
  engine_needs_update: boolean;
}
declare interface VerifyInstalledProgress {
  version_name: string;
  file: string;
  done_files: number;
  total_files: number;
  done_bytes: number;
  total_bytes: number;
}
// Per-file download error event payload.
declare interface FileErrorPayload {
  version_name: string;
  file: string;
  // hashMismatch | sizeMismatch | network | unpackFailed | copyFailed | verifyFailed
  code: string;
  message: string;
}
// Server-side asset hashes (Get SHA developer tool).
declare interface AssetSha256 {
  name: string;
  size: number | null;
  sha256: string | null;
}

// --- Faction editor settings bundle (.gwfe) ---
// plans/launcher/faction-editor-settings-bundle-plan.md
//
// `FactionBundleManifest`/`FactionBundleManifestFile`/`FactionBundleSummary`
// mirror the on-disk `manifest.json` format byte-for-byte (snake_case, no
// serde rename) — it is a shared file format, not a Tauri IPC payload, and
// keeping the field names identical to the spec (plan §3.3) matters for a
// future non-Rust reader (e.g. a C++ port). Every other faction* type below
// is an ordinary camelCase Tauri command result.
declare interface FactionBundleManifestFile {
  path: string;
  mode: "replace" | "merge_keys";
  size: number;
  sha256: string;
  target?: string;
}
declare interface FactionBundleSummary {
  factions_total: number;
  factions_created: number;
  custom_armament: string[];
  custom_squad_sizes: string[];
  has_relations: boolean;
  has_population: boolean;
  has_point_types: boolean;
}
declare interface FactionBundleManifest {
  schema: number;
  kind: string;
  name: string;
  description: string;
  author: string;
  created_at: string;
  files: FactionBundleManifestFile[];
  summary: FactionBundleSummary;
}
declare interface FactionBundleInspectResult {
  manifest: FactionBundleManifest;
  warnings: string[];
}
declare interface FactionApplyResult {
  outcome: "applied" | "failed" | "rolledBack";
  warnings: string[];
  backupPath: string | null;
}
declare interface FactionProfileItem {
  id: string;
  manifest: FactionBundleManifest;
}

// --- Faction editor settings carried by a game patch ---
// plans/launcher/faction-editor-patch-fields-plan.md
declare interface FePatchInspect {
  patchName: string;
  /// Distinct prop names, for the dialog's list. The section each value
  /// belongs to stays in the fragment on disk and is never sent here.
  fields: string[];
  /// How many (section, key) pairs the fragment carries.
  entries: number;
  fragmentPath: string;
  appliedAt: string | null;
  /// false — the editor was never saved on this install, so there is nothing
  /// to patch and the shipped defaults already carry the new values.
  hasPlayerConfig: boolean;
}
declare interface FePatchApplyResult {
  outcome: "applied" | "failed" | "rolledBack";
  applied: number;
  skippedSections: string[];
  warnings: string[];
  backupPath: string | null;
}

// --- Engine publish dev flow («Залить движок») ---
// plans/launcher/engine-distribution-plan.md §4.5. Command/event payloads of
// `list_engine_source_versions` / `publish_engine_assets` (snake_case serde).
declare interface EngineSourceAsset {
  name: string;
  size: number;
}
declare interface EngineSourceVersion {
  version: string;
  assets: EngineSourceAsset[];
}
declare type EnginePublishPhase = "download" | "upload";
declare interface EnginePublishProgress {
  release_name: string;
  phase: EnginePublishPhase;
  name: string;
  done: number;
  total: number;
  bytes_done: number;
  bytes_total: number;
}
// `engine-publish-log`: one log line of the engine publish.
declare interface EnginePublishLog {
  release_name: string;
  message: string;
}
// Result of `publish_engine_assets`: the automatic index re-publish after the upload.
declare interface EnginePublishResult {
  index_republished: boolean;
  index_error: string | null;
}
