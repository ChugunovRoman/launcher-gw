<script lang="ts">
  // The compatibility label of 11 §6: green — loads, grey — the engine decides at the start, red — does not load.
  import { _ } from "svelte-i18n";
  import { isBadCompat, isUnknownCompat, type CardCompat } from "../../lib/addons";

  let { compat }: { compat: CardCompat | null | undefined } = $props();
</script>

{#if compat}
  <span class="tag" class:tag-ok={compat === "compatible"} class:tag-bad={isBadCompat(compat)} class:tag-muted={isUnknownCompat(compat)} title={$_(`app.addons.compatHint.${compat}`)}>
    {$_(`app.addons.compat.${compat}`)}
  </span>
{/if}

<style>
  .tag {
    font-size: 0.8em;
    padding: 1px 8px;
    border-radius: 10px;
    color: white;
    white-space: nowrap;
    background-color: rgba(61, 93, 236, 0.6);
  }
  .tag-ok {
    background-color: rgba(60, 150, 90, 0.7);
  }
  .tag-bad {
    background-color: rgba(200, 70, 70, 0.75);
  }
  .tag-muted {
    background-color: rgba(120, 120, 120, 0.6);
  }
</style>
