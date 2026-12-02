<script lang="ts">
  // Form row of the hub pages: caption, control(s) in a row, optional hint (or a validation error) under it.
  import type { Snippet } from "svelte";

  let {
    label = undefined,
    hint = undefined,
    error = undefined,
    children,
    grow = false,
  }: { label?: string; hint?: string; error?: string; children: Snippet; grow?: boolean } = $props();
</script>

<div class="fld" class:grow>
  {#if label}<span class="lb">{label}</span>{/if}
  <div class="ctl">{@render children()}</div>
  {#if error}<span class="hint err">{error}</span>{:else if hint}<span class="hint">{hint}</span>{/if}
</div>

<style>
  .fld {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .fld.grow {
    flex: 1;
  }
  .lb {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .ctl {
    display: flex;
    gap: 8px;
    align-items: center;
    min-width: 0;
  }
  .ctl :global(.ui-input) {
    flex: 1;
    min-width: 0;
  }
  .hint {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .hint.err {
    color: var(--c-red-hi);
  }
</style>
