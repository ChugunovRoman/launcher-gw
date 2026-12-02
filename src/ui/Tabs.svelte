<script lang="ts" module>
  export type TabItem = {
    id: string;
    label: string;
    badge?: number | string | null;
    badgeTone?: "red" | "amber" | "neutral";
    hidden?: boolean;
  };
</script>

<script lang="ts">
  let {
    items,
    value = $bindable(),
    onchange = undefined,
    size = "md",
  }: {
    items: TabItem[];
    value: string;
    onchange?: (id: string) => void;
    size?: "sm" | "md";
  } = $props();

  function pick(id: string) {
    value = id;
    onchange?.(id);
  }
</script>

<div class="ui-tabs {size}" role="tablist">
  {#each items.filter((i) => !i.hidden) as it (it.id)}
    <button role="tab" class="tab" class:on={value === it.id} aria-selected={value === it.id} onclick={() => pick(it.id)}>
      <span>{it.label}</span>
      {#if it.badge !== undefined && it.badge !== null && it.badge !== 0 && it.badge !== ""}
        <span class="bd {it.badgeTone ?? 'neutral'}">{it.badge}</span>
      {/if}
    </button>
  {/each}
</div>

<style>
  .ui-tabs {
    display: flex;
    gap: 2px;
    border-bottom: 1px solid var(--c-line);
    overflow-x: auto;
    scrollbar-width: none;
  }
  .tab {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    padding: 0 14px;
    background: none;
    border: none;
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-md);
    cursor: pointer;
    white-space: nowrap;
  }
  .sm .tab {
    height: 30px;
    padding: 0 10px;
    font-size: var(--fs-sm);
  }
  .tab:hover {
    color: var(--c-text);
  }
  .tab.on {
    color: var(--c-text);
  }
  .tab.on::after {
    content: "";
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: -1px;
    height: 2px;
    background: var(--c-amber);
  }
  .bd {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: var(--c-panel-3);
    color: var(--c-text-2);
  }
  .bd.red {
    background: var(--c-red);
    color: #fff;
  }
  .bd.amber {
    background: var(--c-amber);
    color: var(--c-text-inv);
  }
</style>
