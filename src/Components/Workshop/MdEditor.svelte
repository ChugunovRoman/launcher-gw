<script lang="ts">
  // Markdown editor with a language switch and a preview (card description, release notes).
  import { _ } from "svelte-i18n";
  import { Tabs } from "../../ui";
  import { Segmented } from "../../ui/settings";
  import Markdown from "../Home/Markdown.svelte";

  let {
    value = $bindable(""),
    langs = [],
    lang = $bindable(""),
    file = "",
    placeholder = "",
    rows = 9,
    disabled = false,
    title = undefined,
  }: {
    value?: string;
    /** Language tabs ({id, label, badge}); none — a single text. */
    langs?: { id: string; label: string; badge?: string }[];
    lang?: string;
    file?: string;
    placeholder?: string;
    rows?: number;
    disabled?: boolean;
    /** The single tab label when there are no languages. */
    title?: string;
  } = $props();

  let mode = $state<"text" | "preview">("text");
  let tabs = $derived(
    langs.length > 0
      ? langs.map((l) => ({ id: l.id, label: l.label, badge: l.badge ?? null, badgeTone: "amber" as const }))
      : [{ id: "_", label: title ?? $_("ui.workshop.md.text") }],
  );
  let tabValue = $derived(langs.length > 0 ? lang : "_");
</script>

<div class="mdx">
  <div class="mdbar">
    <Tabs items={tabs} value={tabValue} size="sm" onchange={(id) => id !== "_" && (lang = id)} />
    <span class="sp"></span>
    <Segmented
      options={[
        { value: "text", label: $_("ui.workshop.md.text") },
        { value: "preview", label: $_("ui.workshop.md.preview") },
      ]}
      bind:value={mode} />
  </div>
  {#if mode === "text"}
    <textarea bind:value {rows} {placeholder} {disabled} aria-label={title ?? file}></textarea>
  {:else}
    <div class="mdprev">
      {#if value.trim()}<Markdown text={value} />{:else}<span class="ui-dim small">{$_("ui.workshop.md.empty")}</span>{/if}
    </div>
  {/if}
  <div class="foot">
    <span>{file}</span>
    <span>{$_("ui.workshop.md.chars", { values: { n: value.length } })}</span>
  </div>
</div>