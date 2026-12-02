<script lang="ts">
  import type { Snippet } from "svelte";
  import { AlertTriangle, Info, XCircle, CheckCircle2, X } from "lucide-svelte";

  // Single banner. For the home warning stack see Components/Home/AlertStack.svelte.
  let {
    tone = "warn",
    title = undefined,
    text = undefined,
    actions = undefined,
    children = undefined,
    onclose = undefined,
    compact = false,
  }: {
    tone?: "info" | "warn" | "error" | "ok";
    title?: string;
    text?: string;
    actions?: Snippet;
    children?: Snippet;
    onclose?: () => void;
    compact?: boolean;
  } = $props();

  const icons = { info: Info, warn: AlertTriangle, error: XCircle, ok: CheckCircle2 };
  let Icon = $derived(icons[tone]);
</script>

<div class="ui-alert {tone}" class:compact role={tone === "error" ? "alert" : "status"}>
  <span class="bar"></span>
  <span class="ic"><Icon size={16} strokeWidth={1.8} /></span>
  <div class="tx">
    {#if title}<b>{title}</b>{/if}
    {#if text}<span>{text}</span>{/if}
    {@render children?.()}
  </div>
  {#if actions}<div class="act">{@render actions()}</div>{/if}
  {#if onclose}
    <button class="x" aria-label="close" onclick={onclose}><X size={14} /></button>
  {/if}
</div>

<style>
  .ui-alert {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 12px 10px 14px;
    background: rgba(20, 22, 23, 0.92);
    border: 1px solid var(--c-line);
    min-width: 0;
  }
  .compact {
    padding: 6px 10px 6px 12px;
  }
  .bar {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--c-text-3);
  }
  .ic {
    display: inline-flex;
    flex: none;
    color: var(--c-text-2);
  }
  .tx {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: var(--fs-md);
  }
  .tx b {
    color: var(--c-text);
    font-weight: 600;
  }
  .tx span {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }
  .act {
    display: flex;
    gap: 8px;
    flex: none;
  }
  .x {
    background: none;
    border: none;
    color: var(--c-text-3);
    cursor: pointer;
    display: inline-flex;
    padding: 2px;
  }
  .x:hover {
    color: var(--c-text);
  }
  .warn {
    border-color: rgba(212, 138, 28, 0.4);
    background: rgba(48, 34, 14, 0.88);
  }
  .warn .bar {
    background: var(--c-amber);
  }
  .warn .ic {
    color: var(--c-amber-hi);
  }
  .error {
    border-color: var(--c-red-line);
    background: rgba(56, 20, 16, 0.9);
  }
  .error .bar {
    background: var(--c-red);
  }
  .error .ic {
    color: var(--c-red-hi);
  }
  .info .bar {
    background: var(--c-blue);
  }
  .info .ic {
    color: var(--c-blue);
  }
  .ok .bar {
    background: var(--c-green);
  }
  .ok .ic {
    color: var(--c-green);
  }
</style>
