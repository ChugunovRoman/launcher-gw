<script lang="ts">
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";
  import { useSettingsPage } from "./context.svelte";

  // "label — control" line: hint under the label, mono tech key chip, changed marker with "was: X",
  // error / disabled reason under the line. Hidden when it does not pass the page search / "only changed".
  let {
    label,
    hint = undefined,
    techKey = undefined,
    keywords = undefined,
    changed = false,
    initial = undefined,
    error = undefined,
    note = undefined,
    disabled = false,
    disabledReason = undefined,
    layout = "row",
    children = undefined,
    extra = undefined,
  }: {
    label: string;
    hint?: string;
    techKey?: string;
    /** additional search text */
    keywords?: string;
    changed?: boolean;
    /** shown as "was: X" while changed */
    initial?: string;
    error?: string;
    /** non-error note under the line (warn tone) */
    note?: string;
    disabled?: boolean;
    disabledReason?: string;
    layout?: "row" | "stack";
    children?: Snippet;
    /** content under the control (previews) */
    extra?: Snippet;
  } = $props();

  const page = useSettingsPage();
  let hidden = $derived(!!page && (!page.matches(label, hint, techKey, keywords) || (page.onlyChanged && !changed)));
</script>

<div class="fr {layout}" class:fr-hidden={hidden} class:changed class:disabled>
  <div class="l">
    <div class="lt">
      <span class="lbl">{label}</span>
      {#if techKey}<code class="key">{techKey}</code>{/if}
    </div>
    {#if hint}<div class="hint">{hint}</div>{/if}
  </div>
  <div class="c">
    <div class="ctl">
      {@render children?.()}
      {#if changed && initial !== undefined}
        <span class="was" title={initial}>{$_("ui.service.page.was", { values: { value: initial } })}</span>
      {/if}
    </div>
    {#if extra}{@render extra()}{/if}
  </div>
  {#if error || note || (disabled && disabledReason)}
    <div class="msg">
      {#if error}<span class="err">{error}</span>{/if}
      {#if note}<span class="note">{note}</span>{/if}
      {#if disabled && disabledReason}<span class="why">{disabledReason}</span>{/if}
    </div>
  {/if}
</div>

<style>
  .fr {
    position: relative;
    display: grid;
    grid-template-columns: minmax(190px, 300px) minmax(0, 1fr);
    column-gap: 16px;
    align-items: center;
    min-height: 40px;
    padding: 6px 0 6px 12px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .fr:last-child {
    border-bottom: none;
  }
  .fr.stack {
    align-items: start;
  }
  .fr-hidden {
    display: none;
  }
  .changed::before {
    content: "";
    position: absolute;
    left: 0;
    top: 50%;
    margin-top: -3px;
    width: 6px;
    height: 6px;
    background: var(--c-text);
  }
  .stack.changed::before {
    top: 18px;
  }
  .l {
    min-width: 0;
  }
  .lt {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 8px;
  }
  .lbl {
    color: var(--c-text);
    line-height: 1.3;
  }
  .disabled .lbl {
    color: var(--c-text-3);
  }
  .key {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-2);
    padding: 1px 5px;
    border: 1px solid var(--c-line-2);
    background: rgba(0, 0, 0, 0.3);
    white-space: nowrap;
  }
  .hint {
    margin-top: 2px;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    line-height: 1.3;
  }
  .c {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .ctl {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 12px;
    min-width: 0;
  }
  .was {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .msg {
    grid-column: 1 / -1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 4px;
    font-size: var(--fs-sm);
  }
  .err {
    color: var(--c-red-hi);
  }
  .note {
    color: var(--c-yellow);
  }
  .why {
    color: var(--c-text-3);
  }
</style>
