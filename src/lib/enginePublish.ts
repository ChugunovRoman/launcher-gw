import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Event } from "@tauri-apps/api/event";
import { get } from "svelte/store";
import {
  enginePublish,
  showDlgEnginePublish,
  updateEnginePublish,
  createEnginePublishState,
  emptyPhase,
  ENGINE_PUBLISH_LOG_LIMIT,
} from "../store/enginePublish";
import { errorText, hasErrorCode } from "./errorCodes";

// Engine publish dev flow («Залить движок», plan §4.5). Same pattern as
// lib/patchUpload.ts: listeners registered once in init.ts, state in a global
// store so the dialog can be closed/reopened without losing progress.

const unlisten: Map<string, () => void> = new Map();

export async function initEnginePublishListeners() {
  if (unlisten.size > 0) return;

  unlisten.set(
    "engine-publish-progress",
    await listen("engine-publish-progress", (e: Event<EnginePublishProgress>) => handleProgress(e.payload)),
  );
  unlisten.set(
    "engine-publish-log",
    await listen("engine-publish-log", (e: Event<EnginePublishLog>) => handleLog(e.payload)),
  );
}

function handleProgress(p: EnginePublishProgress) {
  // Progress of one publish only: stragglers of another release are dropped
  // without publishing a new state object.
  const s = get(enginePublish);
  if (s.status !== "running" || s.releaseName !== p.release_name) return;

  updateEnginePublish((st) => {
    const phase = st[p.phase];
    st[p.phase] = {
      done: p.done,
      total: p.total,
      files: new Map(phase.files).set(p.name, { bytes_done: p.bytes_done, bytes_total: p.bytes_total }),
    };
  });
}

/// `engine-publish-log` line of the publish shown in the dialog. Routed by
/// release name only (not by status): the final cancelled / failed line may
/// arrive around the moment the invoke settles.
function handleLog(p: EnginePublishLog) {
  if (get(enginePublish).releaseName !== p.release_name) return;
  updateEnginePublish((s) => {
    s.log = [...s.log.slice(-(ENGINE_PUBLISH_LOG_LIMIT - 1)), p.message];
  });
}

/// Open the dialog for `releaseName`. A running publish (of any release) and
/// the last result of the same release stay on screen; another release starts
/// from a fresh state that keeps the already loaded xray-16 version list.
export function openEnginePublish(releaseName: string) {
  const s = get(enginePublish);
  if (s.status !== "running" && s.releaseName !== releaseName) {
    const fresh = createEnginePublishState(releaseName);
    if (s.versions.length > 0) {
      fresh.versions = s.versions;
      fresh.selectedVersion = s.selectedVersion;
      fresh.status = "ready";
    }
    enginePublish.set(fresh);
  }
  showDlgEnginePublish.set(true);
}

/// Load the xray-16 versions with engine artifacts (`force` bypasses the cache).
export async function loadEngineSourceVersions(force = false) {
  if (get(enginePublish).status === "running") return;
  updateEnginePublish((s) => {
    s.status = "loading";
    s.error = null;
  });
  try {
    const versions = await invoke<EngineSourceVersion[]>("list_engine_source_versions", { force });
    updateEnginePublish((s) => {
      s.versions = versions;
      if (!versions.some((v) => v.version === s.selectedVersion)) {
        s.selectedVersion = versions.length > 0 ? versions[0].version : "";
      }
      // An empty list is a valid answer (shown as "no versions"), not an error.
      s.status = "ready";
    });
  } catch (e) {
    updateEnginePublish((s) => {
      s.status = "loadFailed";
      s.error = errorText(e);
    });
  }
}

export async function startEnginePublish() {
  const { releaseName, selectedVersion, status } = get(enginePublish);
  if (!releaseName || !selectedVersion || status === "running" || status === "loading") return;
  updateEnginePublish((s) => {
    s.status = "running";
    s.error = null;
    s.log = [];
    s.indexRepublished = null;
    s.indexError = null;
    // A retry must not show the file rows of the previous run.
    s.download = emptyPhase();
    s.upload = emptyPhase();
  });
  try {
    const result = await invoke<EnginePublishResult>("publish_engine_assets", { versionName: releaseName, engineVersion: selectedVersion });
    updateEnginePublish((s) => {
      s.status = "done";
      s.indexRepublished = result.index_republished;
      s.indexError = result.index_error;
    });
  } catch (e) {
    updateEnginePublish((s) => {
      s.status = hasErrorCode(e, "USER_CANCELLED") ? "cancelled" : "failed";
      s.error = errorText(e);
    });
  }
}

export async function cancelEnginePublish() {
  try {
    await invoke<void>("cancel_engine_publish");
  } catch (e) {
    console.error("cancel_engine_publish failed:", e);
  }
}
