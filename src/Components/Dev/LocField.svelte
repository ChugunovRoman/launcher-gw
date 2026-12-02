<script lang="ts">
  // Text field with ru / en variants (stage9.md §4.3: ru required where marked, en optional). One language at a time;
  // a dot marks a language with text. Markdown fields get a live preview toggle (side by side).
  import { _ } from "svelte-i18n";
  import { Eye, EyeOff } from "lucide-svelte";
  import Markdown from "../Home/Markdown.svelte";
  import { LANGS, type Lang } from "./mediaPublish.svelte";

  let {
    label,
    value = $bindable(),
    multiline = false,
    markdown = false,
    rows = 3,
    required = false,
    error = undefined,
    placeholder = undefined,
    maxlength = undefined,
  }: {
    label: string;
    /** Edited in place (a field of the editor draft). */
    value: Record<string, string>;
    multiline?: boolean;
    markdown?: boolean;
    rows?: number;
    required?: boolean;
    /** Validation message (shown under the field, the ru tab is marked). */
    error?: string;
    placeholder?: string;
    maxlength?: number;
  } = $props();

  let lang = $state<Lang>("ru");
  let preview = $state(false);
</script>

<div class="lf">
  <div class="top">
    <span class="lb">{label}{#if required}<span class="req">*</span>{/if}</span>
    <div class="langs" role="tablist">
      {#each LANGS as l (l)}
        <button
          role="tab"
          aria-selected={lang === l}
          class="lg"
          class:on={lang === l}
          class:bad={!!error && l === "ru"}
          onclick={() => (lang = l)}
          title={$_(`ui.dev.ed.lang.${l}`)}>
          {l.toUpperCase()}{#if value[l]?.trim()}<span class="dot"></span>{/if}
        </button>
      {/each}
      {#if markdown}
        <button class="lg pv" class:on={preview} onclick={() => (preview = !preview)} title={$_("ui.dev.ed.previewHint")}>
          {#if preview}<EyeOff size={13} />{:else}<Eye size={13} />{/if}
          {$_("ui.dev.ed.preview")}
        </button>
      {/if}
    </div>
  </div>
  <div class="body" class:split={markdown && preview}>
    {#if multiline}
      <textarea
        class="ui-input ta"
        class:invalid={!!error && lang === "ru"}
        {rows}
        {maxlength}
        placeholder={lang === "en" ? $_("ui.dev.ed.enFallback") : placeholder}
        bind:value={value[lang]}></textarea>
    {:else}
      <input
        class="ui-input"
        class:invalid={!!error && lang === "ru"}
        {maxlength}
        placeholder={lang === "en" ? $_("ui.dev.ed.enFallback") : placeholder}
        bind:value={value[lang]} />
    {/if}
    {#if markdown && preview}
      <div class="pvbox">
        {#if value[lang]?.trim()}
          <Markdown text={value[lang]} />
        {:else}
          <span class="none">{$_("ui.dev.ed.previewEmpty")}</span>
        {/if}
      </div>
    {/if}
  </div>
  {#if error}<span class="err">{error}</span>{/if}
</div>

<style>
  .lf {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .lb {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .req {
    color: var(--c-amber-hi);
    margin-left: 2px;
  }
  .langs {
    display: flex;
    gap: 2px;
  }
  .lg {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 20px;
    padding: 0 7px;
    background: none;
    border: 1px solid var(--c-line);
    color: var(--c-text-3);
    font: inherit;
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.06em;
    cursor: pointer;
  }
  .lg:hover {
    color: var(--c-text);
  }
  .lg.on {
    border-color: var(--c-amber-line);
    color: var(--c-amber-hi);
    background: var(--c-amber-bg);
  }
  .lg.bad {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .lg.pv {
    margin-left: 6px;
    font-weight: 500;
    letter-spacing: 0.02em;
  }
  .dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--c-green);
  }
  .body {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .body.split {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .body > .ui-input {
    width: 100%;
  }
  .ta {
    height: auto;
    min-height: 60px;
    padding: 7px 10px;
    resize: vertical;
    line-height: 1.45;
    font-family: inherit;
  }
  .pvbox {
    min-width: 0;
    max-height: 320px;
    overflow-y: auto;
    padding: 8px 10px;
    border: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.6);
  }
  .none {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .err {
    font-size: var(--fs-xs);
    color: var(--c-red-hi);
  }
</style>
