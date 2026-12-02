<script lang="ts">
  // The tab "Conflicts": the files of several enabled addons before the start (§8.5, K7) — the winner and why, the files
  // the engine merges, the prediction of the merge by gw_merge (its path can be chosen); the rules are set in "Merge".
  import { _ } from "svelte-i18n";
  import { RefreshCw, Sparkles, GitMerge } from "lucide-svelte";
  import { Alert, Badge, EmptyState, Panel, UiButton } from "../../ui";
  import { currentView } from "../../store/menu";
  import { MERGE_CORE } from "../../lib/merge";
  import { unavailableText, type PredictedConflict } from "../../lib/addons";
  import type { AddonsCtl } from "./addonsCtl.svelte";

  type ConflictFilter = "all" | "order" | "merge";
  type ConflictSort = "file" | "addons" | "kind";

  let { ctl }: { ctl: AddonsCtl } = $props();

  let conflictFilter = $state<ConflictFilter>("all");
  let conflictSort = $state<ConflictSort>("file");
  let expanded = $state<Record<string, boolean>>({});

  let conflicts = $derived(ctl.conflicts);
  let conflictItems = $derived.by(() => {
    const files = (conflicts?.files ?? []).filter((f) => conflictFilter === "all" || (conflictFilter === "order" ? byOrderOnly(f) : f.mergeable));
    const by: Record<ConflictSort, (a: PredictedConflict, b: PredictedConflict) => number> = {
      file: () => 0,
      addons: (a, b) => b.addons.length - a.addons.length,
      kind: (a, b) => a.kind.localeCompare(b.kind),
    };
    return files.sort((a, b) => by[conflictSort](a, b) || a.file.localeCompare(b.file));
  });

  /** Not merged, no rule of the player, no load_after: only the order decides (what the launch button warns of). */
  function byOrderOnly(f: PredictedConflict): boolean {
    return !f.mergeable && f.resolvedBy === "order";
  }

  /** A known value of the merge report through the locale of "Merge", an unknown one as is. */
  function mergeLabel(group: string, value: string): string {
    if (!value) return "";
    return $_(`app.merge.${group}.${value}`, { default: value });
  }

  function winnerLabel(id: string): string {
    if (id === MERGE_CORE || id === "base") return $_("app.merge.winnerCore");
    if (id === "merged") return $_("app.merge.winnerMerged");
    if (id === "none" || !id) return "?";
    return id;
  }
</script>

<div class="conflicts">
  <Panel title={$_("app.addons.tabs.conflicts")}>
    {#snippet actions()}
      <UiButton size="sm" icon={RefreshCw} disabled={ctl.conflictsLoading || !ctl.versionName} onclick={() => ctl.loadConflicts(false)}>
        {$_("app.addons.conflicts.refresh")}
      </UiButton>
      <UiButton
        size="sm"
        icon={Sparkles}
        disabled={ctl.conflictsLoading || !ctl.versionName || !conflicts?.mergeTool || !!conflicts?.unavailable || !conflicts?.mergeable}
        onclick={() => ctl.loadConflicts(true)}>
        {$_("app.addons.conflicts.predict")}
      </UiButton>
      <UiButton size="sm" icon={GitMerge} onclick={() => currentView.select("merge")}>{$_("app.addons.conflicts.openMerge")}</UiButton>
    {/snippet}

    <p class="hint">{$_("app.addons.conflicts.hint")}</p>
    {#if ctl.conflictsError}
      <Alert tone="error" compact text={ctl.conflictsError} />
    {/if}
    {#if ctl.conflictsLoading}
      <p class="dim">{$_("app.addons.conflicts.loading")}</p>
    {/if}

    {#if conflicts}
      {#if conflicts.unavailable}
        <!-- No gw_merge plan: the conflicts are not known (the launcher has no ports of the rules of the engine) -->
        {@const notice = unavailableText(conflicts.unavailableReason, conflicts.unavailableDetail)}
        <Alert tone="warn" text={$_(notice.key, { values: notice.values })} />
      {:else}
        <p class="summary">
          {$_("app.addons.conflicts.summary", { values: { total: conflicts.total, byOrder: conflicts.byOrder, mergeable: conflicts.mergeable } })}
        </p>
        {#if conflicts.files.length < conflicts.total}
          <p class="dim">{$_("app.addons.conflicts.cut", { values: { shown: conflicts.files.length, total: conflicts.total } })}</p>
        {/if}
        {#if conflicts.predicted}
          <p class:warn={conflicts.unresolvedAtoms > 0} class:dim={conflicts.unresolvedAtoms === 0}>
            {$_("app.addons.conflicts.predictedSummary", { values: { count: conflicts.unresolvedAtoms } })}
          </p>
        {/if}
      {/if}
      <div class="tool">
        {#if conflicts.mergeTool}
          <span class="mono dim">{$_("app.addons.conflicts.tool", { values: { path: conflicts.mergeTool } })}</span>
        {/if}
        <button class="ui-link" onclick={() => ctl.setMergeTool(true)}>{$_("app.addons.conflicts.chooseTool")}</button>
        <button class="ui-link" onclick={() => ctl.setMergeTool(false)}>{$_("app.addons.conflicts.toolBesideEngine")}</button>
      </div>
    {/if}
  </Panel>

  {#if conflicts && !conflicts.unavailable}
    {#if conflicts.total === 0}
      <EmptyState title={$_("app.addons.conflicts.none")} />
    {:else}
      <div class="toolbar">
        <select class="ui-select" bind:value={conflictFilter}>
          <option value="all">{$_("app.addons.conflicts.filter.all")}</option>
          <option value="order">{$_("app.addons.conflicts.filter.order")}</option>
          <option value="merge">{$_("app.addons.conflicts.filter.merge")}</option>
        </select>
        <select class="ui-select" bind:value={conflictSort}>
          <option value="file">{$_("app.addons.conflicts.sort.file")}</option>
          <option value="addons">{$_("app.addons.conflicts.sort.addons")}</option>
          <option value="kind">{$_("app.addons.conflicts.sort.kind")}</option>
        </select>
      </div>
      {#if conflictItems.length === 0}
        <p class="dim">{$_("app.addons.emptyCatalog")}</p>
      {/if}
    {/if}
    {#each conflictItems as f (f.file)}
      {@const m = f.merge}
      {@const atoms = (m?.conflicts.length ?? 0) + (m?.rebaseConflicts.length ?? 0)}
      <div class="file ui-chamfer" class:order={byOrderOnly(f)}>
        <div class="head">
          <span class="mono path">{f.file}</span>
          <Badge>{f.kind}</Badge>
          {#if f.mergeable}
            <Badge tone="green">{$_("app.addons.conflicts.mergeable")}</Badge>
          {:else if byOrderOnly(f)}
            <Badge tone="amber">{$_("app.addons.conflicts.byOrderTag")}</Badge>
          {/if}
          {#if f.note}
            <Badge>{mergeLabel("notes", f.note)}</Badge>
          {/if}
        </div>
        <p>{$_("app.addons.conflicts.addons", { values: { list: f.addons.join(" → ") } })}</p>
        <p class:dim={f.mergeable}>
          {f.mergeable
            ? $_("app.addons.conflicts.winnerMerge", { values: { winner: winnerLabel(f.winner), by: mergeLabel("resolvedBy", f.resolvedBy) } })
            : $_("app.addons.conflicts.winner", { values: { winner: winnerLabel(f.winner), by: mergeLabel("resolvedBy", f.resolvedBy) } })}
        </p>
        {#if m}
          {#if m.status === "engine" || m.status === "noBase"}
            <p class="dim">{$_(`app.addons.conflicts.merge.${m.status}`)}</p>
          {:else if m.status === "predicted"}
            <p class:warn={m.unresolved > 0 || m.mergeStatus === "fallback"}>
              {$_("app.addons.conflicts.merge.predicted", {
                values: { status: mergeLabel("status", m.mergeStatus), merged: m.atomsMerged, unresolved: m.unresolved },
              })}
            </p>
          {:else}
            <p class="dim">{$_(`app.addons.conflicts.merge.${m.status}`, { default: m.status })}</p>
          {/if}
          {#if m.error}
            <p class="dim mono">{m.error}</p>
          {/if}
          {#if atoms > 0}
            <button class="ui-link small" onclick={() => (expanded[f.file] = !expanded[f.file])}>
              {expanded[f.file] ? $_("app.addons.hide") : $_("app.addons.conflicts.showAtoms", { values: { count: atoms } })}
            </button>
            {#if expanded[f.file]}
              {#each m.conflicts as c (c.atom)}
                <div class="atom" class:open={c.unresolved}>
                  <div class="head">
                    <span class="mono">{c.atom}</span>
                    {#if c.unresolved}<Badge tone="red">{$_("app.merge.unresolved")}</Badge>{/if}
                  </div>
                  <p>
                    {$_("app.merge.conflictLine", {
                      values: { addons: c.addons.join(", "), winner: winnerLabel(c.winner), by: mergeLabel("resolvedBy", c.resolvedBy) },
                    })}
                    {#if c.lost.length > 0}{$_("app.merge.lost", { values: { list: c.lost.join(", ") } })}{/if}
                  </p>
                </div>
              {/each}
              {#each m.rebaseConflicts as rc}
                <div class="atom" class:open={rc.unresolved}>
                  <div class="head">
                    <span class="mono">{rc.atom}</span>
                    <span class="dim">{rc.addon}</span>
                    {#if rc.unresolved}<Badge tone="red">{$_("app.merge.unresolved")}</Badge>{/if}
                  </div>
                  <p>
                    {$_("app.merge.rebaseLine", {
                      values: { reason: mergeLabel("rebase", rc.reason), winner: winnerLabel(rc.winner), by: mergeLabel("resolvedBy", rc.resolvedBy) },
                    })}
                    {#if rc.note}<span class="dim"> ({rc.note})</span>{/if}
                  </p>
                </div>
              {/each}
              <p class="dim">{$_("app.addons.conflicts.rulesHint")}</p>
            {/if}
          {/if}
        {/if}
      </div>
    {/each}
  {/if}
</div>

<style>
  .conflicts {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  p {
    margin: 2px 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    word-break: break-word;
  }
  .hint {
    margin-bottom: 8px;
  }
  .summary {
    color: var(--c-text);
    font-size: var(--fs-md);
    margin-top: 6px;
  }
  .dim {
    color: var(--c-text-3);
  }
  .warn {
    color: var(--c-amber-hi);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    word-break: break-all;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .tool {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    margin-top: 8px;
    font-size: var(--fs-sm);
  }
  .toolbar {
    display: flex;
    gap: 8px;
  }
  .file {
    --_fill: var(--c-panel-solid);
    --_cut: 6px;
    padding: 10px 14px;
  }
  .file.order {
    --_line: var(--c-amber-line);
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 4px;
  }
  .path {
    color: var(--c-text);
  }
  .atom {
    margin: 6px 0 0 4px;
    padding: 4px 0 4px 10px;
    border-left: 2px solid var(--c-line-2);
  }
  .atom.open {
    border-left-color: var(--c-red);
  }
</style>
