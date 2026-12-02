<script lang="ts">
  // Artwork / cover. Falls back to a stable built-in art picked by seed (static/ui/art/<kind>-N.jpg).
  let {
    src = undefined,
    seed = "",
    kind = "cover",
    alt = "",
    class: cls = "",
    style = "",
  }: {
    src?: string | null;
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

  let fallback = $derived(`/static/ui/art/${kind}-${(hash(seed || kind) % COUNTS[kind]) + 1}.jpg`);
  let url = $derived(src || fallback);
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
