<script lang="ts">
  // The connected game installs of a workshop addon (plan §6.1): a chip per version with "×" (disconnect).
  import { _ } from "svelte-i18n";
  import { X } from "lucide-svelte";

  let {
    versions,
    small = false,
    disabled = false,
    onremove,
  }: { versions: string[]; small?: boolean; disabled?: boolean; onremove: (version: string) => void } = $props();
</script>

{#if versions.length > 0}
  <div class="vchips" class:sm={small}>
    {#each versions as v (v)}
      <span class="vchip" class:sm={small} title={v}>
        <span class="vn">{v}</span>
        <button
          class="x"
          {disabled}
          title={$_("ui.workshop.connect.disconnectFrom", { values: { version: v } })}
          aria-label={$_("ui.workshop.connect.disconnectFrom", { values: { version: v } })}
          onclick={(e) => {
            e.stopPropagation();
            onremove(v);
          }}><X size={small ? 11 : 13} strokeWidth={2} /></button>
      </span>
    {/each}
  </div>
{/if}