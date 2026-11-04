import { writable } from "svelte/store";

// Engine publish dev flow («Залить движок», plan §4.5): dialog state + the
// per-file progress and log filled by the global listeners in
// lib/enginePublish.ts. One publish runs at a time, so a
// single state object is enough; it outlives the dialog, so closing and
// reopening it for the same release keeps the progress / result.

export type EnginePublishStatus =
  | "idle"
  | "loading"
  | "loadFailed"
  | "ready"
  | "running"
  | "done"
  | "failed"
  | "cancelled";

export interface EnginePublishFile {
  bytes_done: number;
  bytes_total: number;
}

export interface EnginePublishPhaseState {
  done: number;
  total: number;
  files: Map<string, EnginePublishFile>;
}

export interface EnginePublishState {
  /// Game release the engine is published into (= event `release_name`).
  releaseName: string;
  status: EnginePublishStatus;
  /// xray-16 releases carrying engine artifacts (dialog source list).
  versions: EngineSourceVersion[];
  selectedVersion: string;
  download: EnginePublishPhaseState;
  upload: EnginePublishPhaseState;
  /// Error of the version list load / the publish (invoke rejection text).
  error: string | null;
  /// `engine-publish-log` lines of this publish.
  log: string[];
  /// Outcome of the automatic index re-publish after the upload
  /// (`EnginePublishResult`; null = no successful publish yet).
  indexRepublished: boolean | null;
  /// Error text of a failed index re-publish.
  indexError: string | null;
}

export const ENGINE_PUBLISH_LOG_LIMIT = 200;

export function emptyPhase(): EnginePublishPhaseState {
  return { done: 0, total: 0, files: new Map() };
}

export function createEnginePublishState(releaseName = ""): EnginePublishState {
  return {
    releaseName,
    status: "idle",
    versions: [],
    selectedVersion: "",
    download: emptyPhase(),
    upload: emptyPhase(),
    error: null,
    log: [],
    indexRepublished: null,
    indexError: null,
  };
}

export const enginePublish = writable<EnginePublishState>(createEnginePublishState());
/// Modal visibility of the publish dialog (Dialogs/EnginePublish.svelte).
export const showDlgEnginePublish = writable(false);

/// Applies `updater` to a shallow copy of the state and publishes it. Nested
/// objects (phases, maps, arrays) are replaced by the updater, never mutated.
export function updateEnginePublish(updater: (s: EnginePublishState) => void) {
  enginePublish.update((current) => {
    const next: EnginePublishState = { ...current };
    updater(next);
    return next;
  });
}
