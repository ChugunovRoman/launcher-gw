<script lang="ts">
  // Small confirmation modal of the hub editors (publish / discard / delete / reload): title, text, optional list.
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";
  import { UiButton } from "../../ui";

  let {
    title,
    text = undefined,
    items = [],
    confirmLabel,
    danger = false,
    onconfirm,
    oncancel,
    children = undefined,
  }: {
    title: string;
    text?: string;
    items?: string[];
    confirmLabel: string;
    danger?: boolean;
    onconfirm: () => void;
    oncancel: () => void;
    children?: Snippet;
  } = $props();
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && oncancel()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="ovl" onclick={oncancel}>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div class="box ui-chamfer" role="dialog" aria-modal="true" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <h3 class="ui-caption" class:danger>{title}</h3>
    {#if text}<p>{text}</p>{/if}
    {#if items.length}
      <ul>
        {#each items as it (it)}<li>{it}</li>{/each}
      </ul>
    {/if}
    {@render children?.()}
    <div class="act">
      <UiButton variant="ghost" onclick={oncancel}>{$_("ui.dev.ed.cancel")}</UiButton>
      <UiButton variant={danger ? "danger" : "primary"} onclick={onconfirm}>{confirmLabel}</UiButton>
    </div>
  </div>
</div>

<style>
  .ovl {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: grid;
    place-items: center;
    background: var(--c-overlay);
  }
  .box {
    width: min(460px, calc(100vw - 40px));
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    padding: 18px 20px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  h3 {
    margin: 0;
  }
  p {
    margin: 0;
    font-size: var(--fs-md);
    color: var(--c-text-2);
  }
  ul {
    margin: 0;
    padding: 0 0 0 18px;
    font-size: var(--fs-sm);
    color: var(--c-text);
  }
  li {
    margin: 2px 0;
    overflow-wrap: anywhere;
  }
  .act {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }
</style>
