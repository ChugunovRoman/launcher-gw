<script lang="ts">
  // "Overview" section of the version page: gallery + description + facts.
  // Screenshots and the markdown description come from media.json (lib/media.ts, stage9.md §1.5) or, for a version the
  // player added himself, from his own media (VersionMediaEdit). Without them — a "no data" frame and a neutral text;
  // an editable version offers to add them.
  import { _, locale } from "svelte-i18n";
  import { onMount } from "svelte";
  import { ChevronLeft, ChevronRight, X, Maximize2, ImagePlus, Palette } from "lucide-svelte";
  import { Cover, ZoomPan, UiButton } from "../../ui";
  import Markdown from "../Home/Markdown.svelte";
  import { fmtBytes, formatInstalledDate } from "../../lib/versionActions";
  import { formatDate, formatDateTime } from "../../lib/news";
  import { versionStats, statsFor, initVersionStats } from "../../lib/versionStats";
  import { mediaOf } from "../../lib/media";
  import { onMarkdownClick } from "../../lib/addonPage";
  import { navigate } from "../../store/menu";

  let {
    version,
    installed,
    origin,
    releaseDate = null,
    editable = false,
  }: { version: Version; installed: boolean; origin: VersionOrigin; releaseDate?: string | null; editable?: boolean } = $props();

  type Item = { kind: "banner" | "shot"; path: string };

  let media = $derived($mediaOf(version.name));
  /** Thumbnails next to the main image; the rest are reachable in the lightbox ("+N" on the last one). */
  const MAX_THUMBS = 4;
  // Real pictures only: the screenshots, else the banner; nothing — the "no data" frame.
  let items = $derived.by<Item[]>(() => {
    const shots = media?.screenshots ?? [];
    if (shots.length) return shots.map((p): Item => ({ kind: "shot", path: p }));
    return media?.banner ? [{ kind: "banner", path: media.banner }] : [];
  });
  let thumbs = $derived(items.length > 1 ? items.slice(0, MAX_THUMBS) : []);
  let more = $derived(thumbs.length ? items.length - thumbs.length : 0);
  let current = $state(0);
  let cur = $derived(Math.max(0, Math.min(current, items.length - 1)));
  let lightbox = $state<number | null>(null);

  function openEditor() {
    navigate("versionMedia", { name: version.name });
  }

  let lastPatch = $derived(version.installed_updates?.length ? version.installed_updates[version.installed_updates.length - 1] : null);
  // Stage 9 A3/A5: install date and last launch of the version.
  let stats = $derived(installed ? statsFor($versionStats, version) : null);
  onMount(initVersionStats);

  function step(d: number) {
    if (lightbox === null) return;
    lightbox = (lightbox + d + items.length) % items.length;
  }
  function onKey(e: KeyboardEvent) {
    if (lightbox === null) return;
    if (e.key === "Escape") {
      e.stopPropagation();
      lightbox = null;
    } else if (e.key === "ArrowRight") step(1);
    else if (e.key === "ArrowLeft") step(-1);
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="ov">
  <div class="gallery" class:single={thumbs.length === 0}>
    {#if items.length}
      <button class="main" onclick={() => (lightbox = cur)} title={$_("ui.versions.overview.fullscreen")}>
        <Cover kind={items[cur].kind} path={items[cur].path} class="img" />
        <span class="count"><Maximize2 size={12} /> {cur + 1} / {items.length}</span>
      </button>
    {:else}
      <div class="main empty">
        <Cover kind="shot" class="img" />
        {#if editable}
          <div class="add">
            <UiButton size="sm" icon={ImagePlus} onclick={openEditor}>{$_("ui.versions.overview.addShots")}</UiButton>
          </div>
        {/if}
      </div>
    {/if}
    {#if thumbs.length}
      <div class="thumbs">
        {#each thumbs as it, i}
          {@const last = more > 0 && i === thumbs.length - 1}
          <button
            class="th"
            class:on={i === cur}
            onclick={() => (last ? (lightbox = i) : (current = i))}
            aria-label={`${i + 1}`}>
            <Cover kind={it.kind} path={it.path} class="img" />
            {#if last}<span class="more">+{more}</span>{/if}
          </button>
        {/each}
      </div>
    {/if}
  </div>

  <div class="side">
    {#if media?.description}
      <div class="desc" role="presentation" onclick={onMarkdownClick} onauxclick={onMarkdownClick}>
        <Markdown text={media.description} />
      </div>
    {:else if editable}
      <p class="desc ui-muted">{$_("ui.versions.overview.noDescriptionLocal")}</p>
    {:else}
      <p class="desc ui-muted">{$_("ui.versions.overview.descriptionPlaceholder")}</p>
    {/if}
    {#if editable}
      <div class="edit">
        <UiButton size="sm" variant="ghost" icon={Palette} onclick={openEditor}>{$_("ui.versions.overview.editMedia")}</UiButton>
      </div>
    {/if}
    <dl class="facts">
      <dt>{$_("ui.versions.overview.source")}</dt>
      <dd>{$_(`ui.versions.overview.origin.${origin}`)}</dd>
      {#if releaseDate}
        <dt>{$_("ui.versions.overview.releaseDate")}</dt>
        <dd>{formatDate(releaseDate, $locale)}</dd>
      {/if}
      {#if installed}
        {#if stats?.installed_at}
          <dt>{$_("ui.versions.overview.installedAt")}</dt>
          <dd>{formatDate(stats.installed_at, $locale)}</dd>
        {/if}
        <dt>{$_("ui.versions.overview.lastLaunch")}</dt>
        <dd>{stats?.last_launched_at ? formatDateTime(stats.last_launched_at, $locale) : $_("ui.versions.overview.neverLaunched")}</dd>
        {#if lastPatch}
          <dt>{$_("ui.versions.overview.lastPatch")}</dt>
          <dd><span class="ui-value">{lastPatch.name}</span>{#if lastPatch.installed_at}{" · "}{formatInstalledDate(lastPatch.installed_at)}{/if}</dd>
        {/if}
        <dt>{$_("ui.versions.overview.patchesInstalled")}</dt>
        <dd>{version.installed_updates?.length ?? 0}</dd>
        {#if version.engine_pin}
          <dt>{$_("app.engine.title")}</dt>
          <dd>{version.engine_pin}{#if version.engine_edition}{" · "}{$_(`app.engine.editions.${version.engine_edition}`)}{/if}</dd>
        {/if}
      {:else}
        {#if version.manifest?.compressed_size}
          <dt>{$_("ui.versions.dl.sizeDownload")}</dt>
          <dd>{fmtBytes($_, version.manifest.compressed_size)}</dd>
        {/if}
        {#if version.manifest?.total_size}
          <dt>{$_("ui.versions.dl.sizeDisk")}</dt>
          <dd>{fmtBytes($_, version.manifest.total_size)}</dd>
        {/if}
        {#if version.manifest?.engine?.version}
          <dt>{$_("app.engine.title")}</dt>
          <dd>{version.manifest.engine.version}</dd>
        {/if}
      {/if}
    </dl>
  </div>
</div>

{#if lightbox !== null && items[lightbox]}
  <div class="lb" role="dialog" aria-modal="true" tabindex="-1" onclick={() => (lightbox = null)} onkeydown={(e) => (onKey(e), e.stopPropagation())}>
    <button class="nav l" onclick={(e) => (e.stopPropagation(), step(-1))} aria-label={$_("ui.common.prev")}><ChevronLeft size={28} /></button>
    <div class="frame" role="presentation" onclick={(e) => e.stopPropagation()}>
      {#key lightbox}
        <ZoomPan>
          <Cover kind={items[lightbox].kind} path={items[lightbox].path} class="img" />
        </ZoomPan>
      {/key}
      <span class="count">{lightbox + 1} / {items.length}</span>
    </div>
    <button class="nav r" onclick={(e) => (e.stopPropagation(), step(1))} aria-label={$_("ui.common.next")}><ChevronRight size={28} /></button>
    <button class="close" onclick={() => (lightbox = null)} aria-label={$_("ui.common.close")}><X size={20} /></button>
  </div>
{/if}

<style>
  .ov {
    display: grid;
    grid-template-columns: minmax(0, 1.45fr) minmax(260px, 1fr);
    gap: 20px;
    align-items: start; /* a long description must not stretch the gallery */
  }
  .gallery {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 120px;
    gap: 8px;
    min-width: 0;
    max-width: 760px;
  }
  .gallery.single {
    grid-template-columns: minmax(0, 1fr);
    max-width: 632px;
  }
  .main.empty {
    cursor: default;
  }
  .add {
    position: absolute;
    left: 50%;
    bottom: 14%;
    transform: translateX(-50%);
  }
  .edit {
    display: flex;
    margin-top: -6px;
  }
  button {
    font: inherit;
  }
  .main,
  .th {
    position: relative;
    padding: 0;
    border: 1px solid var(--c-line);
    background: #0d0f10;
    cursor: pointer;
    overflow: hidden;
  }
  .main :global(.img) {
    width: 100%;
    aspect-ratio: 16 / 9 !important;
  }
  .main:hover {
    border-color: var(--c-line-2);
  }
  .count {
    position: absolute;
    right: 8px;
    bottom: 8px;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    background: rgba(8, 9, 10, 0.8);
    border: 1px solid var(--c-line-2);
    color: var(--c-text-2);
    font-size: var(--fs-xs);
  }
  .thumbs {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
  }
  .th {
    flex: 1;
    min-height: 0;
  }
  .th :global(.img) {
    width: 100%;
    height: 100%;
    aspect-ratio: auto !important;
    opacity: 0.65;
    transition: opacity var(--t-fast);
  }
  .th:hover :global(.img),
  .th.on :global(.img) {
    opacity: 1;
  }
  .more {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(8, 9, 10, 0.6);
    color: var(--c-text);
    font-size: var(--fs-lg);
    font-weight: 600;
  }
  .th.on {
    border-color: var(--c-amber);
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }
  .desc {
    margin: 0;
    line-height: 1.55;
  }
  .facts {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 14px;
    margin: 0;
    font-size: var(--fs-sm);
  }
  dt {
    color: var(--c-text-3);
  }
  dd {
    margin: 0;
    color: var(--c-text);
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .lb {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 16px;
    background: var(--c-overlay);
    backdrop-filter: blur(3px);
  }
  .frame {
    position: relative;
    width: min(82vw, 1280px);
    border: 1px solid var(--c-line-2);
  }
  .frame :global(.img) {
    width: 100%;
    aspect-ratio: 16 / 9 !important;
  }
  .nav,
  .close {
    background: rgba(12, 13, 14, 0.8);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
  }
  .nav:hover,
  .close:hover {
    border-color: var(--c-amber);
    color: var(--c-amber-hi);
  }
  .close {
    position: absolute;
    top: 20px;
    right: 20px;
    width: 36px;
    height: 36px;
  }
  @media (max-width: 1100px) {
    .ov {
      grid-template-columns: 1fr;
    }
  }
</style>
