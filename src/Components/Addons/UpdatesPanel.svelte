<script lang="ts">
  // The tab "Updates": every compatible update of the catalog (one by one or all) and the enabled addons stuck
  // without a compatible version (the game will not load them) with "Disable".
  import { _ } from "svelte-i18n";
  import { RefreshCw } from "lucide-svelte";
  import { Panel, UiButton, EmptyState } from "../../ui";
  import { observeRows } from "./observeTile";
  import AddonImage from "./AddonImage.svelte";
  import CompatTag from "./CompatTag.svelte";
  import { installedSource, type AddonsCtl } from "./addonsCtl.svelte";
  import type { InstalledView } from "../../lib/addons";

  const { watchRow, near } = observeRows();
  let { ctl, onOpen }: { ctl: AddonsCtl; onOpen: (a: InstalledView) => void } = $props();

  let why = $derived(ctl.lockReason || undefined);
</script>

<div class="updates">
  <Panel title={$_("app.addons.tabs.updates")}>
    {#snippet actions()}
      <UiButton
        size="sm"
        variant="primary"
        icon={RefreshCw}
        title={why}
        disabled={ctl.locked || ctl.updatable.length === 0}
        onclick={() => ctl.openInstall({ kind: "update", ids: ctl.updatable.map((a) => a.id) })}>
        {$_("app.addons.updateAll", { values: { count: ctl.updatable.length } })}
      </UiButton>
    {/snippet}
    {#if ctl.updatable.length === 0}
      <EmptyState title={$_("app.addons.noUpdates")} />
    {/if}
    {#each ctl.updatable as a (a.id)}
      <div class="row" use:watchRow={a.id}>
        <AddonImage id={a.id} rev={a.rev} path={near.has(a.id) ? a.icon : null} placeholder={a.name} versionName={ctl.versionName} source={installedSource(a) ?? ""} style="width: 28px; height: 28px;" />
        <button class="name" onclick={() => onOpen(a)}>{a.name}</button>
        <span class="vers"><span class="from">{a.version}</span> → <span class="to">{a.update}</span></span>
        <CompatTag compat={ctl.availableById.get(a.id)?.versions.find((v) => v.v === a.update)?.compat ?? "compatible"} />
        <span class="spacer"></span>
        <UiButton size="sm" variant="ghost" onclick={() => onOpen(a)}>{$_("app.addons.whatsNew")}</UiButton>
        <UiButton size="sm" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "update", ids: [a.id] })}>{$_("app.addons.update")}</UiButton>
      </div>
    {/each}
  </Panel>

  {#if ctl.stuck.length > 0}
    <Panel title={$_("app.addons.stuckTitle")} tone="danger">
      <p class="hint">{$_("app.addons.stuckHint")}</p>
      {#each ctl.stuck as a (a.id)}
        <div class="row">
          <button class="name" onclick={() => onOpen(a)}>{a.name}</button>
          <span class="mono">{a.id} {a.version ?? ""}</span>
          <CompatTag compat={a.compat} />
          <span class="spacer"></span>
          {#if !a.required}
            <UiButton size="sm" variant="outline-danger" title={why} disabled={ctl.locked} onclick={() => ctl.disable(a)}>{$_("app.addons.disable")}</UiButton>
          {/if}
        </div>
      {/each}
    </Panel>
  {/if}
</div>

<style>
  .updates {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 40px;
    padding: 6px 2px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .row:last-child {
    border-bottom: none;
  }
  .name {
    min-width: 0;
    padding: 0;
    background: none;
    border: none;
    font: inherit;
    font-weight: 600;
    color: var(--c-text);
    cursor: pointer;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .name:hover {
    color: var(--c-amber-hi);
  }
  .vers {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    white-space: nowrap;
  }
  .from {
    color: var(--c-text-2);
  }
  .to {
    color: var(--c-blue);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .hint {
    margin: 0 0 8px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .spacer {
    flex: 1;
  }
</style>
