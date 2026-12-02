<script lang="ts">
  import type { Snippet } from "svelte";

  // ProfileBar slot with KPIs instead of actions (MG). Red numbers are problems.
  let {
    caption,
    note = undefined,
    items,
    children = undefined,
  }: {
    caption: string;
    note?: string;
    items: { value: number | string; label: string; tone?: "neutral" | "red" | "amber" | "green" }[];
    children?: Snippet;
  } = $props();
</script>

<div class="sm">
  <span class="ui-caption cap">{caption}</span>
  {#if note}<span class="note">{note}</span>{/if}
  {@render children?.()}
  <div class="kpis">
    {#each items as it, i (i)}
      <span class="kpi {it.tone ?? 'neutral'}"><b>{it.value}</b> {it.label}</span>
    {/each}
  </div>
</div>

<style>
  .sm {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 14px;
    min-height: 46px;
    padding: 7px 12px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
  }
  .cap {
    font-size: var(--fs-sm);
  }
  .note {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    min-width: 0;
  }
  .kpis {
    margin-left: auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
  }
  .kpi {
    padding: 0 12px;
    border-left: 1px solid var(--c-line);
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .kpi:first-child {
    border-left: none;
  }
  .kpi b {
    font-family: var(--f-head);
    font-size: var(--fs-lg);
    font-weight: 600;
    color: var(--c-text);
    margin-right: 2px;
  }
  .kpi.red,
  .kpi.red b {
    color: var(--c-red-hi);
  }
  .kpi.amber b {
    color: var(--c-amber-hi);
  }
  .kpi.green b {
    color: var(--c-green);
  }
</style>
