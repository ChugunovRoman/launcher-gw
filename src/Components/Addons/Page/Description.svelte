<script lang="ts">
  // The description of an addon page: markdown in the language of the launcher (11 §3.3) through marked + DOMPurify;
  // its images of the addon's catalog/ through the backend (`showMarkdownImages`); links open in the browser.
  // Long text is folded to ~10 lines with "Expand".
  import { _ } from "svelte-i18n";
  import { Panel } from "../../../ui";
  import { addonDescriptionMarkdown, showMarkdownImages, type AddonDetails } from "../../../lib/addons";
  import { errorLine, onMarkdownClick } from "../../../lib/addonPage";

  let { details, versionName }: { details: AddonDetails; versionName: string } = $props();

  let description = $derived(details.description ? addonDescriptionMarkdown(details.description, details.descriptionFile) : null);
  let descriptionEl = $state<HTMLElement | null>(null);
  let open = $state(false);
  let long = $state(false);

  // The images of the description (files of the addon's catalog/) go into their placeholders once {@html} put them
  $effect(() => {
    const [md, el, card] = [description, descriptionEl, details];
    if (!md || !el || !card || md.images.length === 0) return;
    return showMarkdownImages(el, md, card.id, card.rev, versionName || undefined, card.sourceId);
  });

  $effect(() => {
    const el = descriptionEl;
    void description;
    if (el) long = el.scrollHeight > 300;
  });
</script>

<Panel title={$_("app.addons.card.description")}>
  {#snippet actions()}
    {#if details.descriptionFile}<span class="file">{details.descriptionFile}</span>{/if}
  {/snippet}
  {#if description}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="markdown-body" class:folded={long && !open} bind:this={descriptionEl} onclick={onMarkdownClick} onauxclick={onMarkdownClick}>
      {@html description.html}
    </div>
    {#if long}
      <button class="ui-link more" onclick={() => (open = !open)}>{open ? $_("ui.addons.page.collapse") : $_("ui.addons.page.expand")}</button>
    {/if}
  {:else if details.descriptionError}
    <p class="dim">{errorLine(details.descriptionError)}</p>
  {:else}
    <p class="dim">{$_("app.addons.card.noDescription")}</p>
  {/if}
</Panel>

<style>
  .file {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .dim {
    margin: 0;
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .more {
    align-self: flex-start;
    margin-top: 6px;
    font-size: var(--fs-sm);
  }
  .markdown-body {
    font-size: var(--fs-md);
    line-height: 1.5;
    color: var(--c-text-2);
    word-break: break-word;
    user-select: text;
  }
  .markdown-body.folded {
    max-height: 260px;
    overflow: hidden;
    mask-image: linear-gradient(180deg, #000 70%, transparent);
  }
  .markdown-body :global(a) {
    color: var(--c-amber-hi);
  }
  .markdown-body :global(p) {
    margin: 0 0 8px;
  }
  .markdown-body :global(img.markdown-image) {
    display: block;
    max-width: 100%;
    height: auto;
    margin: 8px 0;
    border: 1px solid var(--c-line);
  }
  .markdown-body :global(h1),
  .markdown-body :global(h2),
  .markdown-body :global(h3) {
    margin: 12px 0 6px;
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.04em;
    color: var(--c-text);
  }
  .markdown-body :global(ul),
  .markdown-body :global(ol) {
    margin: 0 0 8px;
    padding-left: 20px;
  }
  .markdown-body :global(li::marker) {
    color: var(--c-amber);
  }
  .markdown-body :global(code) {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    padding: 0 4px;
    background: var(--c-panel-3);
  }
</style>
