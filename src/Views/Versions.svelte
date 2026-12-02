<script lang="ts">
  // "Versions" section — grid of portrait tiles (concept VS-B1x).
  // Every per-version action lives on the version page (Views/VersionPage.svelte);
  // shared logic — lib/versionActions.ts.
  import { _ } from "svelte-i18n";
  import { onMount } from "svelte";
  import { Plus, RefreshCw, Search, X, AlertTriangle } from "lucide-svelte";
  import { PageHeader, UiButton, Tabs, Alert, EmptyState, type TabItem } from "../ui";
  import {
    localVersions,
    versionsWillBeLoaded,
    startupState,
    expandedKey,
    remoteKey,
    showDlgAddVersion,
    patchCheckResults,
  } from "../store/main";
  import { versions, selectedVersion, mainVersion } from "../store/upload";
  import { loadVersions } from "../lib/versions";
  import { patchChecks, missingPatches, missingSize, checkAllInstalled } from "../lib/patchCheck";
  import { hasLocalVersion, isVersionErrored, isManualVersion, initVersionActionListeners } from "../lib/versionActions";
  import { translateBackendError } from "../lib/errorCodes";
  import VersionTile from "../Components/Versions/VersionTile.svelte";
  import AttentionStrip, { type AttentionItem } from "../Components/Versions/AttentionStrip.svelte";

  type Filter = "all" | "installed" | "available";
  const FILTER_KEY = "gw.versions.filter";
  const COLLAPSE_KEY = "gw.versions.attentionCollapsed";

  let filter = $state<Filter>((sessionStorage.getItem(FILTER_KEY) as Filter) || "all");
  let query = $state("");
  let refreshing = $state(false);
  let refreshError = $state<string | null>(null);
  let collapsedSig = $state<string>(sessionStorage.getItem(COLLAPSE_KEY) ?? "");

  $effect(() => {
    sessionStorage.setItem(FILTER_KEY, filter);
  });

  let installed = $derived([...$localVersions.values()]);
  let available = $derived($versions.filter((v) => !hasLocalVersion(v, $localVersions)));

  function sortInstalled(list: Version[]): Version[] {
    return [...list].sort((a, b) => Number(b.name === $selectedVersion) - Number(a.name === $selectedVersion));
  }
  function sortAvailable(list: Version[]): Version[] {
    // Downloads and failed downloads first, then the rest in the index order.
    const rank = (v: Version) => (v.inProgress ? 0 : isVersionErrored(v) || v.isStoped ? 1 : 2);
    return [...list].sort((a, b) => rank(a) - rank(b));
  }

  let q = $derived(query.trim().toLowerCase());
  let match = (v: Version) => !q || v.name.toLowerCase().includes(q);

  type Entry = { key: string; version: Version; installed: boolean; isMain: boolean; manual: boolean };
  let entries = $derived.by<Entry[]>(() => {
    const list: Entry[] = [];
    if (filter !== "available") {
      for (const v of sortInstalled(installed).filter(match)) {
        const isMain = !!$mainVersion && $mainVersion.name === v.name;
        list.push({ key: `l:${v.name}`, version: v, installed: true, isMain, manual: isManualVersion(v, $mainVersion) });
      }
    }
    if (filter !== "installed") {
      for (const v of sortAvailable(available).filter(match)) {
        list.push({ key: `r:${v.path}|${v.name}`, version: v, installed: false, isMain: false, manual: false });
      }
    }
    return list;
  });

  let tabs = $derived<TabItem[]>([
    { id: "all", label: $_("ui.versions.filter.all"), badge: installed.length + available.length },
    { id: "installed", label: $_("ui.versions.filter.installed"), badge: installed.length },
    { id: "available", label: $_("ui.versions.filter.available"), badge: available.length },
  ]);

  // "Needs attention": missing patches of installed versions, interrupted downloads.
  let attention = $derived.by<AttentionItem[]>(() => {
    const items: AttentionItem[] = [];
    for (const v of installed) {
      const st = $patchChecks.get(v.name);
      const count = missingPatches(st).length || ($patchCheckResults.get(v.name)?.count ?? 0);
      if (count > 0) items.push({ kind: "patches", version: v, count, bytes: missingSize(st) });
    }
    for (const v of available) {
      if (!v.inProgress && (v.isStoped || isVersionErrored(v))) items.push({ kind: "download", version: v, errored: isVersionErrored(v) });
    }
    return items;
  });
  let attentionSig = $derived(attention.map((i) => `${i.kind}:${i.version.name}`).join("|"));
  let attentionCollapsed = $derived(!!attentionSig && collapsedSig === attentionSig);

  function collapseAttention() {
    collapsedSig = attentionSig;
    sessionStorage.setItem(COLLAPSE_KEY, attentionSig);
  }
  function expandAttention() {
    collapsedSig = "";
    sessionStorage.removeItem(COLLAPSE_KEY);
  }

  let listPending = $derived($startupState.releases.status === "pending" || !$versionsWillBeLoaded);
  let listError = $derived($startupState.releases.status === "error");

  async function refreshList() {
    refreshing = true;
    refreshError = null;
    try {
      await loadVersions(true);
    } catch (e) {
      refreshError = translateBackendError(e, $_);
    } finally {
      refreshing = false;
    }
  }

  let subtitle = $derived(
    $_("ui.versions.subtitle", { values: { total: installed.length + available.length, installed: installed.length } }),
  );

  onMount(() => {
    void initVersionActionListeners();
    // Keep the download panel of an active / paused download expanded across view switches.
    const inProgress = $versions.find((v) => v.inProgress || v.isStoped);
    $expandedKey = inProgress ? remoteKey(inProgress.name) : null;
    // Background patch check of installed versions (respects its own rate limit).
    void checkAllInstalled($selectedVersion);
  });
</script>

<div class="page">
  <PageHeader title={$_("ui.versions.title")} {subtitle}>
    {#snippet actions()}
      <UiButton icon={RefreshCw} loading={refreshing} onclick={refreshList}>{$_("ui.versions.refresh")}</UiButton>
      <UiButton icon={Plus} onclick={() => showDlgAddVersion.set(true)}>{$_("ui.versions.addVersion")}</UiButton>
    {/snippet}
  </PageHeader>

  <div class="tool">
    <div class="tabs"><Tabs items={tabs} bind:value={filter} size="sm" /></div>
    {#if attentionCollapsed}
      <button class="att-count" onclick={expandAttention} title={$_("ui.versions.attention.expand")}>
        <AlertTriangle size={13} />{attention.length}
      </button>
    {/if}
    <label class="search">
      <Search size={14} />
      <input class="ui-input" placeholder={$_("ui.versions.search")} bind:value={query} />
      {#if query}<button class="clr" onclick={() => (query = "")} aria-label={$_("ui.common.clear")}><X size={13} /></button>{/if}
    </label>
    <span class="sp"></span>
    {#if listPending}
      <span class="status ui-muted">{$_("app.releases.refreshing")}</span>
    {/if}
    <div class="legend">
      <span>{$_("ui.versions.legend.title")}</span>
      <span><i class="f"></i>{$_("ui.versions.legend.installed")}</span>
      <span><i class="e"></i>{$_("ui.versions.legend.missing")}</span>
      <span><i class="h"></i>{$_("ui.versions.legend.installing")}</span>
    </div>
  </div>

  {#if refreshError}
    <Alert tone="error" title={$_("ui.versions.refreshFailed")} text={refreshError} onclose={() => (refreshError = null)} />
  {:else if listError && $versions.length > 0}
    <Alert tone="warn" text={$_("app.releases.refreshFailed")}>
      {#snippet actions()}
        <UiButton size="sm" onclick={refreshList}>{$_("ui.common.retry")}</UiButton>
      {/snippet}
    </Alert>
  {/if}

  {#if !attentionCollapsed}
    <AttentionStrip items={attention} oncollapse={collapseAttention} />
  {/if}

  {#if $versions.length === 0 && installed.length === 0 && listPending}
    <!-- Empty list + still loading: skeleton tiles -->
    <div class="ui-muted loading">{$_("app.download.loadData")}</div>
    <div class="grid">
      {#each Array(5) as _s}
        <div class="skel"><div class="sk-cv"></div><div class="sk-l"></div><div class="sk-l short"></div></div>
      {/each}
    </div>
  {:else if $versions.length === 0 && listError && filter !== "installed" && installed.length === 0}
    <!-- Empty list + error: no cached list -->
    <EmptyState icon={AlertTriangle} title={$_("ui.versions.empty.noListTitle")} text={$_("app.releases.noSavedList")}>
      <UiButton icon={RefreshCw} loading={refreshing} onclick={refreshList}>{$_("ui.common.retry")}</UiButton>
      <UiButton icon={Plus} onclick={() => showDlgAddVersion.set(true)}>{$_("ui.versions.addManually")}</UiButton>
    </EmptyState>
  {:else if entries.length === 0 && q}
    <EmptyState icon={Search} title={$_("ui.versions.empty.notFound", { values: { q: query.trim() } })}>
      <UiButton onclick={() => (query = "")}>{$_("ui.versions.empty.resetSearch")}</UiButton>
    </EmptyState>
  {:else if entries.length === 0 && filter === "installed"}
    <EmptyState title={$_("app.releases.noAnyInstalledVersion")} text={$_("ui.versions.empty.installedHint")}>
      <UiButton onclick={() => (filter = "available")}>{$_("ui.versions.empty.showAvailable")}</UiButton>
      <UiButton icon={Plus} onclick={() => showDlgAddVersion.set(true)}>{$_("ui.versions.addManually")}</UiButton>
    </EmptyState>
  {:else}
    {#if filter !== "available" && installed.length === 0 && !q}
      <div class="ui-muted note">{$_("app.releases.noAnyInstalledVersion")}</div>
    {/if}
    <div class="grid">
      {#each entries as e (e.key)}
        <VersionTile version={e.version} installed={e.installed} isMain={e.isMain} manual={e.manual} />
      {/each}
      {#if filter !== "available" && !q}
        <button class="add" onclick={() => showDlgAddVersion.set(true)}>
          <span class="plus"><Plus size={26} strokeWidth={1.4} /></span>
          <b>{$_("ui.versions.addVersion")}</b>
          <span class="ui-muted">{$_("ui.versions.addHint")}</span>
        </button>
      {/if}
    </div>
    {#if filter === "available" && available.length === 0 && !q}
      <EmptyState title={$_("ui.versions.empty.noAvailable")} />
    {/if}
  {/if}
</div>

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 24px 28px;
    min-height: 100%;
  }
  .tool {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .tabs {
    flex: none;
  }
  .tabs :global(.ui-tabs) {
    border-bottom: none;
  }
  .search {
    position: relative;
    display: flex;
    align-items: center;
    color: var(--c-text-3);
    width: 220px;
    min-width: 140px;
    flex-shrink: 1;
  }
  .search :global(svg:first-child) {
    position: absolute;
    left: 9px;
    pointer-events: none;
  }
  .search input {
    width: 100%;
    height: 30px;
    padding-left: 30px;
    padding-right: 26px;
  }
  .clr {
    position: absolute;
    right: 6px;
    background: none;
    border: none;
    color: var(--c-text-3);
    cursor: pointer;
    display: inline-flex;
  }
  .att-count {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--c-red-line);
    background: var(--c-red-bg);
    color: var(--c-red-hi);
    font: inherit;
    font-size: var(--fs-xs);
    font-weight: 700;
    cursor: pointer;
  }
  .sp {
    flex: 1;
  }
  .status {
    font-size: var(--fs-sm);
  }
  .legend {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: nowrap;
  }
  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .legend i {
    width: 9px;
    height: 9px;
    border: 1px solid var(--c-text-2);
  }
  .legend i.f {
    background: var(--c-text-2);
  }
  .legend i.e {
    border-color: var(--c-red-hi);
  }
  .legend i.h {
    border-color: var(--c-amber);
    background: linear-gradient(90deg, var(--c-amber) 50%, transparent 50%);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(176px, 1fr));
    gap: 16px;
  }
  @media (min-width: 1500px) {
    .grid {
      grid-template-columns: repeat(auto-fill, minmax(196px, 1fr));
    }
  }
  .note,
  .loading {
    font-size: var(--fs-sm);
  }
  .add {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    min-height: 300px;
    padding: 0 16px;
    text-align: center;
    border: 1px dashed var(--c-line-2);
    background: rgba(18, 20, 21, 0.7);
    color: var(--c-text);
    font: inherit;
    font-size: var(--fs-sm);
    cursor: pointer;
    transition: border-color var(--t-fast);
  }
  .add:hover {
    border-color: var(--c-amber-line);
  }
  .add:hover .plus {
    color: var(--c-amber-hi);
    border-color: var(--c-amber-line);
  }
  .plus {
    width: 48px;
    height: 48px;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--c-line-2);
    color: var(--c-text-2);
  }
  .add b {
    font-family: var(--f-head);
    font-weight: 500;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    font-size: var(--fs-md);
  }
  .skel {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-bottom: 12px;
    border: 1px solid var(--c-line);
    background: var(--c-panel);
  }
  .sk-cv {
    aspect-ratio: 3 / 4;
    background: linear-gradient(90deg, #1b1e20, #23272a, #1b1e20);
    background-size: 200% 100%;
    animation: sk 1.4s linear infinite;
  }
  .sk-l {
    height: 10px;
    margin: 0 10px;
    background: #23272a;
  }
  .sk-l.short {
    width: 50%;
  }
  @keyframes sk {
    from {
      background-position: 200% 0;
    }
    to {
      background-position: -200% 0;
    }
  }
</style>
