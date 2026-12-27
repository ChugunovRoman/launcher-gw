// Dev mock of `@tauri-apps/api/core` (vite --mode mock only, see ./README.md): `invoke` answers every command of the
// launcher from a table of handlers with demo data (./fixtures.ts, ./addons.ts). Unknown commands: a warning + null.
import { addonsInvoke } from "./addons";
import { mediaHandlers } from "./media";
import { stage9Handlers } from "./stage9";
import { workshopIntercept } from "./workshop";
import { emitSync } from "./event";
import * as fx from "./fixtures";
import { startTimeline } from "./timeline";
import { isEmpty, isOffline, mockLang, restartDialog } from "./scenario";

type Args = Record<string, any>;
type Handler = (args: Args) => unknown | Promise<unknown>;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const ok = () => null;
const MB = 1024 * 1024;

/** The live state the commands change (selected version, language, profiles...). */
const live = {
  lang: mockLang,
  selectedVersion: isEmpty ? undefined : (fx.DEV as string | undefined),
  provider: "github",
  keyProfiles: fx.keyProfiles(),
  factionProfiles: fx.factionProfiles(),
  hidePerfWarning: false,
  uiScale: 1,
  tokens: { github: "ghp_************************3f9a", gitlab: "" } as Dict<string>,
  // Stage 9 A3-A5 / A8: per-version stats and the startup snooze map (in memory).
  versionStats: fx.versionStats() as Record<string, VersionStats>,
  startupSnooze: {} as Record<string, string>,
};

function currentConfig(): AppConfig {
  const cfg = fx.config();
  cfg.lang = live.lang;
  cfg.selected_version = live.selectedVersion;
  cfg.selected_provider_id = live.provider;
  cfg.hide_max_perf_preset_warning = live.hidePerfWarning;
  cfg.ui_scale = live.uiScale;
  cfg.tokens = { ...live.tokens };
  return cfg;
}

/** Merges `patch` into the stats of `name` and emits `version-stats-changed` (as the backend does after a write). */
function setStats(name: string, patch: Partial<VersionStats>) {
  live.versionStats[name] = { ...(live.versionStats[name] ?? {}), ...patch };
  emitSync("version-stats-changed", { ...live.versionStats });
}

function requireOnline(what: string) {
  if (isOffline) throw `PROVIDER_UNAVAILABLE: ${what}: error sending request (github.com)`;
}

/** The real background, read as bytes (the backend sends a cached jpeg the same way). Offline: an error (bg.jpg). */
async function launcherBg(): Promise<number[]> {
  if (isOffline) throw "BG_DOWNLOAD_FAILED: provider unavailable";
  const res = await fetch("/static/ui/art/hero-1.jpg");
  if (!res.ok) throw `BG_DOWNLOAD_FAILED: HTTP ${res.status}`;
  return Array.from(new Uint8Array(await res.arrayBuffer()));
}

/** A fake long operation: progress events of `event` over `steps` ticks, then resolves. */
async function fakeProgress(steps: number, tick: (i: number) => void, ms = 250) {
  for (let i = 1; i <= steps; i++) {
    await sleep(ms);
    tick(i);
  }
}

const handlers: Record<string, Handler> = {
  // --- app / config ------------------------------------------------------------------------------------------------
  get_config: () => currentConfig(),
  get_lang: () => live.lang,
  set_lang: ({ lang }) => {
    live.lang = lang === "en" ? "en" : "ru";
    return live.lang;
  },
  get_startup_state: () => fx.startupState(),
  get_game_status: () => ({ running: false, pid: null, version_name: null }),
  allow_pack_mod: () => true,
  update: () => {
    if (isOffline) throw "UPDATE_CHECK_FAILED: provider unavailable";
    return restartDialog;
  },
  restart_app: ok,
  app_exit: ok,
  log_error: ({ msg }) => {
    console.debug("[mock] log_error:", msg);
    return null;
  },
  get_launcher_bg: () => launcherBg(),
  check_install_path: () => [],
  check_file_exists: () => true,
  check_available_disk_space: () => true,
  open_explorer: ({ path }) => {
    console.info("[mock] open_explorer:", path);
    return null;
  },
  emit_file_list_stats: ok,
  set_default_install_path: ok,
  set_default_download_path: ok,
  set_hide_max_perf_preset_warning: ({ value }) => {
    live.hidePerfWarning = !!value;
    return null;
  },
  set_ui_scale: ({ scale }) => {
    // The real backend zooms the webview; in the browser the CSS zoom of the page is the closest stand-in.
    live.uiScale = Math.round(Math.min(1.5, Math.max(0.5, Number(scale) || 1)) * 100) / 100;
    (document.documentElement.style as any).zoom = String(live.uiScale);
    return live.uiScale;
  },

  // --- providers / tokens ------------------------------------------------------------------------------------------
  get_api_providers_stats: () => fx.providersStats(),
  ping_api_provider: ({ providerId }) => {
    const found = fx.providersStats().find(([id]) => id === providerId);
    return found ?? [providerId, { available: false, latency_ms: null }];
  },
  set_current_api_provider: ({ provider }) => {
    live.provider = provider;
    return null;
  },
  get_provider_ids: () => ["github", "gitlab"],
  get_tokens: () => ({ ...live.tokens }),
  set_token_for_provider: ({ providerId, token }) => {
    live.tokens[providerId] = token ? `${String(token).slice(0, 4)}****${String(token).slice(-4)}` : "";
    return null;
  },

  // --- versions ----------------------------------------------------------------------------------------------------
  get_installed_versions: () => fx.installedVersions(),
  get_local_version: () => {
    const main = fx.mainVersion();
    return main ? [main] : [];
  },
  get_main_version: () => fx.mainVersion() ?? null,
  get_available_versions: () => {
    requireOnline("get_available_versions");
    return fx.availableVersions();
  },
  refresh_available_versions: () => {
    requireOnline("refresh_available_versions");
    return fx.availableVersions();
  },
  get_release_manifest: ({ releaseName }) => {
    const m = fx.findManifest(releaseName);
    if (!m) throw `RELEASE_NOT_FOUND: ${releaseName}`;
    return m;
  },
  set_current_game_version: ({ versionName }) => {
    live.selectedVersion = versionName;
    return null;
  },
  add_installed_version_from_ui: ok,
  add_installed_version_from_config: ok,
  delete_installed_version: ({ versionName }) => {
    delete live.versionStats[versionName];
    emitSync("version-stats-changed", { ...live.versionStats });
    return null;
  },
  move_version: ok,
  remove_install_dir: ok,
  remove_download_version: ok,
  clear_progress_version: ok,
  start_download_version: async ({ versionName }) => {
    requireOnline("start_download_version");
    console.info("[mock] start_download_version:", versionName);
    return null;
  },
  continue_download_version: ok,
  cancel_download_version: ok,
  verify_installed_version: async ({ versionName }) => {
    const total = 48213;
    await fakeProgress(4, (i) =>
      emitSync("verify-installed-progress", {
        version_name: versionName,
        file: `gamedata\\configs\\file_${i}.ltx`,
        done_files: (total * i) / 4,
        total_files: total,
        done_bytes: i * 4 * 1024 * MB,
        total_bytes: 16 * 1024 * MB,
      }),
    );
    const report = { checked: total, ok: total, missing: [], size_mismatch: [], hash_mismatch: [], skipped_no_hash: 12, engine_files: [], engine_needs_update: false } satisfies VerifyReport;
    setStats(versionName, { last_verify: { at: new Date().toISOString(), ok: true, total, broken: 0, missing: 0 } });
    return report;
  },
  start_repair_version: ok,
  run_game: ({ versionName }) => {
    console.info("[mock] run_game:", versionName);
    const status: GameStatus = { running: true, pid: 4242, version_name: versionName ?? null };
    if (versionName) setStats(versionName, { last_launched_at: new Date().toISOString() });
    setTimeout(() => emitSync("game-status", status), 100);
    setTimeout(() => emitSync("game-status", { running: false, pid: null, version_name: null }), 6000);
    return status;
  },
  get_version_stats: () => ({ ...live.versionStats }),
  get_startup_snooze: () => ({ ...live.startupSnooze }),
  set_startup_snooze: ({ version, signature }) => {
    if (signature) live.startupSnooze[version] = signature;
    else delete live.startupSnooze[version];
    return null;
  },

  // --- patches -----------------------------------------------------------------------------------------------------
  get_version_patches: async ({ versionName }) => {
    await sleep(300);
    requireOnline("get_version_patches");
    return fx.versionPatches(versionName);
  },
  start_install_patch: async ({ versionName, patchName }) => {
    requireOnline("start_install_patch");
    const file = `${patchName}.zip`;
    await fakeProgress(10, (i) =>
      emitSync("patch-install-progress", {
        stage: i < 8 ? "download" : i < 10 ? "unpack" : "done",
        version: versionName,
        file,
        file_progress: i < 8 ? (i / 7) * 100 : 100,
        total_progress: i * 10,
      } satisfies PatchInstallProgress),
    );
    return { engine_version: null, engine_updated: false, engine_error: null } satisfies PatchInstallResult;
  },
  cancel_install_patch: ok,

  // --- engine ------------------------------------------------------------------------------------------------------
  get_engine_state: ({ versionName }) => fx.engineState(versionName),
  set_engine_edition: async () => {
    await sleep(800);
    return null;
  },
  repair_engine: async () => {
    await sleep(800);
    return null;
  },
  download_engine_symbols: async () => {
    await sleep(800);
    return null;
  },
  delete_engine_symbols: ok,
  delete_engine_edition: ok,
  cancel_engine_operation: ok,

  // --- run params / keybindings ------------------------------------------------------------------------------------
  get_presets: () => fx.presets(),
  update_run_params: () => ({ userLtx: "applied", alifeLtx: "applied" }),
  get_key_profiles: () => live.keyProfiles,
  set_apply_profile: ok,
  save_key_profiles: ok,
  apply_profile_to_ltx: ok,
  add_profile: ({ name, basedOnProfile }) => {
    const base = live.keyProfiles.find((p) => p.name === basedOnProfile) ?? live.keyProfiles[0];
    const fileName = String(name).endsWith(".ltx") ? name : `${name}.ltx`;
    live.keyProfiles = [...live.keyProfiles, { name: fileName, keybinds: { ...(base?.keybinds ?? {}) } }];
    setTimeout(() => emitSync("load-key-profiles", live.keyProfiles), 50);
    return null;
  },
  rename_profile: ({ oldName, newName }) => {
    const fileName = String(newName).endsWith(".ltx") ? newName : `${newName}.ltx`;
    live.keyProfiles = live.keyProfiles.map((p) => (p.name === oldName ? { ...p, name: fileName } : p));
    setTimeout(() => emitSync("load-key-profiles", live.keyProfiles), 50);
    return null;
  },
  delete_profile: ({ name }) => {
    live.keyProfiles = live.keyProfiles.filter((p) => p.name !== name);
    setTimeout(() => emitSync("load-key-profiles", live.keyProfiles), 50);
    return null;
  },
  import_profile: () => ({ name: "Импорт.ltx", keybinds: { ...live.keyProfiles[0].keybinds } }),
  export_profile: ok,

  // --- faction editor ----------------------------------------------------------------------------------------------
  fe_profiles_list: () => live.factionProfiles,
  fe_profiles_dir: () => "C:\\Users\\Player\\AppData\\Roaming\\gw-launcher\\faction_profiles",
  fe_is_game_running: () => false,
  fe_set_version: ok,
  fe_inspect_bundle: () => fx.factionInspect("Импортированные настройки"),
  fe_import_bundle: () => ({ outcome: "applied", warnings: [], backupPath: "C:\\Users\\Player\\AppData\\Roaming\\gw-launcher\\fe_backup\\2025-11-16" }),
  fe_export_bundle: ok,
  fe_reset_to_default: () => ({ outcome: "applied", warnings: [], backupPath: null }),
  fe_profile_save_current: ({ name, description, author }) => {
    const item = { id: `profile-${Date.now()}`, manifest: { ...fx.factionInspect(name).manifest, description: description ?? "", author: author ?? "" } };
    live.factionProfiles = [...live.factionProfiles, item];
    return item;
  },
  fe_profile_inspect: ({ id }) => {
    const p = live.factionProfiles.find((x) => x.id === id);
    return { manifest: p?.manifest ?? fx.factionInspect().manifest, warnings: [] };
  },
  fe_profile_apply: () => ({ outcome: "applied", warnings: [], backupPath: null }),
  fe_profile_export: ok,
  fe_profile_import: () => fx.factionProfiles()[0],
  fe_profile_update_meta: ({ id, name, description }) => {
    live.factionProfiles = live.factionProfiles.map((p) => (p.id === id ? { ...p, manifest: { ...p.manifest, name, description } } : p));
    return live.factionProfiles.find((p) => p.id === id) ?? null;
  },
  fe_profile_delete: ({ id }) => {
    live.factionProfiles = live.factionProfiles.filter((p) => p.id !== id);
    return null;
  },
  fe_patch_inspect: ({ versionName, patchName }) => fx.fePatchInspect(versionName ?? fx.DEV, patchName),
  fe_patch_apply: () => ({ outcome: "applied", applied: 27, skippedSections: [], warnings: [], backupPath: null }),

  // --- slots / merge -----------------------------------------------------------------------------------------------
  slots_get_state: ({ versionName }) => {
    if (isEmpty) throw "SLOTS_ERR_NO_VERSION: ";
    return fx.slotsState(versionName ?? live.selectedVersion ?? fx.DEV);
  },
  slots_set_choice: ({ slot, provider, versionName }) => {
    const s = fx.slotsState(versionName ?? live.selectedVersion ?? fx.DEV);
    const found = s.slots.find((x) => x.id === slot);
    if (!found) throw `SLOTS_ERR_UNKNOWN_SLOT: ${slot}`;
    found.selected = provider;
    found.storedChoice = provider === "core" ? null : provider;
    return s;
  },
  merge_get_report: ({ versionName }) => {
    if (isEmpty) throw "MERGE_ERR_NO_VERSION: ";
    return fx.mergeReportState(versionName ?? live.selectedVersion ?? fx.DEV);
  },
  merge_get_warning: () => {
    if (isEmpty) throw "MERGE_ERR_NO_VERSION: ";
    return fx.mergeWarning();
  },
  merge_set_atom_winner: ({ versionName }) => fx.mergeReportState(versionName ?? fx.DEV),
  merge_set_file_winner: ({ versionName }) => fx.mergeReportState(versionName ?? fx.DEV),
  merge_set_pair: ({ versionName }) => fx.mergeReportState(versionName ?? fx.DEV),
  merge_remove_pair: ({ versionName }) => fx.mergeReportState(versionName ?? fx.DEV),
  merge_patch_list: () => fx.mergePatchList(),
  merge_patch_open: ({ file, atom, addons }) => ({
    id: "patch_gwd_companion_extended_gwd_quests",
    targets: addons ?? ["gwd_companion_extended", "gwd_quests"],
    file: file ?? "configs\\misc\\task_manager.ltx",
    kind: String(file ?? ".ltx").endsWith(".xml") ? "xml" : "ltx",
    atom: atom ?? null,
    name: "Совместимость компаньонов и квестов",
    exists: false,
    fragment: "",
    fragmentExists: false,
    fragmentState: null,
    variants: atom
      ? {
          atom,
          variants: [
            { owner: "core", base: true, present: true, text: "reward_money = 1500" },
            { owner: "gwd_quests", base: false, present: true, text: "reward_money = 2500" },
            { owner: "gwd_companion_extended", base: false, present: true, text: "reward_money = 1800" },
          ],
          ltxHeader: "[tm_companion_escort]",
          withoutBase: false,
        }
      : null,
    variantsError: null,
    sides: addons ?? ["gwd_companion_extended", "gwd_quests"],
    mergeTool: "D:\\Games\\GlobalWar\\Global War Dev\\bin\\x64\\gw_merge.exe",
    baseAvailable: true,
    ruleWinner: null,
    gameTooOld: null,
    unavailable: false,
    unavailableReason: "",
    unavailableDetail: "",
  }),
  merge_patch_with_atom: ({ fragment, ltxHeader, variant }) => `${fragment ?? ""}\n${ltxHeader ?? ""}\n${variant ?? ""}`.trim(),
  merge_patch_preview: () => ({
    state: "merged",
    reason: "",
    status: "merged",
    unresolved: 0,
    conflicts: [],
    error: "",
    atomFound: true,
    atomResolvedBy: "patch",
    luaChecked: false,
    fragmentChecked: true,
    fragmentError: "",
    merged: "[tm_companion_escort]\nreward_money = 2500\nprior = 3\n",
    mergedTruncated: false,
  }),
  merge_patch_save: () => ({
    dir: "D:\\Games\\GlobalWar\\Global War Dev\\addons\\patch_gwd_companion_extended_gwd_quests",
    warnings: [],
    fragmentState: { file: "configs\\misc\\task_manager.ltx", status: "ok", staleTargets: [], missingTargets: [], reason: "", ruleWinner: "" },
    list: fx.mergePatchList(),
  }),

  // --- pack / unpack -----------------------------------------------------------------------------------------------
  set_pack_paths: () => currentConfig(),
  set_unpack_paths: ok,
  detect_engine_version: () => ({ commit: "3f9a2c1d7e", version: "gw-2025.11.1", published: true }) satisfies EngineDetection,
  pending_game_snapshots: async () => [],
  retry_game_snapshot: async () => {},
  create_split_archives: async () => {
    await fakeProgress(5, (i) =>
      emitSync("packing-progress", { status: 1, current_file: `gamedata\\textures\\pack_${i}.dds`, total_size: 12 * 1024 * MB, processed_size: i * 2.4 * 1024 * MB, percentage: i * 20 }),
    );
    return { skippedFiles: [], totalFilesCount: 48213, engineVersion: "gw-2025.11.1", engineDetection: { commit: "3f9a2c1d7e", version: "gw-2025.11.1", published: true }, engineWarnings: [], addonWarnings: [], releaseWarnings: [] };
  },
  extract_archive: async () => {
    await fakeProgress(4, (i) => emitSync("unpack_archive_progress", { status: 1, current_file: `part0${i}.zip`, total_size: 8 * 1024 * MB, processed_size: i * 2 * 1024 * MB, percentage: i * 25 }));
    return null;
  },

  // --- releases (developer) ----------------------------------------------------------------------------------------
  get_unpublished_releases: () => ["Global War 0.5.6 Beta"],
  get_release_assets_sha: ({ name }) => fx.findManifest(name) ?? fx.manifest("gw-0.5.5", 6, 1900 * MB),
  detect_patch_source_mode: () => "git",
  set_patch_source_dir: ok,
  set_patch_upload_dir: ok,
  set_patch_exclude_patterns: ok,
  collect_patch: async () => {
    await fakeProgress(3, (i) =>
      emitSync("patch-collect-progress", { stage: i < 3 ? "diff" : "done", repo: ".", repos_done: i, repos_total: 3, files_done: i * 70, files_total: 214 } satisfies PatchCollectProgress),
    );
    return fx.patchCollectResult();
  },
  upload_patch: async () => ({ repos: [{ repo_rel_path: ".", tagged: true, pushed: true, skipped: false }], warnings: [] }),
  cancel_patch_upload: ok,
  preview_index: () => JSON.stringify({ schema: 2, releases: fx.availableVersions().map((v) => ({ name: v.name, tag: v.path })) }, null, 2),
  commit_index: ok,
  republish_index_force: ok,
  create_release_repos: ok,
  upload_v2_release: ok,
  continue_upload_v2: ok,
  cancel_upload: ok,
  list_engine_source_versions: () => fx.engineSourceVersions(),
  publish_engine_assets: async () => ({ index_republished: true, index_error: null }),
  cancel_engine_publish: ok,

  // --- addon author ------------------------------------------------------------------------------------------------
  author_token_state: () => fx.authorTokenState(),
  author_set_token: () => fx.authorTokenState(),
  author_get_operation: () => null,
  author_dismiss_operation: ok,
  author_cancel: ok,
  author_check: ({ folder }) => ({
    folder,
    manifest: { id: "gwd_companion_extended", version: "1.3.0", typeName: "script", apiMin: "0.1.0", depends: "", hasPlugin: false, luaEntry: "gwd_companion_extended.script", caps: [] },
    card: {
      name: { ru: "Компаньоны+", en: "Companions+" },
      summary: { ru: "Расширенные команды напарников", en: "Extended companion commands" },
      tags: ["gameplay", "companions"],
      license: "CC-BY-NC-4.0",
      maintainers: ["gw-team"],
      descriptions: ["docs/description.md", "docs/description.en.md"],
      icon: true,
      screenshots: 4,
    },
    catalogFolder: `${folder}\\catalog`,
    fileCount: 214,
    totalSize: 96 * MB,
    excluded: [".git", "*.psd"],
    findings: [{ level: "warning", code: "screenshotLarge", message: "screenshots/2.png is 3.1 MB", path: "catalog/screenshots/2.png" }],
    errors: 0,
    tag: "v1.3.0",
  }),
  author_pack: () => null,
  author_check_access: () => ({ fullName: "Global-War-Addons/gwd_companion_extended", defaultBranch: "main", private: false, canPush: true }),
  author_plan: () => null,
  author_publish: () => null,

  // --- addons (./addons.ts) ----------------------------------------------------------------------------------------

  // --- stage 9: version media / news (./media.ts); updater state, token check (./stage9.ts — wins over the above) --
  ...mediaHandlers,
  ...stage9Handlers,
};

export async function invoke<T>(cmd: string, args: Args = {}, _options?: unknown): Promise<T> {
  startTimeline();
  // The addon workshop (./workshop.ts): workshop_*, and the author / test-connection commands of its folders
  const ws = await workshopIntercept(cmd, args ?? {});
  if (ws.handled) return ws.value as T;
  if (cmd.startsWith("addons_")) return (await addonsInvoke(cmd, args ?? {})) as T;
  const handler = handlers[cmd];
  if (!handler) {
    console.warn(`[mock] invoke: unknown command '${cmd}'`, args);
    return null as T;
  }
  await sleep(15);
  return (await handler(args ?? {})) as T;
}

/** Every command the mock answers (the addon ones are handled in ./addons.ts). */
export const mockedCommands = (): string[] => Object.keys(handlers).sort();

export function transformCallback(callback?: (response: unknown) => void, _once = false): number {
  void callback;
  return 0;
}

export function convertFileSrc(filePath: string, _protocol = "asset"): string {
  return filePath;
}

export function isTauri(): boolean {
  return false;
}

export class Channel<T = unknown> {
  id = 0;
  onmessage: (response: T) => void = () => {};
}

export class Resource {
  rid = 0;
  async close(): Promise<void> {}
}

export class PluginListener {
  async unregister(): Promise<void> {}
}

export async function addPluginListener(): Promise<PluginListener> {
  return new PluginListener();
}

const w = window as any;
w.__mock = w.__mock ?? {};
w.__mock.invoke = invoke;
w.__mock.commands = mockedCommands;
