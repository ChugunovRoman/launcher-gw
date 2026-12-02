<script lang="ts">
  // Row of squares, one per patch of the line (VS-B1x): filled = installed,
  // red outline = not downloaded, half = being installed.
  import { _ } from "svelte-i18n";
  import { patchChecks, missingPatches } from "../../lib/patchCheck";
  import { patchInstallProgress } from "../../store/main";

  let { version, max = 12 }: { version: Version; max?: number } = $props();

  const MAX_VISIBLE = 12;

  let installed = $derived(version.installed_updates?.length ?? 0);
  let missing = $derived(missingPatches($patchChecks.get(version.name)));
  let installing = $derived(
    $patchInstallProgress && $patchInstallProgress.version === version.name && !["done", "error"].includes($patchInstallProgress.stage)
      ? $patchInstallProgress
      : null,
  );

  type Cell = "f" | "e" | "h";
  let cells = $derived.by(() => {
    const list: Cell[] = Array(installed).fill("f");
    missing.forEach((_p, i) => list.push(i === 0 && installing ? "h" : "e"));
    if (!missing.length && installing) list.push("h");
    return list;
  });
  let limit = $derived(Math.min(max, MAX_VISIBLE));
  let visible = $derived(cells.length > limit ? cells.slice(cells.length - limit) : cells);
  let notDownloaded = $derived(missing.length - (installing && missing.length ? 1 : 0));
</script>

{#if cells.length}
  <div class="chain" title={$_("ui.versions.chain.title", { values: { installed, missing: missing.length } })}>
    {#if cells.length > visible.length}<em class="more">…</em>{/if}
    {#each visible as c}
      <i class={c}></i>
    {/each}
    {#if installing}
      <em class="ui-muted">{missing[0]?.name ?? ""} · {Math.round(installing.total_progress)}%</em>
    {:else if notDownloaded > 0}
      <em class="ui-danger">+{notDownloaded}</em>
    {/if}
  </div>
{/if}

<style>
  .chain {
    display: flex;
    align-items: center;
    gap: 3px;
    height: 12px;
    font-size: var(--fs-xs);
    min-width: 0;
  }
  i {
    width: 9px;
    height: 9px;
    border: 1px solid var(--c-text-2);
    flex: none;
  }
  i.f {
    background: var(--c-text-2);
  }
  i.e {
    border-color: var(--c-red-hi);
  }
  i.h {
    border-color: var(--c-amber);
    background: linear-gradient(90deg, var(--c-amber) 50%, transparent 50%);
  }
  em {
    font-style: normal;
    margin-left: 4px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  em.more {
    margin: 0 2px 0 0;
    color: var(--c-text-3);
  }
</style>
