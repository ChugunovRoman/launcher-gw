<script lang="ts">
  // News entry (shared by the home "Project news" panel and the "All news" feed).
  import { Cover } from "../../ui";

  let {
    seed,
    title,
    date = "",
    text = "",
    label = "",
    size = "sm",
    onclick = undefined,
  }: {
    seed: string;
    title: string;
    date?: string;
    text?: string;
    label?: string;
    size?: "sm" | "md" | "lg";
    onclick?: () => void;
  } = $props();
</script>

<svelte:element
  this={onclick ? "button" : "div"}
  class="news {size}"
  class:click={!!onclick}
  role={onclick ? "button" : undefined}
  onclick={onclick}>
  <Cover kind="news" {seed} class="thumb" />
  <div class="txt">
    {#if label}<span class="label">{label}</span>{/if}
    <b title={title}>{title}</b>
    {#if date && !label}<span class="date">{date}</span>{/if}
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
</style>
