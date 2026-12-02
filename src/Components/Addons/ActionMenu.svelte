<script lang="ts" module>
  import { writable } from "svelte/store";
  /** Only one menu is open at a time: the owner token of the open one. */
  const openMenu = writable<symbol | null>(null);
</script>

<script lang="ts">
  // A small drop-down menu ("⋯" of a tile or a row, "Local ▾"). Rendered into document.body: its triggers live inside
  // `.ui-chamfer` blocks whose clip-path would cut a fixed-positioned child.
  import type { Snippet } from "svelte";
  import { MoreHorizontal } from "lucide-svelte";
  import { UiButton } from "../../ui";
  import type { MenuItem } from "./addonsCtl.svelte";

  let {
    items,
    label = undefined,
    icon = MoreHorizontal,
    title = undefined,
    variant = "secondary",
    size = "sm",
    disabled = false,
    footer = undefined,
  }: {
    items: MenuItem[];
    label?: string;
    icon?: any;
    title?: string;
    variant?: "secondary" | "ghost";
    size?: "sm" | "md";
    disabled?: boolean;
    footer?: Snippet;
  } = $props();

  const me = Symbol("menu");
  let open = $state(false);
  let wrap = $state<HTMLElement | null>(null);
  let pos = $state("");

  // Another menu opened: this one closes.
  $effect(() => openMenu.subscribe((id) => id !== me && (open = false)));
  $effect(() => {
    if (!open) openMenu.update((id) => (id === me ? null : id));
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return { destroy: () => node.remove() };
  }

  function toggle(e: MouseEvent) {
    e.stopPropagation();
    if (open || !wrap) {
      open = false;
      return;
    }
    const r = wrap.getBoundingClientRect();
    const right = Math.max(8, window.innerWidth - r.right);
    pos =
      r.bottom + 280 > window.innerHeight && r.top > 280
        ? `right:${right}px;bottom:${window.innerHeight - r.top + 4}px`
        : `right:${right}px;top:${r.bottom + 4}px`;
    openMenu.set(me);
    open = true;
  }

  // Any scroll moves the trigger away: the menu closes
  $effect(() => {
    if (!open) return;
    const close = () => (open = false);
    document.addEventListener("scroll", close, true);
    return () => document.removeEventListener("scroll", close, true);
  });

  let visible = $derived(items.filter((i) => !i.hidden));
</script>

<svelte:window onclick={() => (open = false)} onkeydown={(e) => e.key === "Escape" && (open = false)} onresize={() => (open = false)} />

<!-- Nothing to offer (e.g. a first-party addon): no trigger at all instead of an empty menu. -->
{#if visible.length > 0 || footer}
  <span class="am" bind:this={wrap}>
    {#if label}
      <UiButton {size} {variant} {icon} {title} {disabled} onclick={toggle}>{label}</UiButton>
    {:else}
      <UiButton {size} {variant} {icon} {title} {disabled} onclick={toggle} />
    {/if}
  </span>
{/if}

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="menu" style={pos} use:portal onclick={(e) => e.stopPropagation()}>
    {#each visible as it}
      <button
        class="item"
        class:danger={it.danger}
        disabled={it.disabled}
        title={it.title}
        onclick={() => {
          open = false;
          it.onclick();
        }}>
        {#if it.icon}
          {@const Icon = it.icon}
          <Icon size={14} strokeWidth={1.6} />
        {/if}
        <span>{it.label}</span>
      </button>
    {/each}
    {#if footer}
      <div class="foot">{@render footer()}</div>
    {/if}
  </div>
{/if}

<style>
  .am {
    display: inline-flex;
  }
  .menu {
    position: fixed;
    z-index: 50;
    min-width: 200px;
    max-width: 340px;
    padding: 4px;
    background: var(--c-panel-solid);
    border: 1px solid var(--c-line-2);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.55);
  }
  .item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    background: none;
    border: none;
    color: var(--c-text);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    cursor: pointer;
  }
  .item:hover:not(:disabled) {
    background: var(--c-hover);
    color: var(--c-amber-hi);
  }
  .item:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .item.danger {
    color: var(--c-red-hi);
  }
  .foot {
    padding: 6px 10px 4px;
    margin-top: 4px;
    border-top: 1px solid var(--c-line-soft);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: normal;
  }
</style>
