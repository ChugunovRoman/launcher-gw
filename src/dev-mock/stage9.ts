// Dev-mock handlers of stage 9 (vite --mode mock only): the launcher update
// state (A6) and the token check (A7). Hooked into core.ts by the lead:
// `...stage9Handlers` in the handler table.
//
// - scenario=offline: the last launcher update failed at the "check" stage;
//   "Retry" in the titlebar fails again and emits `launcher-update-error`.
// - Tokens: github answers ok with scopes, gitlab — 401 in default,
//   offline — a network error, clean — ok for both.
import { emitSync } from "./event";
import { isOffline, restartDialog, scenario } from "./scenario";

const OFFLINE_ERROR = { stage: "check", error: "error sending request for url (raw.githubusercontent.com): connection timed out" };

let updateState: { status: string; version: string | null; stage: string | null; error: string | null } = isOffline
  ? { status: "error", version: null, stage: OFFLINE_ERROR.stage, error: OFFLINE_ERROR.error }
  : { status: restartDialog ? "ready" : "latest", version: restartDialog ? "0.3.8" : null, stage: null, error: null };

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Run params presets of the player (stage 9 A13). */
let runPresets: { name: string; params: any }[] = [];

/** Paused patch downloads (stage 9 A12): Global War Dev has 0.5.5-patch6 half downloaded in the default scenario. */
let partials: Record<string, { patch: string; bytes: number }[]> =
  scenario === "default" ? { "Global War Dev": [{ patch: "0.5.5-patch6", bytes: 312 * 1024 * 1024 }] } : {};

export const stage9Handlers: Record<string, (args: any) => unknown> = {
  get_patch_partials: ({ versionName }: { versionName: string }) => partials[versionName] ?? [],
  discard_patch_download: ({ versionName, patchName }: { versionName: string; patchName: string }) => {
    partials = { ...partials, [versionName]: (partials[versionName] ?? []).filter((p) => p.patch !== patchName) };
    return null;
  },
  // Run params page (stage 9 A13): presets of the player and the preview of the command line.
  get_run_presets: () => [...runPresets],
  save_run_preset: ({ name, params }: { name: string; params: any }) => {
    const n = String(name ?? "").trim();
    if (!n || n.length > 60) throw new Error("RUN_PRESET_BAD_NAME");
    runPresets = [...runPresets.filter((p) => p.name !== n), { name: n, params }];
    return [...runPresets];
  },
  delete_run_preset: ({ name }: { name: string }) => {
    runPresets = runPresets.filter((p) => p.name !== name);
    return [...runPresets];
  },
  preview_run_params: ({ params }: { params: any }) => {
    const flags: [boolean, string][] = [
      [params?.check_no_staging, "-no_staging"],
      [params?.check_spawner, "-dbg"],
      [params?.check_without_cache, "-noprefetch"],
      [params?.checks, "-checks"],
      [params?.ui_debug, "-uidbg"],
      [params?.debug_spawn, "-dbgsspwn"],
    ];
    return [...flags.filter(([on]) => on).map(([, f]) => f), ...String(params?.cmd_params ?? "").split(/\s+/).filter(Boolean)];
  },
  get_launcher_update_state: () => ({ ...updateState }),

  // Same answers as core.ts `update`, plus the state and the error event of A6.
  update: () => {
    if (isOffline) {
      updateState = { status: "error", version: null, stage: OFFLINE_ERROR.stage, error: OFFLINE_ERROR.error };
      emitSync("launcher-update-error", OFFLINE_ERROR);
      throw `UPDATE_CHECK_FAILED: ${OFFLINE_ERROR.error}`;
    }
    updateState = restartDialog
      ? { status: "ready", version: "0.3.8", stage: null, error: null }
      : { status: "latest", version: null, stage: null, error: null };
    return restartDialog;
  },

  check_provider_token: async ({ providerId }: { providerId?: string }) => {
    await sleep(600);
    if (isOffline) return { ok: false, login: null, scopes: [], error: "TOKEN_NETWORK" };
    if (providerId === "github") return { ok: true, login: "gw-dev", scopes: ["repo", "workflow"], error: null };
    if (providerId === "gitlab") {
      return scenario === "clean"
        ? { ok: true, login: "gw-dev", scopes: ["api", "write_repository"], error: null }
        : { ok: false, login: null, scopes: [], error: "TOKEN_INVALID" };
    }
    return { ok: false, login: null, scopes: [], error: "TOKEN_UNKNOWN_PROVIDER" };
  },
};
