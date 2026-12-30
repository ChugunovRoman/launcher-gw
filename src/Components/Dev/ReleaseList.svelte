<script lang="ts">
  // Left column of the Releases page: search, pinned "Release index" + paused/running release upload,
  // then the releases with a status line (concept DV-D1).
  import { _ } from "svelte-i18n";
  import { Search, ArrowDownAZ, TriangleAlert, LoaderCircle, FileJson, Upload } from "lucide-svelte";
  import { versions, showUploading, inProcess, releaseName, totalFiles, uploadedFiles } from "../../store/upload";
  import { patchUploads, isPatchUploadActive, type PatchUploadState } from "../../store/patchUpload";
  import { PATCH_STAGE_LABEL_KEYS } from "../../lib/patchUpload";
  import { UiButton, ProgressBar, EmptyState } from "../../ui";

  let {
    selected,
    unpublished,
    readUploadState,
    onselect,
    oncontinue,
    oncancel,
    onnew,
  }: {
    selected: string | null;
    unpublished: Set<string> | null;
    readUploadState: (map: Map<string, PatchUploadState>, name: string) => PatchUploadState;
    onselect: (name: string) => void;
    oncontinue: () => void;
    oncancel: () => void;
    onnew: () => void;
  } = $props();

  let query = $state("");
  let sort = $state<"az" | "problems">("az");

  function rank(name: string, map: Map<string, PatchUploadState>): number {
    const s = map.get(name);
    if (s?.status === "failed") return 0;
    if (unpublished?.has(name)) return 1;
    if (isPatchUploadActive(s)) return 2;
    return 3;
  }

  let list = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const items = $versions.filter((v) => !q || v.name.toLowerCase().includes(q));
    const map = $patchUploads;
    return [...items].sort((a, b) => {
      if (sort === "problems") {
        const r = rank(a.name, map) - rank(b.name, map);
        if (r !== 0) return r;
      }
      return a.name.localeCompare(b.name);
    });
  });

  let unpublishedCount = $derived(unpublished ? unpublished.size : 0);
</script>

<div class="rlist">
  <div class="search">
    <Search size={14} />
    <input class="ui-input" type="search" bind:value={query} placeholder={$_("ui.dev.rel.search")} />
  </div>

  <div class="scroll">
    <!-- Pinned: release index (preview / commit / force re-publish). -->
    <button class="pin" class:on={selected === "__republish__"} class:bad={unpublishedCount > 0} onclick={() => onselect("__republish__")}>
      <span class="pin-t"><FileJson size={14} /> {$_("ui.dev.rel.indexTitle")}</span>
      {#if unpublishedCount > 0}
        <span class="pin-s ui-danger">{$_("ui.dev.rel.unpublishedCount", { values: { count: unpublishedCount } })}</span>
      {:else}
        <span class="pin-s">{$_("ui.dev.rel.indexSub")}</span>
      {/if}
    </button>

    <!-- Pinned: release upload (running or paused). -->
    {#if $showUploading}
      <div class="pin upl" class:on={selected === "__uploading__"} class:bad={!$inProcess}>
        <button class="pin-hit" onclick={() => onselect("__uploading__")}>
          <span class="pin-t">
            {#if $inProcess}<span class="sp"><LoaderCircle size={14} /></span>{:else}<Upload size={14} />{/if}
            {$inProcess ? $_("app.releases.uploading") : $_("app.releases.stoped")}
          </span>
          <span class="pin-s">{$releaseName} · {$uploadedFiles} / {$totalFiles}</span>
        </button>
        {#if $inProcess}
          <ProgressBar value={$totalFiles > 0 ? ($uploadedFiles / $totalFiles) * 100 : null} height={3} />
          <div class="pin-act">
            <UiButton size="sm" variant="ghost" onclick={oncancel}>{$_("ui.dev.rel.stop")}</UiButton>
          </div>
        {:else}
          <div class="pin-act">
            <UiButton size="sm" onclick={oncontinue}>{$_("ui.dev.rel.continue")}</UiButton>
          </div>
        {/if}
      </div>
    {/if}

    <div class="cap">
      <span>{$_("ui.dev.rel.listTitle")} · {$versions.length}</span>
      <button class="sort" onclick={() => (sort = sort === "az" ? "problems" : "az")} title={$_("ui.dev.rel.sortHint")}>
        {#if sort === "az"}<ArrowDownAZ size={13} /> {$_("ui.dev.rel.sortAz")}{:else}<TriangleAlert size={13} /> {$_("ui.dev.rel.sortProblems")}{/if}
      </button>
    </div>

    {#if $versions.length === 0}
      <EmptyState title={$_("ui.dev.rel.emptyTitle")} text={$_("ui.dev.rel.emptyText")}>
        <UiButton size="sm" disabled={$showUploading} onclick={onnew}>{$_("ui.dev.rel.newRelease")}</UiButton>
      </EmptyState>
    {:else if list.length === 0}
      <div class="none">{$_("ui.dev.rel.nothingFound")}</div>
    {/if}

    <!-- Key on path+name: either alone can collide (GitLab subgroups may
         share a display name, GitHub descriptions may share a path). -->
    {#each list as version (version.path + "|" + version.name)}
      {@const ups = readUploadState($patchUploads, version.name)}
      <button class="row" class:on={selected === version.name} onclick={() => onselect(version.name)} title={version.path}>
        <span class="name">{version.name}</span>
        {#if isPatchUploadActive(ups)}
          <span class="st run">
            <span class="sp"><LoaderCircle size={12} /></span>
            {$_("app.releases.patch.headerStatus", {
              values: { stage: ups.currentStage ? $_(PATCH_STAGE_LABEL_KEYS[ups.currentStage]) : "" },
            })}
          </span>
        {:else if ups.status === "failed"}
          <span class="st bad" title={ups.error?.message ?? ""}>{$_("app.releases.patch.headerFailed")}</span>
        {:else if unpublished?.has(version.name)}
          <span class="st bad" title={$_("app.releases.notPublishedHint")}>{$_("app.releases.notPublished")}</span>
        {:else if unpublished}
          <span class="st">{$_("ui.dev.rel.inIndex")}</span>
        {/if}
      </button>
    {/each}
  </div>
</div>

<style>
  .rlist {
    width: 248px;
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.45);
  }
  .search {
    position: relative;
    padding: 10px 10px 8px;
    color: var(--c-text-3);
  }
  .search :global(svg) {
    position: absolute;
    left: 20px;
    top: 19px;
  }
  .search .ui-input {
    width: 100%;
    padding-left: 30px;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 10px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .pin {
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: 100%;
    padding: 8px 10px;
    background: var(--c-panel-2);
    border: 1px solid var(--c-line);
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .pin.upl {
    cursor: default;
    gap: 6px;
  }
  .pin-hit {
    display: flex;
    flex-direction: column;
    gap: 3px;
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .pin:hover {
    border-color: var(--c-line-2);
  }
  .pin.bad {
    border-color: var(--c-red-line);
    background: rgba(56, 20, 16, 0.55);
  }
  .pin.on {
    border-color: var(--c-amber-line);
  }
  .pin-t {
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
  }
  .pin-s {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pin-act {
    display: flex;
    gap: 6px;
  }
  .cap {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 8px 2px 0;
    font-size: 10px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  .sort {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: none;
    border: none;
    color: var(--c-text-3);
    font: inherit;
    font-size: 10px;
    letter-spacing: 0.04em;
    cursor: pointer;
  }
  .sort:hover {
    color: var(--c-amber-hi);
  }
  .none {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    padding: 8px 2px;
  }
  .row {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    padding: 7px 10px 7px 12px;
    background: none;
    border: none;
    border-bottom: 1px solid var(--c-line-soft);
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .row:hover {
    background: var(--c-hover);
  }
  .row.on {
    background: var(--c-active-row);
  }
  .row.on::before {
    content: "";
    position: absolute;
    left: 0;
    top: 6px;
    bottom: 6px;
    width: 3px;
    background: var(--c-amber);
  }
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .st {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .st.run {
    color: var(--c-amber-hi);
  }
  .st.bad {
    color: var(--c-red-hi);
  }
  .sp {
    display: inline-flex;
    animation: dev-spin 1s linear infinite;
    flex: none;
  }
  @keyframes dev-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
