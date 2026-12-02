<script lang="ts">
  // Artwork / cover. `path` — an image of the release index repo (media.json / news.json) or of the player's own media
  // of a local version (`local/...`), loaded through the backend; `src` — a ready URL. Without an image: a "no data"
  // plate (`placeholder="nodata"`) or plain dark (`"blank"`, for decorative backgrounds). While an image loads the
  // cover stays plain dark, so "no data" never flashes before a real picture.
  import { _ } from "svelte-i18n";
  import { ImageOff } from "lucide-svelte";
  import { indexImage } from "../lib/media";

  let {
    src = undefined,
    path = undefined,
    kind = "cover",
    alt = "",
    class: cls = "",
    style = "",
    placeholder = "nodata",
  }: {
    src?: string | null;
    path?: string | null;
    /** Not used any more (the built-in art picked by seed is gone); kept so the callers need no change. */
    seed?: string;
    kind?: "cover" | "banner" | "news" | "shot";
    alt?: string;
    class?: string;
    style?: string;
    placeholder?: "nodata" | "blank";
  } = $props();

  let loaded = $state<string | null>(null);
  let loading = $state(false);
  $effect(() => {
    const p = path;
    loaded = null;
    loading = !!p;
    if (!p) return;
    let alive = true;
    void indexImage(p).then((url) => {
      if (!alive) return;
      loaded = url;
      loading = false;
    });
    return () => {
      alive = false;
    };
  });

  let url = $derived(src || loaded);
  let noData = $derived(!url && !loading && placeholder === "nodata");
</script>

<div
  class="ui-cover {kind} {cls}"
  class:nodata={noData}
  {style}
  role="img"
  aria-label={alt || (noData ? $_("ui.common.noData") : "")}
  style:background-image={url ? `url('${url}')` : undefined}>
  {#if noData}
    <div class="nd">
      <ImageOff strokeWidth={1.5} />
      <span>{$_("ui.common.noData")}</span>
    </div>
  {/if}
</div>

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
  /* "No data": a dark hatched plate, sized by the cover itself (container units), the caption drops on small ones. */
  .nodata {
    container-type: inline-size;
    background-color: #141618;
    background-image: repeating-linear-gradient(-45deg, rgba(255, 255, 255, 0.025) 0 6px, transparent 6px 14px);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.04);
  }
  .nd {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    color: var(--c-text-3);
    opacity: 0.75;
    pointer-events: none;
  }
  .nd :global(svg) {
    width: clamp(14px, 16cqw, 36px);
    height: auto;
  }
  .nd span {
    font-family: var(--f-mono);
    font-size: clamp(9px, 5cqw, 12px);
    letter-spacing: 0.22em;
    text-transform: uppercase;
    white-space: nowrap;
  }
  @container (max-width: 90px) {
    .nd span {
      display: none;
    }
  }
</style>
