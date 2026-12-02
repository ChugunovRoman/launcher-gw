<script lang="ts">
  import type { Snippet, Component } from "svelte";

  let {
    icon = undefined,
    title,
    text = undefined,
    children = undefined,
  }: { icon?: Component<any> | any; title: string; text?: string; children?: Snippet } = $props();
</script>

<div class="ui-empty">
  {#if icon}
    {@const Icon = icon}
    <span class="ic"><Icon size={32} strokeWidth={1.3} /></span>
  {/if}
  <b>{title}</b>
  {#if text}<span>{text}</span>{/if}
  {#if children}<div class="act">{@render children()}</div>{/if}
</div>

<style>
  .ui-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 32px 16px;
    text-align: center;
    color: var(--c-text-2);
  }
  .ic {
    color: var(--c-text-3);
  }
  b {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--c-text);
  }
  span {
    max-width: 420px;
  }
  .act {
    margin-top: 8px;
    display: flex;
    gap: 8px;
  }
</style>
