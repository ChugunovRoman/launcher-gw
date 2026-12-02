<script lang="ts">
  import { _ } from "svelte-i18n";
  import { onMount } from "svelte";
  import { get } from "svelte/store";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import { Upload, Download, Save, RotateCcw, Pencil, Trash2, FileInput, Check } from "lucide-svelte";

  import FactionSummary from "../Components/FactionSummary.svelte";
  import { UiButton, EmptyState } from "../ui";
  import { SettingsPage, Section, ProfileBar, Callout, VersionContext, type BarAction } from "../ui/settings";

  import { localVersions, appConfig } from "../store/main";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { FACTION_DEFAULT_VERSION_NAME } from "../consts";
  import {
    factionProfiles,
    factionVersionName,
    factionSelectedId,
    factionBusy,
    factionOpError,
    showDlgFactionMeta,
    factionMetaMode,
    showDlgFactionRename,
    factionRenameTarget,
    showDlgFactionDelete,
    factionDeleteTarget,
    showDlgFactionApplyConfirm,
    factionApplyContext,
    showDlgFactionGameRunning,
    factionResult,
    showDlgFactionResult,
  } from "../store/factionSettings";
  import {
    loadFactionProfiles,
    isFactionGameRunning,
    inspectFactionBundle,
    inspectFactionProfile,
    importFactionProfile,
    exportFactionProfile,
    factionErrorKey,
    factionMessageDetail,
    factionBundleFileName,
    setFactionVersion,
  } from "../lib/factionSettings";

  let selected = $derived($factionProfiles.find((p) => p.id === $factionSelectedId));
  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));

  onMount(async () => {
    try {
      await loadFactionProfiles();
    } catch (e) {
      showError(e);
    }
  });

  // The version list arrives asynchronously (bootstrap fetches it), so the
  // preselection runs whenever it changes rather than once on mount. The
  // current pick is read with `get` so writing it back does not re-trigger
  // this effect.
  $effect(() => {
    const names = [...$localVersions.values()].map((v) => v.name);
    const saved = $appConfig?.faction_settings_version;
    if (names.length === 0 || get(factionVersionName)) return;

    const dev = names.find((n) => n.toLowerCase() === FACTION_DEFAULT_VERSION_NAME.toLowerCase());
    // Preference order: the version saved for this screen, the dev build, the
    // version selected for launching, then whatever is installed.
    const resolved = (saved && names.find((n) => n === saved)) || dev || names.find((n) => n === get(launchVersion)) || names[0];

    factionVersionName.set(resolved);
  });

  async function handleVersionChange(name: string) {
    $factionOpError = "";
    $factionVersionName = name;
    $factionSelectedId = undefined;
    try {
      await setFactionVersion(name);
    } catch (e) {
      showError(e);
    }
  }

  function showError(e: unknown) {
    console.error("faction settings:", e);
    $factionOpError = `${$_(factionErrorKey(e))} ${factionMessageDetail(String(e))}`.trim();
  }

  function selectProfile(id: string) {
    $factionSelectedId = id;
  }

  /** `true` when it is safe to proceed; otherwise the "close the game first"
   * dialog is shown. */
  async function guardGameRunning(): Promise<boolean> {
    if (await isFactionGameRunning()) {
      $showDlgFactionGameRunning = true;
      return false;
    }
    return true;
  }

  function openSaveAsDialog() {
    $factionOpError = "";
    $factionMetaMode = "save";
    $showDlgFactionMeta = true;
  }

  function openExportCurrentDialog() {
    $factionOpError = "";
    $factionMetaMode = "exportCurrent";
    $showDlgFactionMeta = true;
  }

  async function handleResetDefault() {
    if ($factionBusy) return;
    $factionOpError = "";
    $factionBusy = true;
    try {
      if (!(await guardGameRunning())) return;
      $factionApplyContext = { kind: "resetDefault" };
      $showDlgFactionApplyConfirm = true;
    } catch (e) {
      showError(e);
    } finally {
      $factionBusy = false;
    }
  }

  async function handleApplyProfile(id: string) {
    if ($factionBusy) return;
    $factionOpError = "";
    $factionBusy = true;
    try {
      if (!(await guardGameRunning())) return;
      // Re-inspect against the local install so the confirm dialog can warn
      // about factions this mod version does not know.
      const inspected = await inspectFactionProfile(id);
      $factionApplyContext = { kind: "applyProfile", id, manifest: inspected.manifest, warnings: inspected.warnings };
      $showDlgFactionApplyConfirm = true;
    } catch (e) {
      showError(e);
    } finally {
      $factionBusy = false;
    }
  }

  async function handleImportFile() {
    if ($factionBusy) return;
    $factionOpError = "";
    const path = await open({ multiple: false, filters: [{ name: "Faction editor settings", extensions: ["gwfe"] }] });
    if (!path || Array.isArray(path)) return;

    $factionBusy = true;
    try {
      if (!(await guardGameRunning())) return;
      const inspected = await inspectFactionBundle(path);
      $factionApplyContext = { kind: "importFile", path, manifest: inspected.manifest, warnings: inspected.warnings };
      $showDlgFactionApplyConfirm = true;
    } catch (e) {
      showError(e);
    } finally {
      $factionBusy = false;
    }
  }

  async function handleImportProfile() {
    if ($factionBusy) return;
    $factionOpError = "";
    const path = await open({ multiple: false, filters: [{ name: "Faction editor settings", extensions: ["gwfe"] }] });
    if (!path || Array.isArray(path)) return;

    $factionBusy = true;
    try {
      const item = await importFactionProfile(path);
      await loadFactionProfiles();
      $factionSelectedId = item.id;
    } catch (e) {
      showError(e);
    } finally {
      $factionBusy = false;
    }
  }

  async function handleExportProfile(id: string, name: string) {
    if ($factionBusy) return;
    $factionOpError = "";
    const destPath = await save({
      filters: [{ name: "Faction editor settings", extensions: ["gwfe"] }],
      defaultPath: factionBundleFileName(name),
    });
    if (!destPath) return;

    $factionBusy = true;
    try {
      await exportFactionProfile(id, destPath);
      $factionResult = { ok: true, message: $_("app.factionSettings.exportSaved"), detail: destPath, warnings: [], backupPath: null };
      $showDlgFactionResult = true;
    } catch (e) {
      showError(e);
    } finally {
      $factionBusy = false;
    }
  }

  function handleRenameProfile(id: string, name: string, description: string) {
    $factionOpError = "";
    $factionRenameTarget = { id, name, description };
    $showDlgFactionRename = true;
  }

  function handleDeleteProfile(id: string, name: string) {
    $factionOpError = "";
    $factionDeleteTarget = { id, name };
    $showDlgFactionDelete = true;
  }

  let noVersion = $derived(versionOptions.length === 0);
  let barActions = $derived<BarAction[]>([
    { id: "saveAs", label: $_("app.factionSettings.saveCurrentAs"), icon: Save, onclick: openSaveAsDialog, disabled: noVersion },
    { id: "exportCurrent", label: $_("ui.service.fe.exportCurrent"), icon: Download, onclick: openExportCurrentDialog, disabled: noVersion },
    { id: "importApply", label: $_("ui.service.fe.importAndApply"), icon: Upload, onclick: handleImportFile, disabled: noVersion },
    { id: "reset", label: $_("app.factionSettings.resetDefault"), icon: RotateCcw, onclick: handleResetDefault, danger: true, disabled: noVersion },
  ]);

  const shortDate = (iso: string | undefined | null) => (iso ? new Date(iso).toLocaleDateString() : "—");
</script>

<SettingsPage
  over={$_("ui.service.over.setup")}
  title={$_("ui.nav.factionSettings")}
  subtitle={$_("ui.service.fe.subtitle")}
  saveMode="immediate"
  colWidth={1180}
  saveTitle={$_("ui.service.fe.saveTitle")}
  saveText={$_("ui.service.fe.saveText")}>
  {#snippet actions()}
    <VersionContext value={$factionVersionName} options={versionOptions} busy={$factionBusy} onchange={handleVersionChange} />
  {/snippet}

  {#snippet bar()}
    <ProfileBar caption={$_("ui.service.fe.current")} actions={barActions} busy={$factionBusy} />
  {/snippet}

  {#if noVersion}
    <Callout tone="error" text={$_("app.factionSettings.errors.FE_ERR_NO_VERSION")} />
  {/if}
  {#if $factionOpError}
    <Callout tone="error" text={$factionOpError} onclose={() => ($factionOpError = "")} />
  {/if}

  <div class="cols">
    <Section id="profiles" title={$_("ui.service.fe.saved")} count={$factionProfiles.length} filterable={false} flush>
      {#snippet actions()}
        <UiButton size="sm" icon={FileInput} disabled={$factionBusy} onclick={handleImportProfile}>{$_("ui.service.fe.importToList")}</UiButton>
      {/snippet}
      {#if $factionProfiles.length === 0}
        <EmptyState title={$_("ui.service.fe.noProfilesTitle")} text={$_("app.factionSettings.noProfiles")}>
          <UiButton size="sm" icon={Save} disabled={$factionBusy || noVersion} onclick={openSaveAsDialog}>{$_("app.factionSettings.saveCurrentAs")}</UiButton>
          <UiButton size="sm" icon={FileInput} disabled={$factionBusy} onclick={handleImportProfile}>{$_("ui.service.fe.importToList")}</UiButton>
        </EmptyState>
      {:else}
        <div class="tbl" role="listbox">
          <div class="th">
            <span>{$_("app.factionSettings.name")}</span>
            <span>{$_("app.factionSettings.author")}</span>
            <span>{$_("app.factionSettings.createdAt")}</span>
          </div>
          {#each $factionProfiles as item (item.id)}
            <button class="tr" class:sel={$factionSelectedId === item.id} role="option" aria-selected={$factionSelectedId === item.id} onclick={() => selectProfile(item.id)}>
              <span class="nm">
                <b>{item.manifest.name}</b>
                {#if item.manifest.description}<small>{item.manifest.description}</small>{/if}
              </span>
              <span class="au">{item.manifest.author || "—"}</span>
              <span class="dt">{shortDate(item.manifest.created_at)}</span>
            </button>
          {/each}
        </div>
      {/if}
      <p class="foot">{$_("ui.service.fe.patchHint")}</p>
    </Section>

    <Section id="profile" title={$_("ui.service.fe.profile")} filterable={false}>
      {#if selected}
        <div class="card">
          <h2>{selected.manifest.name}</h2>
          <p class="meta">
            {$_("app.factionSettings.author")}: {selected.manifest.author || "—"}
            {#if selected.manifest.created_at}· {$_("app.factionSettings.createdAt").toLowerCase()} {new Date(selected.manifest.created_at).toLocaleString()}{/if}
          </p>
          {#if selected.manifest.description}
            <p class="desc">{selected.manifest.description}</p>
          {/if}
          <FactionSummary manifest={selected.manifest} meta={false} />
          <p class="note">{$_("ui.service.fe.applyNote")}</p>
          <div class="acts">
            <UiButton size="sm" variant="primary" icon={Check} loading={$factionBusy} onclick={() => handleApplyProfile(selected!.id)}>{$_("app.factionSettings.apply")}</UiButton>
            <UiButton size="sm" icon={Download} disabled={$factionBusy} onclick={() => handleExportProfile(selected!.id, selected!.manifest.name)}>{$_("app.btn.export")}</UiButton>
            <UiButton
              size="sm"
              icon={Pencil}
              disabled={$factionBusy}
              onclick={() => handleRenameProfile(selected!.id, selected!.manifest.name, selected!.manifest.description)}>{$_("app.factionSettings.editMeta")}</UiButton>
            <span class="sp"></span>
            <UiButton size="sm" variant="outline-danger" icon={Trash2} disabled={$factionBusy} onclick={() => handleDeleteProfile(selected!.id, selected!.manifest.name)}
              >{$_("app.factionSettings.delete")}</UiButton>
          </div>
        </div>
      {:else}
        <p class="empty">{$_("app.factionSettings.selectProfile")}</p>
      {/if}
    </Section>
  </div>
</SettingsPage>

<style>
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr);
    gap: 12px;
    align-items: start;
  }
  @container (max-width: 900px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .tbl {
    display: flex;
    flex-direction: column;
  }
  .th,
  .tr {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 120px 96px;
    gap: 10px;
    align-items: center;
    padding: 6px 12px;
  }
  .th {
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--c-text-3);
    border-bottom: 1px solid var(--c-line);
  }
  .tr {
    position: relative;
    min-height: 46px;
    background: none;
    border: none;
    border-bottom: 1px solid var(--c-line-soft);
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .tr:hover {
    background: var(--c-hover);
  }
  .tr.sel {
    background: var(--c-active-row);
  }
  .tr.sel::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--c-amber);
  }
  .nm {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .nm b {
    font-weight: 600;
    color: var(--c-text);
    overflow-wrap: anywhere;
  }
  .nm small {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .au {
    color: var(--c-text-2);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .dt {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .foot {
    margin: 0;
    padding: 10px 12px;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .card h2 {
    margin: 6px 0 4px;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-xl);
    letter-spacing: 0.02em;
    color: var(--c-text);
    overflow-wrap: anywhere;
  }
  .meta {
    margin: 0 0 8px;
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .desc {
    margin: 0;
    color: var(--c-text-2);
  }
  .note {
    margin: 4px 0 12px;
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding-bottom: 6px;
  }
  .sp {
    flex: 1;
  }
  .empty {
    color: var(--c-text-3);
    padding: 24px 0;
    text-align: center;
  }
</style>
