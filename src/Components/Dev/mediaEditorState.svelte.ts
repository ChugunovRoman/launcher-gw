// State of the "Version media" editor (stage9.md §1.1, §1.4). Module-level, so the draft survives switching the hub
// tabs; the base is the `media.json` the editor loaded (its `updated_at` guards the publish against races).
import { primeIndexImage, type MediaEntryRaw, type MediaFile } from "../../lib/media";
import { prepareImage, slugify, type ImageKind, type PreparedImage } from "../../lib/imageCompress";
import { Publisher, bytesToBase64, loadRawMedia, normLoc, stableJson, type PublishPayload } from "./mediaPublish.svelte";

/** Entry with every field present (what the form binds to). */
export type MediaEntryDraft = {
  cover: string | null;
  banner: string | null;
  screenshots: string[];
  description: Record<string, string>;
  tagline: Record<string, string>;
};

function toDraft(e: MediaEntryRaw | undefined): MediaEntryDraft {
  return {
    cover: e?.cover || null,
    banner: e?.banner || null,
    screenshots: [...(e?.screenshots ?? [])],
    description: { ru: "", en: "", ...(e?.description ?? {}) },
    tagline: { ru: "", en: "", ...(e?.tagline ?? {}) },
  };
}

/** Entry as it goes to the repo: empty fields omitted; null when nothing is left. */
export function normEntry(e: MediaEntryDraft | MediaEntryRaw | undefined): MediaEntryRaw | null {
  if (!e) return null;
  const out: MediaEntryRaw = {};
  if (e.cover) out.cover = e.cover;
  if (e.banner) out.banner = e.banner;
  if (e.screenshots?.length) out.screenshots = [...e.screenshots];
  const d = normLoc(e.description);
  if (d) out.description = d;
  const t = normLoc(e.tagline);
  if (t) out.tagline = t;
  return Object.keys(out).length ? out : null;
}

function normVersions(map: Record<string, MediaEntryDraft | MediaEntryRaw>): Record<string, MediaEntryRaw> {
  const out: Record<string, MediaEntryRaw> = {};
  for (const name of Object.keys(map).sort()) {
    const e = normEntry(map[name]);
    if (e) out[name] = e;
  }
  return out;
}

class MediaEditorState {
  loading = $state(false);
  loadError = $state("");
  base = $state.raw<MediaFile | null>(null);
  baseNewsUpdatedAt = $state("");
  draft = $state<Record<string, MediaEntryDraft>>({});
  /** New images, not in the repo yet: path -> prepared bytes. */
  pending = $state.raw<Map<string, PreparedImage>>(new Map());
  selected = $state<string | null>(null);
  publisher = new Publisher();

  baseJson = $derived(stableJson(normVersions(this.base?.versions ?? {})));
  draftJson = $derived(stableJson(normVersions(this.draft)));
  dirty = $derived(!!this.base && this.baseJson !== this.draftJson);

  /** Releases whose entry differs from the base. */
  changedNames = $derived.by(() => {
    const base = this.base?.versions ?? {};
    const names = new Set([...Object.keys(base), ...Object.keys(this.draft)]);
    return [...names].filter((n) => stableJson(normEntry(base[n])) !== stableJson(normEntry(this.draft[n]))).sort();
  });

  /** New images still referenced by the draft (replaced / removed ones are not uploaded). */
  usedPending = $derived.by(() => {
    const used = new Set<string>();
    for (const e of Object.values(this.draft)) {
      if (e.cover) used.add(e.cover);
      if (e.banner) used.add(e.banner);
      for (const s of e.screenshots) used.add(s);
    }
    return [...this.pending.keys()].filter((p) => used.has(p));
  });

  hasMedia(name: string): boolean {
    return !!normEntry(this.draft[name]);
  }

  async load() {
    if (this.loading) return;
    this.loading = true;
    this.loadError = "";
    try {
      const { media, news } = await loadRawMedia();
      this.base = media;
      this.baseNewsUpdatedAt = news.updated_at;
      this.draft = Object.fromEntries(Object.entries(media.versions).map(([k, v]) => [k, toDraft(v)]));
      this.pending = new Map();
    } catch (e) {
      this.loadError = String((e as any)?.message ?? e);
    } finally {
      this.loading = false;
    }
  }

  /** Makes sure the form of `name` has every field (an empty entry is not a change). */
  ensure(name: string): MediaEntryDraft {
    if (!this.draft[name]) this.draft[name] = toDraft(undefined);
    return this.draft[name];
  }

  discard() {
    this.draft = Object.fromEntries(Object.entries(this.base?.versions ?? {}).map(([k, v]) => [k, toDraft(v)]));
    this.pending = new Map();
    this.publisher.reset();
  }

  remove(name: string) {
    this.draft[name] = toDraft(undefined);
  }

  /** Scales and encodes the image, registers it as pending; returns its repo path. */
  async addImage(release: string, file: File, kind: ImageKind): Promise<string> {
    const img = await prepareImage(file, kind);
    const path = `media/${slugify(release)}/${img.hash8}.${img.ext}`;
    primeIndexImage(path, img.previewUrl);
    this.pending = new Map(this.pending).set(path, img);
    return path;
  }

  payload(): PublishPayload {
    const used = new Set(this.usedPending);
    return {
      media: { schema: this.base?.schema ?? 1, updated_at: this.base?.updated_at ?? "", versions: normVersions(this.draft) },
      news: null,
      images: [...this.pending].filter(([p]) => used.has(p)).map(([path, img]) => ({ path, data: bytesToBase64(img.bytes) })),
      baseMediaUpdatedAt: this.base?.updated_at ?? "",
      baseNewsUpdatedAt: this.baseNewsUpdatedAt,
    };
  }

  /** Publish; when the current provider took it, re-read the repo (keeps the result rows for a mirror retry). */
  async publish() {
    if (await this.publisher.publish(this.payload())) await this.load();
  }

  async retry(provider: string) {
    if (await this.publisher.retry(provider)) await this.load();
  }
}

export const mediaEditor = new MediaEditorState();
