<script lang="ts">
  // The page of a workshop addon (plans/addon_workshop/plan.md §8, frames 05–13). Route: workshopAddon {path, tab?}.
  // The header is shared by the tabs Overview / Card / Manifest / Check / Repository / Publish; a tab opened once stays
  // mounted (hidden) so unsaved edits survive a switch. "More": open in editor, update template files, remove from the
  // workshop, delete the folder (disconnects from every install first; asks again when there are unpushed commits).
  import "../Components/Workshop/workshop.css";
  import { onMount, untrack } from "svelte";
  import { _ } from "svelte-i18n";
  import { Hammer, FolderSearch, Unlink } from "lucide-svelte";
  import { PageHeader, Tabs, Alert, EmptyState, UiButton, ProgressBar } from "../ui";
  import ConfirmBox from "../Components/Dev/ConfirmBox.svelte";
  import AddonHero from "../Components/Workshop/AddonHero.svelte";
  import ConnectFlow from "../Components/Workshop/ConnectFlow.svelte";
  import OverviewTab from "../Components/Workshop/OverviewTab.svelte";
  import CardTab from "../Components/Workshop/CardTab.svelte";
  import ManifestTab from "../Components/Workshop/ManifestTab.svelte";
  import CheckTab from "../Components/Workshop/CheckTab.svelte";
  import RepoTab from "../Components/Workshop/RepoTab.svelte";
  import PublishTab from "../Components/Workshop/PublishTab.svelte";
  import TemplateDialog from "../Components/Workshop/TemplateDialog.svelte";
  import { routeParams, openSection, setRouteParams } from "../store/menu";
  import { selectedVersion } from "../store/upload";
  import { chooseVersion, launchApp } from "../lib/launch";
  import { authorCheck, type FolderCheck } from "../lib/addonAuthor";
  import {
    workshopAddons,
    remoteStates,
    refreshWorkshop,
    refreshEnv,
    envCheck,
    loadRemote,
    remoteOf,
    inCatalog,
    samePath,
    workshopReadManifest,
    workshopForget,
    workshopDelete,
    workshopRelocate,
    putAddon,
    lostLinks,
    workshopNotice,
    dropAddon,
    openFolder,
    openInEditor,
    errorText,
    errorCode,
    type Manifest,
  } from "../lib/workshop";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";

  const TABS = ["overview", "card", "manifest", "check", "repo", "publish"] as const;
  type Tab = (typeof TABS)[number];

  let path = $derived(String($routeParams.path ?? ""));
  let tab = $state<Tab>(untrack(() => (TABS.includes($routeParams.tab) ? $routeParams.tab : "overview")));
  let visited = $state<Set<Tab>>(new Set([untrack(() => tab)]));
  let loading = $state(false);
  let error = $state("");
  let check = $state<FolderCheck | null>(null);
  let checkedAt = $state<string | null>(null);
  let checkBusy = $state(false);
  let checkId = 0;
  let manifestReadId = 0;
  let manifest = $state<Manifest | null>(null);
  let publisher = $state<PublishTab | null>(null);
  let repoRevision = $state(0);
  let pulling = $state(false);
  let notice = $state("");
  let cardDirty = $state(false);
  let manifestDirty = $state(false);
  let connecting = $state(false);
  let connector = $state<ConnectFlow | null>(null);
  let templateOpen = $state(false);
  let confirm = $state<"" | "forget" | "delete" | "deleteForce">("");
  let actionBusy = $state(false);

  let addon = $derived($workshopAddons?.find((a) => samePath(a.path) === samePath(path)) ?? null);
  let remote = $derived(addon ? remoteOf($remoteStates, addon) : null);
  let warnings = $derived(check?.findings.filter((f) => f.level === "warning").length ?? 0);

  let tabs = $derived(
    TABS.map((id) => ({
      id,
      label: $_(`ui.workshop.tabs.${id}`),
      badge:
        id === "check"
          ? check
            ? check.errors || warnings || null
            : null
          : id === "card"
            ? cardDirty
              ? "•"
              : null
            : id === "manifest"
              ? manifestDirty
                ? "•"
                : null
              : id === "repo" && addon?.repo && addon.git && (addon.git.dirty > 0 || addon.git.ahead > 0)
                ? addon.git.dirty + addon.git.ahead
                : null,
      badgeTone: (id === "check" && check && check.errors > 0 ? "red" : "amber") as "red" | "amber",
    })),
  );

  onMount(async () => {
    if ($workshopNotice) {
      notice = $workshopNotice;
      workshopNotice.set("");
    }
    loading = true;
    try {
      if (!$workshopAddons) await refreshWorkshop();
      if (!$envCheck) void refreshEnv().catch(() => null);
    } catch (e) {
      error = errorText($_, e);
    } finally {
      loading = false;
    }
    const a = addon;
    if (!a || !a.exists) return;
    void readManifest(a.path);
    void loadRemote(a).catch(() => null);
    void runCheck();
  });

  function pick(id: string) {
    const t = id as Tab;
    if (pulling && (t === "card" || t === "manifest" || t === "publish")) return;
    tab = t;
    if (!visited.has(t)) visited = new Set([...visited, t]);
  }

  async function readManifest(folder: string) {
    const id = ++manifestReadId;
    const result = await workshopReadManifest(folder).catch(() => null);
    if (id === manifestReadId) manifest = result;
  }

  function saved(m?: Manifest) {
    if (m) {
      manifestReadId++;
      manifest = m;
    }
    publisher?.filesChanged(!!m);
    repoRevision++;
    void refreshWorkshop().catch(() => null);
    void runCheck();
  }

  function pulled() {
    // Pull is allowed only with clean editors. Reload both from disk when next opened.
    visited = new Set([...visited].filter((t) => t !== "card" && t !== "manifest"));
    manifest = null;
    publisher?.filesChanged(true);
    void readManifest(path);
    void runCheck();
  }

  function checked(result: FolderCheck) {
    checkId++;
    check = result;
    checkedAt = new Date().toISOString();
    checkBusy = false;
  }

  async function runCheck() {
    const a = addon;
    if (!a) return;
    const id = ++checkId;
    check = null;
    checkBusy = true;
    try {
      const result = await authorCheck(a.path, "", a.repo ?? "");
      if (id === checkId) checked(result);
    } catch (e) {
      if (id === checkId) error = errorText($_, e);
    } finally {
      if (id === checkId) checkBusy = false;
    }
  }

  async function guard(fn: () => Promise<void>) {
    error = "";
    try {
      await fn();
    } catch (e) {
      error = errorText($_, e);
    }
  }

  async function play() {
    const a = addon;
    if (!a || a.linked_versions.length === 0) return;
    const v = a.linked_versions.includes($selectedVersion ?? "") ? $selectedVersion! : a.linked_versions[0];
    await guard(async () => {
      if (v !== $selectedVersion) await chooseVersion(v);
      await launchApp();
    });
  }

  async function relocate() {
    const a = addon;
    if (!a) return;
    const picked = await openDialog({ directory: true, multiple: false }).catch(() => null);
    if (typeof picked !== "string" || !picked) return;
    await guard(async () => {
      const moved = await workshopRelocate(a.path, picked);
      const lost = lostLinks(a, moved);
      if (lost.length) workshopNotice.set($_("ui.workshop.list.relinkLost", { values: { list: lost.join(", ") } }));
      putAddon(moved, a.path);
      setRouteParams({ path: moved.path, tab });
    });
  }

  async function forget() {
    const a = addon;
    confirm = "";
    if (!a) return;
    actionBusy = true;
    await guard(async () => {
      await workshopForget(a.path);
      dropAddon(a.path);
      openSection("workshop");
    });
    actionBusy = false;
  }

  async function remove(force: boolean) {
    const a = addon;
    confirm = "";
    if (!a) return;
    actionBusy = true;
    try {
      await workshopDelete(a.path, force);
      dropAddon(a.path);
      openSection("workshop");
    } catch (e) {
      if (!force && errorCode(e) === "WORKSHOP_ERR_UNPUSHED") confirm = "deleteForce";
      else error = errorText($_, e);
    } finally {
      actionBusy = false;
    }
  }
</script>

<div class="ws">
  <PageHeader back crumbs={[{ label: $_("ui.workshop.title"), onclick: () => openSection("workshop") }, { label: addon?.name ?? addon?.id ?? path }]} title="" />

  {#if error}
    <Alert tone="error" text={error} onclose={() => (error = "")} />
  {/if}
  {#if notice}
    <Alert tone="warn" text={notice} onclose={() => (notice = "")} />
  {/if}

  {#if !addon}
    {#if loading}
      <ProgressBar value={null} label={$_("ui.common.loading")} />
    {:else}
      <EmptyState icon={Hammer} title={$_("ui.workshop.addon.notFound")} text={path}>
        <UiButton onclick={() => openSection("workshop")}>{$_("ui.workshop.done.toList")}</UiButton>
      </EmptyState>
    {/if}
  {:else}
    <AddonHero
      {addon}
      {remote}
      {manifest}
      busy={connecting}
      onopenfolder={() => guard(() => openFolder(addon!.path))}
      onconnect={(v) => connector?.connect(addon!, v)}
      oneditor={() => guard(() => openInEditor(addon!.path))}
      ontemplate={() => (templateOpen = true)}
      onforget={() => (confirm = "forget")}
      ondelete={() => (confirm = "delete")}
      onplay={play} />

    {#if !addon.exists}
      <Alert tone="warn" title={$_("ui.workshop.addon.missingTitle")} text={$_("ui.workshop.addon.missingText", { values: { path: addon.path } })}>
        {#snippet actions()}
          <UiButton size="sm" icon={FolderSearch} onclick={relocate}>{$_("ui.workshop.list.find")}</UiButton>
          <UiButton size="sm" variant="ghost" icon={Unlink} onclick={() => (confirm = "forget")}>{$_("ui.workshop.addon.forget")}</UiButton>
        {/snippet}
      </Alert>
    {:else}
      {#if addon.id_mismatch}
        <Alert tone="warn" title={$_("ui.workshop.addon.idMismatchTitle")} text={$_("ui.workshop.addon.idMismatchText", { values: { id: addon.id } })} />
      {/if}

      <Tabs items={tabs} value={tab} onchange={pick} />

      {#if visited.has("overview")}
        <div hidden={tab !== "overview"} class="tabp">
          <OverviewTab
            {addon}
            {remote}
            {check}
            {connecting}
            ontab={pick}
            onconnect={(v) => connector?.connect(addon!, v)}
            ondisconnect={(v) => connector?.disconnect(addon!, v, inCatalog(remote))} />
        </div>
      {/if}
      {#if visited.has("card")}
        <div hidden={tab !== "card"} class="tabp"><CardTab {addon} active={tab === "card"} bind:dirty={cardDirty} onsaved={() => saved()} /></div>
      {/if}
      {#if visited.has("manifest")}
        <div hidden={tab !== "manifest"} class="tabp">
          <ManifestTab
            {addon}
            external={manifest}
            active={tab === "manifest"}
            bind:dirty={manifestDirty}
            onsaved={saved} />
        </div>
      {/if}
      {#if visited.has("check")}
        <div hidden={tab !== "check"} class="tabp"><CheckTab {check} {checkedAt} busy={checkBusy} path={addon.path} onrecheck={runCheck} ontab={pick} /></div>
      {/if}
      {#if visited.has("repo")}
        <div hidden={tab !== "repo"} class="tabp">
          <RepoTab {addon} active={tab === "repo"} editsDirty={cardDirty || manifestDirty} {repoRevision} bind:pulling onpulled={pulled} />
        </div>
      {/if}
      {#if visited.has("publish")}
        <div hidden={tab !== "publish"} class="tabp">
          <PublishTab
            bind:this={publisher}
            {addon}
            {manifest}
            {check}
            {checkBusy}
            onchecked={checked}
            onrecheck={runCheck}
            ontab={pick}
            onmanifest={saved} />
        </div>
      {/if}
    {/if}
  {/if}
</div>

{#if addon && templateOpen}
  <TemplateDialog {addon} onclose={() => (templateOpen = false)} />
{/if}

{#if addon && confirm === "forget"}
  <ConfirmBox
    title={$_("ui.workshop.addon.forgetTitle")}
    text={$_("ui.workshop.addon.forgetText", { values: { path: addon.path } })}
    confirmLabel={$_("ui.workshop.addon.forget")}
    onconfirm={forget}
    oncancel={() => (confirm = "")} />
{:else if addon && (confirm === "delete" || confirm === "deleteForce")}
  <ConfirmBox
    title={$_(confirm === "deleteForce" ? "ui.workshop.addon.deleteUnpushedTitle" : "ui.workshop.addon.deleteTitle")}
    text={$_(confirm === "deleteForce" ? "ui.workshop.addon.deleteUnpushedText" : "ui.workshop.addon.deleteText", { values: { path: addon.path } })}
    items={confirm === "delete" ? addon.linked_versions.map((v) => $_("ui.workshop.addon.willDisconnect", { values: { version: v } })) : []}
    confirmLabel={$_("ui.workshop.addon.delete")}
    danger
    onconfirm={() => remove(confirm === "deleteForce")}
    oncancel={() => (confirm = "")} />
{/if}

<ConnectFlow bind:this={connector} bind:busy={connecting} onerror={(t) => (error = t)} />

<style>
  .tabp {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }
  .tabp[hidden] {
    display: none;
  }
</style>
