<script lang="ts">
  import { _ } from "svelte-i18n";
  import { open } from "@tauri-apps/plugin-shell";
  import { ChevronsLeft, ChevronsRight } from "lucide-svelte";

  import { NAV_ITEMS, NAV_SETTINGS, NAV_GROUP_KEYS, type NavGroup } from "../../lib/nav";
  import { COMMUNITY_LINKS } from "../../lib/links";
  import NavRow from "./NavRow.svelte";

  let { collapsed = $bindable(false) }: { collapsed?: boolean } = $props();

  const groups: NavGroup[] = ["game", "setup", "service"];
</script>

<nav class="sidebar" class:collapsed>
  <div class="scroll">
    {#each groups as g}
      {@const items = NAV_ITEMS.filter((i) => i.group === g)}
      {#if items.length}
        {#if !collapsed}<div class="grp">{$_(NAV_GROUP_KEYS[g])}</div>{:else}<div class="grp-line"></div>{/if}
        {#each items as it (it.id)}<NavRow item={it} {collapsed} />{/each}
      {/if}
    {/each}
  </div>

  <div class="foot">
    <NavRow item={NAV_SETTINGS} {collapsed} />
    {#if !collapsed}
      <div class="social">
        {#each COMMUNITY_LINKS as l (l.id)}
          {@const Ico = l.icon}
          <span class="soc" title={l.label}><Ico size={16} color="#a8a298" onclick={() => open(l.url)} /></span>
        {/each}
      </div>
    {/if}
    <button class="collapse" onclick={() => (collapsed = !collapsed)} title={$_(collapsed ? "ui.nav.expand" : "ui.nav.collapse")}>
      {#if collapsed}<ChevronsRight size={14} />{:else}<ChevronsLeft size={14} /><span>{$_("ui.nav.collapse")}</span>{/if}
    </button>
  </div>
</nav>

<style>
  .sidebar {
    width: var(--sidebar-w);
    height: 100%;
    flex: none;
    display: flex;
    flex-direction: column;
    background: rgba(14, 16, 17, 0.92);
    border-right: 1px solid var(--c-line);
    transition: width var(--t-med) var(--ease);
    min-height: 0;
  }
  .sidebar.collapsed {
    width: var(--sidebar-w-collapsed);
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 8px 0;
    min-height: 0;
  }
  .grp {
    padding: 14px 18px 6px;
    font-size: 10px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--c-text-3);
    white-space: nowrap;
  }
  .grp-line {
    height: 1px;
    margin: 10px 14px;
    background: var(--c-line);
  }
  .foot {
    border-top: 1px solid var(--c-line);
    padding: 6px 0 4px;
  }
  .social {
    display: flex;
    gap: 2px;
    padding: 6px 14px 2px;
  }
  .soc {
    width: 28px;
    height: 26px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    opacity: 0.8;
  }
  .soc:hover {
    opacity: 1;
  }
  .collapse {
    width: 100%;
    height: 28px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 18px;
    background: none;
    border: none;
    color: var(--c-text-3);
    font: inherit;
    font-size: var(--fs-xs);
    cursor: pointer;
  }
  .collapsed .collapse {
    justify-content: center;
    padding: 0;
  }
  .collapse:hover {
    color: var(--c-text);
  }
</style>
