import { invoke } from "@tauri-apps/api/core";
import { derived, get, writable, type Readable } from "svelte/store";
import { _, locale } from "svelte-i18n";

import {
  configReady,
  localVersions,
  gameStatus,
  launcherDwnNeedUpdate,
  launcherDwnProgress,
  launcherDwnVersion,
  showDlgRestartApp,
  startupState,
} from "../store/main";
import { selectedVersion, versions } from "../store/upload";
import { checkAllInstalled, checkVersionPatches, missingPatches, missingSize, patchChecks, type PatchCheckState } from "./patchCheck";
import { initPatchInstall, installNextPatch, nextPatch, patchInstallFor, pausedNext, refreshPatchPartials } from "./patchInstall";
import {
  addonsProblems,
  addonsWarning,
  conflictsUnavailable,
  fileConflicts,
  initLaunchWarnings,
  launchableVersions,
  mergeWarning,
  openAddons,
  openConflicts,
  openMerge,
  refreshLaunchWarnings,
} from "./launch";
import { launcherUpdateError, retryLauncherUpdate } from "./launcherUpdate";
import { translateBackendError } from "./errorCodes";

/**
 * Startup checks (plan §5, concepts system/D): patch check of the selected version once the providers are reachable,
 * the problem list shown by the home stack, the strip over the compact dock and the startup dialog (SY-D1).
 */

// ---------------------------------------------------------------------------------------------------------------------
// Helpers

/** "1,3 ГБ" / "412 МБ" in the current locale. */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null) return "";
  const t = get(_);
  const loc = get(locale) ?? "ru";
  const gb = bytes / 1024 ** 3;
  const nf = new Intl.NumberFormat(loc, { maximumFractionDigits: gb >= 1 ? 1 : 0 });
  return gb >= 1 ? `${nf.format(gb)} ${t("ui.common.gb")}` : `${nf.format(bytes / 1024 ** 2)} ${t("ui.common.mb")}`;
}

/** Last installed patch of a version, or null. */
export function lastInstalledPatch(v: Version | undefined): InstalledPatch | null {
  const list = v?.installed_updates ?? [];
  return list.length ? list[list.length - 1] : null;
}

// ---------------------------------------------------------------------------------------------------------------------
// Check state

/** Patch check state of the selected version. */
export const selectedPatchCheck: Readable<PatchCheckState | undefined> = derived([patchChecks, selectedVersion], ([$c, $v]) =>
  $v ? $c.get($v) : undefined,
);

/** The launcher update is downloaded and waits for a restart (same rule as the titlebar). */
export const launcherReady = derived(
  [launcherDwnNeedUpdate, launcherDwnVersion, launcherDwnProgress],
  ([$need, $ver, $p]) => !!($need && $ver && $p >= 100),
);

/** "pending" while checking, "error" when the server or the patch check failed, else "ok". */
export const updateCheckState = derived([startupState, selectedPatchCheck], ([$s, $pc]) => {
  if ($s.providers.status === "error") return "error" as const;
  if ($pc?.state === "error") return "error" as const;
  if ($s.providers.status === "pending" || !$pc || $pc.state === "checking") return "pending" as const;
  return "ok" as const;
});

/** When the last check finished (for "checked at 14:02"). */
export const lastCheckAt = derived(selectedPatchCheck, ($pc) => ($pc && $pc.state !== "checking" ? $pc.checkedAt : null));

export function retryChecks() {
  const v = get(selectedVersion);
  void checkAllInstalled(v, true);
  refreshLaunchWarnings();
}

// ---------------------------------------------------------------------------------------------------------------------
// Problems

export type ProblemAction = { label: string; run: () => void; disabled?: boolean; hint?: string };
export type Problem = {
  id: string;
  level: "critical" | "warn";
  title: string;
  text?: string;
  action?: ProblemAction;
};

function restartApp() {
  invoke("restart_app");
}

export const problems: Readable<Problem[]> = derived(
  [
    _,
    selectedVersion,
    selectedPatchCheck,
    launcherReady,
    launcherDwnVersion,
    updateCheckState,
    startupState,
    addonsWarning,
    addonsProblems,
    fileConflicts,
    conflictsUnavailable,
    mergeWarning,
    patchInstallFor,
    gameStatus,
    launcherUpdateError,
    pausedNext,
  ],
  ([t, $sel, $pc, $ready, $lver, $check, $s, $aw, $ap, $fc, $cu, $mw, $inst, $g, $lue, $paused]) => {
    const out: Problem[] = [];
    const installing = !!$inst($sel);

    const missing = missingPatches($pc);
    if ($sel && missing.length && !installing) {
      const next = nextPatch($sel);
      const size = missingSize($pc);
      const paused = $paused($sel);
      out.push({
        id: "patches",
        level: "critical",
        title: t("ui.home.problem.patches.title", { values: { version: $sel, count: missing.length } }),
        text: t("ui.home.problem.patches.text"),
        action: {
          label: paused
            ? t("ui.home.problem.patches.resume")
            : size
              ? t("ui.home.problem.patches.actionSize", { values: { size: formatBytes(size) } })
              : t("ui.home.problem.patches.action"),
          hint: paused
            ? t("ui.home.problem.patches.pausedHint", { values: { patch: paused.patch, done: formatBytes(paused.bytes) } })
            : next
              ? t("ui.home.problem.patches.next", { values: { patch: next.name } })
              : undefined,
          run: () => void installNextPatch($sel),
          disabled: $g.running,
        },
      });
    }

    if ($ready) {
      out.push({
        id: "launcher",
        level: "critical",
        title: t("ui.home.problem.launcher.title", { values: { version: $lver ?? "" } }),
        text: installing ? t("ui.home.problem.launcher.textDeferred") : t("ui.home.problem.launcher.text"),
        action: { label: t("ui.home.problem.launcher.action"), run: restartApp, disabled: installing },
      });
    }

    // Launcher self-update failed (A6). Offline is reported once, by the "check" problem below.
    if ($lue && !$ready && $s.providers.status !== "error") {
      out.push({
        id: "launcherUpdate",
        level: "warn",
        title: t(`ui.titlebar.launcher.failed.${$lue.stage}`),
        text: $lue.error ? translateBackendError($lue.error, t) : undefined,
        action: { label: t("ui.common.retry"), run: () => void retryLauncherUpdate() },
      });
    }

    if ($check === "error") {
      const offline = $s.providers.status === "error";
      out.push({
        id: "check",
        level: "critical",
        title: t("ui.home.problem.check.title"),
        text: offline ? t("ui.home.problem.check.offline") : t("ui.home.problem.check.text", { values: { error: $pc?.error ?? "" } }),
        action: { label: t("ui.common.retry"), run: retryChecks },
      });
    }

    if (!$g.running && $aw && $ap > 0) {
      const parts: string[] = [];
      if ($aw.failed.length) parts.push(t("app.addons.launchWarning.failed", { values: { list: $aw.failed.join(", ") } }));
      if ($aw.needsConsent.length)
        parts.push(t("app.addons.launchWarning.needsConsent", { values: { list: $aw.needsConsent.join(", ") } }));
      if ($aw.revoked.length) parts.push(t("app.addons.launchWarning.revoked", { values: { list: $aw.revoked.join(", ") } }));
      out.push({
        id: "addons",
        level: "warn",
        title: t("ui.home.problem.addons.title", { values: { count: $ap } }),
        text: parts.join("; "),
        action: { label: t("ui.common.open"), run: openAddons },
      });
    }

    if (!$g.running && $aw && $fc > 0) {
      out.push({
        id: "fileConflicts",
        level: "warn",
        title: t("app.addons.launchWarning.fileConflicts", { values: { count: $fc } }),
        text: $aw.mergeFiles > 0 ? t("app.addons.launchWarning.mergeFiles", { values: { count: $aw.mergeFiles } }) : undefined,
        action: { label: t("ui.home.problem.conflicts.action"), run: openConflicts },
      });
    }

    if (!$g.running && $cu) {
      out.push({
        id: "conflictsUnavailable",
        level: "warn",
        title: t(`app.addons.launchWarning.conflictsUnavailable.${$cu}`),
        action: { label: t("ui.home.problem.conflicts.action"), run: openConflicts },
      });
    }

    if (!$g.running && $mw && $mw.unresolved > 0) {
      const parts: string[] = [];
      if ($mw.strictLaunch) parts.push(t("app.merge.launchWarningStrict"));
      if ($mw.rulesChangedAfterReport) parts.push(t("app.merge.launchWarningRulesChanged"));
      out.push({
        id: "merge",
        level: "warn",
        title: t("app.merge.launchWarning", { values: { count: $mw.unresolved } }),
        text: parts.join("; ") || undefined,
        action: { label: t("ui.common.open"), run: openMerge },
      });
    }

    return out;
  },
);

export const criticalProblems = derived(problems, ($p) => $p.filter((p) => p.level === "critical"));

/** The home problem stack is collapsed (kept for the session, not across restarts). */
export const stackCollapsed = writable(false);

/** First start (SY-D4): release chosen in "Getting started"; undefined = the first of the list. */
export const onboardingVersion = writable<string | undefined>(undefined);
export const onboardingTarget = derived([versions, onboardingVersion], ([$v, $o]) => $v.find((x) => x.name === $o) ?? $v[0]);
/** A release being downloaded (no installed version yet): the dock button shows its progress. */
export const versionDownload = derived(versions, ($v) => $v.find((x) => x.inProgress));

// ---------------------------------------------------------------------------------------------------------------------
// Startup dialog (SY-D1): every start while a critical problem exists; "don't remind until the next patch" is kept in
// the config (`startup_snooze`, stage 9 A8) as a signature of the critical problems (ids + the last known missing
// patch), so a new patch or a new kind of problem shows the dialog again.

/** Legacy localStorage key of the snooze map (before stage 9 A8), migrated into the config once. */
const SNOOZE_KEY = "gwd.startupCheck.snooze";

/** version -> signature, loaded once from the config at init; written through `set_startup_snooze`. */
let snoozeMap: Record<string, string> = {};
/** Resolves once `snoozeMap` is loaded (failures leave it empty). */
let snoozeReady: Promise<void> = Promise.resolve();

function readLegacySnooze(): Record<string, string> | null {
  try {
    const raw = localStorage.getItem(SNOOZE_KEY);
    if (raw == null) return null;
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? (parsed as Record<string, string>) : {};
  } catch {
    return {};
  }
}

async function loadSnooze(): Promise<void> {
  try {
    snoozeMap = { ...((await invoke<Record<string, string>>("get_startup_snooze")) ?? {}) };
  } catch (e) {
    console.error("startup snooze: load failed:", e);
    return;
  }
  // One-time migration from localStorage: entries go to the config, then the key is removed.
  const legacy = readLegacySnooze();
  if (legacy == null) return;
  try {
    for (const [version, signature] of Object.entries(legacy)) {
      if (typeof signature !== "string" || version in snoozeMap) continue;
      snoozeMap[version] = signature;
      await invoke("set_startup_snooze", { version, signature });
    }
    localStorage.removeItem(SNOOZE_KEY);
  } catch (e) {
    console.error("startup snooze: migration failed:", e);
  }
}

function readSnooze(): Record<string, string> {
  return snoozeMap;
}

function snoozeSignature(version: string): string {
  const list = missingPatches(get(patchChecks).get(version));
  const last = list.length ? list[list.length - 1].name : "";
  const ids = get(criticalProblems)
    .map((p) => p.id)
    .sort()
    .join(",");
  return `${ids}|${last}`;
}

export function isSnoozed(version: string | undefined): boolean {
  if (!version) return false;
  const s = readSnooze();
  return version in s && s[version] === snoozeSignature(version);
}

export function setSnooze(version: string | undefined, on: boolean) {
  if (!version) return;
  const signature = on ? snoozeSignature(version) : null;
  if (signature != null) snoozeMap[version] = signature;
  else delete snoozeMap[version];
  invoke("set_startup_snooze", { version, signature }).catch((e) => console.error("startup snooze:", e));
}

export const showStartupCheck = writable(false);

let decided = false;
const startedAt = Date.now();
/** Checks finishing later than this do not raise the dialog: it must not interrupt something already started. */
const LATE_MS = 20000;
/** Grace after the checks: the launcher update status arrives separately. */
const SETTLE_MS = 1500;

function decideStartupDialog() {
  if (decided) return;
  decided = true;
  // Browser mock only: `?noStartupCheck` keeps the screen clean for screenshots.
  if (import.meta.env.MODE === "mock" && new URLSearchParams(location.search).has("noStartupCheck")) return;
  const sel = get(selectedVersion);
  if (!sel || get(launchableVersions).length === 0) return;
  if (get(gameStatus).running) return;
  if (get(patchInstallFor)(sel)) return;
  if (get(criticalProblems).length === 0) return;
  if (isSnoozed(sel)) return;
  // The legacy "restart the launcher?" dialog goes first; ours follows once it is closed.
  if (get(showDlgRestartApp)) {
    const unsub = showDlgRestartApp.subscribe((open) => {
      if (open) return;
      queueMicrotask(() => unsub());
      if (get(criticalProblems).length > 0) showStartupCheck.set(true);
    });
    return;
  }
  showStartupCheck.set(true);
}

// ---------------------------------------------------------------------------------------------------------------------
// Init (called once from App.svelte)

let started = false;
export function initStartup() {
  if (started) return;
  started = true;
  initLaunchWarnings();
  snoozeReady = loadSnooze();
  initPatchInstall();
  // Paused patch downloads of the selected version (the "Continue" of the patches problem, stage 9 A12).
  selectedVersion.subscribe((v) => {
    if (v) void refreshPatchPartials(v);
  });

  // Patch check of every installed version (selected first) once the providers answer; later selections are checked
  // on their own (checkAllInstalled skips versions checked less than 10 min ago).
  let firstPassDone = false;
  derived([configReady, startupState, selectedVersion], ([$r, $s, $v]) => ({ ready: $r, status: $s.providers.status, v: $v })).subscribe(
    ({ ready, status, v }) => {
      if (!ready || status !== "ok") return;
      if (!firstPassDone) {
        firstPassDone = true;
        void checkAllInstalled(v);
      } else if (v && get(localVersions).has(v) && !get(patchChecks).get(v)) {
        void checkVersionPatches(v);
      }
    },
  );

  // Startup dialog: decide once, after the checks of this start have an answer.
  let timer: ReturnType<typeof setTimeout> | null = null;
  derived([configReady, updateCheckState, launchableVersions], ([$r, $c, $l]) => ({ ready: $r, check: $c, count: $l.length })).subscribe(
    ({ ready, check, count }) => {
      if (decided || !ready || timer) return;
      if (count === 0) return; // onboarding instead of the dialog (SY-D4)
      if (check === "pending") return;
      if (Date.now() - startedAt > LATE_MS) {
        decided = true;
        return;
      }
      // The snooze map comes from the config (async); the decision waits for it.
      timer = setTimeout(() => void snoozeReady.then(decideStartupDialog), SETTLE_MS);
    },
  );
}
