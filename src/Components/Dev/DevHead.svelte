<script lang="ts">
  // Compact page header of a hub page: "Development ›" over the page title, note or actions on the right.
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";

  let { title, note = undefined, actions = undefined }: { title: string; note?: string; actions?: Snippet } = $props();
</script>

<header class="devhead">
  <div class="titles">
    <div class="crumb">{$_("ui.dev.crumb")} ›</div>
    <h1>{title}</h1>
  </div>
  {#if actions}
    <div class="act">{@render actions()}</div>
  {:else if note}
    <div class="note">{note}</div>
  {/if}
</header>

<style>
  .devhead {
    flex: none;
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    min-height: 58px;
    padding: 10px 20px 10px 20px;
    border-bottom: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.55);
  }
  .titles {
    min-width: 0;
  }
  .crumb {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  h1 {
    margin: 0;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-xl);
    line-height: 1.2;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .act {
    display: flex;
    gap: 8px;
    align-items: center;
    flex: none;
  }
  .note {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    text-align: right;
    min-width: 0;
  }
</style>
