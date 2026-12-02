<script lang="ts">
  import type { Snippet, Component } from "svelte";

  type Variant = "primary" | "secondary" | "ghost" | "danger" | "outline-danger";
  type Size = "sm" | "md" | "lg";

  let {
    variant = "secondary",
    size = "md",
    icon = undefined,
    iconSize = undefined,
    disabled = false,
    loading = false,
    full = false,
    title = undefined,
    type = "button",
    onclick = undefined,
    children,
    sub = undefined,
    class: cls = "",
  }: {
    variant?: Variant;
    size?: Size;
    icon?: Component<any> | any;
    iconSize?: number;
    disabled?: boolean;
    loading?: boolean;
    full?: boolean;
    title?: string;
    type?: "button" | "submit";
    onclick?: (e: MouseEvent) => void;
    children?: Snippet;
    sub?: Snippet;
    class?: string;
  } = $props();

  let isz = $derived(iconSize ?? (size === "lg" ? 20 : size === "sm" ? 14 : 16));
</script>

<button
  {type}
  {title}
  class="ui-btn {variant} {size} {cls}"
  class:full
  class:loading
  disabled={disabled || loading}
  onclick={(e) => onclick?.(e)}>
  {#if icon}
    {@const Icon = icon}
    <span class="ic"><Icon size={isz} strokeWidth={1.6} /></span>
  {/if}
  {#if children || sub}
    <span class="lbl">
      {#if children}<span class="main">{@render children()}</span>{/if}
      {#if sub}<span class="sub">{@render sub()}</span>{/if}
    </span>
  {/if}
</button>

<style>
  .ui-btn {
    --_cut: 6px;
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border: 1px solid var(--c-line-2);
    background: var(--c-panel-2);
    color: var(--c-text);
    font-family: var(--f-body);
    font-size: var(--fs-md);
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
    transition:
      background var(--t-fast),
      border-color var(--t-fast),
      color var(--t-fast),
      filter var(--t-fast);
    clip-path: polygon(var(--_cut) 0, 100% 0, 100% calc(100% - var(--_cut)), calc(100% - var(--_cut)) 100%, 0 100%, 0 var(--_cut));
    -webkit-app-region: no-drag;
  }
  .ui-btn.sm {
    height: 26px;
    padding: 0 10px;
    font-size: var(--fs-sm);
    --_cut: 4px;
  }
  .ui-btn.md {
    height: 32px;
    padding: 0 14px;
  }
  .ui-btn.lg {
    height: 56px;
    padding: 0 26px;
    --_cut: 12px;
  }
  .ui-btn.full {
    width: 100%;
  }
  .ui-btn:hover:not(:disabled) {
    border-color: var(--c-text-3);
    background: var(--c-panel-3);
  }
  .ui-btn:active:not(:disabled) {
    transform: translateY(1px);
  }
  .ui-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .ic {
    display: inline-flex;
    color: inherit;
    opacity: 0.9;
  }
  .lbl {
    display: flex;
    flex-direction: column;
    align-items: center;
    line-height: 1.15;
    min-width: 0;
  }
  .main {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    font-size: var(--fs-xs);
    font-weight: 500;
    letter-spacing: 0.02em;
    text-transform: none;
    opacity: 0.85;
  }

  /* primary: amber brushed plate */
  .primary {
    border-color: var(--c-amber-hi);
    color: var(--c-text-inv);
    background:
      repeating-linear-gradient(90deg, rgba(255, 255, 255, 0.05) 0 1px, transparent 1px 3px),
      linear-gradient(180deg, var(--c-amber-hi), var(--c-amber) 55%, var(--c-amber-lo));
    font-family: var(--f-head);
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }
  .primary.lg {
    font-size: 20px;
  }
  .primary:hover:not(:disabled) {
    border-color: #f5bb55;
    background:
      repeating-linear-gradient(90deg, rgba(255, 255, 255, 0.06) 0 1px, transparent 1px 3px),
      linear-gradient(180deg, #f2b043, var(--c-amber-hi) 55%, var(--c-amber));
    filter: brightness(1.04);
  }
  .primary:disabled {
    filter: grayscale(0.7);
  }

  .ghost {
    background: transparent;
    border-color: transparent;
    color: var(--c-text-2);
  }
  .ghost:hover:not(:disabled) {
    background: var(--c-hover);
    border-color: transparent;
    color: var(--c-text);
  }

  .danger {
    background: var(--c-red);
    border-color: var(--c-red-hi);
    color: #fff;
  }
  .danger:hover:not(:disabled) {
    background: var(--c-red-hi);
  }
  .outline-danger {
    background: rgba(40, 14, 11, 0.6);
    border-color: var(--c-red-line);
    color: #f3d6d1;
  }
  .outline-danger:hover:not(:disabled) {
    background: rgba(90, 24, 18, 0.7);
    border-color: var(--c-red-hi);
  }

  .loading::after {
    content: "";
    position: absolute;
    left: 0;
    bottom: 0;
    height: 2px;
    width: 40%;
    background: currentColor;
    animation: ui-btn-load 1s linear infinite;
  }
  @keyframes ui-btn-load {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(260%);
    }
  }
</style>
