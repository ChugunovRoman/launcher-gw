<script lang="ts">
  // "Addons" (concept AD-B2 "Build + catalog", plan §7.1): on the left "My build" — the load order of the chosen install
  // always visible (Components/Addons/BuildPanel.svelte); on the right the tabs Catalog / Installed / Updates /
  // Sources / Conflicts with their badges, the banners of the state and the grid of tiles. A tile or a row opens the
  // addon page (Views/AddonPage.svelte). The state and every operation live in Components/Addons/addonsCtl.svelte.ts
  // (moved from this file without changes of logic); the UI state (tab, filters, version) survives "Back".
  // Plans: plans/addons_api_support/11-catalog-distribution.md §9 (K6, K7, K10); the author mode (K8) is the view
  // AddonAuthor.svelte, opened by a button here. Backend: src-tauri/src/handlers/addons.rs, handlers/addon_sources.rs.
  import { _, locale } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { RefreshCw, PenTool, Search, PackageOpen, FolderPlus, ChevronsLeft, ChevronLeft, ChevronRight, ChevronsRight } from "lucide-svelte";

  import { PageHeader, Tabs, Alert, UiButton, EmptyState, type TabItem } from "../ui";
  import BuildPanel from "../Components/Addons/BuildPanel.svelte";
  import AddonTile from "../Components/Addons/AddonTile.svelte";
  import InstalledTile from "../Components/Addons/InstalledTile.svelte";
  import UpdatesPanel from "../Components/Addons/UpdatesPanel.svelte";
  import ConflictsPanel from "../Components/Addons/ConflictsPanel.svelte";
  import SourcesPanel from "../Components/Addons/SourcesPanel.svelte";
  import AddonsDialogs from "../Components/Addons/AddonsDialogs.svelte";
  import ActionMenu from "../Components/Addons/ActionMenu.svelte";
  import { AddonsCtl, TABS, addonsUi, hasProblem, installedSource, type InstalledFilter, type Sort, type Tab } from "../Components/Addons/addonsCtl.svelte";

  import { localVersions } from "../store/main";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { navigate, openSection, routeParams } from "../store/menu";
  import { addonsOpenTab } from "../store/addons";
  import { cardCompat, sourceLabel, type AvailableView, type InstalledView } from "../lib/addons";

  const ctl = new AddonsCtl();
  const CATALOG_PAGE_SIZE = 50;
  let scroll = $state<HTMLDivElement>();
  let catalogScrollRestored = false;

  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));
  let overview = $derived(ctl.overview);
  let installed = $derived(ctl.installed);
  let installedById = $derived(ctl.installedById);
  let officialName = $derived($_("app.addons.sources.officialName"));

  let types = $derived([...new Set((overview?.available ?? []).map((a) => a.typeName))].sort());
  let tags = $derived([...new Set((overview?.available ?? []).flatMap((a) => a.tags))].sort());
  // Listed addons (blocked / revoked only when installed: their warning), compatible unless asked otherwise. An addon
  // that names no release of the game (`[addon] game`, `noGame`) stays shown: its warning and the install off
  let visible = $derived((overview?.available ?? []).filter((a) => a.status === "listed" || installedById.has(a.id)));
  let shown = (a: AvailableView) => !!a.recommended || installedById.has(a.id) || cardCompat(a) === "noGame";
  let hiddenIncompatible = $derived(visible.filter((a) => !shown(a)).length);
  // Sort once per filter change. Typing only searches the already sorted rows.
  let sorted = $derived.by(() => {
    const { showIncompatible, typeFilter, tagFilter, sourceFilter, sort } = addonsUi;
    const items = visible.filter(
      (a) =>
        (showIncompatible || shown(a)) &&
        (!typeFilter || a.typeName === typeFilter) &&
        (!tagFilter || a.tags.includes(tagFilter)) &&
        (!sourceFilter || a.source === sourceFilter),
    );
    const newest = (a: AvailableView) => a.versions.reduce((m, v) => (v.date > m ? v.date : m), "");
    const by: Record<Sort, (a: AvailableView, b: AvailableView) => number> = {
      stars: (a, b) => (b.stars ?? 0) - (a.stars ?? 0),
      downloads: (a, b) => (b.downloads ?? 0) - (a.downloads ?? 0),
      updated: (a, b) => newest(b).localeCompare(newest(a)),
      name: () => 0,
    };
    return items.sort((a, b) => by[sort](a, b) || a.name.localeCompare(b.name));
  });
  let searchText = $derived(sorted.map((a) => [a.id, a.name, a.summary, ...a.authors, ...a.tags].join("\n").toLowerCase()));
  let catalogItems = $derived.by(() => {
    const q = addonsUi.search.trim().toLowerCase();
    if (!q) return sorted;
    const text = searchText;
    return sorted.filter((_, i) => text[i].includes(q));
  });
  let catalogPageCount = $derived(Math.max(1, Math.ceil(catalogItems.length / CATALOG_PAGE_SIZE)));
  let catalogPage = $derived(Math.min(addonsUi.catalogPage, catalogPageCount));
  let pageStart = $derived((catalogPage - 1) * CATALOG_PAGE_SIZE);
  let catalogPageItems = $derived(catalogItems.slice(pageStart, pageStart + CATALOG_PAGE_SIZE));
  let shownCount = $derived(catalogPageCount > 1
    ? { shown: catalogPageItems.length === 1 ? pageStart + 1 : `${pageStart + 1}–${pageStart + catalogPageItems.length}`, total: catalogItems.length }
    : { shown: catalogItems.length, total: visible.length });
  let filtersOn = $derived(!!(addonsUi.search || addonsUi.typeFilter || addonsUi.tagFilter || addonsUi.sourceFilter));

  // "Installed" (AD-B3): the facets of the state
  let problemCount = $derived(installed.filter(hasProblem).length);
  let installedItems = $derived.by(() => {
    const f: Record<InstalledFilter, (a: InstalledView) => boolean> = {
      all: () => true,
      enabled: (a) => a.enabled,
      disabled: (a) => !a.enabled,
      problems: hasProblem,
      updates: (a) => !!a.update,
    };
    return installed.filter(f[addonsUi.installedFilter]);
  });
  let facets = $derived<{ id: InstalledFilter; label: string; count: number; bad?: boolean }[]>([
    { id: "all", label: $_("ui.addons.filter.all"), count: installed.length },
    { id: "enabled", label: $_("ui.addons.filter.enabled"), count: installed.filter((a) => a.enabled).length },
    { id: "disabled", label: $_("ui.addons.filter.disabled"), count: installed.filter((a) => !a.enabled).length },
    { id: "problems", label: $_("ui.addons.filter.problems"), count: problemCount, bad: problemCount > 0 },
    { id: "updates", label: $_("ui.addons.filter.updates"), count: installed.filter((a) => !!a.update).length },
  ]);

  let tabItems = $derived<TabItem[]>([
    { id: "catalog", label: $_("app.addons.tabs.catalog"), badge: overview ? catalogItems.length : null },
    { id: "installed", label: $_("app.addons.tabs.installed"), badge: overview ? installed.length : null },
    { id: "updates", label: $_("app.addons.tabs.updates"), badge: ctl.updatable.length + ctl.stuck.length, badgeTone: ctl.stuck.length > 0 ? "red" : "amber" },
    { id: "sources", label: $_("app.addons.tabs.sources"), badge: ctl.troubledSources.length, badgeTone: "red" },
    {
      id: "conflicts",
      label: $_("app.addons.tabs.conflicts"),
      badge: ctl.conflicts && ctl.conflictsFor === ctl.versionName ? ctl.conflicts.byOrder : null,
      badgeTone: "red",
    },
  ]);

  /** The banners of the state, in the order of importance (concept AD-B2 §0); more than two fold into "N more". */
  type Banner = { key: string; tone: "info" | "warn" | "error"; title?: string; text: string; detail?: string };
  let banners = $derived.by((): Banner[] => {
    const o = overview;
    const list: Banner[] = [];
    if (ctl.opError) list.push({ key: "op", tone: "error", text: ctl.opError });
    if (!o) return list;
    if (o.gameTooOld) list.push({ key: "old", tone: "error", title: $_("app.addons.gameTooOld.title"), text: $_("app.addons.gameTooOld.text"), detail: o.gameTooOld });
    if (o.listDamaged) list.push({ key: "damaged", tone: "error", text: $_("app.addons.listDamaged") });
    if (o.listError) list.push({ key: "listError", tone: "error", text: $_("app.addons.listError", { values: { error: o.listError } }) });
    if (o.gameRunning) list.push({ key: "running", tone: "warn", text: $_("app.addons.gameRunning") });
    if (o.revokedDisabled.length > 0) list.push({ key: "revoked", tone: "error", text: $_("app.addons.revokedDisabled", { values: { list: o.revokedDisabled.join(", ") } }) });
    if (o.catalogError) list.push({ key: "catalog", tone: "warn", text: `${$_("app.addons.catalogError")} ${ctl.errorText(o.catalogError)}` });
    else if (o.catalog?.stale) list.push({ key: "stale", tone: "warn", text: $_("app.addons.catalogStale", { values: { date: dateText(o.catalog.fetchedAt) } }) });
    for (const src of ctl.troubledSources) {
      list.push({
        key: `src-${src.id}`,
        tone: "warn",
        text: src.error
          ? `${$_("app.addons.sources.failedNamed", { values: { name: sourceLabel(src, officialName) } })} ${ctl.errorText(src.error)}`
          : $_("app.addons.sources.staleNamed", { values: { name: sourceLabel(src, officialName), date: dateText(src.fetchedAt) } }),
      });
    }
    if (o.catalogOverride) list.push({ key: "override", tone: "info", text: $_("app.addons.catalogOverride", { values: { url: o.catalogOverride } }) });
    return list;
  });
  let bannersOpen = $state(false);
  let shownBanners = $derived(bannersOpen ? banners : banners.slice(0, 2));

  // The version list arrives asynchronously: the version kept from the last visit, else the one chosen for launching,
  // else the first one.
  $effect(() => {
    const names = versionOptions;
    if (names.length === 0 || untrack(() => ctl.versionName)) return;
    const kept = untrack(() => addonsUi.versionName);
    const launch = get(launchVersion);
    ctl.versionName = (kept && names.includes(kept) && kept) || (launch && names.find((n) => n === launch)) || names[0];
  });

  // Reload when the version or the language of the launcher changes (names, summaries, descriptions — 11 §3.3).
  $effect(() => {
    const name = ctl.versionName;
    const lang = $locale;
    if (name && lang) untrack(() => {
      if (addonsUi.catalogVersionName !== name) {
        addonsUi.catalogVersionName = name;
        resetCatalogPage();
      }
      ctl.load(name, false);
    });
  });

  // Wait for the catalog to arrive before clamping a saved page and restoring its scroll position.
  $effect(() => {
    if (!overview) return;
    if (addonsUi.catalogPage !== catalogPage) untrack(() => setCatalogPage(catalogPage));
    if (catalogScrollRestored || addonsUi.tab !== "catalog" || !scroll) return;
    catalogScrollRestored = true;
    scroll.scrollTop = untrack(() => addonsUi.catalogScrollTop);
  });

  // navigate("addons", { tab }) opens a section directly
  {
    const wanted = TABS.find((t) => t === get(routeParams).tab);
    if (wanted) addonsUi.tab = wanted;
  }

  // The launch button opens the view on a section ("conflicts"): taken once
  $effect(() => {
    const wanted = TABS.find((t) => t === $addonsOpenTab);
    if (!$addonsOpenTab) return;
    if (wanted) addonsUi.tab = wanted;
    addonsOpenTab.set(null);
  });

  // The conflicts are read when their tab is shown (the files of every enabled addon are listed): once per version and
  // after every change of addons
  $effect(() => {
    if (addonsUi.tab === "conflicts" && ctl.versionName && ctl.conflictsFor !== ctl.versionName) untrack(() => ctl.loadConflicts(false));
  });

  function chooseVersion(name: string) {
    ctl.versionName = name;
    addonsUi.versionName = name;
  }

  function setCatalogPage(page: number) {
    addonsUi.catalogPage = page;
    addonsUi.catalogScrollTop = 0;
    if (addonsUi.tab === "catalog" && scroll) scroll.scrollTop = 0;
  }

  function resetCatalogPage() {
    setCatalogPage(1);
  }

  function saveCatalogScroll() {
    if (addonsUi.tab === "catalog" && overview && scroll) addonsUi.catalogScrollTop = scroll.scrollTop;
  }

  function openAvailable(a: AvailableView) {
    saveCatalogScroll();
    navigate("addon", { id: a.id, source: a.source, versionName: ctl.versionName });
  }

  /** The page of an installed addon: of the source it came from (none — the first that lists it, or a local one). */
  function openInstalled(a: InstalledView) {
    saveCatalogScroll();
    navigate("addon", { id: a.id, source: installedSource(a), versionName: ctl.versionName });
  }

  function resetFilters() {
    addonsUi.search = "";
    addonsUi.typeFilter = "";
    addonsUi.tagFilter = "";
    addonsUi.sourceFilter = "";
    resetCatalogPage();
  }

  function noticeText(w: { id: string }): string {
    return $_(w.id, { default: w.id });
  }

  function dateText(value: string | null | undefined): string {
    if (!value) return "?";
    const d = new Date(value);
    return isNaN(d.getTime()) ? value : d.toLocaleString();
  }
</script>

<div class="page">
  <PageHeader
    title={$_("app.addons.title")}
    subtitle={overview ? (overview.engineApi ? $_("app.addons.engineApi", { values: { api: overview.engineApi } }) : $_("app.addons.engineApiUnknown")) : undefined}>
    {#snippet actions()}
      <div class="ver">
        <span class="ver-label">{$_("app.addons.version")}</span>
        <select
          class="ui-select"
          disabled={ctl.loading || ctl.opBusy || versionOptions.length === 0}
          value={ctl.versionName}
          onchange={(e) => chooseVersion((e.currentTarget as HTMLSelectElement).value)}>
          {#each versionOptions as name}
            <option value={name}>{name}</option>
          {/each}
        </select>
        {#if $launchVersion && ctl.versionName && ctl.versionName !== $launchVersion}
          <span class="not-dock" title={$_("ui.addons.notDockHint")}>{$_("ui.addons.notDock")}</span>
        {/if}
      </div>
      <UiButton icon={RefreshCw} loading={ctl.loading} disabled={ctl.loading || ctl.opBusy || !ctl.versionName} onclick={() => ctl.refresh()}>
        {$_("app.addons.refresh")}
      </UiButton>
      <!-- The author mode (11 §9, K8) lives in the workshop (plans/addon_workshop D3): it needs no install of the game -->
      <UiButton icon={PenTool} disabled={ctl.opBusy} onclick={() => openSection("workshop")}>{$_("app.addonAuthor.open")}</UiButton>
    {/snippet}
  </PageHeader>

  {#if versionOptions.length === 0}
    <EmptyState icon={PackageOpen} title={$_("ui.addons.noVersionTitle")} text={$_("app.addons.errors.ADDONS_ERR_NO_VERSION")}>
      <UiButton variant="primary" onclick={() => openSection("versions")}>{$_("ui.addons.toVersions")}</UiButton>
    </EmptyState>
  {:else}
    <div class="cols" class:collapsed={addonsUi.buildCollapsed}>
      <BuildPanel {ctl} onOpen={openInstalled} />

      <section class="pane">
        <Tabs items={tabItems} value={addonsUi.tab} onchange={(id) => (addonsUi.tab = id as Tab)} />

        <div class="scroll" bind:this={scroll}>
          {#if banners.length > 0 || ctl.notices.length > 0}
            <div class="banners">
              {#each shownBanners as b (b.key)}
                <Alert tone={b.tone} title={b.title} text={b.text} compact={!b.title}>
                  {#if b.detail}<span class="mono">{b.detail}</span>{/if}
                </Alert>
              {/each}
              {#if banners.length > 2}
                <button class="ui-link more" onclick={() => (bannersOpen = !bannersOpen)}>
                  {bannersOpen ? $_("app.addons.hide") : $_("ui.addons.moreBanners", { values: { count: banners.length - 2 } })}
                </button>
              {/if}
              {#if ctl.notices.length > 0}
                <Alert tone="info" compact onclose={() => (ctl.notices = [])}>
                  {#each ctl.notices as w}
                    <span class="notice">{noticeText(w)} <span class="mono">{w.addon} {w.detail}</span></span>
                  {/each}
                </Alert>
              {/if}
            </div>
          {/if}

          {#if ctl.loading && !overview}
            <div class="grid">
              {#each Array(6) as _x}
                <div class="skeleton ui-chamfer"></div>
              {/each}
            </div>
          {/if}

          {#if overview}
            {#if addonsUi.tab === "catalog"}
              <div class="toolbar">
                <label class="search">
                  <Search size={14} />
                  <input class="ui-input" type="search" placeholder={$_("app.addons.search")} bind:value={addonsUi.search} oninput={resetCatalogPage} />
                </label>
                <select class="ui-select" bind:value={addonsUi.typeFilter} title={$_("app.addons.allTypes")} onchange={resetCatalogPage}>
                  <option value="">{$_("ui.addons.toolbar.type")}</option>
                  {#each types as type}
                    <option value={type}>{$_(`app.addons.types.${type}`, { default: type })}</option>
                  {/each}
                </select>
                <select class="ui-select" bind:value={addonsUi.tagFilter} title={$_("app.addons.allTags")} onchange={resetCatalogPage}>
                  <option value="">{$_("ui.addons.toolbar.tag")}</option>
                  {#each tags as tag}
                    <option value={tag}>{tag}</option>
                  {/each}
                </select>
                {#if (overview.catalogs?.length ?? 0) > 1}
                  <select class="ui-select" bind:value={addonsUi.sourceFilter} title={$_("app.addons.sources.all")} onchange={resetCatalogPage}>
                    <option value="">{$_("ui.addons.toolbar.source")}</option>
                    {#each overview.catalogs as c (c.sourceId)}
                      <option value={c.sourceId}>{ctl.sourceNames.get(c.sourceId) ?? c.name}</option>
                    {/each}
                  </select>
                {/if}
                <select class="ui-select" bind:value={addonsUi.sort} onchange={resetCatalogPage}>
                  <option value="stars">{$_("app.addons.sort.stars")}</option>
                  <option value="downloads">{$_("app.addons.sort.downloads")}</option>
                  <option value="updated">{$_("app.addons.sort.updated")}</option>
                  <option value="name">{$_("app.addons.sort.name")}</option>
                </select>
              </div>
              <div class="toolbar sub">
                <label class="ui-check">
                  <input type="checkbox" bind:checked={addonsUi.showIncompatible} onchange={resetCatalogPage} />
                  {$_("app.addons.showIncompatible")}
                  {#if !addonsUi.showIncompatible && hiddenIncompatible > 0}
                    <span class="dim">({$_("app.addons.hiddenCount", { values: { count: hiddenIncompatible } })})</span>
                  {/if}
                </label>
                <label class="ui-check">
                  <input
                    type="checkbox"
                    checked={overview.showBeta}
                    disabled={ctl.loading || ctl.opBusy}
                    onchange={(e) => {
                      resetCatalogPage();
                      ctl.toggleBeta(e.currentTarget.checked);
                    }} />
                  {$_("app.addons.showBeta")}
                </label>
              </div>
              <div class="catalog-summary" class:paged={catalogPageCount > 1}>
                <span class="dim">{$_("ui.addons.shown", { values: shownCount })}</span>
                {#if filtersOn}
                  <button class="ui-link" onclick={resetFilters}>{$_("ui.addons.resetFilters")}</button>
                {/if}
                {#if catalogPageCount > 1}
                  {#snippet pageButton(Icon: typeof ChevronLeft, label: string, page: number, disabled: boolean)}
                    <button class="page-button" type="button" aria-label={label} title={label} {disabled} onclick={() => setCatalogPage(page)}>
                      <Icon size={16} aria-hidden="true" />
                    </button>
                  {/snippet}
                  <nav class="pagination" aria-label={$_("ui.addons.pagination.label")}>
                    {@render pageButton(ChevronsLeft, $_("ui.addons.pagination.first"), 1, catalogPage === 1)}
                    {@render pageButton(ChevronLeft, $_("ui.addons.pagination.previous"), catalogPage - 1, catalogPage === 1)}
                    <select
                      class="ui-select page-select"
                      aria-label={$_("ui.addons.pagination.jump")}
                      title={$_("ui.addons.pagination.jump")}
                      value={catalogPage}
                      onchange={(e) => setCatalogPage(Number(e.currentTarget.value))}>
                      {#each Array(catalogPageCount) as _page, i}
                        <option value={i + 1}>{$_("ui.addons.pagination.position", { values: { page: i + 1, total: catalogPageCount } })}</option>
                      {/each}
                    </select>
                    {@render pageButton(ChevronRight, $_("ui.addons.pagination.next"), catalogPage + 1, catalogPage === catalogPageCount)}
                    {@render pageButton(ChevronsRight, $_("ui.addons.pagination.last"), catalogPageCount, catalogPage === catalogPageCount)}
                  </nav>
                {/if}
              </div>

              {#if !overview.catalog && !overview.catalogError}
                <EmptyState title={$_("app.addons.noCatalog")}>
                  <UiButton icon={RefreshCw} disabled={ctl.loading} onclick={() => ctl.refresh()}>{$_("app.addons.refresh")}</UiButton>
                </EmptyState>
              {:else if catalogItems.length === 0}
                <EmptyState title={$_("app.addons.emptyCatalog")}>
                  {#if filtersOn}<UiButton onclick={resetFilters}>{$_("ui.addons.resetFilters")}</UiButton>{/if}
                </EmptyState>
              {/if}
              <div class="grid">
                {#each catalogPageItems as a (`${a.source}/${a.id}`)}
                  <AddonTile {ctl} {a} onOpen={() => openAvailable(a)} />
                {/each}
              </div>
            {:else if addonsUi.tab === "installed"}
              <div class="toolbar facets">
                {#each facets as f (f.id)}
                  <button class="facet" class:on={addonsUi.installedFilter === f.id} class:bad={f.bad} onclick={() => (addonsUi.installedFilter = f.id)}>
                    {f.label} <span class="cnt">{f.count}</span>
                  </button>
                {/each}
              </div>
              {#if installed.length === 0}
                <EmptyState title={$_("app.addons.emptyInstalled")}>
                  <ActionMenu
                    label={$_("ui.addons.build.local")}
                    icon={FolderPlus}
                    disabled={ctl.locked}
                    items={[
                      { label: $_("app.addons.local.fromZip"), onclick: () => ctl.pickLocal("zip") },
                      { label: $_("app.addons.local.fromFolder"), onclick: () => ctl.pickLocal("folder") },
                      { label: $_("app.addons.local.link"), onclick: () => ctl.pickLocal("link") },
                    ]} />
                </EmptyState>
              {:else if installedItems.length === 0}
                <EmptyState title={$_("app.addons.emptyCatalog")} />
              {/if}
              <div class="grid">
                {#each installedItems as a (a.id)}
                  <InstalledTile {ctl} {a} onOpen={() => openInstalled(a)} />
                {/each}
              </div>
            {:else if addonsUi.tab === "updates"}
              <UpdatesPanel {ctl} onOpen={openInstalled} />
            {:else if addonsUi.tab === "sources"}
              <!-- The sources of addons (§7, §9, K10) -->
              <SourcesPanel
                sources={overview.sources ?? []}
                brokenSources={overview.brokenSources ?? []}
                versionName={ctl.versionName}
                busy={ctl.loading || ctl.opBusy}
                onChanged={() => ctl.load(ctl.versionName, false, true)} />
            {:else}
              <!-- The conflicts of files of the enabled addons before the start (§8.5, K7) -->
              <ConflictsPanel {ctl} />
            {/if}
          {/if}
        </div>
      </section>
    </div>
  {/if}
</div>

<AddonsDialogs {ctl} />

<style>
  .page {
    height: 100%;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 24px 16px;
    min-height: 0;
  }
  .ver {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .ver-label {
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--c-text-3);
    white-space: nowrap;
  }
  .ver .ui-select {
    width: 230px;
  }
  .not-dock {
    font-size: var(--fs-xs);
    color: var(--c-amber-hi);
    white-space: nowrap;
  }
  .cols {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 300px minmax(0, 1fr);
    gap: 16px;
  }
  .cols.collapsed {
    grid-template-columns: 44px minmax(0, 1fr);
  }
  @media (min-width: 1500px) {
    .cols {
      grid-template-columns: 340px minmax(0, 1fr);
    }
  }
  .pane {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 12px 4px 12px 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .banners {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .more {
    align-self: flex-start;
    font-size: var(--fs-sm);
  }
  .notice {
    display: block;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    word-break: break-all;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .toolbar .ui-select {
    max-width: 180px;
  }
  .toolbar.sub {
    gap: 16px;
    font-size: var(--fs-sm);
  }
  .search {
    position: relative;
    flex: 1 1 220px;
    min-width: 180px;
    display: flex;
    align-items: center;
    color: var(--c-text-3);
  }
  .search :global(svg) {
    position: absolute;
    left: 10px;
    pointer-events: none;
  }
  .search .ui-input {
    width: 100%;
    padding-left: 30px;
  }
  .dim {
    color: var(--c-text-3);
  }
  .catalog-summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    flex: none;
    font-size: var(--fs-sm);
  }
  .catalog-summary.paged {
    position: sticky;
    top: 0;
    z-index: 2;
    padding: 5px 8px;
    border-bottom: 1px solid var(--c-line);
    background: var(--c-panel-solid);
  }
  .pagination {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: auto;
  }
  .page-button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 1px solid var(--c-line-2);
    border-radius: var(--r);
    background: var(--c-panel-2);
    color: var(--c-text);
    cursor: pointer;
  }
  .page-button:hover:not(:disabled) {
    background: var(--c-panel-3);
    border-color: var(--c-text-3);
  }
  .page-button:focus-visible {
    outline: 1px solid var(--c-amber);
    outline-offset: -1px;
  }
  .page-button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .page-select {
    height: 26px;
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
  }
  .facets {
    gap: 6px;
  }
  .facet {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    background: var(--c-panel-2);
    border: 1px solid var(--c-line);
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-sm);
    cursor: pointer;
  }
  .facet:hover {
    color: var(--c-text);
    border-color: var(--c-line-2);
  }
  .facet.on {
    color: var(--c-text);
    border-color: var(--c-amber);
    background: var(--c-amber-bg);
  }
  .facet.bad .cnt {
    background: var(--c-red);
    color: #fff;
  }
  .cnt {
    min-width: 18px;
    height: 16px;
    padding: 0 5px;
    border-radius: 8px;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: var(--c-panel-3);
    color: var(--c-text-2);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(196px, 1fr));
    gap: 12px;
  }
  .skeleton {
    --_fill: linear-gradient(90deg, var(--c-panel-2), var(--c-panel-3), var(--c-panel-2));
    height: 196px;
    animation: pulse 1.4s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.5;
    }
  }
</style>
