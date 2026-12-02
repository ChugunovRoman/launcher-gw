<script lang="ts">
  // "Before launch · N problems" stack of the home screen (concept B4): red panel over the dock, one row per problem.
  import { _ } from "svelte-i18n";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { TriangleAlert } from "lucide-svelte";
  import { UiButton } from "../../ui";
  import type { Problem } from "../../lib/startup";

  let { problems, collapsed = $bindable(false) }: { problems: Problem[]; collapsed?: boolean } = $props();

  const MAX_ROWS = 3;
  let showAll = $state(false);
  let shown = $derived(showAll ? problems : problems.slice(0, MAX_ROWS));
  let hidden = $derived(problems.length - shown.length);

  // A critical row pulses until the first hover (it is "new" until then).
  let seen = $state<Record<string, boolean>>({});
  function markSeen(id: string) {
    if (!seen[id]) seen = { ...seen, [id]: true };
  }
</script>

{#if collapsed}
  <button class="strip" onclick={() => (collapsed = false)} in:fly={{ y: 8, duration: 180, easing: cubicOut }}>
    <TriangleAlert size={15} strokeWidth={1.8} />
    <b>{$_("ui.home.stack.title", { values: { count: problems.length } })}</b>
    <span class="strip-list">{problems.map((p) => p.title).join(" · ")}</span>
    <span class="ui-link">{$_("ui.common.show")}</span>
  </button>
{:else}
  <section class="stack ui-chamfer" in:fly={{ y: 12, duration: 220, easing: cubicOut }}>
    <header>
      <span class="ico">!</span>
      <h3>{$_("ui.home.stack.title", { values: { count: problems.length } })}</h3>
      <button class="ui-link collapse" onclick={() => (collapsed = true)}>{$_("ui.home.stack.collapse")}</button>
    </header>
    <div class="rows">
      {#each shown as p, i (p.id)}
        <div
          class="row {p.level}"
          class:fresh={p.level === "critical" && !seen[p.id]}
          style="animation-delay:{i * 50}ms"
          role="group"
          onmouseenter={() => markSeen(p.id)}>
          <i class="bar"></i>
          <div class="txt">
            <b title={p.title}>{p.title}</b>
            {#if p.text}<span title={p.text}>{p.text}</span>{/if}
            {#if p.action?.hint}<span class="hint">{p.action.hint}</span>{/if}
          </div>
          {#if p.action}
            <UiButton variant="outline-danger" disabled={p.action.disabled} onclick={() => p.action?.run()}>{p.action.label}</UiButton>
          {/if}
        </div>
      {/each}
    </div>
    {#if hidden > 0}
      <button class="ui-link more" onclick={() => (showAll = true)}>{$_("ui.home.stack.more", { values: { count: hidden } })}</button>
    {/if}
  </section>
{/if}

<style>
  .stack {
    --_line: var(--c-red-line);
    --_fill: linear-gradient(180deg, rgba(58, 24, 19, 0.9), rgba(34, 20, 18, 0.92));
    --_cut: 0px;
    padding: 12px 16px 10px;
    backdrop-filter: blur(6px);
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding-bottom: 10px;
    border-bottom: 1px solid rgba(212, 72, 58, 0.3);
  }
  .ico {
    width: 22px;
    height: 22px;
    flex: none;
    display: inline-grid;
    place-items: center;
    border: 1px solid var(--c-red);
    color: var(--c-red-hi);
    font-weight: 700;
    font-size: 13px;
  }
  h3 {
    margin: 0;
    flex: 1;
    min-width: 0;
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--c-red-hi);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .collapse {
    flex: none;
    font-size: var(--fs-md);
  }
  .rows {
    display: flex;
    flex-direction: column;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 10px 0 10px 0;
    border-bottom: 1px solid rgba(212, 72, 58, 0.18);
    animation: row-in 220ms var(--ease) both;
  }
  .row:last-child {
    border-bottom: none;
  }
  .bar {
    align-self: stretch;
    width: 3px;
    flex: none;
    background: var(--c-red);
  }
  .row.warn .bar {
    background: rgba(212, 72, 58, 0.55);
  }
  .row.fresh .bar {
    animation: pulse 1.6s ease-in-out infinite;
  }
  .txt {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .txt b {
    font-size: var(--fs-lg);
    font-weight: 600;
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .txt span {
    color: var(--c-text-2);
    font-size: var(--fs-md);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .txt .hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .more {
    margin-top: 6px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  @keyframes row-in {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }
  @keyframes pulse {
    0%,
    100% {
      opacity: 1;
      box-shadow: 0 0 0 rgba(236, 98, 82, 0);
    }
    50% {
      opacity: 0.45;
      box-shadow: 0 0 8px rgba(236, 98, 82, 0.8);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .row,
    .row.fresh .bar {
      animation: none;
    }
  }

  .strip {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 14px;
    background: rgba(46, 22, 18, 0.9);
    border: 1px solid var(--c-red-line);
    color: var(--c-red-hi);
    font: inherit;
    cursor: pointer;
    text-align: left;
  }
  .strip b {
    flex: none;
    font-weight: 600;
  }
  .strip-list {
    flex: 1;
    min-width: 0;
    color: var(--c-text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .strip .ui-link {
    flex: none;
  }
</style>
