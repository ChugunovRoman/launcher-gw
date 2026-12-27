<script lang="ts">
  // A tile of an installed addon (concept AD-B3): the place in the load order, on / off, every label and hint of the
  // old row of "Installed", the action that solves its problem right on the tile and "⋯" with all the others.
  import { _ } from "svelte-i18n";
  import { Badge, Cover, Toggle, UiButton } from "../../ui";
  import { observeTile } from "./observeTile";
  import AddonImage from "./AddonImage.svelte";
  import CompatTag from "./CompatTag.svelte";
  import ActionMenu from "./ActionMenu.svelte";
  import { addonCovers, coverKey, tileCover } from "../../lib/addonPage";
  import { isBadCompat, isBlockedCompat, ownsFolder, type InstalledView } from "../../lib/addons";
  import { addonsUi, installedActions, installedSource, trustLabel, type AddonsCtl } from "./addonsCtl.svelte";

  let { ctl, a, onOpen }: { ctl: AddonsCtl; a: InstalledView; onOpen: () => void } = $props();

  // A cancelled toggle (consent dialog closed) re-creates the control with the real value
  let nonce = $state(0);

  let position = $derived(ctl.installed.indexOf(a) + 1);
  let src = $derived(installedSource(a));
  // The cover: the card read in this session, else `cover` of the view (the first screenshot of its catalog card)
  let near = $state(false);
  let cover = $derived(src ? tileCover($addonCovers[coverKey(src, a.id)], a.cover, a.rev, src) : undefined);
  let waitsConsent = $derived(a.trust === "local" && !!a.plugin?.sha256 && !a.plugin.consentOk);
  let failed = $derived(a.reportState === "failed" || (a.enabled && isBadCompat(a.compat)));
  let why = $derived(ctl.lockReason || undefined);

  /** The badge on the cover: the most important state. */
  let badge = $derived.by((): { text: string; tone: "amber" | "red" | "neutral" | "green" | "blue"; solid?: boolean } | null => {
    if (a.catalogStatus) return { text: $_(`app.addons.status.${a.catalogStatus}`, { default: a.catalogStatus }), tone: "red" };
    if (a.reportState === "failed") return { text: $_("ui.addons.status.failed"), tone: "red" };
    if (a.plugin?.needsConsent && waitsConsent) return { text: $_("app.addons.plugin.needsConsent"), tone: "red" };
    if (a.enabled && isBadCompat(a.compat)) return { text: $_(`app.addons.compat.${a.compat}`), tone: "red" };
    if (a.update) return { text: $_("ui.addons.tile.update", { values: { version: a.update } }), tone: "amber", solid: true };
    if (!a.enabled) return { text: $_("ui.addons.status.off"), tone: "neutral" };
    if (a.linked) return { text: $_("app.addons.trust.link"), tone: "blue" };
    return null;
  });

  /** Hints of the old row: every one kept (first line visible, the rest in the tooltip of the line). */
  let hints = $derived.by(() => {
    const list: { text: string; tone: "bad" | "warn" | "dim" }[] = [];
    if (a.sourceState === "moved") list.push({ text: $_("app.addons.sources.movedHint"), tone: "warn" });
    if (a.catalogStatus === "revoked") list.push({ text: $_("app.addons.revokedHint"), tone: "bad" });
    else if (a.catalogStatus === "blocked") list.push({ text: $_("app.addons.blockedHint"), tone: "warn" });
    if (a.reportState === "failed") list.push({ text: $_("app.addons.failed", { values: { reason: a.reportReason ?? "" } }), tone: "bad" });
    if (a.error) list.push({ text: $_("app.addons.brokenFolder", { values: { error: a.error } }), tone: "bad" });
    // `[addon] game`: not for this release (or none named) — a warning only, the game still loads it
    if (isBlockedCompat(a.compat)) list.push({ text: $_(`app.addons.compatHint.${a.compat}`), tone: "warn" });
    if (a.linked) list.push({ text: $_("app.addons.linkedFolder", { values: { dir: a.dir } }), tone: "dim" });
    else if (a.trust === "local" && !ownsFolder(a)) list.push({ text: $_("app.addons.localFolder", { values: { dir: a.dir } }), tone: "dim" });
    if (a.before.length > 0) list.push({ text: $_("app.addons.loadsAfter", { values: { list: a.before.join(", ") } }), tone: "dim" });
    return list;
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  use:observeTile={(value) => (near = value)}
  class="tile ui-chamfer"
  class:off={!a.enabled}
  class:bad={badge?.tone === "red"}
  class:hl={addonsUi.hovered === a.id}
  onpointerenter={() => (addonsUi.hovered = a.id)}
  onpointerleave={() => addonsUi.hovered === a.id && (addonsUi.hovered = "")}>
  <button class="cover" onclick={onOpen} title={a.name}>
    {#if cover}
      <AddonImage id={a.id} rev={cover.rev} path={near ? cover.path : null} placeholder={a.name} versionName={ctl.versionName} source={cover.source} style="position:absolute; inset:0; width:100%; height:100%;" />
    {:else}
      <Cover kind="shot" seed={a.id} class="art" />
    {/if}
    <span class="shade"></span>
    <span class="badges">
      <span class="pos">#{String(position).padStart(2, "0")}</span>
      {#if badge}<Badge tone={badge.tone} solid={badge.solid}>{badge.text}</Badge>{/if}
    </span>
    <span class="icon">
      <AddonImage id={a.id} rev={a.rev} path={near ? a.icon : null} placeholder={a.name} versionName={ctl.versionName} source={src ?? ""} style="width: 34px; height: 34px;" />
    </span>
  </button>

  <div class="body">
    <div class="title">
      <button class="name" onclick={onOpen} title={a.name}>{a.name}</button>
      <span class="ver">{a.version ?? ""}</span>
    </div>
    <div class="meta">
      <span>{trustLabel(a)}</span>
      {#if a.typeName}<span>· {$_(`app.addons.types.${a.typeName}`, { default: a.typeName })}</span>{/if}
      <span class="mono">· {a.id}</span>
    </div>
    <div class="tags">
      {#if a.catalog && a.catalog !== ctl.overview?.catalog?.sourceId}
        <Badge tone="amber">{ctl.sourceNames.get(a.catalog) ?? a.catalog}</Badge>
      {/if}
      {#if a.sourceState}
        <Badge tone="red">{$_(`app.addons.sources.state.${a.sourceState}`, { default: a.sourceState })}</Badge>
      {/if}
      {#if a.pinned}<Badge>{$_("app.addons.pinned")}</Badge>{/if}
      {#if a.compat !== "compatible"}<CompatTag compat={a.compat} games={a.games} />{/if}
      {#if a.plugin}
        {#if !a.plugin.sha256}
          <Badge>{$_("app.addons.plugin.noBuild")}</Badge>
        {:else if a.trust === "local" && a.plugin.consentOk}
          <Badge tone="green">{$_("app.addons.plugin.allowed")}</Badge>
        {:else if a.trust === "local" && a.plugin.needsConsent}
          <!-- shown on the cover -->
        {:else if a.trust === "local"}
          <Badge>{$_("app.addons.plugin.unchecked")}</Badge>
        {:else if a.trust === "index"}
          <Badge title={$_("app.addons.plugin.notLoaded")}>{$_("app.addons.plugin.notLoaded")}</Badge>
        {/if}
      {/if}
      {#if !a.listed && ctl.overview?.listIsList}
        <Badge>{$_("app.addons.notListed")}</Badge>
      {/if}
    </div>
    <div class="hints">
      {#each hints as h}
        <p class="hint {h.tone}" title={h.text}>{h.text}</p>
      {/each}
    </div>
  </div>

  <div class="foot">
    {#key `${ctl.loadRev}:${nonce}`}
      <Toggle
        checked={a.enabled}
        disabled={ctl.locked || a.required}
        title={a.required ? $_("app.addons.requiredHint") : why || (a.enabled ? $_("ui.addons.tile.on") : $_("ui.addons.tile.off"))}
        onchange={(v) => ctl.toggleEnabled(a, v, () => nonce++)} />
    {/key}
    <span class="spacer"></span>
    {#if waitsConsent}
      <UiButton size="sm" variant="outline-danger" title={why} disabled={ctl.locked} onclick={() => ctl.allowPlugin(a)}>{$_("ui.addons.build.allow")}</UiButton>
    {:else if a.catalogStatus === "revoked" && a.trust !== "first_party"}
      <UiButton size="sm" variant="outline-danger" title={why} disabled={ctl.locked} onclick={() => ctl.openRemove(a)}>
        {ownsFolder(a) ? $_("app.addons.remove.button") : $_("app.addons.remove.unlist")}
      </UiButton>
    {:else if a.update && a.source === "index"}
      <UiButton size="sm" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "update", ids: [a.id] })}>{$_("app.addons.update")}</UiButton>
    {:else if a.sourceState === "moved" && a.catalog}
      <UiButton size="sm" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "install", ids: [a.id], source: a.catalog ?? undefined, switchSource: true })}>
        {$_("app.addons.sources.switch")}
      </UiButton>
    {:else if failed && a.enabled && !a.required}
      <UiButton size="sm" variant="outline-danger" title={why} disabled={ctl.locked} onclick={() => ctl.disable(a)}>{$_("app.addons.disable")}</UiButton>
    {:else if ownsFolder(a)}
      <UiButton size="sm" title={why} disabled={ctl.locked} onclick={() => ctl.openVerify([a.id])}>{$_("app.addons.verify.one")}</UiButton>
    {/if}
    <ActionMenu items={installedActions(ctl, a, onOpen)} title={$_("ui.addons.actions")} />
  </div>
</div>

<style>
  .tile {
    --_fill: var(--c-panel-solid);
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .tile.hl {
    --_line: var(--c-amber-line);
  }
  .tile.bad {
    --_line: var(--c-red-line);
  }
  .cover {
    position: relative;
    display: block;
    aspect-ratio: 3.2 / 1;
    margin: 1px 1px 0;
    padding: 0;
    border: none;
    background: none;
    overflow: hidden;
    cursor: pointer;
  }
  .cover :global(.art) {
    position: absolute;
    inset: 0;
    aspect-ratio: auto;
    filter: saturate(0.5) brightness(0.65);
  }
  .tile.off .cover {
    filter: grayscale(0.9) brightness(0.8);
  }
  .shade {
    position: absolute;
    inset: 0;
    background: linear-gradient(180deg, rgba(0, 0, 0, 0.5), rgba(0, 0, 0, 0.1) 60%);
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
  .badges :global(.ui-badge:not(.solid)) {
    background-color: rgba(10, 11, 12, 0.85);
  }
  .pos {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 6px;
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text);
    background: rgba(10, 11, 12, 0.9);
    border: 1px solid var(--c-line-2);
  }
  .icon {
    position: absolute;
    right: 8px;
    bottom: 6px;
  }
  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px 12px 6px;
    min-width: 0;
  }
  .title {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }
  .name {
    flex: 1;
    min-width: 0;
    padding: 0;
    background: none;
    border: none;
    text-align: left;
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    cursor: pointer;
  }
  .name:hover {
    color: var(--c-amber-hi);
  }
  .tile.off .name {
    color: var(--c-text-3);
  }
  .ver {
    flex: none;
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-blue);
  }
  .meta {
    display: flex;
    gap: 4px;
    min-width: 0;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: nowrap;
    overflow: hidden;
  }
  .mono {
    font-family: var(--f-mono);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tags {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .tags:empty {
    display: none;
  }
  .hints {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .hint {
    margin: 0;
    font-size: var(--fs-xs);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--c-text-3);
  }
  .hint.bad {
    color: var(--c-red-hi);
  }
  .hint.warn {
    color: var(--c-amber-hi);
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 12px 10px;
    border-top: 1px solid var(--c-line-soft);
  }
  .foot :global(.ui-btn) {
    min-width: 0;
    flex: 0 1 auto;
  }
  .foot :global(.ui-btn .main) {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .spacer {
    flex: 1;
  }
</style>
