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

export const stage9Handlers: Record<string, (args: any) => unknown> = {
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
