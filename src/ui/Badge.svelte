<script lang="ts">
  import type { Snippet } from "svelte";

  // tone: neutral grey | amber (attention/accent) | red (problem) | green (ok) | blue (info/value)
  let {
    tone = "neutral",
    solid = false,
    round = false,
    title = undefined,
    children,
  }: {
    tone?: "neutral" | "amber" | "red" | "green" | "blue";
    solid?: boolean;
    round?: boolean;
    title?: string;
    children?: Snippet;
  } = $props();
</script>

<span class="ui-badge {tone}" class:solid class:round {title}>{@render children?.()}</span>

<style>
  .ui-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 20px;
    padding: 0 7px;
    font-size: var(--fs-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    white-space: nowrap;
    border: 1px solid var(--c-line-2);
    color: var(--c-text-2);
    background: rgba(0, 0, 0, 0.35);
  }
  .round {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    justify-content: center;
    letter-spacing: 0;
  }
  .amber {
    border-color: var(--c-amber-line);
    color: var(--c-amber-hi);
    background: var(--c-amber-bg);
  }
  .red {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
    background: var(--c-red-bg);
  }
  .green {
    border-color: rgba(92, 184, 92, 0.45);
    color: var(--c-green);
    background: var(--c-green-bg);
  }
  .blue {
    border-color: rgba(91, 155, 213, 0.45);
    color: var(--c-blue);
    background: var(--c-blue-bg);
  }
  .solid.red {
    background: var(--c-red);
    border-color: var(--c-red);
    color: #fff;
  }
  .solid.amber {
    background: var(--c-amber);
    border-color: var(--c-amber);
    color: var(--c-text-inv);
  }
  .solid.green {
    background: var(--c-green);
    border-color: var(--c-green);
    color: #0d1a0d;
  }
</style>
