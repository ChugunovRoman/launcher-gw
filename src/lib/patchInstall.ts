import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { derived, get, writable } from "svelte/store";
import { _ } from "svelte-i18n";

import {
  fetchLocalVersions,
  localVersions,
  patchInstallProgress,
  patchSaveWarningContext,
  patchSaveWarningProceed,
  showDlgPatchSaveWarning,
} from "../store/main";
import { selectedVersion } from "../store/upload";
import { createMapStore } from "../store/helpers";
import { engineProgress, isVersionBusy, versionTasks, type VersionTask } from "../store/engine";
import { showDlgFactionPatchApply, factionPatchContext } from "../store/factionSettings";
import { inspectFactionPatch } from "./factionSettings";
import { refreshEngineState } from "./engine";
import { translateBackendError } from "./errorCodes";
import { checkVersionPatches, missingPatches, patchChecks } from "./patchCheck";
import { formatSpeedBytesPerSec } from "../utils/dwn";

/**
 * Shared patch install (plan §5): the dock "Update and play", the startup check and the versions views.
 * Same backend calls as the old Versions.svelte handlers (`start_install_patch`, `cancel_install_patch`).
 *
 * Interface for other views:
 * - `installNextPatch(versionName)` — next missing patch of the version (asks PatchSaveWarning when it breaks saves);
 * - `requestInstallPatch(versionName, patchName)` — a given patch, with the same save warning;
 * - `installPatch(versionName, patchName)` — a given patch, no questions;
 * - `cancelInstallPatch(versionName)`;
 * - stores `installingPatch`, `patchInstallErrors`, `patchDownloadInfo`; global progress stays in `patchInstallProgress`.
 */

export type PatchDownloadInfo = { file: string; bytes: number; totalBytes: number; speedValue: number; sfxValue: string };

/** The patch being installed from this UI (null when idle). */
export const installingPatch = writable<{ version: string; patch: string } | null>(null);
/** Byte progress of the download stage of the current install. */
export const patchDownloadInfo = writable<PatchDownloadInfo | null>(null);
/** Last install error per version (already translated). */
export const patchInstallErrors = createMapStore<string, string>();

/** Mark a long-running task of an installed version (isVersionBusy) for the duration of `fn`. False when busy. */
export async function withVersionTask(name: string, task: VersionTask, fn: () => Promise<void>): Promise<boolean> {
  if (get(isVersionBusy)(name)) return false;
  versionTasks.setItem(name, task);
  try {
    await fn();
  } finally {
    versionTasks.delItem(name);
  }
  return true;
}

let listenersStarted = false;
/** Idempotent: byte progress (`download-speed-status`) and the save-warning "continue" signal. */
export function initPatchInstall() {
  if (listenersStarted) return;
  listenersStarted = true;

  listen<[string, string, number, number, number]>("download-speed-status", (e) => {
    const cur = get(installingPatch);
    const [versionName, fileName, bytes, totalBytes, speed] = e.payload;
    if (cur && versionName === cur.version) {
      const [speedValue, sfxValue] = formatSpeedBytesPerSec(speed);
      patchDownloadInfo.set({ file: fileName, bytes, totalBytes, speedValue, sfxValue });
    }
  }).catch((e) => console.error("patchInstall: listen download-speed-status", e));

  patchInstallProgress.subscribe((p) => {
    if (p && p.stage !== "download") patchDownloadInfo.set(null);
  });

  // PatchSaveWarning lives at the app root. Only a warning opened by this module is consumed here (store subscribers
  // run synchronously, before the effect of Versions.svelte reads the signal), the others are left to their owner.
  patchSaveWarningProceed.subscribe((ctx) => {
    if (!ctx || !pendingWarning) return;
    if (ctx.version !== pendingWarning.version || ctx.patchName !== pendingWarning.patchName) return;
    pendingWarning = null;
    patchSaveWarningProceed.set(null);
    void runInstall(ctx.version, ctx.patchName, true);
  });
  showDlgPatchSaveWarning.subscribe((open) => {
    // Closed without "continue": forget it on the next tick (continue sets the signal right after closing).
    if (!open && pendingWarning) {
      const p = pendingWarning;
      setTimeout(() => {
        if (pendingWarning === p) {
          pendingWarning = null;
          if (chain?.version === p.version) chain = null;
        }
      }, 0);
    }
  });
}

let pendingWarning: { version: string; patchName: string } | null = null;

function t(key: string, values?: Record<string, any>): string {
  return get(_)(key, values ? { values } : undefined);
}

/** The next patch to install: `is_next` of the check result, else the first missing one. */
export function nextPatch(versionName: string): PatchInfo | null {
  const list = missingPatches(get(patchChecks).get(versionName));
  return list.find((p) => p.is_next) ?? list[0] ?? null;
}

/**
 * Running patch chain: every missing patch of `version` one by one, then the game when `launch`. Stops on an error,
 * a cancel, an engine failure or a save warning closed without "continue".
 */
let chain: { version: string; launch: boolean } | null = null;

/** Install all missing patches of a version in order (runs the patch check first when there is no result yet). */
export async function installNextPatch(versionName: string): Promise<void> {
  await startChain(versionName, false);
}

/** "Update and play": all missing patches, then the game. */
export async function updateAndPlay(versionName: string): Promise<void> {
  await startChain(versionName, true);
}

async function startChain(versionName: string, launch: boolean) {
  // A chain waiting on nothing (lost dialog etc.) must not block a new one.
  if (get(installingPatch) || pendingWarning) return;
  if (get(isVersionBusy)(versionName)) return;
  if (!get(patchChecks).get(versionName)?.result) await checkVersionPatches(versionName);
  if (get(installingPatch) || pendingWarning) return;
  chain = { version: versionName, launch };
  await continueChain(versionName);
}

async function continueChain(versionName: string) {
  if (!chain || chain.version !== versionName) return;
  // Unknown state after a failed re-check: stop instead of launching or reinstalling blindly.
  if (get(patchChecks).get(versionName)?.state !== "ok") {
    chain = null;
    return;
  }
  const next = nextPatch(versionName);
  if (next) {
    await requestInstallPatch(versionName, next.name);
    return;
  }
  const launch = chain.launch;
  chain = null;
  if (launch) {
    // Dynamic import: launch.ts pulls the version stores this module is imported with.
    const { launchApp } = await import("./launch");
    if (get(selectedVersion) === versionName) await launchApp();
  }
}

/** Install a patch; a save-breaking one asks PatchSaveWarning first. */
export async function requestInstallPatch(versionName: string, patchName: string): Promise<void> {
  if (get(installingPatch) || pendingWarning) return;
  const info = get(patchChecks)
    .get(versionName)
    ?.result?.patches.find((p) => p.name === patchName);
  if (info?.breaks_saves) {
    initPatchInstall();
    pendingWarning = { version: versionName, patchName };
    patchSaveWarningContext.set({ version: versionName, patchName });
    showDlgPatchSaveWarning.set(true);
    return;
  }
  await runInstall(versionName, patchName);
}

async function runInstall(versionName: string, patchName: string, savesConfirmed = false) {
  if (!get(localVersions).get(versionName)) {
    patchInstallErrors.setItem(versionName, t("app.patches.installVersionGone"));
    if (chain?.version === versionName) chain = null;
    return;
  }
  lastInstallOk = false;
  const started = await installPatch(versionName, patchName, savesConfirmed);
  if (pendingWarning) return;
  // The chain goes on only after the version task is released (isVersionBusy).
  if (chain?.version !== versionName) return;
  if (started && lastInstallOk) await continueChain(versionName);
  else chain = null;
}

/** Result of the last doInstall: installed without errors (the engine step included). */
let lastInstallOk = false;

/** Install a patch right away (no save warning). Returns false when the version is busy. */
export function installPatch(versionName: string, patchName: string, savesConfirmed = false): Promise<boolean> {
  if (get(installingPatch)) return Promise.resolve(false);
  initPatchInstall();
  return withVersionTask(versionName, "patch", () => doInstall(versionName, patchName, savesConfirmed));
}

async function doInstall(name: string, patchName: string, savesConfirmed: boolean) {
  installingPatch.set({ version: name, patch: patchName });
  patchInstallErrors.delItem(name);
  // Fresh 0% bar right away instead of the stale "done" of a previous install.
  patchInstallProgress.set({ stage: "download", version: name, file: "", file_progress: 0, total_progress: 0 });
  patchDownloadInfo.set(null);

  try {
    const result = await invoke<PatchInstallResult>("start_install_patch", { versionName: name, patchName, savesConfirmed });
    // The patch is installed even when its engine step failed (the engine block offers "Update engine").
    if (result?.engine_error) {
      patchInstallErrors.setItem(
        name,
        t("app.patches.engineFailed", {
          version: result.engine_version ?? "",
          error: translateBackendError(result.engine_error, get(_)),
        }),
      );
    }
    await fetchLocalVersions();
    await checkVersionPatches(name);
    await offerPatchSettings(name, patchName, true);
    // A pause that came too late to stop the download (unpacking, verifying) still stops the chain.
    lastInstallOk = !result?.engine_error && !pausing.has(name);
  } catch (e) {
    if (String(e).includes("PATCH_SAVE_CONFIRMATION_REQUIRED")) {
      pendingWarning = { version: name, patchName };
      patchSaveWarningContext.set(pendingWarning);
      showDlgPatchSaveWarning.set(true);
      return;
    }
    // A pause is a cancel that keeps the downloaded files: no error, the next install resumes.
    if (!(pausing.has(name) && String(e).includes("USER_CANCELLED"))) patchInstallErrors.setItem(name, translateBackendError(e, get(_)));
  } finally {
    pausing.delete(name);
    installingPatch.set(null);
    patchInstallProgress.set(null);
    patchDownloadInfo.set(null);
    engineProgress.delItem(name);
    await refreshEngineState(name);
    await refreshPatchPartials(name);
  }
}

export async function cancelInstallPatch(versionName: string) {
  await invoke<void>("cancel_install_patch", { versionName });
}

// ---------------------------------------------------------------------------------------------------------------------
// Pause / resume (stage 9 A12): the backend keeps the files of a stopped install in `.patches/<patch>` and the next
// install of that patch continues from them.

export type PatchPartial = { patch: string; bytes: number };

/** Downloads of patches left on disk, per version. */
export const patchPartials = createMapStore<string, PatchPartial[]>();
const pausing = new Set<string>();

export async function refreshPatchPartials(versionName: string) {
  try {
    patchPartials.setItem(versionName, await invoke<PatchPartial[]>("get_patch_partials", { versionName }));
  } catch (e) {
    console.warn("get_patch_partials:", e);
  }
}

/** Stop the download keeping what is downloaded; "Update" continues it. */
export async function pauseInstallPatch(versionName: string) {
  pausing.add(versionName);
  await cancelInstallPatch(versionName);
}

/** Drop the downloaded part of a paused patch. */
export async function discardPatchDownload(versionName: string, patchName: string) {
  try {
    await invoke<void>("discard_patch_download", { versionName, patchName });
  } finally {
    await refreshPatchPartials(versionName);
  }
}

/** The paused download of the next patch of a version (what "Update" would continue), else null. */
export const pausedNext = derived([patchPartials, patchChecks], ([$p, _c]) => (versionName: string | undefined) => {
  if (!versionName) return null;
  const next = nextPatch(versionName);
  return (next && $p.get(versionName)?.find((x) => x.patch === next.name)) || null;
});

/**
 * "Apply the faction editor settings this patch changed?" dialog. Silent when the patch carries none; `unsolicited`
 * (raised by an install) also skips players who never saved the editor. Failures are only logged.
 */
export async function offerPatchSettings(versionName: string, patchName: string, unsolicited = false) {
  if (get(showDlgFactionPatchApply)) return;
  try {
    const inspect = await inspectFactionPatch(versionName, patchName);
    if (!inspect || inspect.fields.length === 0) return;
    if (unsolicited && !inspect.hasPlayerConfig) return;
    factionPatchContext.set({
      versionName,
      patchName,
      fields: inspect.fields,
      hasPlayerConfig: inspect.hasPlayerConfig,
      appliedAt: inspect.appliedAt,
    });
    showDlgFactionPatchApply.set(true);
  } catch (e) {
    console.error("fe_patch_inspect failed:", e);
  }
}

/** Patch install running for a version (this UI or backend events): progress in 0..100, else null. */
export const patchInstallFor = derived([patchInstallProgress, installingPatch], ([$p, $inst]) => (name: string | undefined) => {
  if (!name) return null;
  if ($p && $p.version === name && $p.stage !== "done" && $p.stage !== "error") {
    return { patch: $inst?.version === name ? $inst.patch : fileToPatch($p.file), progress: $p.total_progress, stage: $p.stage };
  }
  if ($inst && $inst.version === name) return { patch: $inst.patch, progress: 0, stage: "download" as const };
  return null;
});

function fileToPatch(file: string): string {
  return (file || "").replace(/\.(zip|7z)$/i, "");
}
