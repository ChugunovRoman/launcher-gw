<script lang="ts">
  // The screenshots of an addon page (AP-B1): the main frame with ‹ ›, a strip of thumbnails, a full-screen lightbox
  // (←/→, Esc; wheel zoom and drag in `ZoomPan`). Images come only through the backend (`AddonImage` → addons_get_media).
  import { _ } from "svelte-i18n";
  import { ChevronLeft, ChevronRight, X } from "lucide-svelte";
  import AddonImage from "../AddonImage.svelte";
  import { ZoomPan } from "../../../ui";

  let {
    id,
    rev,
    source,
    versionName,
    shots,
  }: { id: string; rev: string | null; source: string; versionName: string; shots: string[] } = $props();

  let index = $state(0);
  let zoom = $state(false);

  let current = $derived(shots[Math.min(index, shots.length - 1)] ?? null);

  function step(d: number) {
    if (shots.length === 0) return;
    index = (index + d + shots.length) % shots.length;
  }

  function key(e: KeyboardEvent) {
    if (!zoom) return;
    if (e.key === "Escape") {
      e.stopPropagation();
      zoom = false;
    } else if (e.key === "ArrowLeft") step(-1);
    else if (e.key === "ArrowRight") step(1);
  }
</script>

<svelte:window onkeydown={key} />

{#if current}
  <div class="gallery">
    <div class="main">
      <button class="frame" onclick={() => (zoom = true)} title={$_("ui.addons.page.zoom")}>
        {#key current}
          <AddonImage {id} {rev} path={current} {versionName} {source} style="width: 100%; height: 100%;" />
        {/key}
      </button>
      {#if shots.length > 1}
        <button class="nav prev" aria-label={$_("ui.common.prev")} onclick={() => step(-1)}><ChevronLeft size={18} /></button>
        <button class="nav next" aria-label={$_("ui.common.next")} onclick={() => step(1)}><ChevronRight size={18} /></button>
      {/if}
      <span class="count">{$_("ui.addons.page.shotCount", { values: { n: index + 1, total: shots.length } })}</span>
    </div>
    {#if shots.length > 1}
      <div class="thumbs">
        {#each shots as shot, i}
          <button class="thumb" class:on={i === index} onclick={() => (index = i)}>
            <AddonImage {id} {rev} path={shot} {versionName} {source} style="width: 100%; height: 100%;" />
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

{#if zoom && current}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="lightbox" onclick={() => (zoom = false)}>
    <button class="close" aria-label={$_("ui.common.close")} onclick={() => (zoom = false)}><X size={20} /></button>
    {#if shots.length > 1}
      <button class="nav big prev" aria-label={$_("ui.common.prev")} onclick={(e) => (e.stopPropagation(), step(-1))}><ChevronLeft size={26} /></button>
      <button class="nav big next" aria-label={$_("ui.common.next")} onclick={(e) => (e.stopPropagation(), step(1))}><ChevronRight size={26} /></button>
    {/if}
    <div class="big-frame" onclick={(e) => e.stopPropagation()}>
      {#key current}
        <ZoomPan>
          <AddonImage {id} {rev} path={current} {versionName} {source} style="display: block; max-width: 88vw; max-height: 84vh; min-width: 320px; min-height: 180px; object-fit: contain;" />
        </ZoomPan>
      {/key}
    </div>
    <span class="count big-count">{index + 1} / {shots.length}</span>
  </div>
{/if}

<style>
  .gallery {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .main {
    position: relative;
    aspect-ratio: 16 / 9;
    background: #0d0f10;
    border: 1px solid var(--c-line);
    overflow: hidden;
  }
  .frame {
    display: block;
    width: 100%;
    height: 100%;
    padding: 0;
    border: none;
    background: none;
    cursor: zoom-in;
  }
  .nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    display: inline-flex;
    padding: 6px;
    background: rgba(10, 11, 12, 0.75);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
    cursor: pointer;
  }
  .nav:hover {
    color: var(--c-amber-hi);
    border-color: var(--c-amber-line);
  }
  .prev {
    left: 10px;
  }
  .next {
    right: 10px;
  }
  .count {
    position: absolute;
    right: 10px;
    bottom: 10px;
    padding: 2px 8px;
    font-size: var(--fs-xs);
    color: var(--c-text-2);
    background: rgba(10, 11, 12, 0.8);
    border: 1px solid var(--c-line-2);
  }
  .thumbs {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(96px, 1fr));
    gap: 6px;
  }
  .thumb {
    aspect-ratio: 16 / 9;
    padding: 0;
    background: #0d0f10;
    border: 1px solid var(--c-line);
    overflow: hidden;
    cursor: pointer;
    opacity: 0.7;
  }
  .thumb:hover {
    opacity: 1;
  }
  .thumb.on {
    opacity: 1;
    border-color: var(--c-amber);
  }
  .lightbox {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--c-overlay);
    backdrop-filter: blur(3px);
  }
  .big-frame {
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.7);
  }
  .close {
    position: absolute;
    top: 16px;
    right: 16px;
    display: inline-flex;
    padding: 6px;
    background: rgba(10, 11, 12, 0.8);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
    cursor: pointer;
  }
  .nav.big {
    padding: 10px;
  }
  .nav.big.prev {
    left: 24px;
  }
  .nav.big.next {
    right: 24px;
  }
  .big-count {
    right: auto;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
  }
</style>
