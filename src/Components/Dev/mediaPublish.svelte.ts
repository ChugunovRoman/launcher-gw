// Shared part of the dev editors "Version media" / "News" (plans/launcher_redesigne/stage9.md §1.4, §4.2):
// raw files, normalization (empty fields are omitted), base64 of the new images and the publish state
// (per-provider results, retry of one provider, MEDIA_CONFLICT).
import { invoke } from "@tauri-apps/api/core";
import { errorText } from "../../lib/errorCodes";
import { loadMedia, type LocText, type MediaFile, type NewsFile, type MediaPublishResult } from "../../lib/media";

export const MEDIA_CONFLICT = "MEDIA_CONFLICT";
export const MEDIA_INVALID = "MEDIA_INVALID";
/** A mirror provider not written because the current one refused the publish. */
export const MEDIA_SKIPPED = "MEDIA_SKIPPED";
const MEDIA_ERROR_CODES = [MEDIA_CONFLICT, MEDIA_INVALID, MEDIA_SKIPPED] as const;

/** Languages of the editors: `ru` is required where a text is required, `en` is optional (stage9.md §4.3). */
export const LANGS = ["ru", "en"] as const;
export type Lang = (typeof LANGS)[number];

type Translate = (key: string, options?: any) => string;

/** Both files as the repo has them now (always revalidated by the backend). Missing parts are filled with defaults. */
export async function loadRawMedia(): Promise<{ media: MediaFile; news: NewsFile }> {
  const [m, n] = await invoke<[MediaFile | null, NewsFile | null]>("get_index_media_raw");
  return {
    media: { schema: m?.schema ?? 1, updated_at: m?.updated_at ?? "", versions: m?.versions ?? {} },
    news: { schema: n?.schema ?? 1, updated_at: n?.updated_at ?? "", items: n?.items ?? [] },
  };
}

/** Texts without empty languages, `ru` first; null when nothing is left. */
export function normLoc(t: LocText | null | undefined, trim = true): LocText | null {
  if (!t) return null;
  const keys = Object.keys(t).sort((a, b) => (a === "ru" ? -1 : b === "ru" ? 1 : a.localeCompare(b)));
  const out: LocText = {};
  for (const k of keys) {
    const v = typeof t[k] === "string" ? (trim ? t[k].trim() : t[k]) : "";
    if (v.trim()) out[k] = v;
  }
  return Object.keys(out).length ? out : null;
}

/** JSON with sorted object keys: equal data gives equal text (dirty checks). */
export function stableJson(v: unknown): string {
  return JSON.stringify(v, (_k, val) =>
    val && typeof val === "object" && !Array.isArray(val)
      ? Object.fromEntries(Object.keys(val).sort().map((k) => [k, (val as any)[k]]))
      : val,
  );
}

/** Bytes -> base64 in chunks (a single `String.fromCharCode(...bytes)` overflows the stack on big images). */
export function bytesToBase64(bytes: Uint8Array): string {
  let s = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) s += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  return btoa(s);
}

/** Known code of a publish error, if any. */
export function mediaErrorCode(text: string | null | undefined): (typeof MEDIA_ERROR_CODES)[number] | undefined {
  const s = text ?? "";
  return MEDIA_ERROR_CODES.find((c) => s.includes(c));
}

/** Localized text of a publish error: the code's text (+ the detail for MEDIA_INVALID), else the raw text. */
export function translateMediaError(text: string | null | undefined, t: Translate): string {
  const raw = text ?? "";
  const code = mediaErrorCode(raw);
  if (!code) return raw;
  const msg = t(`ui.dev.pub.err.${code}`);
  if (code !== MEDIA_INVALID) return msg;
  const detail = raw.slice(raw.indexOf(code) + code.length).replace(/^[:\s]+/, "");
  return detail ? `${msg}: ${detail}` : msg;
}

export type PublishPayload = {
  media: MediaFile | null;
  news: NewsFile | null;
  images: { path: string; data: string }[];
  baseMediaUpdatedAt: string;
  baseNewsUpdatedAt: string;
};

/**
 * Publish state of one editor. `publish()` sends to every provider (the current one first, checked against the base);
 * `retry(id)` repeats the same request for one provider. Both return true when the current provider got the files in
 * this call — the editor then re-reads the repo (new base), the player views are refreshed here.
 */
export class Publisher {
  busy = $state(false);
  /** Provider being retried (null — the whole publish or nothing). */
  retrying = $state<string | null>(null);
  results = $state<MediaPublishResult[] | null>(null);
  /** Rejection of the whole call (validation, no providers…), raw text. */
  error = $state("");
  /** Number of new images of the last publish. */
  sentImages = $state(0);

  private payload: PublishPayload | null = null;
  private current: string | null = null;

  conflict = $derived(!!this.results?.some((r) => !r.ok && mediaErrorCode(r.error) === MEDIA_CONFLICT) || mediaErrorCode(this.error) === MEDIA_CONFLICT);
  allOk = $derived(!!this.results && this.results.length > 0 && this.results.every((r) => r.ok));

  /** A file the provider already wrote moves its base: a retry must not see its own write as a conflict. */
  private advanceBase(row: MediaPublishResult | undefined) {
    if (!row || !this.payload || !row.updated_at) return;
    if (row.written?.includes("media.json")) this.payload.baseMediaUpdatedAt = row.updated_at;
    if (row.written?.includes("news.json")) this.payload.baseNewsUpdatedAt = row.updated_at;
  }

  reset() {
    if (this.busy) return;
    this.results = null;
    this.error = "";
    this.payload = null;
    this.current = null;
  }

  async publish(payload: PublishPayload): Promise<boolean> {
    if (this.busy) return false;
    this.busy = true;
    this.retrying = null;
    this.results = null;
    this.error = "";
    this.payload = payload;
    this.sentImages = payload.images.length;
    try {
      const res = await invoke<MediaPublishResult[]>("publish_index_media", { ...payload });
      this.results = res;
      this.current = res[0]?.provider ?? null;
      this.advanceBase(res[0]);
      const primaryOk = !!res[0]?.ok;
      if (primaryOk) void loadMedia(true);
      return primaryOk;
    } catch (e) {
      this.error = errorText(e);
      return false;
    } finally {
      this.busy = false;
    }
  }

  async retry(provider: string): Promise<boolean> {
    if (this.busy || !this.payload) return false;
    this.busy = true;
    this.retrying = provider;
    try {
      const res = await invoke<MediaPublishResult[]>("publish_index_media", { ...this.payload, providers: [provider] });
      const row = res.find((r) => r.provider === provider) ?? { provider, ok: false, error: "no result", uploaded: 0, updated_at: "", written: [] };
      if (provider === this.current) this.advanceBase(row);
      this.results = (this.results ?? []).map((r) => (r.provider === provider ? row : r));
      const primaryOk = row.ok && provider === this.current;
      if (row.ok) void loadMedia(true);
      return primaryOk;
    } catch (e) {
      this.results = (this.results ?? []).map((r) => (r.provider === provider ? { ...r, ok: false, error: errorText(e) } : r));
      return false;
    } finally {
      this.busy = false;
      this.retrying = null;
    }
  }
}
