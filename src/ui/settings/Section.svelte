<script lang="ts">
  import type { Snippet } from "svelte";
  import { ChevronDown } from "lucide-svelte";

  // A titled block of a SettingsPage. The header sticks to the top of the scroll area.
  // `filterable` sections hide themselves while searching when none of their FieldRows match.
  let {
    id,
    title,
    count = undefined,
    hint = undefined,
    changed = false,
    problem = false,
    problemTone = "danger",
    collapsible = false,
    collapsed = $bindable(false),
    filterable = true,
    flush = false,
    actions = undefined,
    children = undefined,
  }: {
    id: string;
    title: string;
    count?: number | string;
    hint?: string;
    changed?: boolean;
    problem?: boolean;
    /** red (default) or yellow for information-only warnings */
    problemTone?: "danger" | "warn";
    collapsible?: boolean;
    collapsed?: boolean;
    filterable?: boolean;
    /** no inner padding (tables) */
    flush?: boolean;
    actions?: Snippet;
    children?: Snippet;
  } = $props();
</script>

<section class="sec" class:problem class:warn={problem && problemTone === "warn"} data-section={id} data-filterable={filterable ? "" : undefined}>
  <header>
    {#if collapsible}
      <button class="tg" aria-expanded={!collapsed} onclick={() => (collapsed = !collapsed)}>
        <span class="chev" class:closed={collapsed}><ChevronDown size={14} /></span>
        <h3 class="ui-caption" class:danger={problem && problemTone !== "warn"} class:warn={problem && problemTone === "warn"}>{title}</h3>
      </button>
    {:else}
      <h3 class="ui-caption" class:danger={problem && problemTone !== "warn"} class:warn={problem && problemTone === "warn"}>{title}</h3>
    {/if}
    {#if count !== undefined && count !== ""}<span class="cnt">{count}</span>{/if}
    {#if changed}<span class="mk" aria-hidden="true"></span>{/if}
    {#if hint}<span class="hint">{hint}</span>{/if}
    {#if actions}<div class="act">{@render actions()}</div>{/if}
  </header>
  {#if !collapsed}
    <div class="inner" class:flush>
      {@render children?.()}
    </div>
  {/if}
</section>

<style>
  .sec {
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    min-width: 0;
  }
  .sec.problem {
    border-color: var(--c-red-line);
  }
  .sec.problem.warn {
    border-color: rgba(224, 179, 65, 0.4);
  }
  h3.warn {
    color: var(--c-yellow);
  }
  h3.warn::before {
    background: var(--c-yellow);
  }
  header {
    position: sticky;
    top: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 10px;
    min-height: 38px;
    padding: 7px 12px;
    background: var(--c-panel-2);
    border-bottom: 1px solid var(--c-line);
  }
  .tg {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    color: inherit;
  }
  .chev {
    display: inline-flex;
    color: var(--c-text-3);
    transition: transform var(--t-fast);
  }
  .chev.closed {
    transform: rotate(-90deg);
  }
  .cnt {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .mk {
    width: 6px;
    height: 6px;
    background: var(--c-text);
  }
  .hint {
    flex: 1 1 200px;
    min-width: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .act {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .inner {
    padding: 4px 12px 8px;
  }
  .inner.flush {
    padding: 0;
  }
</style>
