import { writable, derived } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { patchUploads } from "../../store/patchUpload";

// Shared state of the development hub (concept DV-D1): what the hub submenu shows
// for pages that are not mounted right now.

export type DevTab = "releases" | "pack" | "unpack" | "tokens" | "media" | "news" | "background" | "launcherAssets";
export const DEV_TABS: DevTab[] = ["releases", "pack", "unpack", "tokens", "media", "news", "background", "launcherAssets"];

/** Last open tab of the hub (remembered for the session). */
export const lastDevTab = writable<DevTab>("releases");

/** One-shot request to switch the hub tab from inside a hub page (consumed by Views/Dev.svelte). */
export const devTabRequest = writable<DevTab | null>(null);

/**
 * One-shot request to the Releases page: open this item in the detail pane
 * (release name, "__add__", "__republish__", "__uploading__"). Consumed by Releases.svelte.
 */
export const releasesFocus = writable<string | null>(null);

/** Releases missing from the published index (`get_unpublished_releases`); null = not loaded yet. */
export const unpublishedReleases = writable<Set<string> | null>(null);

/** Masked tokens per provider id (`get_tokens`); "" = no token. */
export const tokenMasks = writable<Record<string, string>>({});
export const tokenMasksLoaded = writable(false);

/** Re-reads the masks. Rebuilt from scratch: the backend drops the entry of a deleted token. */
export async function refreshTokenMasks(providerIds: string[] = []) {
  try {
    const map = await invoke<Dict<string>>("get_tokens");
    tokenMasks.update((cur) => {
      const next: Record<string, string> = {};
      for (const id of [...Object.keys(cur), ...providerIds]) next[id] = "";
      for (const [id, mask] of Object.entries(map ?? {})) next[id] = (mask as string) || "";
      return next;
    });
    tokenMasksLoaded.set(true);
  } catch (e) {
    console.error("Failed to load token masks:", e);
  }
}

/** Number for the "Releases" badge: unpublished releases + failed patch uploads. */
export const releasesBadge = derived([unpublishedReleases, patchUploads], ([$u, $p]) => {
  let n = $u ? $u.size : 0;
  for (const s of $p.values()) if (s.status === "failed") n++;
  return n;
});
