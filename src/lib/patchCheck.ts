import { invoke } from "@tauri-apps/api/core";
import { get, writable } from "svelte/store";
import { createMapStore } from "../store/helpers";
import { localVersions, patchCheckResults } from "../store/main";

/**
 * Shared patch check (plan §5): one place for home, dock, versions grid and the version page.
 * Full results live in `patchChecks`; the short count stays in `patchCheckResults` (menu badges, tiles).
 */
export type PatchCheckState = {
  state: "checking" | "ok" | "error";
  result?: PatchCheckResult;
  error?: string;
  checkedAt: number;
};

export const patchChecks = createMapStore<string, PatchCheckState>();

/** True while the startup / background check pass is running. */
export const patchCheckRunning = writable(false);

const inflight = new Map<string, Promise<PatchCheckResult | null>>();

export async function checkVersionPatches(versionName: string): Promise<PatchCheckResult | null> {
  const running = inflight.get(versionName);
  if (running) return running;

  // An unregistered folder found by the directory scan has no catalog
  // identity. Passing its folder name to get_version_patches fails at startup.
  if (get(localVersions).get(versionName)?.origin === "scan") {
    const result = { patches: [], missing: [] };
    const checkedAt = Date.now();
    patchChecks.setItem(versionName, { state: "ok", result, checkedAt });
    patchCheckResults.setItem(versionName, { count: 0, checkedAt });
    return result;
  }

  const prev = get(patchChecks).get(versionName);
  patchChecks.setItem(versionName, { ...(prev ?? { checkedAt: 0 }), state: "checking" });

  const p = (async () => {
    try {
      const result = await invoke<PatchCheckResult>("get_version_patches", { versionName });
      patchChecks.setItem(versionName, { state: "ok", result, checkedAt: Date.now() });
      patchCheckResults.setItem(versionName, { count: result.missing.length, checkedAt: Date.now() });
      return result;
    } catch (e: any) {
      const msg = typeof e === "string" ? e : String(e?.message ?? e);
      // Same as the old Versions view: a failed check drops the stale result (badges, "Update" mode).
      patchChecks.setItem(versionName, { state: "error", error: msg, checkedAt: Date.now() });
      patchCheckResults.delItem(versionName);
      return null;
    } finally {
      inflight.delete(versionName);
    }
  })();
  inflight.set(versionName, p);
  return p;
}

const MIN_INTERVAL_MS = 10 * 60 * 1000;

/**
 * Check the selected version first, then every other installed version in the background.
 * Versions checked less than 10 minutes ago are skipped unless `force`.
 */
export async function checkAllInstalled(selected: string | undefined, force = false) {
  patchCheckRunning.set(true);
  try {
    const names = Array.from(get(localVersions).keys());
    const order = selected && names.includes(selected) ? [selected, ...names.filter((n) => n !== selected)] : names;
    for (const name of order) {
      const st = get(patchChecks).get(name);
      if (!force && st && st.state === "ok" && Date.now() - st.checkedAt < MIN_INTERVAL_MS) continue;
      await checkVersionPatches(name);
    }
  } finally {
    patchCheckRunning.set(false);
  }
}

/** Missing (not downloaded) patches of a version, in install order. */
export function missingPatches(st: PatchCheckState | undefined): PatchInfo[] {
  const r = st?.result;
  if (!r) return [];
  const missing = new Set(r.missing);
  return r.patches.filter((p) => missing.has(p.name));
}

/** Total size of missing patches in bytes (null when unknown). */
export function missingSize(st: PatchCheckState | undefined): number | null {
  const list = missingPatches(st);
  if (!list.length) return 0;
  if (list.some((p) => p.size == null)) return null;
  return list.reduce((a, p) => a + (p.size ?? 0), 0);
}
