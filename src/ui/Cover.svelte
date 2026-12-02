<script lang="ts">
  // Artwork / cover. `path` — an image of the release index repo (media.json / news.json, loaded through the backend);
  // `src` — a ready URL. Until one of them is there, a stable built-in art picked by seed (static/ui/art/<kind>-N.jpg).
  import { indexImage } from "../lib/media";

  let {
    src = undefined,
    path = undefined,
    seed = "",
    kind = "cover",
    alt = "",
    class: cls = "",
    style = "",
  }: {
    src?: string | null;
    path?: string | null;
    seed?: string;
    kind?: "cover" | "banner" | "news" | "shot";
    alt?: string;
    class?: string;
    style?: string;
  } = $props();

  // Must match the number of generated files per kind in static/ui/art.
  const COUNTS: Record<string, number> = { cover: 6, banner: 4, news: 4, shot: 4 };

  function hash(s: string): number {
    let h = 2166136261;
    for (let i = 0; i < s.length; i++) {
      h ^= s.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    return Math.abs(h);
  }

  let loaded = $state<string | null>(null);
  $effect(() => {
    const p = path;
    loaded = null;
    if (!p) return;
    let alive = true;
    void indexImage(p).then((url) => {
      if (alive) loaded = url;
    });
    return () => {
      alive = false;
    };
  });

  let fallback = $derived(`/static/ui/art/${kind}-${(hash(seed || kind) % COUNTS[kind]) + 1}.jpg`);
  let url = $derived(src || loaded || fallback);
</script>

<div class="ui-cover {kind} {cls}" {style} role="img" aria-label={alt} style:background-image="url('{url}')"></div>

<style>
  .ui-cover {
    position: relative;
    background-color: #1b1e20;
    background-size: cover;
    background-position: center;
    overflow: hidden;
  }
  .cover {
    aspect-ratio: 3 / 4;
  }
  .banner {
    aspect-ratio: 16 / 5;
  }
  .news,
  .shot {
    aspect-ratio: 16 / 9;
  }
</style>
