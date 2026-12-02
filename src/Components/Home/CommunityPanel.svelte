<script lang="ts">
  // "Community": the 6 links of lib/links.ts as buttons.
  import { _ } from "svelte-i18n";
  import { open } from "@tauri-apps/plugin-shell";
  import { Panel } from "../../ui";
  import { COMMUNITY_LINKS } from "../../lib/links";

  let { text = "" }: { text?: string } = $props();
</script>

<Panel title={$_("ui.home.community.title")}>
  <div class="links">
    {#each COMMUNITY_LINKS as l (l.id)}
      {@const Ico = l.icon}
      <button class="lnk" title={l.label} aria-label={l.label} onclick={() => open(l.url)}>
        <Ico size={18} color="#d9d4ca" />
      </button>
    {/each}
  </div>
  {#if text}<p class="ui-dim note">{text}</p>{/if}
</Panel>

<style>
  .links {
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 1fr));
    gap: 6px;
  }
  .lnk {
    height: 32px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: rgba(12, 13, 14, 0.6);
    border: 1px solid var(--c-line);
    cursor: pointer;
    transition:
      border-color var(--t-fast),
      background var(--t-fast);
  }
  .lnk:hover {
    border-color: var(--c-amber-line);
    background: var(--c-amber-bg);
  }
  .lnk :global(svg) {
    pointer-events: none;
  }
  .note {
    margin: 8px 0 0;
    font-size: var(--fs-sm);
  }
</style>
