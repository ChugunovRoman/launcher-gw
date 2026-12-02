import { invoke } from "@tauri-apps/api/core";
import { derived, get, writable, type Readable } from "svelte/store";
import { locale } from "svelte-i18n";

import { configReady, startupState } from "../store/main";

/**
 * Version media and project news of the release index repo (plans/launcher_redesigne/stage9.md §1):
 * `get_version_media` / `get_news` (texts already in the UI language) and `get_index_image` (a `data:` URL).
 * Loaded once the providers answer and again when the language changes. Nothing published — empty data, the views
 * fall back to the built-in art.
 */

export type VersionMedia = {
  cover: string | null;
  banner: string | null;
  screenshots: string[];
  description: string | null;
  tagline: string | null;
};

export type NewsItem = {
  id: string;
  date: string;
  pinned: boolean;
  title: string;
  summary: string | null;
  body: string | null;
  image: string | null;
  link: string | null;
  versions: string[];
};

export const versionMedia = writable<Map<string, VersionMedia>>(new Map());
export const newsItems = writable<NewsItem[]>([]);
/** "idle" before the first load, "loading", "ok"; a failed load leaves the previous data and goes back to "ok". */
export const mediaState = writable<"idle" | "loading" | "ok">("idle");

/** Media of one version (undefined when it has none). */
export const mediaOf = derived(versionMedia, ($m) => (name: string | undefined | null) => (name ? $m.get(name) : undefined));

let loadSeq = 0;

export async function loadMedia(force = false) {
  const lang = get(locale) ?? "ru";
  const seq = ++loadSeq;
  mediaState.set("loading");
  const [media, news] = await Promise.all([
    invoke<Record<string, VersionMedia>>("get_version_media", { lang, force }).catch((e) => {
      console.error("get_version_media:", e);
      return null;
    }),
    invoke<NewsItem[]>("get_news", { lang, force }).catch((e) => {
      console.error("get_news:", e);
      return null;
    }),
  ]);
  if (seq !== loadSeq) return; // a newer load (language switch) wins
  if (media) versionMedia.set(new Map(Object.entries(media)));
  if (news) newsItems.set(news);
  mediaState.set("ok");
}

let started = false;
/** Idempotent: first load when the providers answer, then on every language change. */
export function initMedia() {
  if (started) return;
  started = true;
  let lastLang: string | null | undefined;
  derived([configReady, startupState, locale], ([$r, $s, $l]) => ({ ready: $r && $s.providers.status !== "pending", lang: $l })).subscribe(
    ({ ready, lang }) => {
      if (!ready || !lang || lang === lastLang) return;
      lastLang = lang;
      void loadMedia();
    },
  );
}

// ---------------------------------------------------------------------------------------------------------------------
// Images

const images = new Map<string, Promise<string | null>>();

/** An image of the index repo (`media/…`, `news/…`) as a `data:` URL; null when it cannot be loaded. Deduplicated. */
export function indexImage(path: string): Promise<string | null> {
  let p = images.get(path);
  if (!p) {
    p = invoke<string>("get_index_image", { path }).catch((e) => {
      console.warn("get_index_image:", path, e);
      images.delete(path); // try again on the next use
      return null;
    });
    images.set(path, p);
  }
  return p;
}

/** A store with the `data:` URL of `path` (null while loading or without a path). */
export function indexImageStore(path: string | null | undefined): Readable<string | null> {
  return {
    subscribe(run) {
      run(null);
      if (!path) return () => {};
      let alive = true;
      void indexImage(path).then((url) => alive && run(url));
      return () => {
        alive = false;
      };
    },
  };
}

// ---------------------------------------------------------------------------------------------------------------------
// News visibility

/** News for the selected version: general ones and those naming it. */
export function newsFor(list: NewsItem[], version: string | undefined | null): NewsItem[] {
  return list.filter((n) => n.versions.length === 0 || (!!version && n.versions.includes(version)));
}
