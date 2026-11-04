import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Event } from "@tauri-apps/api/event";
import { get } from "svelte/store";
import { engineErrors, engineOps, engineProgress, engineStates, isVersionBusy } from "../store/engine";
import { fetchLocalVersions } from "../store/main";
import { errorText } from "./errorCodes";

// Engine editions / debug symbols of installed versions
// (plans/launcher/engine-distribution-fixes-plan.md §2, §5).

/// Canonical editions (`utils::engine::ENGINE_EDITIONS`), labels `app.engine.editions.*`.
export const ENGINE_EDITIONS = ["release", "debug", "mixed", "mastergold"] as const;
export const DEFAULT_ENGINE_EDITION = "release";

/// Operations that download and can be cancelled (`cancel_engine_operation`).
const CANCELLABLE_OPS: EngineOpKind[] = ["edition", "update", "symbols-download"];

export function isCancellableEngineOp(op: EngineOpKind | null | undefined): boolean {
  return !!op && CANCELLABLE_OPS.includes(op);
}

const unlisten: Map<string, () => void> = new Map();

export async function initEngineListeners() {
  if (unlisten.size > 0) return;

  unlisten.set(
    "engine-download-progress",
    await listen("engine-download-progress", (e: Event<EngineDownloadProgress>) => {
      engineProgress.setItem(e.payload.version_name, e.payload);
    }),
  );
}

/// Re-read the engine state of an installed version. A failed command means
/// "no engine block" (contract §5), so the state is dropped then.
export async function refreshEngineState(versionName: string) {
  try {
    const state = await invoke<EngineState>("get_engine_state", { versionName });
    engineStates.setItem(versionName, state);
  } catch (e) {
    console.warn("get_engine_state failed:", versionName, e);
    engineStates.delItem(versionName);
  }
}

/// Run one engine command of a version. Refused while the version is busy
/// (`isVersionBusy`); the error stays in `engineErrors` until the next run.
export async function runEngineOperation(versionName: string, op: EngineOpKind, command: string, args: Record<string, unknown> = {}) {
  if (get(isVersionBusy)(versionName)) return;
  engineOps.setItem(versionName, op);
  engineErrors.delItem(versionName);
  engineProgress.delItem(versionName);
  try {
    await invoke<void>(command, { versionName, ...args });
  } catch (e) {
    engineErrors.setItem(versionName, errorText(e));
  } finally {
    engineOps.delItem(versionName);
    engineProgress.delItem(versionName);
    await refreshEngineState(versionName);
    // The commands update engine_edition / engine_pin of the version record.
    try {
      await fetchLocalVersions();
    } catch (e) {
      console.error("fetchLocalVersions after an engine operation failed:", e);
    }
  }
}

export async function cancelEngineOperation(versionName: string) {
  try {
    await invoke<void>("cancel_engine_operation", { versionName });
  } catch (e) {
    console.error("cancel_engine_operation failed:", e);
  }
}

/// Byte progress (0..100) of an engine download / extraction step.
export function engineProgressPercent(p: EngineDownloadProgress | undefined): number {
  if (!p || p.total_bytes <= 0) return 0;
  return Math.min(100, (p.bytes / p.total_bytes) * 100);
}
