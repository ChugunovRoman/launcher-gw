<script lang="ts" module>
  export type AttentionItem =
    | { kind: "patches"; version: Version; count: number; bytes: number | null }
    | { kind: "download"; version: Version; errored: boolean };
</script>

<script lang="ts">
  // "Needs attention" row above the grid (VS-B1x, from VS-B3): one entry per
  // version with a button that solves it.
  import { _ } from "svelte-i18n";
  import { AlertTriangle } from "lucide-svelte";
  import { UiButton } from "../../ui";
  import { isVersionBusy } from "../../store/engine";
  import { installNextPatch, continueDownload, fmtBytes } from "../../lib/versionActions";
  import { patchInstallFor } from "../../lib/patchInstall";
  import { navigate } from "../../store/menu";

  let {
    items,
    oncollapse,
  }: {
    items: AttentionItem[];
    oncollapse: () => void;
  } = $props();

  let showAll = $state(false);
  let visible = $derived(showAll ? items : items.slice(0, 2));
</script>

{#if items.length}
  <div class="att" role="status">
    <span class="cap ui-caption danger"><AlertTriangle size={14} />{$_("ui.versions.attention.title", { values: { n: items.length } })}</span>
    <div class="list">
      {#each visible as it (it.kind + it.version.name)}
        {@const name = it.version.name}
        <div class="itm">
          <button class="nm" onclick={() => navigate("version", { name, anchor: it.kind === "patches" ? "patches" : "install" })}>{name}</button>
          {#if it.kind === "patches"}
            {#if $patchInstallFor(name)}
              <span class="s">{$_("app.patches.installing")} · {Math.round($patchInstallFor(name)?.progress ?? 0)}%</span>
            {:else}
              <span class="s">
                {$_("ui.versions.attention.patches", { values: { n: it.count } })}{#if it.bytes}{" · "}{fmtBytes($_, it.bytes)}{/if}
              </span>
              <UiButton variant="outline-danger" size="sm" disabled={$isVersionBusy(name)} onclick={() => installNextPatch(name)}>
                {$_("ui.versions.attention.download")}
              </UiButton>
            {/if}
          {:else}
            <span class="s">
              {it.errored
                ? $_("ui.versions.attention.failed", { values: { pct: Math.round(it.version.downloadProgress ?? 0) } })
                : $_("ui.versions.attention.paused", { values: { pct: Math.round(it.version.downloadProgress ?? 0) } })}
            </span>
            <UiButton variant="outline-danger" size="sm" onclick={() => continueDownload(it.version)}>
              {it.errored ? $_("app.download.retryFailed") : $_("app.download.continue")}
            </UiButton>
          {/if}
        </div>
      {/each}
      {#if items.length > 2}
        <button class="ui-link more" onclick={() => (showAll = !showAll)}>
          {showAll ? $_("ui.common.hide") : $_("ui.versions.attention.more", { values: { n: items.length - 2 } })}
        </button>
      {/if}
    </div>
    <button class="ui-link x" onclick={oncollapse}>{$_("ui.versions.attention.collapse")}</button>
  </div>
{/if}

<style>
  .att {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 42px;
    padding: 6px 12px;
    border: 1px solid var(--c-red-line);
    background: rgba(40, 18, 15, 0.9);
    font-size: var(--fs-sm);
  }
  .cap {
    flex: none;
    white-space: nowrap;
    font-size: var(--fs-sm);
    gap: 8px;
  }
  .cap::before {
    display: none;
  }
  .list {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
  }
  .itm {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-left: 12px;
    border-left: 1px solid rgba(212, 72, 58, 0.35);
    min-width: 0;
  }
  .nm {
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    font-weight: 600;
    color: var(--c-text);
    cursor: pointer;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 200px;
  }
  .nm:hover {
    color: var(--c-amber-hi);
  }
  .s {
    color: #d9b3ad;
    white-space: nowrap;
  }
  .more,
  .x {
    font-size: var(--fs-sm);
    white-space: nowrap;
    color: var(--c-text-2);
  }
  .x {
    flex: none;
  }
</style>
