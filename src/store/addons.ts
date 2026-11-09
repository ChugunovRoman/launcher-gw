import { writable } from "svelte/store";

/** Bumped after every change of addons (the view "Addons"): the launch button reads its warning again. */
export const addonsRevision = writable(0);

/** The updates of the installed addons of one version: their number and ids. */
export type AddonUpdatesInfo = { count: number; ids: string[] };

/**
 * The updates of the installed addons (11 §8.8) by the name of the version: checked once in the background for each
 * version chosen for launching, refreshed by the view "Addons". The badge of the menu item "Addons" shows the entry of
 * the chosen version — kept per version, so going back to a version checked before shows its number again.
 */
export const addonUpdates = writable<Record<string, AddonUpdatesInfo>>({});

/** Records the updates of `versionName` (the badge). */
export function setAddonUpdates(versionName: string, count: number, ids: string[]) {
  addonUpdates.update((all) => ({ ...all, [versionName]: { count, ids } }));
}

/** The section the view "Addons" opens on next (the launch button: "conflicts"); read once and cleared by the view. */
export const addonsOpenTab = writable<string | null>(null);
