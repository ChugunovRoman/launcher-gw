// State of the "News" editor (stage9.md §1.2, §1.4). Module-level, so the draft survives switching the hub tabs.
import { primeIndexImage, type NewsFile, type NewsItemRaw } from "../../lib/media";
import { prepareImage, slugify, type PreparedImage } from "../../lib/imageCompress";
import { Publisher, bytesToBase64, loadRawMedia, normLoc, stableJson, type PublishPayload } from "./mediaPublish.svelte";

/** A news item with every field present (what the form binds to) + editor flags. */
export type NewsDraft = {
  /** Stable key of the list row (the id may change while the item is new). */
  key: string;
  isNew: boolean;
  /** The id was typed by hand: stop deriving it from the date and the title. */
  idTouched: boolean;
  id: string;
  date: string;
  pinned: boolean;
  title: Record<string, string>;
  summary: Record<string, string>;
  body: Record<string, string>;
  image: string | null;
  link: string;
  versions: string[];
};

export type NewsErrors = Partial<Record<"id" | "idDup" | "date" | "title" | "link", true>>;

const ID_RE = /^[A-Za-z0-9._-]+$/;
const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;

let keySeq = 0;

function toDraft(n: NewsItemRaw | null): NewsDraft {
  return {
    key: `n${++keySeq}`,
    isNew: !n,
    idTouched: false,
    id: n?.id ?? "",
    date: n?.date ?? today(),
    pinned: !!n?.pinned,
    title: { ru: "", en: "", ...(n?.title ?? {}) },
    summary: { ru: "", en: "", ...(n?.summary ?? {}) },
    body: { ru: "", en: "", ...(n?.body ?? {}) },
    image: n?.image || null,
    link: n?.link ?? "",
    versions: [...(n?.versions ?? [])],
  };
}

export function today(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** Id of a new item: `<date>-<slug of the ru title>`. */
export function autoId(n: Pick<NewsDraft, "date" | "title">): string {
  const t = (n.title.ru || n.title.en || "").trim();
  return t ? `${n.date}-${slugify(t, 40)}` : n.date;
}

/** Item as it goes to the repo: empty optional fields omitted. */
export function normItem(n: NewsDraft | NewsItemRaw): NewsItemRaw {
  const out: NewsItemRaw = { id: n.id.trim(), date: n.date, pinned: !!n.pinned, title: normLoc(n.title) ?? {} };
  const s = normLoc(n.summary);
  if (s) out.summary = s;
  const b = normLoc(n.body);
  if (b) out.body = b;
  if (n.image) out.image = n.image;
  if (n.link?.trim()) out.link = n.link.trim();
  if (n.versions?.length) out.versions = [...n.versions].sort();
  return out;
}

/** Pinned first, then the newest. */
export function newsOrder<T extends { pinned: boolean; date: string; id: string }>(a: T, b: T): number {
  if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
  return b.date.localeCompare(a.date) || a.id.localeCompare(b.id);
}

function itemsJson(items: (NewsDraft | NewsItemRaw)[]): string {
  return stableJson(items.map(normItem).sort((a, b) => a.id.localeCompare(b.id)));
}

class NewsEditorState {
  loading = $state(false);
  loadError = $state("");
  base = $state.raw<NewsFile | null>(null);
  baseMediaUpdatedAt = $state("");
  items = $state<NewsDraft[]>([]);
  pending = $state.raw<Map<string, PreparedImage>>(new Map());
  selected = $state<string | null>(null);
  publisher = new Publisher();

  dirty = $derived(!!this.base && itemsJson(this.base.items) !== itemsJson(this.items));

  sorted = $derived([...this.items].sort(newsOrder));

  /** Validation per row key (only rows with problems). */
  errors = $derived.by(() => {
    const out = new Map<string, NewsErrors>();
    const ids = new Map<string, number>();
    for (const n of this.items) ids.set(n.id.trim(), (ids.get(n.id.trim()) ?? 0) + 1);
    for (const n of this.items) {
      const e: NewsErrors = {};
      const id = n.id.trim();
      if (!id || !ID_RE.test(id)) e.id = true;
      else if ((ids.get(id) ?? 0) > 1) e.idDup = true;
      if (!DATE_RE.test(n.date)) e.date = true;
      if (!n.title.ru?.trim()) e.title = true;
      if (n.link.trim() && !/^https:\/\/\S+$/i.test(n.link.trim())) e.link = true;
      if (Object.keys(e).length) out.set(n.key, e);
    }
    return out;
  });

  changedCount = $derived.by(() => {
    const base = new Map((this.base?.items ?? []).map((n) => [n.id, stableJson(normItem(n))]));
    const cur = new Set(this.items.map((n) => n.id.trim()));
    let c = 0;
    for (const n of this.items) if (base.get(n.id.trim()) !== stableJson(normItem(n))) c++;
    for (const id of base.keys()) if (!cur.has(id)) c++;
    return c;
  });

  usedPending = $derived.by(() => {
    const used = new Set(this.items.map((n) => n.image).filter(Boolean) as string[]);
    return [...this.pending.keys()].filter((p) => used.has(p));
  });

  isChanged(n: NewsDraft): boolean {
    if (n.isNew) return true;
    const b = this.base?.items.find((x) => x.id === n.id);
    return !b || stableJson(normItem(b)) !== stableJson(normItem(n));
  }

  async load() {
    if (this.loading) return;
    this.loading = true;
    this.loadError = "";
    try {
      const { media, news } = await loadRawMedia();
      this.base = news;
      this.baseMediaUpdatedAt = media.updated_at;
      const sel = this.items.find((n) => n.key === this.selected)?.id;
      this.items = news.items.map(toDraft);
      this.selected = this.items.find((n) => n.id === sel)?.key ?? null;
      this.pending = new Map();
    } catch (e) {
      this.loadError = String((e as any)?.message ?? e);
    } finally {
      this.loading = false;
    }
  }

  discard() {
    const sel = this.items.find((n) => n.key === this.selected)?.id;
    this.items = (this.base?.items ?? []).map(toDraft);
    this.selected = this.items.find((n) => n.id === sel)?.key ?? null;
    this.pending = new Map();
    this.publisher.reset();
  }

  create(): NewsDraft {
    const n = toDraft(null);
    n.id = autoId(n);
    this.items.push(n);
    this.selected = n.key;
    return n;
  }

  remove(key: string) {
    this.items = this.items.filter((n) => n.key !== key);
    if (this.selected === key) this.selected = null;
  }

  async setImage(n: NewsDraft, file: File) {
    const img = await prepareImage(file, "news");
    const path = `news/${n.id.trim() || "draft"}/${img.hash8}.${img.ext}`;
    primeIndexImage(path, img.previewUrl);
    this.pending = new Map(this.pending).set(path, img);
    n.image = path;
  }

  /** New images of new items live under `news/<id>/`: move them when the id changed after the image was picked. */
  private fixImagePaths() {
    let next: Map<string, PreparedImage> | null = null;
    for (const n of this.items) {
      if (!n.image || !this.pending.has(n.image)) continue;
      const file = n.image.split("/").pop()!;
      const want = `news/${n.id.trim()}/${file}`;
      if (want === n.image) continue;
      next ??= new Map(this.pending);
      const img = next.get(n.image)!;
      next.set(want, img);
      primeIndexImage(want, img.previewUrl);
      n.image = want;
    }
    if (next) this.pending = next;
  }

  payload(): PublishPayload {
    this.fixImagePaths();
    const used = new Set(this.usedPending);
    return {
      media: null,
      news: { schema: this.base?.schema ?? 1, updated_at: this.base?.updated_at ?? "", items: [...this.items].sort(newsOrder).map(normItem) },
      images: [...this.pending].filter(([p]) => used.has(p)).map(([path, img]) => ({ path, data: bytesToBase64(img.bytes) })),
      baseMediaUpdatedAt: this.baseMediaUpdatedAt,
      baseNewsUpdatedAt: this.base?.updated_at ?? "",
    };
  }

  async publish() {
    if (this.errors.size) return;
    if (await this.publisher.publish(this.payload())) await this.load();
  }

  async retry(provider: string) {
    if (await this.publisher.retry(provider)) await this.load();
  }
}

export const newsEditor = new NewsEditorState();
