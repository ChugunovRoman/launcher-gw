import type { Component } from "svelte";
import { derived, type Readable } from "svelte/store";
import {
  House,
  Newspaper,
  Layers,
  Puzzle,
  SlidersHorizontal,
  Keyboard,
  Flag,
  LayoutGrid,
  GitMerge,
  Wrench,
  Hammer,
  Settings,
} from "lucide-svelte";
import { allowPackMod, patchCheckResults } from "../store/main";
import { addonUpdates } from "../store/addons";
import { selectedVersion } from "../store/upload";
import { unseenNewsCount } from "./media";

/**
 * Sidebar registry (plan §3.1). The base uses its own registry instead of hard-coded markup,
 * so a new section is one entry here.
 */
export type NavGroup = "game" | "setup" | "service";

export type NavItem = {
  id: string; // view id in App.svelte
  labelKey: string; // i18n key
  icon: Component<any> | any;
  group: NavGroup;
  visible?: Readable<boolean>;
  badge?: Readable<number>;
  /** "red" (default) — a problem to fix; "amber" — something new, not a problem. */
  badgeTone?: "red" | "amber";
  /** Extra views that keep this item highlighted (detail pages). */
  also?: string[];
};

const always = derived(allowPackMod, () => true);

/** Number of installed versions with not downloaded patches. */
export const versionsBadge = derived(patchCheckResults, ($m) => {
  let n = 0;
  for (const v of $m.values()) if (v.count > 0) n++;
  return n;
});

/** Addon updates for the version chosen for launching. */
export const addonsBadge = derived([addonUpdates, selectedVersion], ([$u, $sel]) => ($sel && ($u as any)[$sel]?.count) || 0);

export const NAV_ITEMS: NavItem[] = [
  { id: "home", labelKey: "ui.nav.home", icon: House, group: "game" },
  { id: "news", labelKey: "ui.nav.news", icon: Newspaper, group: "game", badge: unseenNewsCount, badgeTone: "amber" },
  { id: "versions", labelKey: "ui.nav.versions", icon: Layers, group: "game", badge: versionsBadge, also: ["version", "versionMedia"] },
  { id: "addons", labelKey: "ui.nav.addons", icon: Puzzle, group: "game", badge: addonsBadge, also: ["addon", "addonAuthor"] },
  { id: "runParams", labelKey: "ui.nav.runParams", icon: SlidersHorizontal, group: "setup" },
  { id: "keybindings", labelKey: "ui.nav.keybindings", icon: Keyboard, group: "setup" },
  { id: "factionSettings", labelKey: "ui.nav.factionSettings", icon: Flag, group: "setup" },
  { id: "slots", labelKey: "ui.nav.slots", icon: LayoutGrid, group: "setup" },
  { id: "merge", labelKey: "ui.nav.merge", icon: GitMerge, group: "setup" },
  // The addon workshop (plans/addon_workshop/plan.md D3, D8): for every player, not only in the developer mode.
  { id: "workshop", labelKey: "ui.nav.workshop", icon: Hammer, group: "service", also: ["workshopNew", "workshopAddon"] },
  {
    id: "dev",
    labelKey: "ui.nav.dev",
    icon: Wrench,
    group: "service",
    visible: allowPackMod,
    also: ["pack", "unpack", "releases", "tokens"],
  },
];

export const NAV_SETTINGS: NavItem = { id: "settings", labelKey: "ui.nav.settings", icon: Settings, group: "service" };

export const NAV_GROUP_KEYS: Record<NavGroup, string> = {
  game: "ui.nav.group.game",
  setup: "ui.nav.group.setup",
  service: "ui.nav.group.service",
};

export { always };
