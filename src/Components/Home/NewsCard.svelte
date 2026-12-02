<script lang="ts">
  // News entry (shared by the home "Project news" panel and the "All news" feed). `path` — an image of the release
  // index repo (news.json), the built-in art by `seed` until it loads or without one; `fresh` — the "new" marker.
  import { _ } from "svelte-i18n";
  import { Cover } from "../../ui";

  let {
    seed,
    title,
    path = null,
    date = "",
    text = "",
    label = "",
    fresh = false,
    full = false,
    size = "sm",
    onclick = undefined,
  }: {
    seed: string;
    title: string;
    path?: string | null;
    date?: string;
    text?: string;
    label?: string;
    fresh?: boolean;
    /** Show the whole text instead of 2–3 lines. */
    full?: boolean;
    size?: "sm" | "md" | "lg";
    onclick?: () => void;
  } = $props();

  let meta = $derived(label || date);
</script>

<svelte:element
  this={onclick ? "button" : "div"}
  class="news {size}"
  class:click={!!onclick}
  class:full
  role={onclick ? "button" : undefined}
  onclick={onclick}>
  <Cover kind="news" {path} {seed} class="thumb" />
  <div class="txt">
    {#if meta || fresh}
      <span class="meta">
        {#if fresh}<span class="new">{$_("ui.home.news.new")}</span>{/if}
        {#if meta}<span class={label ? "label" : "date"}>{meta}</span>{/if}
      </span>
    {/if}
    <b title={title}>{title}</b>
    {#if text}<span class="desc">{text}</span>{/if}
  </div>
</svelte:element>

<style>
  .news {
    display: flex;
    gap: 12px;
    min-width: 0;
    text-align: left;
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    font: inherit;
  }
  .news.click {
    cursor: pointer;
  }
  .news.click:hover b {
    color: var(--c-amber-hi);
  }
  .news :global(.thumb) {
    flex: none;
    width: 120px;
    border: 1px solid var(--c-line);
  }
  .news.md :global(.thumb) {
    width: 150px;
  }
  .news.lg :global(.thumb) {
    width: 240px;
  }
  .txt {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .label {
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  b {
    font-weight: 600;
    font-size: var(--fs-lg);
    color: var(--c-text);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    transition: color var(--t-fast);
  }
  .lg b {
    font-size: var(--fs-xl);
  }
  .date {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .desc {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .lg .desc,
  .md .desc {
    font-size: var(--fs-md);
    -webkit-line-clamp: 3;
    line-clamp: 3;
  }
  .full .desc,
  .full b {
    display: block;
    -webkit-line-clamp: unset;
    line-clamp: unset;
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .meta > span:last-child {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .new {
    flex: none;
    height: 16px;
    padding: 0 5px;
    display: inline-flex;
    align-items: center;
    font-family: var(--f-head);
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    background: var(--c-amber);
    color: var(--c-text-inv);
  }
</style>
