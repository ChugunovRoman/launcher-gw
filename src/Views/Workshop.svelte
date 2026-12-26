<script lang="ts">
  // "Мастерская" — the author's own addons (plans/addon_workshop/plan.md §7, frame 04): the environment line of step 0,
  // filters, a tile per addon with its status (local / application / repo / release / folder not found), the game
  // installs it is connected to (chips with ×), "template update" chip; tiles "Create" / "Add existing".
  import "../Components/Workshop/workshop.css";
  import { onMount } from "svelte";
  import { _ } from "svelte-i18n";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { Plus, FolderPlus, FolderOpen, Plug, CheckCircle2, AlertTriangle, GitBranch, Github, Folder, Layers, Search, RefreshCw, Hammer, ShieldCheck } from "lucide-svelte";

  import { PageHeader, UiButton, Tabs, Cover, Alert, EmptyState, ProgressBar } from "../ui";
  import StatusChip from "../Components/Workshop/StatusChip.svelte";
  import VersionChips from "../Components/Workshop/VersionChips.svelte";
  import ConnectFlow from "../Components/Workshop/ConnectFlow.svelte";
  import { navigate } from "../store/menu";
  import { selectedVersion } from "../store/upload";
  import { gameStatus } from "../store/main";
  import {
    workshopAddons,
    envCheck,
    remoteStates,
    refreshWorkshop,
    refreshEnv,
    loadRemote,
    remoteOf,
    statusChip,
    needsAction,
    inCatalog,
    workshopImport,
    workshopForget,
    workshopRelocate,
    lostLinks,
    putAddon,
    dropAddon,
    openFolder,
    errorText,
    type WorkshopAddon,
  } from "../lib/workshop";

  type Filter = "all" | "local" | "catalog" | "action";

  let filter = $state<Filter>("all");
  let query = $state("");
  let loading = $state(false);
  let error = $state("");
  let busyPath = $state("");
  let connecting = $state(false);
  let connector = $state<ConnectFlow | null>(null);

  let list = $derived($workshopAddons ?? []);
  let env = $derived($envCheck);
  let envOk = $derived(!!env && env.can_create && env.can_publish);

  function counts(all: WorkshopAddon[]) {
    const remote = $remoteStates;
    return {
      all: all.length,
      local: all.filter((a) => !a.repo && a.mode === "none").length,
      catalog: all.filter((a) => inCatalog(remoteOf(remote, a))).length,
      action: all.filter((a) => needsAction(a, remoteOf(remote, a))).length,
    };
  }
  let n = $derived(counts(list));

  let shown = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const remote = $remoteStates;
    return list.filter((a) => {
      if (q && ![a.id, a.name ?? "", a.path].some((s) => s.toLowerCase().includes(q))) return false;
      if (filter === "local") return !a.repo && a.mode === "none";
      if (filter === "catalog") return inCatalog(remoteOf(remote, a));
      if (filter === "action") return needsAction(a, remoteOf(remote, a));
      return true;
    });
  });

  let tabs = $derived([
    { id: "all", label: $_("ui.workshop.list.filterAll"), badge: n.all },
    { id: "local", label: $_("ui.workshop.list.filterLocal"), badge: n.local },
    { id: "catalog", label: $_("ui.workshop.list.filterCatalog"), badge: n.catalog },
    { id: "action", label: $_("ui.workshop.list.filterAction"), badge: n.action, badgeTone: "amber" as const },
  ]);

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    error = "";
    try {
      const [addons] = await Promise.all([refreshWorkshop(), $envCheck ? Promise.resolve($envCheck) : refreshEnv()]);
      // The catalog side (application, releases) — network, one addon after another, cached for a few minutes
      for (const a of addons) if (a.exists && (a.repo || a.mode === "official")) await loadRemote(a).catch(() => null);
    } catch (e) {
      error = errorText($_, e);
    } finally {
      loading = false;
    }
  }

  function open(a: WorkshopAddon) {
    navigate("workshopAddon", { path: a.path });
  }

  function onKey(e: KeyboardEvent, a: WorkshopAddon) {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      open(a);
    }
  }

  async function addExisting() {
    const picked = await openDialog({ directory: true, multiple: false }).catch(() => null);
    if (typeof picked !== "string" || !picked) return;
    error = "";
    try {
      const added = await workshopImport(picked);
      putAddon(added);
    } catch (e) {
      error = errorText($_, e);
    }
  }

  async function relocate(a: WorkshopAddon) {
    const picked = await openDialog({ directory: true, multiple: false }).catch(() => null);
    if (typeof picked !== "string" || !picked) return;
    busyPath = a.path;
    error = "";
    try {
      const moved = await workshopRelocate(a.path, picked);
      const lost = lostLinks(a, moved);
      if (lost.length) error = $_("ui.workshop.list.relinkLost", { values: { list: lost.join(", ") } });
      putAddon(moved, a.path);
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busyPath = "";
    }
  }

  async function forget(a: WorkshopAddon) {
    busyPath = a.path;
    error = "";
    try {
      await workshopForget(a.path);
      dropAddon(a.path);
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busyPath = "";
    }
  }

  async function reveal(a: WorkshopAddon) {
    try {
      await openFolder(a.path);
    } catch (e) {
      error = errorText($_, e);
    }
  }

  function connectSelected(a: WorkshopAddon) {
    if (!$selectedVersion) {
      navigate("workshopAddon", { path: a.path });
      return;
    }
    void connector?.connect(a, $selectedVersion);
  }
</script>

<div class="ws">
  <PageHeader
    title={$_("ui.workshop.title")}
    subtitle={$_("ui.workshop.list.subtitle", { values: { count: list.length } })}>
    {#snippet actions()}
      <!-- The environment check is a page of its own (the first step of the wizard): a way in without starting an addon -->
      <UiButton icon={ShieldCheck} onclick={() => navigate("workshopNew", { step: 0 })} title={$_("ui.workshop.env.subtitle")}>{$_("ui.workshop.env.pageTitle")}</UiButton>
      <UiButton icon={FolderPlus} onclick={addExisting}>{$_("ui.workshop.list.addExisting")}</UiButton>
      <UiButton variant="primary" icon={Plus} onclick={() => navigate("workshopNew")}>{$_("ui.workshop.list.create")}</UiButton>
    {/snippet}
  </PageHeader>

  {#if env}
    <div class="envstrip" class:warn={!envOk}>
      <span class="lead">
        {#if envOk}<CheckCircle2 size={15} strokeWidth={1.8} />{:else}<AlertTriangle size={15} strokeWidth={1.8} />{/if}
        {envOk ? $_("ui.workshop.list.envOk") : env.can_create ? $_("ui.workshop.list.envNoPublish") : $_("ui.workshop.list.envNoCreate")}
      </span>
      <span class="sepv" aria-hidden="true"></span>
      {#if env.git_version}<span class="it" title={$_("ui.workshop.env.rows.git.title")}><GitBranch size={13} />git {env.git_version}</span>{/if}
      {#if env.login}<span class="it" title={$_("ui.workshop.env.rows.token.title")}><Github size={13} />{env.login}</span>{/if}
      {#if env.root}<span class="it" title={env.root}><Folder size={13} />{env.root}</span>{/if}
      {#if $selectedVersion}<span class="it" title={$selectedVersion}><Layers size={13} />{$selectedVersion}</span>{/if}
      <span class="sp"></span>
      <button class="ui-link small" onclick={() => navigate("workshopNew", { step: 0 })}>{$_("ui.workshop.list.envDetails")}</button>
    </div>
  {/if}

  {#if error}
    <Alert tone="error" text={error} onclose={() => (error = "")} />
  {/if}

  <div class="tool">
    <Tabs items={tabs} bind:value={filter} size="sm" />
    <label class="search">
      <Search size={14} />
      <input class="ui-input" bind:value={query} placeholder={$_("ui.workshop.list.search")} aria-label={$_("ui.workshop.list.search")} />
    </label>
    <span class="sp"></span>
    <UiButton size="sm" variant="ghost" icon={RefreshCw} loading={loading} onclick={load} title={$_("ui.workshop.list.refresh")}>{$_("ui.workshop.list.refresh")}</UiButton>
  </div>

  {#if loading && $workshopAddons === null}
    <ProgressBar value={null} label={$_("ui.common.loading")} />
  {/if}

  {#if $workshopAddons !== null && list.length === 0}
    <EmptyState icon={Hammer} title={$_("ui.workshop.list.emptyTitle")} text={$_("ui.workshop.list.emptyText")} />
  {:else if list.length > 0 && shown.length === 0}
    <EmptyState icon={Search} title={$_("ui.workshop.list.noMatch")} />
  {/if}

  <div class="grid">
    {#each shown as a (a.path)}
      {@const remote = remoteOf($remoteStates, a)}
      {@const chip = statusChip(a, remote)}
      <div
        class="tile"
        class:missing={!a.exists}
        role="link"
        tabindex="0"
        title={a.name ?? a.id}
        onclick={() => open(a)}
        onkeydown={(e) => onKey(e, a)}>
        <div class="cv">
          <Cover src={a.icon} kind="shot" alt={a.name ?? a.id} />
          {#if a.exists && (a.template_update || a.id_mismatch)}
            <div class="chips">
              {#if a.id_mismatch}<span class="chip red">{$_("ui.workshop.status.idMismatch")}</span>{/if}
              {#if a.template_update}<span class="chip amber"><RefreshCw size={11} strokeWidth={2} />{$_("ui.workshop.status.templateUpdate")}</span>{/if}
            </div>
          {/if}
          {#if a.exists}
            <div class="hov">
              <UiButton
                size="sm"
                icon={Plug}
                disabled={connecting || $gameStatus.running || (!!$selectedVersion && a.linked_versions.includes($selectedVersion))}
                title={$gameStatus.running ? $_("app.addons.errors.ADDONS_ERR_GAME_RUNNING") : undefined}
                onclick={(e) => {
                  e.stopPropagation();
                  connectSelected(a);
                }}>{$_("ui.workshop.connect.connect")}</UiButton>
              <UiButton
                size="sm"
                icon={FolderOpen}
                onclick={(e) => {
                  e.stopPropagation();
                  reveal(a);
                }}>{$_("ui.workshop.openFolder")}</UiButton>
              <span class="hint">{$_("ui.workshop.list.openHint")}</span>
            </div>
          {/if}
        </div>
        <div class="tbd">
          <b>{a.name ?? a.id}</b>
          <div class="id">{a.id}</div>
          <div class="sub">{[a.version ? `v${a.version}` : "", a.type ?? ""].filter(Boolean).join(" · ")}</div>
          {#if a.exists}
            <VersionChips versions={a.linked_versions} small disabled={connecting || $gameStatus.running} onremove={(v) => connector?.disconnect(a, v, inCatalog(remote))} />
          {:else}
            <div class="tacts">
              <UiButton
                size="sm"
                loading={busyPath === a.path}
                onclick={(e) => {
                  e.stopPropagation();
                  relocate(a);
                }}>{$_("ui.workshop.list.find")}</UiButton>
              <UiButton
                size="sm"
                variant="ghost"
                disabled={busyPath === a.path}
                onclick={(e) => {
                  e.stopPropagation();
                  forget(a);
                }}>{$_("ui.workshop.list.forget")}</UiButton>
            </div>
            <span class="ui-dim xs ell" title={a.path}>{$_("ui.workshop.list.wasIn", { values: { path: a.path } })}</span>
          {/if}
          <div class="stl"><StatusChip {chip} /></div>
        </div>
      </div>
    {/each}
    <button class="add" onclick={() => navigate("workshopNew")}>
      <span class="plus"><Plus size={22} strokeWidth={1.5} /></span>
      <b>{$_("ui.workshop.list.create")}</b>
      <span class="ui-muted">{$_("ui.workshop.list.createHint")}</span>
    </button>
    <button class="add" onclick={addExisting}>
      <span class="plus"><FolderPlus size={22} strokeWidth={1.5} /></span>
      <b>{$_("ui.workshop.list.addExisting")}</b>
      <span class="ui-muted">{$_("ui.workshop.list.addExistingHint")}</span>
    </button>
  </div>
</div>

<ConnectFlow bind:this={connector} bind:busy={connecting} onerror={(t) => (error = t)} />