<script lang="ts">
  import { _ } from "svelte-i18n";
  import { fromStore, readable } from "svelte/store";
  import type { NavItem } from "../../lib/nav";
  import { currentView, openSection } from "../../store/menu";

  let { item, collapsed = false }: { item: NavItem; collapsed?: boolean } = $props();

  // The registry entry never changes for a mounted row.
  const vis = fromStore(item.visible ?? readable(true));
  const badge = fromStore(item.badge ?? readable(0));

  let active = $derived(item.id === $currentView || (item.also ?? []).includes($currentView));
  let Icon = $derived(item.icon);
</script>

{#if vis.current}
  <button
    class="it"
    class:on={active}
    class:collapsed
    onclick={() => openSection(item.id)}
    title={collapsed ? $_(item.labelKey) : undefined}
    aria-current={active ? "page" : undefined}>
    <span class="ic"><Icon size={18} strokeWidth={1.5} /></span>
    {#if !collapsed}<span class="lbl">{$_(item.labelKey)}</span>{/if}
    {#if badge.current > 0}<span class="bd" class:dot={collapsed} class:amber={item.badgeTone === "amber"}>{collapsed ? "" : badge.current}</span>{/if}
  </button>
{/if}

<style>
  .it {
    position: relative;
    width: 100%;
    height: 38px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 16px 0 20px;
    background: none;
    border: none;
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
    transition:
      background var(--t-fast),
      color var(--t-fast);
  }
  .it.collapsed {
    padding: 0;
    justify-content: center;
  }
  .it:hover {
    background: var(--c-hover);
    color: var(--c-text);
  }
  .it.on {
    background: linear-gradient(90deg, rgba(212, 138, 28, 0.16), var(--c-active-row) 60%);
    color: var(--c-text);
  }
  .it.on::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--c-amber);
  }
  .it.on .ic {
    color: var(--c-amber-hi);
  }
  .ic {
    display: inline-flex;
    flex: none;
  }
  .lbl {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .bd {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--c-red);
    color: #fff;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .bd.amber {
    background: var(--c-amber);
    color: var(--c-text-inv);
  }
  .bd.dot {
    position: absolute;
    top: 7px;
    right: 14px;
    min-width: 8px;
    width: 8px;
    height: 8px;
    padding: 0;
  }
</style>
