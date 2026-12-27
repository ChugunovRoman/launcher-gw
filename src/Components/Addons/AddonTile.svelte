<script lang="ts">
  // A tile of the catalog, as on the site (gw-site AddonCard): a square art over the whole top — the icon of the card
  // (256×256), else its first screenshot, else a built-in art; the badges of the state, name, tags, authors, ★ / ⬇
  // (no summary: it is on the addon page); the actions on hover / focus. A click anywhere else opens the addon page.
  import { _ } from "svelte-i18n";
  import { Download, Star } from "lucide-svelte";
  import { Badge, Cover, UiButton } from "../../ui";
  import { observeTile } from "./observeTile";
  import AddonImage from "./AddonImage.svelte";
  import CompatTag from "./CompatTag.svelte";
  import { addonCovers, coverKey, tileCover } from "../../lib/addonPage";
  import { cardCompat, cardGames, isBlockedCompat, type AvailableView } from "../../lib/addons";
  import { addonsUi, type AddonsCtl } from "./addonsCtl.svelte";

  let { ctl, a, onOpen }: { ctl: AddonsCtl; a: AvailableView; onOpen: () => void } = $props();

  let near = $state(false);
  let mine = $derived(ctl.installedById.get(a.id));
  // Installed from another source than the one of this tile (11 §7.3): "Change the source" installs it from here
  let otherSource = $derived(!!mine && mine.source === "index" && !a.installedHere);
  let position = $derived(mine ? ctl.installed.indexOf(mine) + 1 : 0);
  let beta = $derived(!!a.recommended && !!a.versions.find((v) => v.v === a.recommended)?.pre);
  let cover = $derived(
    a.icon ? { path: a.icon, rev: a.rev, source: a.source } : tileCover($addonCovers[coverKey(a.source, a.id)], a.cover, a.rev, a.source),
  );
  let why = $derived(ctl.lockReason || undefined);
  let compat = $derived(cardCompat(a));
  // `[addon] game`: made for another release or none named — the install stays off, the reason in its hint
  let blocked = $derived(!a.recommended && isBlockedCompat(compat));

  function key(e: KeyboardEvent) {
    if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
      e.preventDefault();
      onOpen();
    }
  }

  function num(n: number): string {
    return n >= 1000 ? `${(n / 1000).toFixed(n >= 10000 ? 0 : 1)}k` : String(n);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  use:observeTile={(value) => (near = value)}
  class="tile ui-chamfer"
  class:hl={addonsUi.hovered === a.id}
  role="button"
  tabindex="0"
  title={a.name}
  onclick={onOpen}
  onkeydown={key}
  onpointerenter={() => (addonsUi.hovered = a.id)}
  onpointerleave={() => addonsUi.hovered === a.id && (addonsUi.hovered = "")}>
  <div class="cover">
    {#if cover}
      <AddonImage id={a.id} rev={cover.rev} path={near ? cover.path : null} placeholder={a.name} versionName={ctl.versionName} source={cover.source} style="position:absolute; inset:0; width:100%; height:100%;" />
    {:else}
      <Cover kind="shot" seed={a.id} class="art" />
    {/if}
    <div class="shade"></div>
    <div class="badges">
      {#if mine && otherSource}
        <Badge title={$_("app.addons.sources.installedFrom", { values: { version: mine.version ?? "?", source: ctl.sourceNames.get(mine.catalog ?? "") ?? mine.catalog ?? "?" } })}>
          #{String(position).padStart(2, "0")} · {mine.version ?? "?"}
        </Badge>
      {:else if mine}
        <Badge tone="green">#{String(position).padStart(2, "0")} · {$_("ui.addons.tile.installed", { values: { version: mine.version ?? "?" } })}</Badge>
      {/if}
      {#if mine?.update && !otherSource}
        <Badge tone="amber" solid>{$_("ui.addons.tile.update", { values: { version: mine.update } })}</Badge>
      {/if}
      {#if !a.official}
        <Badge tone="amber" title={$_("app.addons.sources.thirdPartyHint")}>{a.sourceName || a.source}</Badge>
      {/if}
      {#if a.status !== "listed"}
        <Badge tone="red">{$_(`app.addons.status.${a.status}`, { default: a.status })}</Badge>
      {/if}
    </div>
    {#if a.recommended}
      <span class="ver">v{a.recommended}</span>
    {/if}
    <!-- A click on the shade opens the addon (the tile); one on a button (even a disabled one) only does its action -->
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="hover" onclick={(e) => (e.target as Element | null)?.closest("button") && e.stopPropagation()}>
      {#if !mine && a.recommended}
        <UiButton size="sm" variant="primary" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "install", ids: [a.id], source: a.source })}>
          {$_("app.addons.install")}
        </UiButton>
      {:else if otherSource && a.recommended}
        <UiButton size="sm" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "install", ids: [a.id], source: a.source, switchSource: true })}>
          {$_("app.addons.sources.switch")}
        </UiButton>
      {:else if !mine && blocked}
        <UiButton size="sm" variant="primary" disabled title={$_(`app.addons.compatHint.${compat}`)}>{$_("app.addons.install")}</UiButton>
      {:else if mine?.update && mine.source === "index"}
        <UiButton size="sm" variant="primary" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "update", ids: [a.id] })}>
          {$_("app.addons.update")}
        </UiButton>
      {/if}
      <UiButton size="sm" onclick={onOpen}>{$_("app.addons.more")}</UiButton>
    </div>
  </div>
  <div class="body">
    <div class="name">{a.name}</div>
    <div class="tags">
      <CompatTag {compat} games={cardGames(a)} />
      {#if beta}<Badge tone="amber">{$_("app.addons.beta")}</Badge>{/if}
      <span class="type" title={a.tags.join(", ")}>{$_(`app.addons.types.${a.typeName}`, { default: a.typeName })}{#if a.tags.length > 0}&nbsp;· {a.tags.join(", ")}{/if}</span>
    </div>
    <div class="meta">
      <span class="authors" title={a.authors.join(", ")}>{a.authors.join(", ")}</span>
      {#if a.stars !== null && a.downloads !== null}
        <span class="stat"><Star size={11} />{num(a.stars)}</span>
        <span class="stat"><Download size={11} />{num(a.downloads)}</span>
      {/if}
    </div>
  </div>
</div>

<style>
  .tile {
    --_fill: var(--c-panel-solid);
    display: flex;
    flex-direction: column;
    min-width: 0;
    cursor: pointer;
    outline: none;
    transition: filter var(--t-fast);
  }
  .tile:hover,
  .tile:focus-visible,
  .tile.hl {
    --_line: var(--c-amber-line);
  }
  .cover {
    position: relative;
    aspect-ratio: 1 / 1;
    overflow: hidden;
    margin: 1px 1px 0;
  }
  .cover :global(.art) {
    position: absolute;
    inset: 0;
    aspect-ratio: auto;
    filter: saturate(0.6) brightness(0.75);
  }
  .shade {
    position: absolute;
    inset: 0;
    background: linear-gradient(180deg, rgba(0, 0, 0, 0.4), rgba(0, 0, 0, 0) 30%, rgba(0, 0, 0, 0) 75%, rgba(0, 0, 0, 0.45));
  }
  .badges {
    position: absolute;
    left: 8px;
    right: 8px;
    top: 8px;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .badges :global(.ui-badge) {
    background-color: rgba(10, 11, 12, 0.82);
  }
  .badges :global(.ui-badge.solid) {
    background-color: var(--c-amber);
  }
  .ver {
    position: absolute;
    right: 8px;
    bottom: 8px;
    padding: 1px 6px;
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-blue);
    background: rgba(10, 11, 12, 0.85);
    border: 1px solid var(--c-line-2);
  }
  .hover {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: rgba(8, 9, 10, 0.62);
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--t-fast);
  }
  .tile:hover .hover,
  .tile:focus-within .hover {
    opacity: 1;
    pointer-events: auto;
  }
  .body {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 9px 12px 10px;
    min-width: 0;
  }
  .name {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.02em;
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tags {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    overflow: hidden;
  }
  .type {
    min-width: 0;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .authors {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .stat {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    flex: none;
  }
</style>
