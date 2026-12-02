<script lang="ts">
  import type { Snippet } from "svelte";
  import { ArrowLeft } from "lucide-svelte";
  import { _ } from "svelte-i18n";
  import { canGoBack, goBack } from "../store/menu";

  // Page title with optional breadcrumbs and back button.
  let {
    title,
    overline = undefined,
    subtitle = undefined,
    crumbs = [],
    back = false,
    actions = undefined,
    children = undefined,
  }: {
    title: string;
    overline?: string;
    subtitle?: string;
    crumbs?: { label: string; onclick?: () => void }[];
    back?: boolean;
    actions?: Snippet;
    children?: Snippet;
  } = $props();
</script>

<div class="ui-pagehead">
  {#if back || crumbs.length}
    <nav class="crumbs">
      {#if back}
        <button class="back" onclick={() => goBack()} disabled={!$canGoBack}>
          <ArrowLeft size={14} />
          {$_("ui.common.back")}
        </button>
      {/if}
      {#each crumbs as c, i}
        {#if i > 0 || back}<span class="sep">/</span>{/if}
        {#if c.onclick}
          <button class="crumb" onclick={c.onclick}>{c.label}</button>
        {:else}
          <span class="crumb cur">{c.label}</span>
        {/if}
      {/each}
    </nav>
  {/if}
  <div class="row">
    <div class="titles">
      {#if overline}<div class="over">{overline}</div>{/if}
      <h1>{title}</h1>
      {#if subtitle}<div class="sub">{subtitle}</div>{/if}
    </div>
    {#if actions}<div class="act">{@render actions()}</div>{/if}
  </div>
  {@render children?.()}
</div>

<style>
  .ui-pagehead {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .crumbs {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .back,
  .crumb {
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    color: var(--c-text-2);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .back:hover,
  .crumb:hover:not(.cur) {
    color: var(--c-amber-hi);
  }
  .back:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .crumb.cur {
    color: var(--c-text);
    cursor: default;
  }
  .sep {
    color: var(--c-text-3);
  }
  .row {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
  }
  .titles {
    min-width: 0;
  }
  .over {
    font-size: var(--fs-xs);
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  h1 {
    margin: 0;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-2xl);
    line-height: 1.15;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    color: var(--c-text-2);
    font-size: var(--fs-md);
  }
  .act {
    display: flex;
    gap: 8px;
    align-items: center;
    flex: none;
  }
</style>
