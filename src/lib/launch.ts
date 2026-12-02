import { invoke } from "@tauri-apps/api/core";
import { join } from "@tauri-apps/api/path";
import { derived, get, writable } from "svelte/store";

import { gameStatus, launchError, localVersions, showDlgLaunchError } from "../store/main";
import { navigate, openSection } from "../store/menu";
import { mainVersion, selectedVersion } from "../store/upload";
import { isVersionBusy } from "../store/engine";
import { addonsOpenTab, addonsRevision } from "../store/addons";
import { normalizeLaunchError } from "./main";
import { getMergeWarning, type MergeWarning } from "./merge";
import { getAddonsWarning, type AddonsWarning } from "./addons";

/**
 * Launch logic (moved from Components/LaunchBtn.svelte): used by the dock button, F5 and the problem stack.
 * Game liveness is owned by the backend GameTracker ($gameStatus mirrors it); here we only send run_game.
 */

// ---------------------------------------------------------------------------------------------------------------------
// Launch warnings: merge conflicts of the last start's report and addons that will not work at the next start.

export const mergeWarning = writable<MergeWarning | null>(null);
export const addonsWarning = writable<AddonsWarning | null>(null);

/** Distinct addons with a problem (failed at the last start, waiting for plugin consent, revoked). */
export const addonsProblems = derived(addonsWarning, ($w) =>
  $w ? new Set([...$w.failed, ...$w.needsConsent, ...$w.revoked]).size : 0,
);
/** Files of several enabled addons decided only by their order (not merged, no rule of the player). */
export const fileConflicts = derived(addonsWarning, ($w) => $w?.fileConflicts ?? 0);
/** No gw_merge plan: the conflicts of files are unknown. noBase is not told (state before the first start). */
const CONFLICTS_UNAVAILABLE_SHOWN = ["noTool", "tooOld", "failed"];
export const conflictsUnavailable = derived(addonsWarning, ($w) =>
  CONFLICTS_UNAVAILABLE_SHOWN.includes($w?.fileConflictsUnavailable ?? "") ? $w!.fileConflictsUnavailable : "",
);

let warningsStarted = false;
let mergeSeq = 0;
let addonsSeq = 0;

/** Re-read both warnings for the selected version (only the last answer counts). */
export function refreshLaunchWarnings() {
  const version = get(selectedVersion);
  const running = get(gameStatus).running;
  const ms = ++mergeSeq;
  const as = ++addonsSeq;
  if (running || !version) {
    mergeWarning.set(null);
    addonsWarning.set(null);
    return;
  }
  getMergeWarning(version)
    .then((w) => ms === mergeSeq && mergeWarning.set(w))
    .catch((e) => {
      console.error("merge warning:", e);
      if (ms === mergeSeq) mergeWarning.set(null);
    });
  getAddonsWarning(version)
    .then((w) => as === addonsSeq && addonsWarning.set(w))
    .catch((e) => {
      console.error("addons warning:", e);
      if (as === addonsSeq) addonsWarning.set(null);
    });
}

/**
 * Idempotent. Warnings are read for the selected version, again when the game exits (it rewrites the report) and
 * after every change in the view "Addons" (addonsRevision).
 */
export function initLaunchWarnings() {
  if (warningsStarted) return;
  warningsStarted = true;
  let lastKey = "";
  derived([selectedVersion, addonsRevision, gameStatus], ([$v, $rev, $g]) => `${$v ?? ""}|${$rev}|${$g.running}`).subscribe(
    (key) => {
      if (key === lastKey) return;
      lastKey = key;
      refreshLaunchWarnings();
    },
  );
}

export function openAddons() {
  openSection("addons");
}
export function openConflicts() {
  addonsOpenTab.set("conflicts");
  openSection("addons");
}
export function openMerge() {
  openSection("merge");
}

// ---------------------------------------------------------------------------------------------------------------------
// Launch

/** An operation of the version (engine, patch, verify, move, removal) blocks the launch. */
export const selectedBusy = derived([selectedVersion, isVersionBusy], ([$v, $busy]) => !!$v && $busy($v));

/** Every launchable version: installed ones + the one next to the launcher (it is in localVersions too). */
export const launchableVersions = derived([localVersions, mainVersion], ([$local, $main]) => {
  const list = [...$local.values()];
  if ($main && !$local.has($main.name)) list.push($main);
  return list;
});

/** Version object of the current selection. */
export const selectedVersionInfo = derived([selectedVersion, localVersions, mainVersion], ([$v, $local, $main]) => {
  if (!$v) return undefined;
  return $local.get($v) ?? ($main?.name === $v ? $main : undefined);
});

/** Same as the old LaunchBtn.launchApp. */
export async function launchApp() {
  const main = get(mainVersion);
  const selected = get(selectedVersion);
  if (!main && !selected) {
    openSection("versions");
    return;
  }
  if (get(gameStatus).running) return;
  if (get(selectedBusy)) return;

  // Only treat the launch as "main version" when the selection IS the main version.
  const useMain = !!main && selected === main.name;
  const versionName = useMain ? null : selected;
  if (!useMain && !versionName) {
    openSection("versions");
    return;
  }
  if (!useMain && versionName && !get(localVersions).get(versionName)) {
    console.error("Selected version not found in localVersions:", versionName);
    return;
  }

  try {
    await invoke<GameStatus>("run_game", { versionName, useMain });
  } catch (e) {
    launchError.set(normalizeLaunchError(e));
    showDlgLaunchError.set(true);
  }
}

/** Choose the version for launching (same as "Choose" on the versions page). */
export async function chooseVersion(name: string) {
  await invoke<void>("set_current_game_version", { versionName: name });
  selectedVersion.set(name);
}

// ---------------------------------------------------------------------------------------------------------------------
// Session timer ("In game 00:42"): when the game started, as seen by this launcher session.

export const gameStartedAt = writable<number | null>(null);
gameStatus.subscribe((s) => {
  if (s.running && get(gameStartedAt) === null) gameStartedAt.set(Date.now());
  if (!s.running) gameStartedAt.set(null);
});

// ---------------------------------------------------------------------------------------------------------------------
// Folders / pages of a version

export async function openGameDir(v: Version) {
  await invoke("open_explorer", { path: v.installed_path });
}
export async function openLogDir(v: Version) {
  const path = await join(v.installed_path, "appdata", "logs");
  await invoke("open_explorer", { path });
}
export async function openCrashDir(v: Version) {
  const path = await join(v.installed_path, "appdata", "crashreports");
  await invoke("open_explorer", { path, createDir: true });
}
export async function openSavesDir(v: Version) {
  const path = await join(v.installed_path, "appdata", "savedgames");
  await invoke("open_explorer", { path, createDir: true });
}
export function openVersionPage(name: string, anchor?: string) {
  navigate("version", anchor ? { name, anchor } : { name });
}
