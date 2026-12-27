// The addon page (Views/AddonPage.svelte, concept AP-B1 + the "what will happen" panel of AP-B3): loading of the card
// (`addons_get_details`), links, markdown clicks, the summary of what installing a version does — built on the client
// from the fields of the version (depends, caps, sizes, replaces); the exact plan is still shown by InstallDialog.
import { get, writable } from "svelte/store";
import { _ } from "svelte-i18n";
import { open } from "@tauri-apps/plugin-shell";
import {
  addonsError,
  dependsIds,
  getAddonDetails,
  isBadCompat,
  isBlockedCompat,
  type AddonDetails,
  type AvailableView,
  type InstalledView,
  type VersionView,
} from "./addons";

// ---------------------------------------------------------------------------------------------------------------------
// Covers of the catalog tiles: the views carry `cover` (the first screenshot, stage 9 A10); the first screenshot of
// every card read in this session is kept here too for the matching revision.

/** `path` of the cover in `catalog/` of the addon, `rev` of that `catalog/`, `source` — its catalog. */
export type CoverRef = { path: string; rev: string | null; source: string };

/**
 * The cover of a tile: the first screenshot of the card read in this session, else `cover` of the view (stage 9 A10:
 * the backend sends the first screenshot of the catalog card with the list), else none — the built-in art.
 */
export function tileCover(known: CoverRef | undefined, cover: string | null | undefined, rev: string | null, source: string | null): CoverRef | undefined {
  if (known && (!rev || known.rev === rev)) return known;
  if (cover && source) return { path: cover, rev, source };
  return undefined;
}

export const addonCovers = writable<Record<string, CoverRef>>({});

export function coverKey(source: string, id: string): string {
  return `${source}/${id}`;
}

export function rememberCover(d: AddonDetails) {
  const path = d.screenshots[0];
  if (!path) return;
  addonCovers.update((all) => ({ ...all, [coverKey(d.sourceId, d.id)]: { path, rev: d.rev, source: d.sourceId } }));
}

// ---------------------------------------------------------------------------------------------------------------------
// Loading of the card

export type DetailsResult = { details: AddonDetails | null; error: string; code: string };

/** A loader that drops older answers (another addon, version or language). `load` resolves null for a dropped one. */
export function createDetailsLoader() {
  let seq = 0;
  return {
    async load(id: string, versionName: string, lang: string, source?: string): Promise<DetailsResult | null> {
      const mine = ++seq;
      try {
        const details = await getAddonDetails(id, versionName || undefined, lang, source);
        if (mine !== seq) return null;
        rememberCover(details);
        return { details, error: "", code: "" };
      } catch (e) {
        if (mine !== seq) return null;
        const info = addonsError(e);
        return { details: null, error: `${get(_)(info.key)} ${info.detail}`.trim(), code: info.code };
      }
    },
    cancel() {
      seq++;
    },
  };
}

/** The replaced files of one version of a card (stage 9 A11). */
export type ReplacesResult = Pick<AddonDetails, "replaces" | "replacesVersion">;

/**
 * Reads `replaces` of the version picked in "What will happen" (`addons_get_details` with `version`). Drops older
 * answers like `createDetailsLoader`; a failure gives "not known" (null), never an error of the page.
 */
export function createReplacesLoader() {
  let seq = 0;
  return {
    async load(id: string, versionName: string, lang: string, source: string | undefined, version: string): Promise<ReplacesResult | null> {
      const mine = ++seq;
      try {
        const d = await getAddonDetails(id, versionName || undefined, lang, source, version);
        if (mine !== seq) return null;
        return { replaces: d.replaces, replacesVersion: d.replacesVersion };
      } catch (e) {
        if (mine !== seq) return null;
        console.info("addons: replaces of", id, version, e);
        return { replaces: null, replacesVersion: null };
      }
    },
    cancel() {
      seq++;
    },
  };
}

/** Only https:// opens, in the browser — never inside the launcher. */
export function openUrl(url: string | null | undefined) {
  if (url && /^https:\/\//i.test(url)) open(url).catch((err) => console.error("addons: open", url, err));
}

/** Links of the markdown open in the browser, never inside the launcher (the middle button too). */
export function onMarkdownClick(e: MouseEvent) {
  const link = (e.target as HTMLElement | null)?.closest("a");
  if (!link) return;
  e.preventDefault();
  if (e.type === "auxclick" && e.button !== 1) return;
  openUrl(link.getAttribute("href") ?? "");
}

/** A version the catalog installs here: not withdrawn, loads on this game and is made for its release. */
export function installable(v: VersionView): boolean {
  return !v.yanked && !v.revoked && !isBadCompat(v.compat) && !isBlockedCompat(v.compat);
}

export function errorLine(err: { code: string; detail: string } | null | undefined): string {
  if (!err) return "";
  const info = addonsError(err);
  return `${get(_)(info.key)} ${info.detail}`.trim();
}

// ---------------------------------------------------------------------------------------------------------------------
// What installing a version does (AP-B3 "Что произойдёт")

export type ImpactTone = "ok" | "warn" | "bad" | "neutral";
/** `key` — a locale key (ui.addons.page.impact.*), `values` — its values. */
export type ImpactLine = { tone: ImpactTone; key: string; values?: Record<string, string | number> };

export function versionImpact(
  v: VersionView,
  details: AddonDetails,
  installed: InstalledView | null,
  installedById: Map<string, InstalledView>,
  availableById: Map<string, AvailableView>,
  size: (n: number) => string,
  capLabel: (cap: string) => string,
): ImpactLine[] {
  const lines: ImpactLine[] = [];
  if (installed?.version && installed.version === v.v) lines.push({ tone: "ok", key: "ui.addons.page.impact.current" });
  for (const dep of dependsIds(v.depends)) {
    const have = installedById.get(dep);
    const name = have?.name ?? availableById.get(dep)?.name ?? dep;
    lines.push(
      have
        ? { tone: "ok", key: "ui.addons.page.impact.depOk", values: { name, version: have.version ?? "" } }
        : { tone: "neutral", key: "ui.addons.page.impact.depInstall", values: { name } },
    );
  }
  for (const id of dependsIds(v.conflicts)) {
    const have = installedById.get(id);
    lines.push({ tone: have ? "bad" : "neutral", key: have ? "ui.addons.page.impact.conflictInstalled" : "ui.addons.page.impact.conflict", values: { name: have?.name ?? id } });
  }
  if (v.caps.length > 0) lines.push({ tone: "bad", key: "ui.addons.page.impact.caps", values: { list: v.caps.map(capLabel).join(", ") } });
  if (v.pluginApi) lines.push({ tone: "warn", key: "ui.addons.page.impact.plugin", values: { api: v.pluginApi } });
  if (v.breaksSaves) lines.push({ tone: "bad", key: "ui.addons.page.impact.breaksSaves" });
  if (v.pre) lines.push({ tone: "warn", key: "ui.addons.page.impact.beta" });
  if (isBadCompat(v.compat)) lines.push({ tone: "bad", key: `app.addons.compatHint.${v.compat}` });
  // `[addon] game`: another release or none named — not installed here; the release of the install not known — grey
  if (isBlockedCompat(v.compat)) lines.push({ tone: "warn", key: `app.addons.compatHint.${v.compat}` });
  if (v.compat === "gameUnknown") lines.push({ tone: "neutral", key: "app.addons.compatHint.gameUnknown" });
  if (v.games) lines.push({ tone: "neutral", key: "app.addons.card.games", values: { games: v.games } });
  if (v.yanked || v.revoked) lines.push({ tone: "bad", key: "ui.addons.page.impact.withdrawn" });
  if (details.replaces && details.replacesVersion === v.v) {
    lines.push(
      details.replaces.count === 0
        ? { tone: "ok", key: "app.addons.card.replacesNone" }
        : { tone: "neutral", key: "ui.addons.page.impact.replaces", values: { count: details.replaces.count, texts: details.replaces.texts } },
    );
  }
  lines.push({ tone: "neutral", key: "ui.addons.page.impact.size", values: { download: size(v.downloadSize), unpacked: size(v.size) } });
  return lines;
}
