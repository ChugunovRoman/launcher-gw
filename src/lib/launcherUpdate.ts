// Launcher self-update state for the UI (stage 9 A6): the last state from the
// backend (`get_launcher_update_state`) plus the `launcher-update-error` event,
// so a subscriber that mounts late still sees a failed check / download.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { derived, writable, type Readable } from "svelte/store";
import { runLauncherUpdate } from "./main";

export type LauncherUpdateStatus = "idle" | "checking" | "downloading" | "ready" | "latest" | "error";
export type LauncherUpdateStage = "check" | "download" | "verify";

/** `get_launcher_update_state` (handlers/updater.rs). */
export interface LauncherUpdateState {
  status: LauncherUpdateStatus;
  version: string | null;
  stage: LauncherUpdateStage | null;
  error: string | null;
}

/** Payload of the `launcher-update-error` event. */
export interface LauncherUpdateError {
  stage: LauncherUpdateStage;
  error: string;
}

const IDLE: LauncherUpdateState = { status: "idle", version: null, stage: null, error: null };

const state = writable<LauncherUpdateState>(IDLE);

/** The full last known state. */
export const launcherUpdateState: Readable<LauncherUpdateState> = { subscribe: state.subscribe };

/** The failure of the last update run, null when the last run did not fail. */
export const launcherUpdateError: Readable<LauncherUpdateError | null> = derived(state, (s) =>
  s.status === "error" ? { stage: s.stage ?? "check", error: s.error ?? "" } : null,
);

let initialized = false;
let retrying = false;

/** Idempotent: reads the current state once and subscribes to the error event. */
export async function initLauncherUpdate(): Promise<void> {
  if (initialized) return;
  initialized = true;
  try {
    await listen<LauncherUpdateError>("launcher-update-error", (event) => {
      state.update((s) => ({ ...s, status: "error", stage: event.payload.stage, error: event.payload.error }));
    });
  } catch (e) {
    console.error("launcher-update-error listen failed:", e);
  }
  await refreshLauncherUpdateState();
}

/** Re-read the state from the backend (keeps the current one when the command fails). */
export async function refreshLauncherUpdateState(): Promise<void> {
  try {
    const s = await invoke<LauncherUpdateState | null>("get_launcher_update_state");
    if (s && typeof s.status === "string") state.set({ ...IDLE, ...s });
  } catch (e) {
    console.error("get_launcher_update_state failed:", e);
  }
}

/** "Retry" of the titlebar: runs the same update as the startup check. */
export async function retryLauncherUpdate(): Promise<void> {
  if (retrying) return;
  retrying = true;
  state.set({ ...IDLE, status: "checking" });
  try {
    await runLauncherUpdate();
  } finally {
    retrying = false;
    await refreshLauncherUpdateState();
  }
}
