<script lang="ts">
  // A list of short values as removable tokens + an input (Enter / comma adds): depends, load_after, conflicts,
  // tags, maintainers.
  import { _ } from "svelte-i18n";
  import { X } from "lucide-svelte";

  let {
    values = $bindable([]),
    placeholder = "",
    label,
    max = 0,
    tag = false,
    pattern = undefined,
  }: {
    values?: string[];
    placeholder?: string;
    label: string;
    /** 0 — no limit. */
    max?: number;
    /** Body font (tags), not mono. */
    tag?: boolean;
    /** A value must match it to be added. */
    pattern?: RegExp;
  } = $props();

  let input = $state("");
  let bad = $state(false);
  let full = $derived(max > 0 && values.length >= max);

  function add() {
    const v = input.trim().replace(/,$/, "").trim();
    if (!v) return;
    if (pattern && !pattern.test(v)) {
      bad = true;
      return;
    }
    if (!values.includes(v) && !full) values = [...values, v];
    input = "";
    bad = false;
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter" || e.key === ",") {
      e.preventDefault();
      add();
    } else if (e.key === "Backspace" && !input && values.length > 0) {
      values = values.slice(0, -1);
    }
  }
</script>

<div class="tokens" class:invalid={bad} role="group" aria-label={label}>
  {#each values as v (v)}
    <span class="tok" class:tag title={v}>
      <span>{v}</span>
      <button class="x" aria-label={$_("ui.workshop.removeValue", { values: { value: v } })} onclick={() => (values = values.filter((x) => x !== v))}><X size={12} strokeWidth={2} /></button>
    </span>
  {/each}
  {#if !full}
    <input
      bind:value={input}
      onkeydown={onKey}
      onblur={add}
      oninput={() => (bad = false)}
      {placeholder}
      aria-label={label}
      spellcheck="false" />
  {/if}
</div>

<style>
  .invalid {
    border-color: var(--c-red) !important;
  }
</style>