import { derived, type Readable } from "svelte/store";
import { patchChecks } from "./patchCheck";
import { localVersions } from "../store/main";

/**
 * Project news — placeholder until `news.json` + `get_news(lang)` exist (plan §9.2). Texts are locale keys
 * (`ui.home.news.items.<id>.*`), images are the built-in art (`Cover kind="news"` by seed).
 */
export type NewsItem = {
  id: string;
  /** ISO date */
  date: string;
  pinned?: boolean;
};

/** Sample items for the browser mock only: real builds show no project news until the backend feed exists. */
export const NEWS: NewsItem[] =
  import.meta.env.MODE === "mock"
    ? [
        { id: "testers", date: "2026-10-18", pinned: true },
        { id: "devlog12", date: "2026-10-02" },
        { id: "devlog11", date: "2026-09-14" },
      ]
    : [];

export const newsTitleKey = (id: string) => `ui.home.news.items.${id}.title`;
export const newsTextKey = (id: string) => `ui.home.news.items.${id}.text`;

/** One entry of the "All news" feed: a project news item or a patch of a version. */
export type FeedEntry =
  | { kind: "news"; id: string; date: string | null; pinned: boolean }
  | { kind: "patch"; id: string; version: string; patch: string; notes: string | null; date: string | null; installed: boolean };

/**
 * Patches of every known version: installed ones (with their install date and notes) and the missing ones from the
 * last patch check (with their publish date from the index, when known).
 */
export const patchFeed: Readable<FeedEntry[]> = derived([localVersions, patchChecks], ([$local, $checks]) => {
  const out: FeedEntry[] = [];
  for (const v of $local.values()) {
    const installed = new Set<string>();
    for (const p of v.installed_updates ?? []) {
      installed.add(p.name);
      out.push({
        kind: "patch",
        id: `${v.name}/${p.name}`,
        version: v.name,
        patch: p.name,
        notes: p.notes ?? null,
        date: p.installed_at ?? null,
        installed: true,
      });
    }
    for (const p of $checks.get(v.name)?.result?.patches ?? []) {
      if (installed.has(p.name)) continue;
      // Not installed yet: the publish date from the index (stage 9 A2), when the index has it.
      out.push({
        kind: "patch",
        id: `${v.name}/${p.name}`,
        version: v.name,
        patch: p.name,
        notes: p.notes,
        date: p.published_at ?? null,
        installed: false,
      });
    }
  }
  return out;
});

/** "18.10.2026" (ru) / "10/18/2026" (en); "" for a missing or bad date. */
export function formatDate(iso: string | null | undefined, loc: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (isNaN(d.getTime())) return "";
  return new Intl.DateTimeFormat(loc || "ru", { day: "2-digit", month: "2-digit", year: "numeric" }).format(d);
}

/** Date with time ("18.10.2026, 14:05"); "" for a missing or bad date. */
export function formatDateTime(iso: string | null | undefined, loc: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (isNaN(d.getTime())) return "";
  return new Intl.DateTimeFormat(loc || "ru", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(d);
}

/** Markdown notes as plain text for 2–3 line previews. */
export function notesPreview(md: string | null | undefined): string {
  if (!md) return "";
  return md
    .split("\n")
    .map((l) => l.replace(/^#+\s*/, "").replace(/^[-*>]\s*/, "").replace(/[*_`]/g, "").trim())
    .filter(Boolean)
    .join(" · ");
}
