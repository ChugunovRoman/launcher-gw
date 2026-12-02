<script lang="ts">
  import { _ } from "svelte-i18n";
  import { marked } from "marked";
  import DOMPurify from "dompurify";
  import { showDlgPatchNotes, patchNotesData } from "../store/main";
  import Modal from "./Base.svelte";
  import { UiButton } from "../ui";

  /// Converts GitHub blob URLs to raw URLs so <img> tags get actual image data
  /// instead of an HTML page.  e.g.:
  ///   github.com/user/repo/blob/branch/path/img.png
  ///   → raw.githubusercontent.com/user/repo/branch/path/img.png
  function fixImageUrls(md: string): string {
    return md.replace(
      /https?:\/\/github\.com\/([^/]+)\/([^/]+)\/blob\/([^)\s"']+)/g,
      (_, user, repo, rest) => `https://raw.githubusercontent.com/${user}/${repo}/${rest}`,
    );
  }

  const renderedHtml = $derived(
    $patchNotesData?.notes
      ? DOMPurify.sanitize(
          marked.parse(fixImageUrls($patchNotesData.notes), { gfm: true, breaks: true, async: false }) as string,
        )
      : "",
  );

  function handleClose() {
    console.log("Dlg was closed");
  }
</script>

<Modal bind:showModal={$showDlgPatchNotes} onClose={handleClose} maxWidth="min(90%, 980px)">
  {#snippet header()}
    <span class="ui-caption">{$_("app.patches.notes")}</span>
  {/snippet}

  <div class="patch-notes-body">
    {#if $patchNotesData}
      <h3 class="patch-name-title">{$patchNotesData.title}</h3>
      {#if renderedHtml}
        <div class="markdown-body">{@html renderedHtml}</div>
      {:else}
        <p class="no-notes">{$_("app.patches.noNotes")}</p>
      {/if}
    {/if}
  </div>

  {#snippet footer()}
    <UiButton onclick={() => ($showDlgPatchNotes = false)}>{$_("app.dlg.ok")}</UiButton>
  {/snippet}
</Modal>

<style>
  .patch-notes-body {
    min-height: 40vh;
    max-height: 70vh;
    overflow-y: auto;
    text-align: left;
    padding-right: 6px;
  }
  .patch-name-title {
    margin: 0 0 12px;
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-xl);
    letter-spacing: 0.04em;
    color: var(--c-blue);
  }
  .no-notes {
    color: var(--c-text-3);
    font-style: italic;
    margin: 0;
  }

  /* Markdown rendered content */
  .markdown-body {
    color: var(--c-text-2);
    font-family: var(--f-body);
    font-size: var(--fs-md);
    line-height: 1.6;
  }
  .markdown-body :global(h1),
  .markdown-body :global(h2),
  .markdown-body :global(h3),
  .markdown-body :global(h4) {
    color: var(--c-text);
    font-family: var(--f-head);
    font-weight: 500;
    letter-spacing: 0.04em;
    margin: 1.1rem 0 0.5rem;
  }
  .markdown-body :global(h1) { font-size: 1.35rem; }
  .markdown-body :global(h2) { font-size: 1.2rem; }
  .markdown-body :global(h3) { font-size: 1.05rem; }
  .markdown-body :global(h4) { font-size: 0.95rem; }
  .markdown-body :global(p) {
    margin: 0.5rem 0;
  }
  .markdown-body :global(ul),
  .markdown-body :global(ol) {
    padding-left: 1.4rem;
    margin: 0.5rem 0;
  }
  .markdown-body :global(li) {
    margin: 0.25rem 0;
  }
  .markdown-body :global(li::marker) {
    color: var(--c-amber);
  }
  .markdown-body :global(code) {
    font-family: var(--f-mono);
    background: rgba(0, 0, 0, 0.35);
    padding: 0.1em 0.4em;
    font-size: 0.85em;
  }
  .markdown-body :global(pre) {
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid var(--c-line);
    padding: 0.75rem 1rem;
    overflow-x: auto;
    margin: 0.75rem 0;
  }
  .markdown-body :global(pre code) {
    background: none;
    padding: 0;
  }
  .markdown-body :global(a) {
    color: var(--c-blue);
    text-decoration: underline;
  }
  .markdown-body :global(a:hover) {
    color: var(--c-amber-hi);
  }
  .markdown-body :global(blockquote) {
    border-left: 3px solid var(--c-amber-line);
    margin: 0.75rem 0;
    padding: 0.25rem 1rem;
    color: var(--c-text-3);
  }
  .markdown-body :global(hr) {
    border: none;
    border-top: 1px solid var(--c-line-soft);
    margin: 1rem 0;
  }
  .markdown-body :global(strong) {
    color: var(--c-text);
  }
  .markdown-body :global(img) {
    max-width: 100%;
  }
  .markdown-body :global(table) {
    border-collapse: collapse;
    margin: 0.75rem 0;
    width: 100%;
  }
  .markdown-body :global(th),
  .markdown-body :global(td) {
    border: 1px solid var(--c-line);
    padding: 0.4rem 0.75rem;
    text-align: left;
  }
  .markdown-body :global(th) {
    color: var(--c-text);
    background: rgba(255, 255, 255, 0.04);
  }
</style>