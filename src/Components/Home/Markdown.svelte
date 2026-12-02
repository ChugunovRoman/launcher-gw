<script lang="ts">
  // Patch notes markdown (same pipeline as Dialogs/PatchNotes.svelte: marked + DOMPurify).
  import { marked } from "marked";
  import DOMPurify from "dompurify";

  let { text = "", compact = false }: { text?: string | null; compact?: boolean } = $props();

  // GitHub blob URLs -> raw URLs so images load.
  function fixImageUrls(md: string): string {
    return md.replace(
      /https?:\/\/github\.com\/([^/]+)\/([^/]+)\/blob\/([^)\s"']+)/g,
      (_m, user, repo, rest) => `https://raw.githubusercontent.com/${user}/${repo}/${rest}`,
    );
  }

  let html = $derived(text ? DOMPurify.sanitize(marked.parse(fixImageUrls(text), { gfm: true, breaks: true, async: false }) as string) : "");
</script>

<div class="md" class:compact>{@html html}</div>

<style>
  .md {
    color: var(--c-text);
    font-size: var(--fs-md);
    line-height: 1.5;
    user-select: text;
  }
  .md :global(h1),
  .md :global(h2),
  .md :global(h3),
  .md :global(h4) {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-sm);
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--c-text-2);
    margin: 8px 0 4px;
  }
  .md :global(:first-child) {
    margin-top: 0;
  }
  .md :global(p) {
    margin: 4px 0;
  }
  .md :global(ul),
  .md :global(ol) {
    margin: 2px 0;
    padding: 0;
    list-style: none;
  }
  .md :global(li) {
    position: relative;
    padding-left: 18px;
    margin: 3px 0;
  }
  .md :global(li)::before {
    content: "";
    position: absolute;
    left: 2px;
    top: 0.55em;
    width: 6px;
    height: 6px;
    background: var(--c-amber);
  }
  .md :global(strong) {
    color: #fff;
  }
  .md :global(code) {
    font-family: var(--f-mono);
    font-size: 0.9em;
    background: rgba(0, 0, 0, 0.35);
    padding: 0 4px;
  }
  .md :global(blockquote) {
    margin: 6px 0;
    padding-left: 10px;
    border-left: 2px solid var(--c-line-2);
    color: var(--c-text-2);
  }
  .md :global(a) {
    color: var(--c-blue);
  }
  .md :global(img) {
    max-width: 100%;
  }
  .compact :global(h1),
  .compact :global(h2),
  .compact :global(h3),
  .compact :global(h4) {
    display: none;
  }
</style>
