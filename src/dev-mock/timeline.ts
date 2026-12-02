/// <reference types="vite/client" />
// The events the backend would send after the start, by scenario, and `?view=` (vite --mode mock only).
import { emitSync } from "./event";
import { DEV } from "./fixtures";
import { scenario, startParams, startView, withProblems } from "./scenario";

let started = false;
const MB = 1024 * 1024;
const LAUNCHER_NEXT = "0.3.8";
const LAUNCHER_SIZE = 14 * MB;

/** Started by the first `invoke` (after `init()` registered the listeners of lib/*). Idempotent. */
export function startTimeline() {
  if (started) return;
  started = true;

  if (withProblems) {
    setTimeout(() => {
      // 2 patches for the chosen version (badge of the version card / menu)
      emitSync("patches-available", [DEV, 2]);
    }, 900);
  }

  if (scenario === "default") {
    setTimeout(() => {
      // The launcher 0.3.8 is downloaded and waits for a restart
      emitSync("download-launcher-status", [LAUNCHER_NEXT, LAUNCHER_SIZE, LAUNCHER_SIZE]);
      emitSync("launcher-new-version", LAUNCHER_NEXT);
    }, 1200);
  }

  if (scenario === "downloading") startDownloading();

  const view = startView;
  if (view) setTimeout(() => void openView(view), 700);
}

/** A patch install in progress and the launcher update downloading: progress events on a loop. */
function startDownloading() {
  const patch = "0.5.5-patch6";
  const file = `${patch}.zip`;
  let tick = 0;
  setInterval(() => {
    tick = (tick + 1) % 60;
    const total = Math.min(100, (tick / 50) * 100);
    const stage: PatchInstallProgress["stage"] = tick < 40 ? "download" : tick < 50 ? "unpack" : "done";
    emitSync("patch-install-progress", {
      stage,
      version: DEV,
      file,
      file_progress: stage === "download" ? (tick / 40) * 100 : 100,
      total_progress: total,
      error: null,
    } satisfies PatchInstallProgress);
    if (tick % 10 === 0) emitSync("patch-install-log", `[${new Date().toLocaleTimeString()}] ${stage}: ${file} (${Math.round(total)}%)`);
    const bytes = Math.min(LAUNCHER_SIZE, Math.round(((tick % 30) / 30) * LAUNCHER_SIZE));
    emitSync("download-launcher-status", [LAUNCHER_NEXT, bytes, LAUNCHER_SIZE]);
  }, 400);
}

/**
 * `?view=<name>` (+ `?params=<json>`): opens a view through the router of the app (src/store/menu.ts):
 * `openSection(view, params)`, else `currentView.select(view, params)`, else `currentView.set(view)`.
 * Silent when the store is gone or looks different.
 */
async function openView(view: string, params: Record<string, unknown> = startParams) {
  try {
    // A glob, not an import: a renamed / removed store must not break the build of the mock.
    const loader = import.meta.glob("../store/menu.ts")["../store/menu.ts"];
    if (!loader) return;
    const menu: any = await loader();
    const store = menu?.currentView;
    if (typeof menu?.openSection === "function") menu.openSection(view, params);
    else if (store && typeof store.select === "function") store.select(view, params);
    else if (store && typeof store.set === "function") store.set(view);
  } catch (e) {
    console.info("[mock] ?view ignored:", e);
  }
}

const w = window as any;
w.__mock = w.__mock ?? {};
w.__mock.openView = (view: string, params: Record<string, unknown> = {}) => void openView(view, params);
