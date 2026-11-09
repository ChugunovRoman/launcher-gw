<script lang="ts">
  // "Addons": the official catalog and the addons of the chosen install (plans/addons_api_support/
  // 11-catalog-distribution.md §9, stages K6, K7; without the tab "Sources" — K10; the author mode — K8 — is the view
  // AddonAuthor.svelte, opened by a button here).
  // The catalog: search, filters by type and tag, sort, compatibility labels (§6), "show incompatible", the card.
  // Installed: the load order (drag or up/down, §8.5), on/off, update / update all compatible, rollback, remove,
  // the plugin consent of local addons (E5, decision 58/6), revoked / blocked / failed markers; from a .zip, a copy of a
  // folder, a folder of development (§8.7), "Verify files" (§8.2).
  // Conflicts: the files of several enabled addons before the start (§8.5, K7) — the winner and why, the files the
  // engine merges, the prediction of the merge by gw_merge; the rules are set in the view "Merge".
  // Sources (K10, §7): the official catalog and the third-party ones of the player side by side — a card per source and
  // id (one id may be in several, each with its source), a filter by source, "Change the source" of an installed addon,
  // the tab "Sources" (Components/Addons/SourcesPanel.svelte).
  // Backend: src-tauri/src/handlers/addons.rs, handlers/addon_sources.rs.
  import { _, locale } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { RefreshCw, ArrowUp, ArrowDown, GripVertical } from "lucide-svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";

  import Scroll from "../Components/Scroll.svelte";
  import Bg from "../Components/Bg.svelte";
  import Button from "../Components/Button.svelte";
  import CompatTag from "../Components/Addons/CompatTag.svelte";
  import AddonDetailsDialog from "../Components/Addons/AddonDetailsDialog.svelte";
  import InstallDialog from "../Components/Addons/InstallDialog.svelte";
  import RemoveDialog from "../Components/Addons/RemoveDialog.svelte";
  import PluginConsentDialog from "../Components/Addons/PluginConsentDialog.svelte";
  import LocalInstallDialog from "../Components/Addons/LocalInstallDialog.svelte";
  import VerifyDialog from "../Components/Addons/VerifyDialog.svelte";
  import AddonImage from "../Components/Addons/AddonImage.svelte";
  import SourcesPanel from "../Components/Addons/SourcesPanel.svelte";

  import { localVersions } from "../store/main";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { currentView } from "../store/menu";
  import { addonsOpenTab, addonsRevision, setAddonUpdates } from "../store/addons";
  import { MERGE_CORE } from "../lib/merge";
  import {
    addonsError,
    cardCompat,
    consentCandidates,
    forgetMissingMedia,
    getAddonConflicts,
    getAddonsState,
    isBadCompat,
    isLinkedFolder,
    orderProblem,
    ownsFolder,
    setAddonEnabled,
    setAddonOptions,
    setAddonOrder,
    setPluginConsent,
    sourceLabel,
    unavailableText,
    type AddonWarning,
    type AddonsOverview,
    type AvailableView,
    type ConflictsView,
    type ConsentMode,
    type InstallRequest,
    type InstalledView,
    type LocalKind,
    type PredictedConflict,
  } from "../lib/addons";

  type Tab = "catalog" | "installed" | "updates" | "conflicts" | "sources";
  type Sort = "stars" | "downloads" | "updated" | "name";
  type ConflictFilter = "all" | "order" | "merge";
  type ConflictSort = "file" | "addons" | "kind";
  const TABS: Tab[] = ["catalog", "installed", "updates", "conflicts", "sources"];

  let versionName = $state("");
  let overview = $state<AddonsOverview | null>(null);
  let loading = $state(false);
  let opBusy = $state(false);
  let opError = $state("");
  let orderError = $state("");
  let notices = $state<AddonWarning[]>([]);
  let tab = $state<Tab>("catalog");

  let search = $state("");
  let typeFilter = $state("");
  let tagFilter = $state("");
  let sourceFilter = $state("");
  let sort = $state<Sort>("stars");
  let showIncompatible = $state(false);

  let detailsId = $state<string | null>(null);
  // The source of the card (K10); null — the one the installed addon came from, else the first that lists it
  let detailsSource = $state<string | null>(null);
  let installRequest = $state<InstallRequest | null>(null);
  let removeTarget = $state<InstalledView | null>(null);
  let consentRequest = $state<{ addons: InstalledView[]; mode: ConsentMode } | null>(null);
  let consentResolve: ((d: Record<string, boolean> | null) => void) | null = null;
  let localRequest = $state<{ kind: LocalKind; path: string } | null>(null);
  let verifyRequest = $state<{ ids?: string[] } | null>(null);

  let conflicts = $state<ConflictsView | null>(null);
  // The version the conflicts are of; "" — stale (read again when the tab is shown)
  let conflictsFor = $state("");
  let conflictsLoading = $state(false);
  let conflictsError = $state("");
  let conflictFilter = $state<ConflictFilter>("all");
  let conflictSort = $state<ConflictSort>("file");
  let expanded = $state<Record<string, boolean>>({});

  let dragId = $state<string | null>(null);
  let dropId = $state<string | null>(null);

  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));
  let installed = $derived(overview?.installed ?? []);
  let installedById = $derived(new Map(installed.map((a) => [a.id, a])));
  // One card per id for the installed ones: of the source it came from, else of the first source (the official one wins)
  let availableById = $derived.by(() => {
    const map = new Map<string, AvailableView>();
    for (const a of overview?.available ?? []) {
      const have = map.get(a.id);
      if (!have || (a.installedHere && !have.installedHere)) map.set(a.id, a);
    }
    return map;
  });
  let availableByKey = $derived(new Map((overview?.available ?? []).map((a) => [`${a.source}/${a.id}`, a])));
  let officialName = $derived($_("app.addons.sources.officialName"));
  let sourceNames = $derived(new Map((overview?.sources ?? []).map((s) => [s.id, sourceLabel(s, officialName)])));
  // The third-party sources on, but not read now: their banners (error / a saved copy)
  let troubledSources = $derived((overview?.sources ?? []).filter((s) => !s.official && s.enabled && (s.error || s.stale)));
  let listedIds = $derived(installed.filter((a) => a.listed).map((a) => a.id));
  // No write now: the game runs, the game does not tell its official addons, addons.ltx is broken, an operation runs
  let locked = $derived(!overview || overview.gameRunning || !!overview.gameTooOld || !!overview.listError || opBusy);
  let updatable = $derived(installed.filter((a) => a.update && a.source === "index"));
  let stuck = $derived(installed.filter((a) => a.enabled && isBadCompat(a.compat) && !a.update));
  let verifiableCount = $derived(installed.filter(ownsFolder).length);
  let conflictItems = $derived.by(() => {
    const files = (conflicts?.files ?? []).filter(
      (f) => conflictFilter === "all" || (conflictFilter === "order" ? byOrderOnly(f) : f.mergeable),
    );
    const by: Record<ConflictSort, (a: PredictedConflict, b: PredictedConflict) => number> = {
      file: () => 0,
      addons: (a, b) => b.addons.length - a.addons.length,
      kind: (a, b) => a.kind.localeCompare(b.kind),
    };
    return files.sort((a, b) => by[conflictSort](a, b) || a.file.localeCompare(b.file));
  });

  let types = $derived([...new Set((overview?.available ?? []).map((a) => a.typeName))].sort());
  let tags = $derived([...new Set((overview?.available ?? []).flatMap((a) => a.tags))].sort());
  // Listed addons (blocked / revoked only when installed: their warning), compatible unless asked otherwise
  let visible = $derived((overview?.available ?? []).filter((a) => a.status === "listed" || installedById.has(a.id)));
  let hiddenIncompatible = $derived(visible.filter((a) => !a.recommended && !installedById.has(a.id)).length);
  let catalogItems = $derived.by(() => {
    const q = search.trim().toLowerCase();
    const items = visible.filter(
      (a) =>
        (showIncompatible || a.recommended || installedById.has(a.id)) &&
        (!typeFilter || a.typeName === typeFilter) &&
        (!tagFilter || a.tags.includes(tagFilter)) &&
        (!sourceFilter || a.source === sourceFilter) &&
        (!q || [a.id, a.name, a.summary, ...a.authors, ...a.tags].some((s) => s.toLowerCase().includes(q))),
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

  // The version list arrives asynchronously: preselect the version chosen for launching, else the first one.
  $effect(() => {
    const names = versionOptions;
    if (names.length === 0 || untrack(() => versionName)) return;
    const launch = get(launchVersion);
    versionName = (launch && names.find((n) => n === launch)) || names[0];
  });

  // Reload when the version or the language of the launcher changes (names, summaries, descriptions — 11 §3.3).
  $effect(() => {
    const name = versionName;
    const lang = $locale;
    if (name && lang) untrack(() => load(name, false));
  });

  // The launch button opens the view on a section ("conflicts"): taken once
  $effect(() => {
    const wanted = TABS.find((t) => t === $addonsOpenTab);
    if (!$addonsOpenTab) return;
    if (wanted) tab = wanted;
    addonsOpenTab.set(null);
  });

  // The conflicts are read when their tab is shown (the files of every enabled addon are listed): once per version and
  // after every change of addons
  $effect(() => {
    if (tab === "conflicts" && versionName && conflictsFor !== versionName) untrack(() => loadConflicts(false));
  });

  function errorText(e: unknown): string {
    const info = addonsError(e);
    return `${$_(info.key)} ${info.detail}`.trim();
  }

  // The last read of the state: an older answer (another version, the previous language) is dropped
  let loadSeq = 0;

  /** `keepError` — after an operation: its error stays shown. */
  async function load(name: string, force: boolean, keepError = false) {
    const seq = ++loadSeq;
    loading = true;
    if (!keepError) opError = "";
    try {
      const state = await getAddonsState(name, force, get(locale) ?? undefined);
      if (seq === loadSeq && name === versionName) {
        overview = state;
        // The badge of the menu: the updates of this version (the menu shows the one chosen for launching)
        const ids = state.installed.filter((a) => a.update).map((a) => a.id);
        setAddonUpdates(name, ids.length, ids);
      }
    } catch (e) {
      console.error("addons:", e);
      if (seq !== loadSeq) return;
      overview = null;
      opError = errorText(e);
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  /** After a change: read the state again, the launch button reads its warning again. */
  async function changed(warnings: AddonWarning[]) {
    notices = warnings;
    conflictsFor = "";
    addonsRevision.update((n) => n + 1);
    await load(versionName, false, true);
  }

  function refresh() {
    if (loading || opBusy || !versionName) return;
    forgetMissingMedia();
    conflictsFor = "";
    load(versionName, true);
  }

  let conflictsSeq = 0;
  // The version `conflicts` are of: the list of another version is not shown while the new one is read
  let conflictsOf = "";

  /** `predict` — gw_merge predicts the merge of the text files. */
  async function loadConflicts(predict: boolean) {
    const name = versionName;
    if (!name) return;
    const seq = ++conflictsSeq;
    if (conflictsOf !== name) conflicts = null;
    conflictsFor = name;
    conflictsLoading = true;
    conflictsError = "";
    try {
      const view = await getAddonConflicts(name, predict);
      if (seq === conflictsSeq && name === versionName) {
        conflicts = view;
        conflictsOf = name;
      }
    } catch (e) {
      console.error("addons: conflicts", e);
      if (seq !== conflictsSeq) return;
      conflicts = null;
      conflictsError = errorText(e);
    } finally {
      if (seq === conflictsSeq) conflictsLoading = false;
    }
  }

  /** The gw_merge of the prediction: a file, or "" — beside the engine again. */
  async function setMergeTool(choose: boolean) {
    let path = "";
    if (choose) {
      const picked = await openDialog({ directory: false, multiple: false });
      if (typeof picked !== "string" || !picked) return;
      path = picked;
    }
    try {
      await setAddonOptions({ gwMergePath: path });
      await loadConflicts(false);
    } catch (e) {
      conflictsError = errorText(e);
    }
  }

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

  async function pickLocal(kind: LocalKind) {
    if (locked) return;
    const picked =
      kind === "zip"
        ? await openDialog({ directory: false, multiple: false, filters: [{ name: "ZIP", extensions: ["zip"] }] })
        : await openDialog({ directory: true, multiple: false });
    if (typeof picked !== "string" || !picked || locked) return;
    localRequest = { kind, path: picked };
  }

  async function onLocalFinished(didChange: boolean, warnings: AddonWarning[]) {
    localRequest = null;
    if (didChange) await changed(warnings);
    await askPluginConsents(warnings);
  }

  /** "Install from the catalog instead" of the dialog of a local install (§8.7). */
  function onCatalogInstall(id: string) {
    localRequest = null;
    const mine = installedById.get(id);
    openInstall(mine?.source === "index" ? { kind: "update", ids: [id] } : { kind: "install", ids: [id] });
  }

  /** A local plugin installed waits for the consent: the same dialog as switching it on (E5). */
  async function askPluginConsents(warnings: AddonWarning[]) {
    const ids = [...new Set(warnings.filter((w) => w.id === "app.addons.warnings.pluginNeedsConsent").map((w) => w.addon))];
    for (const id of ids) {
      const a = installedById.get(id);
      if (locked || !a || a.trust !== "local" || !a.plugin?.sha256 || a.plugin.consentOk) continue;
      const decisions = await askConsent([a], "enable");
      if (!decisions || !decisions[a.id]) continue;
      await runOp(async () => {
        await setPluginConsent(a.id, true, versionName);
        return [];
      });
    }
  }

  function openVerify(ids?: string[]) {
    if (locked) return;
    verifyRequest = { ids };
  }

  async function onVerifyFinished(didChange: boolean, warnings: AddonWarning[]) {
    verifyRequest = null;
    if (didChange) await changed(warnings);
  }

  /** One write: the warnings it returns are shown, an error is localized; the state is read again. */
  async function runOp(action: () => Promise<AddonWarning[]>) {
    if (opBusy) return;
    opBusy = true;
    opError = "";
    orderError = "";
    let warnings: AddonWarning[] = [];
    try {
      warnings = await action();
    } catch (e) {
      console.error("addons:", e);
      opError = errorText(e);
    } finally {
      opBusy = false;
    }
    await changed(warnings);
  }

  function askConsent(addons: InstalledView[], mode: ConsentMode): Promise<Record<string, boolean> | null> {
    return new Promise((resolve) => {
      consentResolve = resolve;
      consentRequest = { addons, mode };
    });
  }

  function onConsent(decisions: Record<string, boolean> | null) {
    consentRequest = null;
    const resolve = consentResolve;
    consentResolve = null;
    resolve?.(decisions);
  }

  /**
   * Before the first appdata\addons.ltx (decision 58/6): until now the engine loaded every folder and its plugin
   * unchecked; the list names them all, and a local plugin then loads only with the consent of the player. One dialog
   * for all of them. false — the player cancelled the operation.
   */
  async function consentGate(): Promise<boolean> {
    const state = overview;
    if (!state || state.listIsList) return true;
    const candidates = consentCandidates(state);
    if (candidates.length === 0) return true;
    const decisions = await askConsent(candidates, "firstList");
    if (!decisions) return false;
    for (const a of candidates.filter((c) => decisions[c.id])) {
      try {
        await setPluginConsent(a.id, true, versionName);
      } catch (e) {
        opError = errorText(e);
        return false;
      }
    }
    return true;
  }

  async function toggleEnabled(a: InstalledView, enabled: boolean, input: HTMLInputElement) {
    if (locked || !(await consentGate())) {
      input.checked = a.enabled;
      return;
    }
    let agree = false;
    if (enabled && a.trust === "local" && a.plugin?.sha256 && !a.plugin.consentOk && overview?.listIsList) {
      const decisions = await askConsent([a], "enable");
      if (!decisions) {
        input.checked = a.enabled;
        return;
      }
      agree = !!decisions[a.id];
    }
    await runOp(async () => {
      if (agree) await setPluginConsent(a.id, true, versionName);
      return setAddonEnabled(a.id, enabled, versionName);
    });
  }

  async function allowPlugin(a: InstalledView) {
    if (locked || !(await consentGate())) return;
    const decisions = await askConsent([a], "enable");
    if (!decisions || !decisions[a.id]) return;
    await runOp(async () => {
      await setPluginConsent(a.id, true, versionName);
      return [];
    });
  }

  async function disable(a: InstalledView) {
    if (locked || !(await consentGate())) return;
    await runOp(() => setAddonEnabled(a.id, false, versionName));
  }

  async function revokePlugin(a: InstalledView) {
    if (locked) return;
    await runOp(async () => {
      await setPluginConsent(a.id, false, versionName);
      return [];
    });
  }

  /** §8.5: an addon placed above what it needs "jumps back" with a hint; the backend checks it again. */
  async function applyOrder(order: string[] | null) {
    if (locked) return;
    orderError = "";
    if (order) {
      const problem = orderProblem(order, installed);
      if (problem) {
        orderError =
          "dep" in problem
            ? $_("app.addons.order.afterDependency", { values: { id: problem.id, dep: problem.dep } })
            : $_("app.addons.order.belowOfficial", { values: { id: problem.id } });
        return;
      }
    }
    if (!(await consentGate())) return;
    await runOp(async () => {
      await setAddonOrder(order, versionName);
      return [];
    });
  }

  function move(id: string, delta: number) {
    const order = [...listedIds];
    const from = order.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= order.length) return;
    [order[from], order[to]] = [order[to], order[from]];
    applyOrder(order);
  }

  // Dragging by the handle with the pointer (HTML5 drag and drop does not reach the page in the Windows webview
  // while the window takes file drops)
  function startDrag(id: string, e: PointerEvent) {
    if (locked) return;
    e.preventDefault();
    dragId = id;
    dropId = id;
    window.addEventListener("pointerup", endDrag, { once: true });
  }

  function endDrag() {
    const [from, to] = [dragId, dropId];
    dragId = null;
    dropId = null;
    if (!from || !to || from === to) return;
    const order = listedIds.filter((id) => id !== from);
    const at = order.indexOf(to);
    order.splice(listedIds.indexOf(from) < listedIds.indexOf(to) ? at + 1 : at, 0, from);
    applyOrder(order);
  }

  /** The card of `id` of `source` (none — the source the installed addon came from, else the first that lists it). */
  function openDetails(id: string, source: string | null = null) {
    detailsSource = source;
    detailsId = id;
  }

  /** The source of an installed addon of a catalog when it is loaded now (its card, its images). */
  function installedSource(a: InstalledView): string | null {
    return a.source === "index" && a.catalog && !a.sourceState ? a.catalog : null;
  }

  function openInstall(request: InstallRequest) {
    if (locked) return;
    installRequest = request;
  }

  async function onInstallFinished(didChange: boolean, warnings: AddonWarning[]) {
    installRequest = null;
    if (didChange) await changed(warnings);
  }

  async function onRemoveFinished(didChange: boolean, warnings: AddonWarning[]) {
    removeTarget = null;
    if (didChange) await changed(warnings);
  }

  async function toggleBeta(value: boolean) {
    try {
      await setAddonOptions({ showBeta: value });
      await load(versionName, false);
    } catch (e) {
      opError = errorText(e);
    }
  }

  function trustLabel(a: InstalledView): string {
    if (a.trust === "first_party") return $_("app.addons.trust.first_party");
    if (a.trust === "index") return $_("app.addons.trust.index");
    if (a.source === "zip") return $_("app.addons.trust.zip");
    if (a.source === "local") return $_("app.addons.trust.copied");
    if (isLinkedFolder(a, installed)) return $_("app.addons.trust.link");
    return $_("app.addons.trust.local");
  }

  function noticeText(w: AddonWarning): string {
    return $_(w.id, { default: w.id });
  }

  function dateText(value: string | null | undefined): string {
    if (!value) return "?";
    const d = new Date(value);
    return isNaN(d.getTime()) ? value : d.toLocaleString();
  }
</script>

<div class="addons_view">
  <h2>{$_("app.addons.title")}</h2>

  <div class="version-row">
    <span class="version-label">{$_("app.addons.version")}</span>
    <select
      class="select version-select"
      disabled={loading || opBusy || versionOptions.length === 0}
      value={versionName}
      onchange={(e) => (versionName = (e.currentTarget as HTMLSelectElement).value)}>
      {#each versionOptions as name}
        <option value={name}>{name}</option>
      {/each}
    </select>
    <Button size="slim" isDisabled={loading || opBusy || !versionName} onclick={refresh}>
      <RefreshCw size={16} style="vertical-align: -3px; margin-right: 6px;" />{$_("app.addons.refresh")}
    </Button>
    <!-- The author mode (11 §9, K8): a view of its own, it needs no install of the game -->
    <Button size="slim" isDisabled={opBusy} onclick={() => currentView.select("addonAuthor")}>{$_("app.addonAuthor.open")}</Button>
    {#if overview}
      <span class="muted small">
        {overview.engineApi ? $_("app.addons.engineApi", { values: { api: overview.engineApi } }) : $_("app.addons.engineApiUnknown")}
      </span>
    {/if}
  </div>

  <div class="tabs">
    <button class="tab" class:active={tab === "catalog"} onclick={() => (tab = "catalog")}>
      {$_("app.addons.tabs.catalog")} ({catalogItems.length})
    </button>
    <button class="tab" class:active={tab === "installed"} onclick={() => (tab = "installed")}>
      {$_("app.addons.tabs.installed")} ({installed.length})
    </button>
    <button class="tab" class:active={tab === "updates"} onclick={() => (tab = "updates")}>
      {$_("app.addons.tabs.updates")}
      {#if updatable.length + stuck.length > 0}<span class="badge">{updatable.length + stuck.length}</span>{/if}
    </button>
    <button class="tab" class:active={tab === "sources"} onclick={() => (tab = "sources")}>
      {$_("app.addons.tabs.sources")}
      {#if troubledSources.length > 0}<span class="badge">{troubledSources.length}</span>{/if}
    </button>
    <button class="tab" class:active={tab === "conflicts"} onclick={() => (tab = "conflicts")}>
      {$_("app.addons.tabs.conflicts")}
      {#if conflicts && conflictsFor === versionName && conflicts.byOrder > 0}<span class="badge">{conflicts.byOrder}</span>{/if}
    </button>
  </div>

  {#if versionOptions.length === 0}
    <p class="error">{$_("app.addons.errors.ADDONS_ERR_NO_VERSION")}</p>
  {/if}

  <Scroll value={400}>
    {#if opError}
      <p class="error">{opError}</p>
    {/if}
    {#if loading && !overview}
      <p class="muted">{$_("app.addons.loading")}</p>
    {/if}

    {#if overview}
      {#if overview.gameTooOld}
        <div class="banner banner-bad">
          <b>{$_("app.addons.gameTooOld.title")}</b>
          <p>{$_("app.addons.gameTooOld.text")}</p>
          <p class="muted small mono">{overview.gameTooOld}</p>
        </div>
      {/if}
      {#if overview.gameRunning}
        <p class="notice">{$_("app.addons.gameRunning")}</p>
      {/if}
      {#if overview.catalogOverride}
        <p class="notice">{$_("app.addons.catalogOverride", { values: { url: overview.catalogOverride } })}</p>
      {/if}
      {#if overview.listDamaged}
        <p class="error">{$_("app.addons.listDamaged")}</p>
      {/if}
      {#if overview.listError}
        <p class="error">{$_("app.addons.listError", { values: { error: overview.listError } })}</p>
      {/if}
      {#if overview.catalogError}
        <p class="notice">{$_("app.addons.catalogError")} {errorText(overview.catalogError)}</p>
      {:else if overview.catalog?.stale}
        <p class="notice">{$_("app.addons.catalogStale", { values: { date: dateText(overview.catalog.fetchedAt) } })}</p>
      {/if}
      {#each troubledSources as src (src.id)}
        <p class="notice small">
          {#if src.error}
            {$_("app.addons.sources.failedNamed", { values: { name: sourceLabel(src, officialName) } })} {errorText(src.error)}
          {:else}
            {$_("app.addons.sources.staleNamed", { values: { name: sourceLabel(src, officialName), date: dateText(src.fetchedAt) } })}
          {/if}
        </p>
      {/each}
      {#if overview.revokedDisabled.length > 0}
        <p class="error">{$_("app.addons.revokedDisabled", { values: { list: overview.revokedDisabled.join(", ") } })}</p>
      {/if}
      {#if notices.length > 0}
        <div class="banner">
          {#each notices as w}
            <p class="small notice">{noticeText(w)} <span class="muted mono">{w.addon} {w.detail}</span></p>
          {/each}
          <button class="link" onclick={() => (notices = [])}>{$_("app.addons.hide")}</button>
        </div>
      {/if}

      {#if tab === "catalog"}
        <div class="toolbar">
          <input class="search" type="search" placeholder={$_("app.addons.search")} bind:value={search} />
          <select class="select" bind:value={typeFilter}>
            <option value="">{$_("app.addons.allTypes")}</option>
            {#each types as type}
              <option value={type}>{$_(`app.addons.types.${type}`, { default: type })}</option>
            {/each}
          </select>
          <select class="select" bind:value={tagFilter}>
            <option value="">{$_("app.addons.allTags")}</option>
            {#each tags as tag}
              <option value={tag}>{tag}</option>
            {/each}
          </select>
          {#if (overview.catalogs?.length ?? 0) > 1}
            <select class="select" bind:value={sourceFilter}>
              <option value="">{$_("app.addons.sources.all")}</option>
              {#each overview.catalogs as c (c.sourceId)}
                <option value={c.sourceId}>{sourceNames.get(c.sourceId) ?? c.name}</option>
              {/each}
            </select>
          {/if}
          <select class="select" bind:value={sort}>
            <option value="stars">{$_("app.addons.sort.stars")}</option>
            <option value="downloads">{$_("app.addons.sort.downloads")}</option>
            <option value="updated">{$_("app.addons.sort.updated")}</option>
            <option value="name">{$_("app.addons.sort.name")}</option>
          </select>
        </div>
        <div class="toolbar">
          <label class="toggle">
            <input type="checkbox" bind:checked={showIncompatible} />
            {$_("app.addons.showIncompatible")}
            {#if !showIncompatible && hiddenIncompatible > 0}
              <span class="muted">({$_("app.addons.hiddenCount", { values: { count: hiddenIncompatible } })})</span>
            {/if}
          </label>
          <label class="toggle">
            <input
              type="checkbox"
              checked={overview.showBeta}
              disabled={loading || opBusy}
              onchange={(e) => toggleBeta((e.currentTarget as HTMLInputElement).checked)} />
            {$_("app.addons.showBeta")}
          </label>
        </div>

        {#if !overview.catalog && !overview.catalogError}
          <p class="muted">{$_("app.addons.noCatalog")}</p>
        {:else if catalogItems.length === 0}
          <p class="muted">{$_("app.addons.emptyCatalog")}</p>
        {/if}
        {#each catalogItems as a (`${a.source}/${a.id}`)}
          {@const mine = installedById.get(a.id)}
          {@const otherSource = !!mine && mine.source === "index" && !a.installedHere}
          <Bg>
            <div class="card">
              <button class="icon-btn" onclick={() => openDetails(a.id, a.source)}>
                <AddonImage id={a.id} rev={a.rev} path={a.icon} placeholder={a.name} {versionName} source={a.source} style="width: 56px; height: 56px; border-radius: 8px;" />
              </button>
              <div class="card-main">
                <div class="head">
                  <button class="name link-plain" onclick={() => openDetails(a.id, a.source)}>{a.name}</button>
                  {#if !a.official}
                    <span class="tag tag-warn" title={$_("app.addons.sources.thirdPartyHint")}>{a.sourceName || a.source}</span>
                  {/if}
                  <span class="tag">{$_(`app.addons.types.${a.typeName}`, { default: a.typeName })}</span>
                  <CompatTag compat={cardCompat(a)} />
                  {#if a.status !== "listed"}
                    <span class="tag tag-bad">{$_(`app.addons.status.${a.status}`, { default: a.status })}</span>
                  {/if}
                  {#if mine && otherSource}
                    <span class="tag tag-muted">
                      {$_("app.addons.sources.installedFrom", { values: { version: mine.version ?? "?", source: sourceNames.get(mine.catalog ?? "") ?? mine.catalog ?? "?" } })}
                    </span>
                  {:else if mine}
                    <span class="tag tag-ok">{$_("app.addons.installedVersion", { values: { version: mine.version ?? "?" } })}</span>
                  {/if}
                  {#if mine?.update && !otherSource}
                    <span class="tag tag-warn">{$_("app.addons.updateAvailable", { values: { version: mine.update } })}</span>
                  {/if}
                </div>
                <p class="small">{a.summary}</p>
                <p class="small muted">
                  {#if a.authors.length > 0}{a.authors.join(", ")} ·{/if}
                  ★ {a.stars ?? 0} · ⬇ {a.downloads ?? 0}
                  {#if a.recommended}· v{a.recommended}{/if}
                  {#if a.tags.length > 0}· {a.tags.join(", ")}{/if}
                </p>
              </div>
              <div class="card-actions">
                <Button size="slim" onclick={() => openDetails(a.id, a.source)}>{$_("app.addons.more")}</Button>
                {#if !mine && a.recommended}
                  <Button size="slim" isDisabled={locked} onclick={() => openInstall({ kind: "install", ids: [a.id], source: a.source })}>{$_("app.addons.install")}</Button>
                {:else if otherSource && a.recommended}
                  <Button size="slim" isDisabled={locked} onclick={() => openInstall({ kind: "install", ids: [a.id], source: a.source, switchSource: true })}>
                    {$_("app.addons.sources.switch")}
                  </Button>
                {:else if mine?.update && mine.source === "index"}
                  <Button size="slim" isDisabled={locked} onclick={() => openInstall({ kind: "update", ids: [a.id] })}>{$_("app.addons.update")}</Button>
                {/if}
              </div>
            </div>
          </Bg>
        {/each}
      {:else if tab === "installed"}
        <div class="toolbar">
          <Button size="slim" isDisabled={locked || listedIds.length < 2} onclick={() => applyOrder(null)}>{$_("app.addons.order.auto")}</Button>
          <Button size="slim" isDisabled={locked || updatable.length === 0} onclick={() => openInstall({ kind: "update", ids: updatable.map((a) => a.id) })}>
            {$_("app.addons.updateAll", { values: { count: updatable.length } })}
          </Button>
        </div>
        <div class="toolbar">
          <Button size="slim" isDisabled={locked} onclick={() => pickLocal("zip")}>{$_("app.addons.local.fromZip")}</Button>
          <Button size="slim" isDisabled={locked} onclick={() => pickLocal("folder")}>{$_("app.addons.local.fromFolder")}</Button>
          <Button size="slim" isDisabled={locked} onclick={() => pickLocal("link")}>{$_("app.addons.local.link")}</Button>
          <Button size="slim" isDisabled={locked || verifiableCount === 0} onclick={() => openVerify()}>{$_("app.addons.verify.all")}</Button>
        </div>
        <p class="muted small">{$_("app.addons.local.hint")}</p>
        <p class="muted small">{$_("app.addons.order.hint")}</p>
        {#if !overview.listIsList}
          <p class="muted small">{$_("app.addons.noList")}</p>
        {/if}
        {#if orderError}
          <p class="error">{orderError}</p>
        {/if}
        {#if installed.length === 0}
          <p class="muted">{$_("app.addons.emptyInstalled")}</p>
        {/if}
        {#each installed as a, i (a.id)}
          {@const inCatalog = availableById.has(a.id)}
          {@const listedPos = listedIds.indexOf(a.id)}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="row"
            class:row-drop={dragId !== null && dropId === a.id && dragId !== a.id}
            class:row-off={!a.enabled}
            onpointerenter={() => dragId && a.listed && (dropId = a.id)}>
            <div class="order">
              {#if a.listed}
                <span class="grip" class:grip-off={locked} onpointerdown={(e) => startDrag(a.id, e)} title={$_("app.addons.order.drag")}>
                  <GripVertical size={16} />
                </span>
                <button class="arrow" disabled={locked || listedPos <= 0} onclick={() => move(a.id, -1)} title={$_("app.addons.order.up")}>
                  <ArrowUp size={14} />
                </button>
                <button class="arrow" disabled={locked || listedPos < 0 || listedPos >= listedIds.length - 1} onclick={() => move(a.id, 1)} title={$_("app.addons.order.down")}>
                  <ArrowDown size={14} />
                </button>
              {/if}
              <span class="pos muted small">{i + 1}</span>
            </div>
            <input
              class="enable"
              type="checkbox"
              checked={a.enabled}
              disabled={locked || a.required}
              title={a.required ? $_("app.addons.requiredHint") : $_("app.addons.enableHint")}
              onchange={(e) => toggleEnabled(a, (e.currentTarget as HTMLInputElement).checked, e.currentTarget as HTMLInputElement)} />
            {#if a.icon}
              <AddonImage id={a.id} rev={a.rev} path={a.icon} placeholder={a.name} {versionName} source={installedSource(a) ?? ""} style="width: 28px; height: 28px; border-radius: 4px;" />
            {/if}
            <div class="row-main">
              <div class="head">
                <b>{a.name}</b>
                <span class="mono muted">{a.id} {a.version ?? ""}</span>
                <span class="tag" class:tag-muted={a.trust === "local"}>{trustLabel(a)}</span>
                {#if a.catalog && a.catalog !== overview.catalog?.sourceId}
                  <span class="tag tag-warn">{sourceNames.get(a.catalog) ?? a.catalog}</span>
                {/if}
                {#if a.sourceState}
                  <span class="tag tag-bad">{$_(`app.addons.sources.state.${a.sourceState}`, { default: a.sourceState })}</span>
                {/if}
                {#if a.typeName}
                  <span class="tag tag-muted">{$_(`app.addons.types.${a.typeName}`, { default: a.typeName })}</span>
                {/if}
                {#if a.pinned}
                  <span class="tag">{$_("app.addons.pinned")}</span>
                {/if}
                {#if a.compat !== "compatible"}
                  <CompatTag compat={a.compat} />
                {/if}
                {#if a.update}
                  <span class="tag tag-warn">{$_("app.addons.updateAvailable", { values: { version: a.update } })}</span>
                {/if}
                {#if a.catalogStatus}
                  <span class="tag tag-bad">{$_(`app.addons.status.${a.catalogStatus}`, { default: a.catalogStatus })}</span>
                {/if}
                {#if a.plugin}
                  {#if !a.plugin.sha256}
                    <span class="tag tag-muted">{$_("app.addons.plugin.noBuild")}</span>
                  {:else if a.trust === "local" && a.plugin.consentOk}
                    <span class="tag tag-ok">{$_("app.addons.plugin.allowed")}</span>
                  {:else if a.trust === "local" && a.plugin.needsConsent}
                    <span class="tag tag-bad">{$_("app.addons.plugin.needsConsent")}</span>
                  {:else if a.trust === "local"}
                    <span class="tag tag-muted">{$_("app.addons.plugin.unchecked")}</span>
                  {:else if a.trust === "index"}
                    <span class="tag tag-muted">{$_("app.addons.plugin.notLoaded")}</span>
                  {/if}
                {/if}
                {#if !a.listed && overview.listIsList}
                  <span class="tag tag-muted">{$_("app.addons.notListed")}</span>
                {/if}
              </div>
              {#if a.sourceState === "moved"}
                <p class="small notice">{$_("app.addons.sources.movedHint")}</p>
              {/if}
              {#if a.catalogStatus === "revoked"}
                <p class="small error">{$_("app.addons.revokedHint")}</p>
              {:else if a.catalogStatus === "blocked"}
                <p class="small notice">{$_("app.addons.blockedHint")}</p>
              {/if}
              {#if a.reportState === "failed"}
                <p class="small error">{$_("app.addons.failed", { values: { reason: a.reportReason ?? "" } })}</p>
              {/if}
              {#if a.error}
                <p class="small error">{$_("app.addons.brokenFolder", { values: { error: a.error } })}</p>
              {/if}
              {#if isLinkedFolder(a, installed)}
                <p class="small muted">{$_("app.addons.linkedFolder", { values: { dir: a.dir } })}</p>
              {:else if a.trust === "local" && !ownsFolder(a)}
                <p class="small muted">{$_("app.addons.localFolder", { values: { dir: a.dir } })}</p>
              {/if}
              {#if a.before.length > 0}
                <p class="small muted">{$_("app.addons.loadsAfter", { values: { list: a.before.join(", ") } })}</p>
              {/if}
            </div>
            <div class="row-actions">
              {#if inCatalog}
                <Button size="slim" onclick={() => openDetails(a.id, installedSource(a))}>{$_("app.addons.more")}</Button>
              {/if}
              {#if a.update && a.source === "index"}
                <Button size="slim" isDisabled={locked} onclick={() => openInstall({ kind: "update", ids: [a.id] })}>{$_("app.addons.update")}</Button>
              {/if}
              {#if a.sourceState === "moved" && a.catalog}
                <!-- Decision 61/1: the source of its id is at another address now — only the player switches to it -->
                <Button
                  size="slim"
                  isDisabled={locked}
                  onclick={() => openInstall({ kind: "install", ids: [a.id], source: a.catalog ?? undefined, switchSource: true })}>
                  {$_("app.addons.sources.switch")}
                </Button>
              {/if}
              {#if a.trust === "local" && a.plugin?.sha256}
                {#if a.plugin.consentOk}
                  <Button size="slim" isDisabled={locked} onclick={() => revokePlugin(a)}>{$_("app.addons.plugin.revoke")}</Button>
                {:else}
                  <Button size="slim" isYellow={true} isDisabled={locked} onclick={() => allowPlugin(a)}>{$_("app.addons.plugin.allow")}</Button>
                {/if}
              {/if}
              {#if ownsFolder(a)}
                <Button size="slim" isDisabled={locked} onclick={() => openVerify([a.id])}>{$_("app.addons.verify.one")}</Button>
              {/if}
              {#if a.trust !== "first_party"}
                <Button size="slim" isRed={true} isDisabled={locked} onclick={() => !locked && (removeTarget = a)}>
                  {ownsFolder(a) ? $_("app.addons.remove.button") : $_("app.addons.remove.unlist")}
                </Button>
              {/if}
            </div>
          </div>
        {/each}
      {:else if tab === "updates"}
        <div class="toolbar">
          <Button size="slim" isDisabled={locked || updatable.length === 0} onclick={() => openInstall({ kind: "update", ids: updatable.map((a) => a.id) })}>
            {$_("app.addons.updateAll", { values: { count: updatable.length } })}
          </Button>
        </div>
        {#if updatable.length === 0}
          <p class="muted">{$_("app.addons.noUpdates")}</p>
        {/if}
        {#each updatable as a (a.id)}
          <Bg>
            <div class="head">
              <b>{a.name}</b>
              <span class="mono">{a.version} → {a.update}</span>
              <CompatTag compat={availableById.get(a.id)?.versions.find((v) => v.v === a.update)?.compat ?? "compatible"} />
              <span class="spacer"></span>
              <Button size="slim" onclick={() => openDetails(a.id, installedSource(a))}>{$_("app.addons.whatsNew")}</Button>
              <Button size="slim" isDisabled={locked} onclick={() => openInstall({ kind: "update", ids: [a.id] })}>{$_("app.addons.update")}</Button>
            </div>
          </Bg>
        {/each}
        {#if stuck.length > 0}
          <h3>{$_("app.addons.stuckTitle")}</h3>
          <p class="muted small">{$_("app.addons.stuckHint")}</p>
          {#each stuck as a (a.id)}
            <Bg>
              <div class="head">
                <b>{a.name}</b>
                <span class="mono muted">{a.id} {a.version ?? ""}</span>
                <CompatTag compat={a.compat} />
                <span class="spacer"></span>
                {#if !a.required}
                  <Button size="slim" isDisabled={locked} onclick={() => disable(a)}>{$_("app.addons.disable")}</Button>
                {/if}
              </div>
            </Bg>
          {/each}
        {/if}
      {:else if tab === "sources"}
        <!-- The sources of addons (§7, §9, K10) -->
        <SourcesPanel
          sources={overview.sources ?? []}
          brokenSources={overview.brokenSources ?? []}
          {versionName}
          busy={loading || opBusy}
          onChanged={() => load(versionName, false, true)} />
      {:else}
        <!-- The conflicts of files of the enabled addons before the start (§8.5, K7) -->
        <div class="toolbar">
          <Button size="slim" isDisabled={conflictsLoading || !versionName} onclick={() => loadConflicts(false)}>
            <RefreshCw size={16} style="vertical-align: -3px; margin-right: 6px;" />{$_("app.addons.conflicts.refresh")}
          </Button>
          <Button
            size="slim"
            isDisabled={conflictsLoading || !versionName || !conflicts?.mergeTool || !!conflicts?.unavailable || !conflicts?.mergeable}
            onclick={() => loadConflicts(true)}>
            {$_("app.addons.conflicts.predict")}
          </Button>
          <Button size="slim" onclick={() => currentView.select("merge")}>{$_("app.addons.conflicts.openMerge")}</Button>
        </div>
        <p class="muted small">{$_("app.addons.conflicts.hint")}</p>
        {#if conflictsError}
          <p class="error">{conflictsError}</p>
        {/if}
        {#if conflictsLoading}
          <p class="muted">{$_("app.addons.conflicts.loading")}</p>
        {/if}
        {#if conflicts}
          {#if conflicts.unavailable}
            <!-- No gw_merge plan: the conflicts are not known (the launcher has no ports of the rules of the engine) -->
            {@const notice = unavailableText(conflicts.unavailableReason, conflicts.unavailableDetail)}
            <p class="notice" title={conflicts.unavailableDetail}>{$_(notice.key, { values: notice.values })}</p>
          {:else}
            <p>
              {$_("app.addons.conflicts.summary", { values: { total: conflicts.total, byOrder: conflicts.byOrder, mergeable: conflicts.mergeable } })}
            </p>
            {#if conflicts.files.length < conflicts.total}
              <p class="muted small">{$_("app.addons.conflicts.cut", { values: { shown: conflicts.files.length, total: conflicts.total } })}</p>
            {/if}
            {#if conflicts.predicted}
              <p class:notice={conflicts.unresolvedAtoms > 0} class:muted={conflicts.unresolvedAtoms === 0} class="small">
                {$_("app.addons.conflicts.predictedSummary", { values: { count: conflicts.unresolvedAtoms } })}
              </p>
            {/if}
          {/if}
          <div class="toolbar">
            {#if conflicts.mergeTool}
              <span class="muted small">{$_("app.addons.conflicts.tool", { values: { path: conflicts.mergeTool } })}</span>
            {/if}
            <button class="link" onclick={() => setMergeTool(true)}>{$_("app.addons.conflicts.chooseTool")}</button>
            <button class="link" onclick={() => setMergeTool(false)}>{$_("app.addons.conflicts.toolBesideEngine")}</button>
          </div>

          {#if conflicts.unavailable}
            <!-- nothing to list -->
          {:else if conflicts.total === 0}
            <p class="muted">{$_("app.addons.conflicts.none")}</p>
          {:else}
            <div class="toolbar">
              <select class="select" bind:value={conflictFilter}>
                <option value="all">{$_("app.addons.conflicts.filter.all")}</option>
                <option value="order">{$_("app.addons.conflicts.filter.order")}</option>
                <option value="merge">{$_("app.addons.conflicts.filter.merge")}</option>
              </select>
              <select class="select" bind:value={conflictSort}>
                <option value="file">{$_("app.addons.conflicts.sort.file")}</option>
                <option value="addons">{$_("app.addons.conflicts.sort.addons")}</option>
                <option value="kind">{$_("app.addons.conflicts.sort.kind")}</option>
              </select>
            </div>
            {#if conflictItems.length === 0}
              <p class="muted">{$_("app.addons.emptyCatalog")}</p>
            {/if}
          {/if}
          {#each conflictItems as f (f.file)}
            {@const m = f.merge}
            {@const atoms = (m?.conflicts.length ?? 0) + (m?.rebaseConflicts.length ?? 0)}
            <div class="row conflict-row" class:conflict-order={byOrderOnly(f)}>
              <div class="row-main">
                <div class="head">
                  <span class="mono file">{f.file}</span>
                  <span class="tag tag-muted">{f.kind}</span>
                  {#if f.mergeable}
                    <span class="tag tag-ok">{$_("app.addons.conflicts.mergeable")}</span>
                  {:else if byOrderOnly(f)}
                    <span class="tag tag-warn">{$_("app.addons.conflicts.byOrderTag")}</span>
                  {/if}
                  {#if f.note}
                    <span class="tag tag-muted">{mergeLabel("notes", f.note)}</span>
                  {/if}
                </div>
                <p class="small">{$_("app.addons.conflicts.addons", { values: { list: f.addons.join(" → ") } })}</p>
                <p class="small" class:muted={f.mergeable}>
                  {f.mergeable
                    ? $_("app.addons.conflicts.winnerMerge", { values: { winner: winnerLabel(f.winner), by: mergeLabel("resolvedBy", f.resolvedBy) } })
                    : $_("app.addons.conflicts.winner", { values: { winner: winnerLabel(f.winner), by: mergeLabel("resolvedBy", f.resolvedBy) } })}
                </p>
                {#if m}
                  {#if m.status === "engine" || m.status === "noBase"}
                    <p class="small muted">{$_(`app.addons.conflicts.merge.${m.status}`)}</p>
                  {:else if m.status === "predicted"}
                    <p class="small" class:notice={m.unresolved > 0 || m.mergeStatus === "fallback"}>
                      {$_("app.addons.conflicts.merge.predicted", {
                        values: { status: mergeLabel("status", m.mergeStatus), merged: m.atomsMerged, unresolved: m.unresolved },
                      })}
                    </p>
                  {:else}
                    <p class="small muted">{$_(`app.addons.conflicts.merge.${m.status}`, { default: m.status })}</p>
                  {/if}
                  {#if m.error}
                    <p class="small muted mono">{m.error}</p>
                  {/if}
                  {#if atoms > 0}
                    <button class="link" onclick={() => (expanded[f.file] = !expanded[f.file])}>
                      {expanded[f.file] ? $_("app.addons.hide") : $_("app.addons.conflicts.showAtoms", { values: { count: atoms } })}
                    </button>
                    {#if expanded[f.file]}
                      {#each m.conflicts as c (c.atom)}
                        <div class="atom" class:atom-open={c.unresolved}>
                          <div class="head">
                            <span class="mono">{c.atom}</span>
                            {#if c.unresolved}<span class="tag tag-bad">{$_("app.merge.unresolved")}</span>{/if}
                          </div>
                          <p class="small">
                            {$_("app.merge.conflictLine", {
                              values: { addons: c.addons.join(", "), winner: winnerLabel(c.winner), by: mergeLabel("resolvedBy", c.resolvedBy) },
                            })}
                            {#if c.lost.length > 0}{$_("app.merge.lost", { values: { list: c.lost.join(", ") } })}{/if}
                          </p>
                        </div>
                      {/each}
                      {#each m.rebaseConflicts as rc}
                        <div class="atom" class:atom-open={rc.unresolved}>
                          <div class="head">
                            <span class="mono">{rc.atom}</span>
                            <span class="muted small">{rc.addon}</span>
                            {#if rc.unresolved}<span class="tag tag-bad">{$_("app.merge.unresolved")}</span>{/if}
                          </div>
                          <p class="small">
                            {$_("app.merge.rebaseLine", {
                              values: { reason: mergeLabel("rebase", rc.reason), winner: winnerLabel(rc.winner), by: mergeLabel("resolvedBy", rc.resolvedBy) },
                            })}
                            {#if rc.note}<span class="muted"> ({rc.note})</span>{/if}
                          </p>
                        </div>
                      {/each}
                      <p class="small muted">{$_("app.addons.conflicts.rulesHint")}</p>
                    {/if}
                  {/if}
                {/if}
              </div>
            </div>
          {/each}
        {/if}
      {/if}
    {/if}
  </Scroll>
</div>

<AddonDetailsDialog
  id={detailsId}
  source={detailsSource}
  {versionName}
  available={detailsId ? ((detailsSource ? availableByKey.get(`${detailsSource}/${detailsId}`) : availableById.get(detailsId)) ?? null) : null}
  installed={detailsId ? (installedById.get(detailsId) ?? null) : null}
  {locked}
  onInstall={(id, version, source, switchSource) => openInstall({ kind: "install", ids: [id], version, source, switchSource })}
  onUpdate={(id) => openInstall({ kind: "update", ids: [id] })}
  onRollback={(id, version) => openInstall({ kind: "rollback", ids: [id], version })}
  onRemove={(a) => !locked && (removeTarget = a)}
  onClose={() => {
    detailsId = null;
    detailsSource = null;
  }} />
<InstallDialog request={installRequest} {versionName} beforeRun={consentGate} onFinished={onInstallFinished} />
<RemoveDialog addon={removeTarget} {versionName} beforeRun={consentGate} onFinished={onRemoveFinished} />
<LocalInstallDialog request={localRequest} {versionName} beforeRun={consentGate} onFinished={onLocalFinished} {onCatalogInstall} />
<VerifyDialog request={verifyRequest} {versionName} beforeRun={consentGate} onFinished={onVerifyFinished} />
<PluginConsentDialog request={consentRequest} onResolve={onConsent} />

<style>
  .addons_view {
    padding: 1.5rem;
    font-family: system-ui, sans-serif;
  }

  h2,
  h3,
  p,
  div,
  label,
  span,
  b {
    color: white;
  }
  h2 {
    margin: 0 0 1rem 0;
  }
  h3 {
    margin: 1.2rem 0 0.4rem 0;
    font-size: 1.05em;
  }
  p {
    margin: 0 0 6px 0;
  }

  .version-row,
  .toolbar,
  .tabs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-bottom: 0.8rem;
    -webkit-app-region: no-drag;
  }
  .version-label {
    opacity: 0.85;
  }
  .select,
  .search {
    -webkit-app-region: no-drag;
    padding: 0.3rem 0.5rem;
    font-size: 0.95rem;
    border: 1px solid #ccc;
    border-radius: 4px;
    background-color: rgba(255, 255, 255, 0.85);
    color: black;
  }
  .version-select {
    min-width: 240px;
  }
  .search {
    min-width: 260px;
    flex: 1;
  }
  .select:disabled {
    opacity: 0.6;
  }

  .tab {
    background: none;
    border: none;
    border-bottom: 2px solid transparent;
    color: white;
    padding: 4px 10px;
    font-size: 1rem;
    cursor: pointer;
    opacity: 0.75;
  }
  .tab.active {
    opacity: 1;
    border-bottom-color: rgba(61, 93, 236, 1);
  }
  .badge {
    margin-left: 6px;
    font-size: 0.8em;
    padding: 0 7px;
    border-radius: 10px;
    background-color: rgba(200, 150, 40, 0.85);
  }

  .banner {
    padding: 8px 12px;
    margin-bottom: 10px;
    border-radius: 6px;
    background-color: rgba(0, 0, 0, 0.35);
    border-left: 3px solid #f5c858;
  }
  .banner-bad {
    border-left-color: #f55858;
    background-color: rgba(120, 30, 30, 0.45);
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }

  .card {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    text-align: left;
  }
  .card-main,
  .row-main {
    flex: 1;
    min-width: 0;
    text-align: left;
  }
  .card-actions,
  .row-actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: stretch;
    text-align: center;
  }
  .row-actions {
    flex-direction: row;
    flex-wrap: wrap;
    justify-content: flex-end;
    max-width: 330px;
  }
  .icon-btn {
    padding: 0;
    border: none;
    background: none;
    cursor: pointer;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 4px;
  }
  .name {
    font-weight: bold;
    font-size: 1.05em;
  }
  .link-plain {
    background: none;
    border: none;
    padding: 0;
    color: white;
    cursor: pointer;
    text-align: left;
  }

  .row {
    -webkit-app-region: no-drag;
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px 12px;
    margin-bottom: 8px;
    border-radius: 6px;
    background-color: rgba(40, 40, 40, 0.6);
    border-top: 2px solid transparent;
  }
  .row-off {
    opacity: 0.75;
  }
  .row-drop {
    border-top-color: rgba(61, 93, 236, 1);
  }
  .order {
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 92px;
  }
  .grip {
    cursor: grab;
    display: flex;
    touch-action: none;
  }
  .grip-off {
    cursor: default;
    opacity: 0.4;
  }
  .arrow {
    background: none;
    border: none;
    color: white;
    cursor: pointer;
    padding: 2px;
    display: flex;
  }
  .arrow:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .pos {
    min-width: 22px;
    text-align: right;
  }
  .enable {
    margin-top: 5px;
    cursor: pointer;
  }

  .tag {
    font-size: 0.8em;
    padding: 1px 8px;
    border-radius: 10px;
    white-space: nowrap;
    background-color: rgba(61, 93, 236, 0.6);
  }
  .tag-muted {
    background-color: rgba(120, 120, 120, 0.5);
  }
  .tag-ok {
    background-color: rgba(60, 150, 90, 0.7);
  }
  .tag-warn {
    background-color: rgba(200, 150, 40, 0.7);
  }
  .tag-bad {
    background-color: rgba(200, 70, 70, 0.75);
  }

  .spacer {
    flex: 1;
  }

  .conflict-row {
    border-left: 3px solid rgba(120, 120, 120, 0.7);
  }
  .conflict-order {
    border-left-color: #f5c858;
  }
  .file {
    font-weight: bold;
  }
  .atom {
    margin-top: 6px;
    padding: 6px 10px;
    border-left: 3px solid rgba(120, 120, 120, 0.7);
    background-color: rgba(0, 0, 0, 0.2);
  }
  .atom-open {
    border-left-color: #f5c858;
  }
  .error {
    color: #f55858;
  }
  .notice {
    color: #f5c858;
  }
  .muted {
    opacity: 0.7;
  }
  .small {
    font-size: 0.88em;
  }
  .mono {
    font-family: monospace;
    font-size: 0.9em;
    word-break: break-all;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: rgba(150, 170, 255, 1);
    cursor: pointer;
    font-size: 0.9em;
  }
</style>
