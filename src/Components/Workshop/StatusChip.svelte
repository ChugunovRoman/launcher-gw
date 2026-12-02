<script lang="ts">
  // One status chip of a workshop addon (plan §7): tile, hero, release lists.
  import { _ } from "svelte-i18n";
  import type { Chip } from "../../lib/workshop";

  let { chip }: { chip: Chip } = $props();
</script>

<span class="chip {chip.tone === 'neutral' ? '' : chip.tone}" title={chip.title}>
  {#if chip.dot}<i class="dt" aria-hidden="true"></i>{/if}
  {$_(chip.key, { values: chip.values ?? {} })}
</span>