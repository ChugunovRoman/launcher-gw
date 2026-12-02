<script lang="ts">
  // "Changes 0.5.5-patchN": notes of the last installed patch (or of the patch being installed).
  import { _ } from "svelte-i18n";
  import { Panel } from "../../ui";
  import Markdown from "./Markdown.svelte";
  import { patchChecks } from "../../lib/patchCheck";
  import { lastInstalledPatch } from "../../lib/startup";
  import { openVersionPage } from "../../lib/launch";

  let { version, installing = null }: { version: Version | undefined; installing?: string | null } = $props();

  let last = $derived(lastInstalledPatch(version));
  let installingInfo = $derived(
    installing && version ? $patchChecks.get(version.name)?.result?.patches.find((p) => p.name === installing) : undefined,
  );
  let patchName = $derived(installing ?? last?.name ?? null);
  let notes = $derived(installing ? (installingInfo?.notes ?? null) : (last?.notes ?? null));
  let title = $derived(
    patchName
      ? $_(installing ? "ui.home.changes.titleInstalling" : "ui.home.changes.title", { values: { patch: patchName } })
      : $_("ui.home.changes.titleNone"),
  );

  let body = $state<HTMLDivElement>();
  let overflow = $state(false);
  $effect(() => {
    void notes;
    if (!body) return;
    const el = body;
    requestAnimationFrame(() => (overflow = el.scrollHeight > el.clientHeight + 2));
  });
</script>

<Panel {title} class="changes">
  <div class="body" class:clip={overflow} bind:this={body}>
    {#if notes}
      <Markdown text={notes} compact />
    {:else}
      <p class="ui-dim">{$_(patchName ? "ui.home.changes.noNotes" : "ui.home.changes.noPatches")}</p>
    {/if}
  </div>
  {#if version}
    <button class="ui-link all" onclick={() => openVersionPage(version.name, "patches")}>{$_("ui.home.changes.all")}</button>
  {/if}
</Panel>

<style>
  .body {
    position: relative;
    max-height: calc(1.5em * 6);
    overflow: hidden;
    font-size: var(--fs-md);
  }
  .body.clip {
    -webkit-mask-image: linear-gradient(180deg, #000 75%, transparent);
    mask-image: linear-gradient(180deg, #000 75%, transparent);
  }
  .body p {
    margin: 0;
  }
  .all {
    margin-top: 8px;
    align-self: flex-start;
  }
</style>
