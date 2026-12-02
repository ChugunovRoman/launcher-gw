import { invoke } from "@tauri-apps/api/core";
import { derived, get, writable, type Readable } from "svelte/store";
import { locale } from "svelte-i18n";

import { configReady, startupState } from "../store/main";
import { selectedVersion } from "../store/upload";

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

/**
 * Media the player gave the versions he added himself (not from the catalog): kept only on this PC
 * (`get_local_media` / `save_local_media`, images as `local/<key>/<file>`). Wins over the media of the index.
 */
export const localMedia = writable<Map<string, VersionMedia>>(new Map());

/** Media of one version (undefined when it has none). */
export const mediaOf = derived(
  [versionMedia, localMedia],
  ([$m, $l]) =>
    (name: string | undefined | null) =>
      name ? ($l.get(name) ?? $m.get(name)) : undefined,
);

/** The first `get_local_media` answered (or failed): the local media editor waits for it before it lets the player edit. */
export const localMediaReady = writable(false);

export async function loadLocalMedia() {
  try {
    const all = await invoke<Record<string, VersionMedia>>("get_local_media");
    localMedia.set(new Map(Object.entries(all)));
  } catch (e) {
    console.error("get_local_media:", e);
  } finally {
    localMediaReady.set(true);
  }
}

/** What the local media editor saves: images as `local/...` paths (new ones as `local/_new/<file>` in `images`). */
export type LocalMediaInput = {
  cover: string | null;
  banner: string | null;
  screenshots: string[];
  description: string | null;
  tagline: string | null;
};

/** Saves the media of a version the player added himself; the store follows. Throws on failure. */
export async function saveLocalMedia(name: string, media: LocalMediaInput, images: { path: string; data: string }[]) {
  const saved = await invoke<VersionMedia | null>("save_local_media", { name, media, images });
  localMedia.update((m) => {
    const next = new Map(m);
    if (saved) next.set(name, saved);
    else next.delete(name);
    return next;
  });
  return saved;
}

/** Sequence of the network loads (a newer one wins) and the language the last applied one was for. */
let loadSeq = 0;
let networkLang: string | null = null;

/**
 * `cached` — only the copies on disk, no network and no provider needed: the first paint on start, so the art of
 * the last session shows at once; the network load that follows replaces it (a newer load always wins).
 */
export async function loadMedia(force = false, cached = false) {
  const lang = get(locale) ?? "ru";
  const seq = cached ? loadSeq : ++loadSeq;
  if (!cached) mediaState.set("loading");
  const [media, news] = await Promise.all([
    invoke<Record<string, VersionMedia>>("get_version_media", { lang, force, cached }).catch((e) => {
      console.error("get_version_media:", e);
      return null;
    }),
    invoke<NewsItem[]>("get_news", { lang, force, cached }).catch((e) => {
      console.error("get_news:", e);
      return null;
    }),
  ]);
  if (cached) {
    // The disk copy is the first paint only: useless once the network answer for this language is on screen, or
    // when the language changed meanwhile. A network load merely in flight does not stop it.
    if (networkLang === lang || (get(locale) ?? "ru") !== lang) return;
  } else {
    if (seq !== loadSeq) return; // a newer network load (language switch) wins
    networkLang = lang;
  }
  if (media) versionMedia.set(new Map(Object.entries(media)));
  if (news) newsItems.set(news);
  if (!cached) mediaState.set("ok");
}

let started = false;
/** Idempotent: the cached copy at once, the network load when the providers answer, then on every language change. */
export function initMedia() {
  if (started) return;
  started = true;
  // The player's own media is on disk: no language, no network, no wait.
  void loadLocalMedia();
  let lastLang: string | null | undefined;
  let cachedLang: string | null | undefined;
  derived([configReady, startupState, locale], ([$r, $s, $l]) => ({ ready: $r, settled: $s.providers.status !== "pending", lang: $l })).subscribe(
    ({ ready, settled, lang }) => {
      if (!lang) return;
      // The cached copy needs no config: it does not wait for the bootstrap, which can take seconds.
      if (!ready || !settled) {
        if (lang !== cachedLang) {
          cachedLang = lang;
          void loadMedia(false, true);
        }
        return;
      }
      if (lang === lastLang) return;
      lastLang = lang;
      void loadMedia();
    },
  );
}

/** Resolves once the provider check of the start is over (at once when it already is). */
function providersSettled(): Promise<void> {
  return new Promise((resolve) => {
    let done = false;
    let unsub: (() => void) | undefined;
    unsub = startupState.subscribe((s) => {
      if (done || s.providers.status === "pending") return;
      done = true;
      resolve();
      // The first call runs inside subscribe(), before `unsub` is assigned.
      queueMicrotask(() => unsub?.());
    });
  });
}

// ---------------------------------------------------------------------------------------------------------------------
// Images

const images = new Map<string, Promise<string | null>>();

async function fetchIndexImage(path: string): Promise<string | null> {
  // A cached copy comes back at once even before the providers answer; an image that is not cached needs the
  // current provider, so a miss that early is tried once more when the check is over (the view does not ask again).
  const early = get(startupState).providers.status === "pending";
  try {
    return await invoke<string>("get_index_image", { path });
  } catch (e) {
    let err = e;
    if (early) {
      await providersSettled();
      try {
        return await invoke<string>("get_index_image", { path });
      } catch (e2) {
        err = e2;
      }
    }
    console.warn("get_index_image:", path, err);
    images.delete(path); // try again on the next use
    return null;
  }
}

/** An image of the index repo (`media/…`, `news/…`) as a `data:` URL; null when it cannot be loaded. Deduplicated. */
export function indexImage(path: string): Promise<string | null> {
  let p = images.get(path);
  if (!p) {
    p = fetchIndexImage(path);
    images.set(path, p);
  }
  return p;
}

/**
 * Puts a ready URL (an object URL of a freshly prepared image) into the image cache under its repo path, so every
 * `Cover` / `indexImage(path)` shows it before (and right after) it is published. Used by the dev media / news editors.
 */
export function primeIndexImage(path: string, url: string) {
  images.set(path, Promise.resolve(url));
}

/** Drops a primed image from the cache (its object URL is revoked by the owner). */
export function forgetIndexImage(path: string) {
  images.delete(path);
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

/** News visible with the selected version (general ones and those naming it), in the order of `get_news`. */
export const visibleNews: Readable<NewsItem[]> = derived([newsItems, selectedVersion], ([$n, $v]) => newsFor($n, $v));

// ---------------------------------------------------------------------------------------------------------------------
// Read state (stage9.md §4.4): ids of the news the player has seen, kept by the backend.

export const newsSeen = writable<Set<string>>(new Set());
/** True once `get_news_seen` answered: until then nothing counts as unseen (no badge flash on start). */
export const newsSeenReady = writable(false);

let seenStarted = false;
/** Idempotent: loads the seen list once. */
export function initNewsSeen() {
  if (seenStarted) return;
  seenStarted = true;
  invoke<string[]>("get_news_seen")
    .then((ids) => {
      newsSeen.update((s) => new Set([...s, ...ids]));
      newsSeenReady.set(true);
    })
    .catch((e) => {
      console.error("get_news_seen:", e);
      seenStarted = false; // try again on the next use; the badge stays hidden meanwhile
    });
}

/** Marks news as seen (no-op for already seen ones). */
export async function markNewsSeen(ids: string[]) {
  const cur = get(newsSeen);
  const fresh = ids.filter((id) => !cur.has(id));
  if (!fresh.length) return;
  newsSeen.set(new Set([...cur, ...fresh]));
  try {
    const all = await invoke<string[]>("mark_news_seen", { ids: fresh });
    newsSeen.update((s) => new Set([...s, ...all]));
  } catch (e) {
    console.error("mark_news_seen:", e);
  }
}

/** Whether a news item is new for the player (false until the seen list is loaded). */
export const isNewsNew = derived([newsSeen, newsSeenReady], ([$s, $r]) => (id: string) => $r && !$s.has(id));

const unseenInner = derived([visibleNews, newsSeen, newsSeenReady], ([$n, $s, $r]) => ($r ? $n.filter((n) => !$s.has(n.id)).length : 0));

/** Number of visible news the player has not seen yet (the "Home" badge). Subscribing loads the seen list. */
export const unseenNewsCount: Readable<number> = {
  subscribe(run, invalidate) {
    initNewsSeen();
    return unseenInner.subscribe(run, invalidate);
  },
};

// ---------------------------------------------------------------------------------------------------------------------
// Raw files of the dev editors (`get_index_media_raw` / `publish_index_media`, stage9.md §1.1, §1.2, §1.4)

/** Texts per language (`ru` is the fallback; empty languages may be omitted). */
export type LocText = Record<string, string>;

export type MediaEntryRaw = {
  cover?: string | null;
  banner?: string | null;
  screenshots?: string[];
  description?: LocText;
  tagline?: LocText;
};

export type MediaFile = { schema: number; updated_at: string; versions: Record<string, MediaEntryRaw> };

export type NewsItemRaw = {
  id: string;
  date: string;
  pinned: boolean;
  title: LocText;
  summary?: LocText | null;
  body?: LocText | null;
  image?: string | null;
  link?: string | null;
  versions?: string[];
};

export type NewsFile = { schema: number; updated_at: string; items: NewsItemRaw[] };

/** `updated_at` — what the publish wrote (the base of the next one), empty on a failure. */
export type MediaPublishResult = { provider: string; ok: boolean; error: string | null; uploaded: number; updated_at: string; written: string[] };
