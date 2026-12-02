import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { writable, type Readable } from "svelte/store";

/**
 * Per-version stats (stage 9 A3-A5): install date, last launch, last integrity check. Keyed by the version name, as
 * written by the backend (`get_version_stats`, event `version-stats-changed`).
 */
const stats = writable<Record<string, VersionStats>>({});
export const versionStats: Readable<Record<string, VersionStats>> = { subscribe: stats.subscribe };

/** Stats of a version by its name, falling back to its path (folder name). */
export function statsFor(map: Record<string, VersionStats>, v: Pick<Version, "name" | "path"> | null | undefined): VersionStats | null {
  if (!v) return null;
  return map[v.name] ?? (v.path ? map[v.path] : undefined) ?? null;
}

/** Re-reads the stats from the backend (fills missing install dates there). */
export async function refreshVersionStats(): Promise<void> {
  try {
    stats.set((await invoke<Record<string, VersionStats>>("get_version_stats")) ?? {});
  } catch (e) {
    console.error("get_version_stats:", e);
  }
}

let started = false;
/** Loads the stats once and follows `version-stats-changed`. Idempotent. */
export function initVersionStats(): void {
  if (started) return;
  started = true;
  void refreshVersionStats();
  listen<Record<string, VersionStats>>("version-stats-changed", (e) => stats.set(e.payload ?? {})).catch((e) =>
    console.error("version-stats-changed:", e),
  );
}
