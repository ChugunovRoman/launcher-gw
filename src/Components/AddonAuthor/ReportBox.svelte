<script lang="ts">
  // The report of a publication (author_publish): the tag, what was uploaded / replaced / removed, what comes next.
  // Shared by the author mode (Views/AddonAuthor.svelte) and the publish tab of the workshop.
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";
  import type { PublishReport } from "../../lib/addonAuthor";

  let {
    report,
    onopen,
    ondismiss = undefined,
    children = undefined,
  }: { report: PublishReport; onopen: (url: string) => void; ondismiss?: () => void; children?: Snippet } = $props();
</script>

<div class="rp">
  <p class="ok">
    {report.published
      ? $_("app.addonAuthor.report.published", { values: { tag: report.tag } })
      : report.draft
        ? $_("app.addonAuthor.report.draft", { values: { tag: report.tag } })
        : $_("app.addonAuthor.report.updated", { values: { tag: report.tag } })}
    {#if report.releaseUrl}<button class="ui-link link" onclick={() => onopen(report.releaseUrl)}>{$_("app.addonAuthor.publish.openRelease")}</button>{/if}
  </p>
  {#if report.uploaded.length > 0}<p class="small">{$_("app.addonAuthor.report.uploaded")}: {report.uploaded.join(", ")}</p>{/if}
  {#if report.replaced.length > 0}<p class="small">{$_("app.addonAuthor.report.replaced")}: {report.replaced.join(", ")}</p>{/if}
  {#if report.deleted.length > 0}<p class="small">{$_("app.addonAuthor.report.deleted")}: {report.deleted.join(", ")}</p>{/if}
  {#if report.skipped.length > 0}<p class="muted small">{$_("app.addonAuthor.report.skipped")}: {report.skipped.join(", ")}</p>{/if}
  <!-- The CI never sees a draft: it checks the release only once it is published -->
  <p class="muted small">
    {report.draft ? $_("app.addonAuthor.report.nextDraft") : $_("app.addonAuthor.report.next")}
    {#if ondismiss}<button class="ui-link link" onclick={ondismiss}>{$_("app.addonAuthor.dismiss")}</button>{/if}
  </p>
  {@render children?.()}
</div>

<style>
  .rp {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  p {
    margin: 0;
    color: var(--c-text);
    font-size: var(--fs-md);
    overflow-wrap: anywhere;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .muted {
    color: var(--c-text-3);
  }
  .ok {
    color: var(--c-green);
  }
  .link {
    margin-left: 6px;
    font-size: inherit;
  }
</style>