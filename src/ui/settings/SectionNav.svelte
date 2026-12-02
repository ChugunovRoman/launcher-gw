<script lang="ts">
  import type { Snippet } from "svelte";
  import type { NavItem } from "./context.svelte";

  // Anchor menu of a SettingsPage: label, counter, "changed" (light square) and "problem" (red or yellow square) markers.
  let {
    items,
    active = undefined,
    onselect,
    footer = undefined,
  }: {
    items: NavItem[];
    active?: string;
    onselect: (id: string) => void;
    footer?: Snippet;
  } = $props();
</script>

<nav class="sn">
  <ul>
    {#each items.filter((i) => !i.hidden) as item (item.id)}
      <li>
        <button class:active={active === item.id} onclick={() => onselect(item.id)}>
          <span class="lbl">{item.label}</span>
          {#if item.changed}<span class="mk changed" aria-hidden="true"></span>{/if}
          {#if item.problem}<span class="mk problem" class:warn={item.problemTone === "warn"} aria-hidden="true"></span>{/if}
          {#if item.count !== undefined && item.count !== ""}<span class="cnt" class:bad={item.problem && item.problemTone !== "warn"} class:warn={item.problem && item.problemTone === "warn"}>{item.count}</span>{/if}
        </button>
      </li>
    {/each}
  </ul>
  {#if footer}
    <div class="foot">{@render footer()}</div>
  {/if}
</nav>

<style>
  .sn {
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 6px 0;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }
  button {
    position: relative;
    width: 100%;
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 30px;
    padding: 5px 10px 5px 12px;
    background: none;
    border: none;
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    cursor: pointer;
  }
  button:hover {
    background: var(--c-hover);
    color: var(--c-text);
  }
  button.active {
    background: var(--c-active-row);
    color: var(--c-text);
  }
  button.active::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--c-amber);
  }
  .lbl {
    flex: 1;
    min-width: 0;
    line-height: 1.25;
  }
  .mk {
    width: 6px;
    height: 6px;
    flex: none;
  }
  .mk.changed {
    background: var(--c-text);
  }
  .mk.problem {
    background: var(--c-red);
  }
  .mk.problem.warn {
    background: var(--c-yellow);
  }
  .cnt {
    flex: none;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    min-width: 14px;
    text-align: right;
  }
  .cnt.bad {
    color: var(--c-red-hi);
  }
  .cnt.warn {
    color: var(--c-yellow);
  }
  .foot {
    border-top: 1px solid var(--c-line);
    padding: 10px 12px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
</style>
