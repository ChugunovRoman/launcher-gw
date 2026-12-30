// Shared logic of the "Versions" section and the version page (plan §6).
// Moved from the old Views/Versions.svelte without changing backend calls.
// State that must survive a view switch (running verify, patch install,
// download errors) lives in module-level stores, not in components.
import { invoke } from "@tauri-apps/api/core";
import { join } from "@tauri-apps/api/path";
import { listen } from "@tauri-apps/api/event";
import { get, writable } from "svelte/store";
import { _ } from "svelte-i18n";

import {
  appConfig,
  expandedKey,
  gameStatus,
  launchError,
  moveProgress,
  patchNotesData,
  remoteKey,
  removeVersion,
  showDlgLaunchError,
  showDlgPatchNotes,
  showDlgRemoveVersion,
  updateLocalVersion,
} from "../store/main";
import { mainVersion, selectedVersion, updateVersionProgress, versions } from "../store/upload";
import { createMapStore } from "../store/helpers";
import { engineErrors, isVersionBusy } from "../store/engine";
import { normalizeLaunchError, warnIfTempPath } from "./main";
import { runEngineOperation } from "./engine";
import { hasErrorCode, translateBackendError } from "./errorCodes";
import { checkVersionPatches } from "./patchCheck";
import {
  initPatchInstall,
  installingPatch,
  patchDownloadInfo,
  patchInstallErrors,
  installNextPatch,
  requestInstallPatch,
  cancelInstallPatch,
  offerPatchSettings,
  withVersionTask,
} from "./patchInstall";
import { getAddonsState, type InstalledView } from "./addons";
import { DownloadStatus } from "../consts";
import { choosePath } from "../utils/path";
import { formatSpeedBytesPerSec, parseBytes } from "../utils/dwn";

type T = (key: string, opts?: any) => string;

/** Alias kept for the version page: patch install errors per version (lib/patchInstall). */
const patchErrors = patchInstallErrors;

// ---------------------------------------------------------------- formatting

/** "1.25 ГБ" from bytes (reuses app.common.*Sfx). */
export function fmtBytes(tr: T, size: number | null | undefined): string {
  if (!size) return "";
  const [v, sfx] = parseBytes(size);
  return `${v} ${tr(`app.common.${sfx}`)}`;
}

export function formatInstalledDate(iso: string | null | undefined): string {
  if (!iso) return "";
  return iso.slice(0, 10);
}

/** Path of a version folder shortened in the middle (full path goes to `title`). */
export function shortPath(p: string | null | undefined, max = 56): string {
  if (!p) return "";
  if (p.length <= max) return p;
  const head = Math.ceil((max - 1) * 0.4);
  const tail = max - 1 - head;
  return `${p.slice(0, head)}…${p.slice(p.length - tail)}`;
}

// ---------------------------------------------------------------- list model

/** A remote release is already installed (by name or folder). */
export function hasLocalVersion(version: Version, locals: Map<string, Version>): boolean {
  for (const [name, local] of locals) {
    if (name === version.name) return true;
    if (local.path === version.name) return true;
    if (local.path === version.path) return true;
  }
  return false;
}

export function isVersionErrored(version: Version): boolean {
  // Paused-but-errored (after an app restart) also counts: Continue retries
  // the failed files, and the Error state must stay visible.
  return !version.inProgress && version.status === DownloadStatus.Error;
}

/**
 * Version added by hand (AddVersion). There is no origin flag yet (plan §9.3 ⊕):
 * a guess — not the launcher's own folder, no manifest, no engine pin, no patches.
 */
export function isManualVersion(v: Version, main: Version | undefined): boolean {
  if (v.is_local || (main && main.name === v.name)) return false;
  return !v.manifest && !v.engine_pin && (v.installed_updates?.length ?? 0) === 0;
}

/**
 * The player may give a version his own cover, banner, screenshots and description (kept only on this PC) when it is
 * not from the catalog: added by hand or found by a scan. Old records without an origin fall back to the rule above.
 */
export function canEditLocalMedia(v: Version | undefined, main: Version | undefined): boolean {
  if (!v || (main && main.name === v.name)) return false;
  if (v.origin === "manual" || v.origin === "scan") return true;
  return (!v.origin || v.origin === "unknown") && isManualVersion(v, main);
}

export function getStatusText(tr: T, status: DownloadStatus | string) {
  switch (status) {
    case DownloadStatus.Init:
      return tr("app.download.text.init");
    case DownloadStatus.Pause:
      return tr("app.download.text.pause");
    case DownloadStatus.DownloadFiles:
      return tr("app.download.text.files");
    case DownloadStatus.Unpacking:
      return tr("app.download.text.unpack");
    case DownloadStatus.Verifying:
      return tr("app.download.text.verify");
    case DownloadStatus.Error:
      return tr("app.download.text.error");
    default:
      return `Invalid status: ${status}`;
  }
}

/** Localized description of a per-file download error code. */
export function fileErrorText(tr: T, code?: string): string {
  switch (code) {
    case "HASH_MISMATCH":
      return tr("app.download.errors.hashMismatch");
    case "SIZE_MISMATCH":
      return tr("app.download.errors.sizeMismatch");
    case "UNPACK_FAILED":
      return tr("app.download.errors.unpackFailed");
    case "WRITE_FAILED":
      return tr("app.download.errors.writeFailed");
    case "COPY_FAILED":
      return tr("app.download.errors.copyFailed");
    case "VERIFY_FAILED":
      return tr("app.download.errors.verifyFailed");
    case "BAD_MANIFEST":
      return tr("app.download.errors.badManifest");
    default:
      return tr("app.download.errors.network");
  }
}

/** Speed shown only while a download actually runs (the stored value is the last non-zero one). */
export function downloadSpeedText(v: Version): string {
  if (v.inProgress) return `${v.speedValue ?? 0} ${v.sfxValue ?? ""}`;
  const [n, s] = formatSpeedBytesPerSec(0);
  return `${n} ${s}`;
}

// ---------------------------------------------------------------- module state

/** Patch install state: shared with the dock / home (lib/patchInstall.ts). */
export { installingPatch, patchDownloadInfo, patchInstallErrors as patchErrors, installNextPatch, cancelInstallPatch, offerPatchSettings };

/** Integrity check of an installed version (raw files only). */
export const verifying = writable<string | null>(null);
export const verifyProgress = writable<{ file: string; done: number; total: number } | null>(null);
export const verifyReports = createMapStore<string, VerifyReport>();
export const verifyErrors = createMapStore<string, string>();
export const repairing = writable<string | null>(null);
export const repairProgress = writable<number | null>(null);

/** Two-step confirmation of deleting an engine edition folder. */
export const confirmDeleteEdition = writable<{ version: string; edition: string } | null>(null);
/** Start/continue errors of a release download (translated codes). */
export const downloadErrors = createMapStore<string, string>();
/** Errors of move / folder actions per version (translated). */
export const versionActionErrors = createMapStore<string, string>();

// ---------------------------------------------------------------- listeners

let listenersReady = false;

/** Idempotent: event listeners used by the version UI (patch install ones live in lib/patchInstall). */
export async function initVersionActionListeners() {
  if (listenersReady) return;
  listenersReady = true;
  initPatchInstall();

  await listen<VerifyInstalledProgress>("verify-installed-progress", (e) => {
    const v = get(verifying);
    if (v && e.payload.version_name === v) {
      verifyProgress.set({ file: e.payload.file, done: e.payload.done_files, total: e.payload.total_files });
    }
  });

  // Repair progress rides the regular download-version events.
  await listen<DownloadProgress>("download-version", (e) => {
    const r = get(repairing);
    if (r && e.payload.version_name === r) repairProgress.set(e.payload.progress);
  });
}

// ---------------------------------------------------------------- busy guard (shared with lib/patchInstall)
export { withVersionTask };

// ---------------------------------------------------------------- choose / run / delete / move / folders

export async function chooseInstalledVersion(version: Version) {
  await invoke<void>("set_current_game_version", { versionName: version.name });
  selectedVersion.set(version.name);
}

export async function runVersion(version: Version) {
  // The backend tracker is the single source of "is running"; while any game
  // session is live no other version can be launched. Nor can a version with a
  // running engine/patch/verify operation.
  if (get(gameStatus).running || get(isVersionBusy)(version.name)) return;
  try {
    await invoke<GameStatus>("run_game", { versionName: version.name, useMain: version.name === get(mainVersion)?.name });
  } catch (e) {
    launchError.set(normalizeLaunchError(e));
    showDlgLaunchError.set(true);
  }
}

export function deleteVersion(version: Version) {
  if (get(isVersionBusy)(version.name)) return;
  removeVersion.set(version);
  showDlgRemoveVersion.set(true);
}

export async function moveVersion(version: Version) {
  if (get(isVersionBusy)(version.name)) return;
  const selected = await choosePath(() => {});
  if (!selected) return;

  versionActionErrors.delItem(version.name);
  let failed = false;
  const started = await withVersionTask(version.name, "move", async () => {
    try {
      await invoke("move_version", { versionName: version.path, dest: selected });
    } catch (e) {
      failed = true;
      versionActionErrors.setItem(version.name, translateBackendError(e, get(_) as any));
    }
  });
  if (!started || failed) return;

  updateLocalVersion(version.name, (v) => ({ ...v, installed_path: selected }));
  setTimeout(() => moveProgress.delItem(version.name), 2000);
}

export async function openGameDir(version: Version) {
  await invoke("open_explorer", { path: version.installed_path });
}
export async function openLogDir(version: Version) {
  const path = await join(version.installed_path, "appdata", "logs");
  await invoke("open_explorer", { path });
}
export async function openCrashReportsDir(version: Version) {
  const path = await join(version.installed_path, "appdata", "crashreports");
  await invoke("open_explorer", { path, createDir: true });
}

// ---------------------------------------------------------------- patches
// The install itself lives in the shared lib/patchInstall.ts (dock, startup check, versions views).

/** "Check for updates" of one installed version (shared lib/patchCheck). */
export async function checkPatches(name: string) {
  patchErrors.delItem(name);
  await checkVersionPatches(name);
}

/** Install button of the next patch: asks PatchSaveWarning first when the patch breaks saves. */
export function requestPatch(versionName: string, patch: PatchInfo) {
  if (get(isVersionBusy)(versionName)) return;
  // Only the next patch of the chain may be installed.
  if (!patch.is_next) return;
  void requestInstallPatch(versionName, patch.name);
}

export function openPatchNotes(title: string, notes: string | null | undefined) {
  patchNotesData.set({ title, notes: notes ?? null });
  showDlgPatchNotes.set(true);
}

// ---------------------------------------------------------------- integrity

export async function verifyIntegrity(name: string) {
  await withVersionTask(name, "verify", async () => {
    verifying.set(name);
    verifyProgress.set(null);
    verifyErrors.delItem(name);
    try {
      const report = await invoke<VerifyReport>("verify_installed_version", { versionName: name });
      verifyReports.setItem(name, report);
    } catch (e: any) {
      verifyErrors.setItem(name, translateBackendError(e, get(_) as any));
    } finally {
      verifying.set(null);
      verifyProgress.set(null);
    }
  });
}

export async function repairFiles(name: string) {
  await withVersionTask(name, "repair", async () => {
    const report = get(verifyReports).get(name);
    if (get(repairing)) return;
    const resume = get(appConfig).progress_download?.[name]?.repair;
    const files = report ? [...report.missing, ...report.size_mismatch, ...report.hash_mismatch] : [];
    if (!resume && files.length === 0) return;

    repairing.set(name);
    repairProgress.set(0);
    verifyErrors.delItem(name);
    try {
      if (resume) await invoke<void>("continue_download_version", { versionName: name });
      else await invoke<void>("start_repair_version", { versionName: name, files });
      if (!report) return;
      // Keep the engine part of the report until the engine is repaired.
      if (report.engine_files.length > 0 || report.engine_needs_update) {
        verifyReports.setItem(name, { ...report, missing: [], size_mismatch: [], hash_mismatch: [] });
      } else {
        verifyReports.delItem(name);
      }
    } catch (e: any) {
      verifyErrors.setItem(name, translateBackendError(e, get(_) as any));
    } finally {
      await invoke<AppConfig>("get_config").then((cfg) => appConfig.set(cfg)).catch(console.error);
      repairing.set(null);
      repairProgress.set(null);
    }
  });
}

/// Engine files from the integrity check: bring the current edition to the pin.
export async function repairEngine(name: string) {
  if (get(isVersionBusy)(name)) return;
  await runEngineOperation(name, "update", "repair_engine");
  if (!get(engineErrors).has(name)) {
    const report = get(verifyReports).get(name);
    if (report) verifyReports.setItem(name, { ...report, engine_files: [], engine_needs_update: false });
  }
}

// ---------------------------------------------------------------- engine
// Every handler re-checks isVersionBusy: a disabled button may still get the click.

export function changeEngineEdition(select: HTMLSelectElement, name: string, state: EngineState) {
  const edition = select.value;
  // The select keeps showing the edition on disk: the backend records the choice
  // only after the new engine is installed.
  select.value = state.edition;
  if (edition === state.edition || get(isVersionBusy)(name)) return;
  void runEngineOperation(name, "edition", "set_engine_edition", { edition });
}
/// "Update engine": set_engine_edition with the current edition downloads the target build.
export function updateEngine(name: string, state: EngineState) {
  if (get(isVersionBusy)(name)) return;
  void runEngineOperation(name, "update", "set_engine_edition", { edition: state.edition });
}
export function downloadSymbols(name: string) {
  if (get(isVersionBusy)(name)) return;
  void runEngineOperation(name, "symbols-download", "download_engine_symbols");
}
export function deleteSymbols(name: string) {
  if (get(isVersionBusy)(name)) return;
  void runEngineOperation(name, "symbols-delete", "delete_engine_symbols");
}
/// Two-step: the first click asks for confirmation, the second deletes.
export function deleteEdition(name: string, edition: string) {
  if (get(isVersionBusy)(name)) return;
  const c = get(confirmDeleteEdition);
  if (c?.version !== name || c.edition !== edition) {
    confirmDeleteEdition.set({ version: name, edition });
    return;
  }
  confirmDeleteEdition.set(null);
  void runEngineOperation(name, "delete-edition", "delete_engine_edition", { edition });
}

export const ENGINE_OP_LABEL_KEYS: Record<EngineOpKind, string> = {
  edition: "app.engine.ops.edition",
  update: "app.engine.ops.update",
  "symbols-download": "app.engine.ops.symbolsDownload",
  "symbols-delete": "app.engine.ops.symbolsDelete",
  "delete-edition": "app.engine.ops.deleteEdition",
};

// ---------------------------------------------------------------- download of a release

function filesProgressFromManifest(manifest: ReleaseManifest, old?: Map<string, VersionFileDownload>) {
  const map = new Map<string, VersionFileDownload>();
  for (const file of manifest.files) {
    const prev = old?.get(file.name);
    map.set(file.name, {
      downloadProgress: prev && file.size > 0 ? (prev.downloadedFileBytes / file.size) * 100 : 0,
      downloadedFileBytes: prev?.downloadedFileBytes || 0,
      totalFileBytes: file.size,
      unpackProgress: prev?.unpackProgress || 0,
      downloadSpeed: 0,
      speedValue: 0,
      sfxValue: "",
      status: prev?.status || 0,
    });
  }
  return map;
}

/** Full manifest of a release (the index stub has aggregate sizes only). */
export async function fetchVersionManifest(releaseName: string) {
  const found = get(versions).find((v) => v.name === releaseName);
  if (found?.manifest && found.manifest.files.length > 0) {
    if (!found.filesProgress || found.filesProgress.size === 0) {
      updateVersionProgress(releaseName, (version) => ({
        filesProgress: filesProgressFromManifest(found.manifest!, version.filesProgress),
      }));
    }
    return;
  }
  try {
    const manifest = await invoke<ReleaseManifest>("get_release_manifest", { releaseName });
    updateVersionProgress(releaseName, (version) => ({
      manifest,
      filesProgress: filesProgressFromManifest(manifest, version.filesProgress),
    }));
  } catch (e) {
    console.error("fetchVersionManifest failed:", e);
    // Zero-size manifest: "0 B" instead of an endless spinner when the request fails.
    updateVersionProgress(releaseName, (version) => ({
      manifest: { total_files_count: 0, total_size: 0, compressed_size: 0, files: [], deleted_files: [] } as unknown as ReleaseManifest,
      filesProgress: version.filesProgress ?? new Map(),
    }));
  }
}

function setDownloadError(name: string, message: string | null) {
  if (message) downloadErrors.setItem(name, message);
  else downloadErrors.delItem(name);
}

/// Outcome of a failed start/continue of a release download.
function applyDownloadError(name: string, error: unknown) {
  // Re-read the version to get a fresh wasCanceled flag after the async gap.
  const updated = get(versions).find((v) => v.name === name);
  if (hasErrorCode(error, "DOWNLOAD_FAILED")) {
    // Some files failed permanently — errored with Retry, NOT a pause.
    updateVersionProgress(name, () => ({ inProgress: false, isStoped: false, status: DownloadStatus.Error }));
  } else if (hasErrorCode(error, "DOWNLOAD_RESUME_REQUIRED")) {
    updateVersionProgress(name, () => ({ inProgress: false, isStoped: true, status: DownloadStatus.Pause }));
  } else if (hasErrorCode(error, "DOWNLOAD_ALREADY_RUNNING")) {
    // A download is already running (a Retry raced with it): keep the progress.
  } else if (hasErrorCode(error, "USER_CANCELLED") && !updated?.wasCanceled) {
    updateVersionProgress(name, () => ({ inProgress: false, isStoped: true }));
  } else {
    updateVersionProgress(name, () => ({ inProgress: false, isStoped: false }));
    // Refusals before the download starts (ENGINE_NOT_AVAILABLE_FOR_PLATFORM, ...).
    if (!hasErrorCode(error, "USER_CANCELLED")) setDownloadError(name, translateBackendError(error, get(_) as any));
  }
}

export type DiskCheck = { input1Checks: string | null; input2Checks: string | null; input1Needed: number; input2Needed: number };

/**
 * Start a release download. Returns the disk-space check when there is not
 * enough room (nothing started then), otherwise null.
 */
export async function startDownload(releaseName: string, engineEdition: string, engineSymbols: boolean): Promise<DiskCheck | null> {
  const check: DiskCheck = { input1Checks: null, input2Checks: null, input1Needed: 0, input2Needed: 0 };
  const version = get(versions).find((v) => v.name === releaseName);
  if (!version) return null;

  // The index stub manifest (no per-file list) cannot build the queue.
  let manifest = version.manifest;
  if (!manifest || manifest.files.length === 0) {
    try {
      manifest = await invoke<ReleaseManifest>("get_release_manifest", { releaseName });
      const m = manifest;
      updateVersionProgress(releaseName, () => ({ manifest: m }));
    } catch (e) {
      setDownloadError(releaseName, translateBackendError(e, get(_) as any));
      return null;
    }
  }

  try {
    const [installFree, downloadFree, sameVolume] = await invoke<[number, number, boolean]>("download_space", {
      install: version.installed_path, downloads: version.download_path,
    });
    // The download can outrun extraction, leaving the full queue on disk.
    check.input1Needed = manifest.total_size + (sameVolume ? manifest.compressed_size : 0);
    check.input2Needed = sameVolume ? check.input1Needed : manifest.compressed_size;
    if (installFree < check.input1Needed) check.input1Checks = "space";
    if (downloadFree < check.input2Needed) check.input2Checks = "space";
  } catch (e) {
    setDownloadError(releaseName, translateBackendError(e, get(_) as any));
    return null;
  }
  if (check.input1Checks || check.input2Checks) return check;

  // Warn (do not block) when the install path is inside a temp folder.
  await warnIfTempPath(version.installed_path);

  const m = manifest;
  updateVersionProgress(releaseName, () => ({
    inProgress: true,
    isStoped: false,
    wasCanceled: false,
    filesProgress: filesProgressFromManifest(m),
    status: DownloadStatus.DownloadFiles,
  }));
  setDownloadError(releaseName, null);

  // Engine choice only for releases that pin an engine build.
  const pinsEngine = !!manifest.engine?.version;
  try {
    await invoke<void>("start_download_version", {
      downloadPath: version.download_path,
      installPath: version.installed_path,
      versionName: version.name,
      engineEdition: pinsEngine ? engineEdition : null,
      engineSymbols: pinsEngine ? engineSymbols : null,
    });
  } catch (error: any) {
    applyDownloadError(releaseName, error);
    await refreshSavedDownload(releaseName);
  }
  return null;
}

/** Continue a paused download / retry failed files (continue_download_version). */
export async function continueDownload(version: Version) {
  // Open the file queue of this release (expandedKey = the expanded download).
  const key = remoteKey(version.name);
  if (get(expandedKey) !== key) expandedKey.set(key);

  updateVersionProgress(version.name, () => ({ inProgress: true, isStoped: false, status: DownloadStatus.DownloadFiles }));
  setDownloadError(version.name, null);
  try {
    await invoke<void>("continue_download_version", { versionName: version.name });
  } catch (error: any) {
    applyDownloadError(version.name, error);
    await refreshSavedDownload(version.name);
  }
}

async function refreshSavedDownload(name: string) {
  try {
    const cfg = await invoke<AppConfig>("get_config");
    appConfig.set(cfg);
    const v = get(versions).find((v) => v.name === name);
    if (!v || v.inProgress || v.wasCanceled) return;
    if (cfg.progress_download?.[name]) {
      updateVersionProgress(name, () => ({ isStoped: true }));
    } else {
      updateVersionProgress(name, () => ({ isStoped: false, status: DownloadStatus.Init }));
    }
  } catch (e) {
    console.error("get_config failed", e);
  }
}

async function cancelDownloadCmd(releaseName: string) {
  await invoke<void>("cancel_download_version", { releaseName });
}

export async function pauseDownload(releaseName: string) {
  await cancelDownloadCmd(releaseName);
  updateVersionProgress(releaseName, () => ({ inProgress: false, isStoped: true }));
  await refreshSavedDownload(releaseName);
}

/** Stop and drop the download (deletes the downloaded data). */
export async function cancelDownload(releaseName: string) {
  await cancelDownloadCmd(releaseName);
  try {
    await invoke<void>("remove_install_dir", { versionName: releaseName });
    await invoke<void>("remove_download_version", { versionName: releaseName });
  } catch (e) {
    setDownloadError(releaseName, translateBackendError(e, get(_) as any));
    return;
  }
  setDownloadError(releaseName, null);
  // Fresh state so no stale progress lingers after cancel.
  updateVersionProgress(releaseName, () => ({
    inProgress: false,
    isStoped: false,
    wasCanceled: true,
    downloadProgress: 0,
    downloadedFilesCnt: 0,
    totalFileCount: 0,
    downloadSpeed: 0,
    speedValue: 0,
    sfxValue: "",
    downloadCurrentFile: "",
    downloadedFileBytes: 0,
    filesProgress: new Map(),
    status: DownloadStatus.Init,
  }));
  // Keep the frontend appConfig copy in sync (prepareVersionItem reads progress_download).
  try {
    const cfg = await invoke<AppConfig>("get_config");
    appConfig.set(cfg);
  } catch (e) {
    console.error("appConfig refresh after cancel failed:", e);
  }
}

/** "Add the version name to the path" checkbox. */
export async function applyAddNamePath(version: Version, addVersionName: boolean) {
  const toggle = async (path: string, segment: string) => {
    const clean = path.replace(/[\\/]+$/, "");
    const last = Math.max(clean.lastIndexOf("/"), clean.lastIndexOf("\\"));
    const present = clean.slice(last + 1) === segment;
    if (addVersionName) return present ? path : join(path, segment);
    return present ? clean.slice(0, last + 1) : path;
  };
  const ipath = await toggle(version.installed_path, version.path);
  const dpath = await toggle(version.download_path, version.path + "_data");
  updateVersionProgress(version.name, () => ({ installed_path: ipath, download_path: dpath }));
}

export async function chooseInstallPath(version: Version, addVersionName: boolean) {
  await choosePath(async (selected) => {
    let path = selected;
    if (addVersionName) path = await join(path, version.path);
    updateVersionProgress(version.name, () => ({ installed_path: path, download_path: addVersionName ? path + "_data" : selected }));
    await warnIfTempPath(path);
  });
}

export async function chooseDownloadDataPath(version: Version) {
  await choosePath((selected) => {
    updateVersionProgress(version.name, () => ({ download_path: selected }));
  });
}

// ---------------------------------------------------------------- addons of a version (lazy, session cache)

export type VersionAddonsState = { state: "loading" | "ok" | "error"; items: InstalledView[]; error?: string };
export const versionAddons = createMapStore<string, VersionAddonsState>();

/** addons_get_state is heavy (catalog, may write): load once per session unless `force`. */
export async function loadVersionAddons(versionName: string, force = false) {
  const cur = get(versionAddons).get(versionName);
  if (!force && cur && cur.state !== "error") return;
  versionAddons.setItem(versionName, { state: "loading", items: cur?.items ?? [] });
  try {
    const st = await getAddonsState(versionName, force);
    versionAddons.setItem(versionName, { state: "ok", items: st.installed ?? [] });
  } catch (e) {
    versionAddons.setItem(versionName, { state: "error", items: [], error: translateBackendError(e, get(_) as any) });
  }
}

/** The source of an installed addon of a catalog when it is loaded now (same rule as Views/Addons). */
export function installedAddonSource(a: InstalledView): string | null {
  return a.source === "index" && a.catalog && !a.sourceState ? a.catalog : null;
}
