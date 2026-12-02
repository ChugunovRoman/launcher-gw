<script lang="ts">
  // "Patches" section: available patches (size, tags, install only `is_next`, save-break warning),
  // install progress (stages, speed, cancel), installed patches (notes, faction settings).
  import { _, locale } from "svelte-i18n";
  import { Download, RefreshCw, X, FileText, SlidersHorizontal, CheckCircle2, Pause } from "lucide-svelte";
  import { Panel, UiButton, Badge, ProgressBar, Alert } from "../../ui";
  import { patchInstallProgress } from "../../store/main";
  import { engineProgress, isVersionBusy } from "../../store/engine";
  import { engineProgressPercent } from "../../lib/engine";
  import { patchChecks, missingPatches, missingSize } from "../../lib/patchCheck";
  import { patchInstallFor, pauseInstallPatch, discardPatchDownload, refreshPatchPartials, pausedNext } from "../../lib/patchInstall";
  import {
    fmtBytes,
    formatInstalledDate,
    installingPatch,
    patchDownloadInfo,
    patchErrors,
    checkPatches,
    requestPatch,
    cancelInstallPatch,
    offerPatchSettings,
    openPatchNotes,
  } from "../../lib/versionActions";
  import { formatDate } from "../../lib/news";

  let { version }: { version: Version } = $props();

  const INSTALLED_LIMIT = 5;

  let name = $derived(version.name);
  let st = $derived($patchChecks.get(name));
  let available = $derived(missingPatches(st));
  let total = $derived(missingSize(st));
  let busy = $derived($isVersionBusy(name));
  let installing = $derived($installingPatch?.version === name ? $installingPatch : $patchInstallFor(name));
  // The install progress of this version (also from the backend when started elsewhere).
  let progress = $derived($patchInstallProgress && $patchInstallProgress.version === name ? $patchInstallProgress : null);
  let showProgress = $derived(!!progress && (!!installing || !["done", "error"].includes(progress.stage)));
  let ep = $derived($engineProgress.get(name));
  let error = $derived($patchErrors.get(name));
  let dlInfo = $derived($patchDownloadInfo);
  let paused = $derived($pausedNext(name));
  $effect(() => {
    void refreshPatchPartials(name);
  });

  // Newest first. Copy before reverse(): the backend order (installed_at asc) is the patch chain base.
  let installedList = $derived([...(version.installed_updates ?? [])].reverse());
  let showAllInstalled = $state(false);
  let installedVisible = $derived(showAllInstalled ? installedList : installedList.slice(0, INSTALLED_LIMIT));

  let checkedAgo = $derived.by(() => {
    if (!st?.checkedAt) return null;
    const min = Math.floor((Date.now() - st.checkedAt) / 60000);
    return min < 1 ? $_("ui.versions.patches.checkedNow") : $_("ui.versions.patches.checkedAgo", { values: { n: min } });
  });

  function stageText(p: PatchInstallProgress): string {
    switch (p.stage) {
      case "download":
        return $_("app.patches.stageDownload");
      case "unpack":
        return $_("app.patches.stageUnpack");
      case "delete":
        return $_("app.patches.stageDelete");
      default:
        return p.stage;
    }
  }
</script>

<div class="head">
  <span class="ui-muted">
    {#if st?.state === "checking"}
      {$_("app.patches.checking")}
    {:else if checkedAgo}
      {checkedAgo}
    {:else}
      {$_("ui.versions.patches.notChecked")}
    {/if}
  </span>
  <button class="ui-link" disabled={st?.state === "checking"} onclick={() => checkPatches(name)}>
    <RefreshCw size={12} />{$_("ui.versions.patches.checkAgain")}
  </button>
  <span class="sp"></span>
  <span class="ui-dim">{$_("ui.versions.patches.orderHint")}</span>
</div>

{#if st?.state === "error"}
  <Alert tone="warn" title={$_("app.patches.checkFailed")} text={st.error}>
    {#snippet actions()}
      <UiButton size="sm" onclick={() => checkPatches(name)}>{$_("ui.common.retry")}</UiButton>
    {/snippet}
  </Alert>
{/if}
{#if error}
  <Alert tone="error" text={error} onclose={() => patchErrors.delItem(name)} />
{/if}

<div class="cols">
  <Panel title={$_("ui.versions.patches.availableN", { values: { n: available.length } })}>
    {#snippet actions()}
      {#if total}<span class="ui-dim small">{$_("ui.versions.patches.total", { values: { size: fmtBytes($_, total) } })}</span>{/if}
    {/snippet}
    {#if !st?.result && st?.state !== "error"}
      <div class="empty ui-muted">{st?.state === "checking" ? $_("app.patches.checking") : $_("ui.versions.patches.notChecked")}</div>
    {:else if available.length === 0}
      <div class="empty ui-ok"><CheckCircle2 size={14} /> {$_("app.patches.upToDate")}</div>
    {:else}
      <div class="list">
        {#each available as patch (patch.name)}
          <div class="row" class:next={patch.is_next}>
            <div class="main">
              <div class="line">
                <b>{patch.name}</b>
                {#if patch.size}<span class="ui-dim">{fmtBytes($_, patch.size)}</span>{/if}
                {#if patch.published_at}
                  <span class="ui-dim" title={$_("ui.versions.patches.publishedAt")}>{formatDate(patch.published_at, $locale)}</span>
                {/if}
              </div>
              {#if patch.updated_fields.length || patch.breaks_saves}
                <div class="tags">
                  {#if patch.updated_fields.length}
                    <Badge tone="blue">{$_("app.factionSettings.patchHasSettings")}</Badge>
                  {/if}
                  {#if patch.breaks_saves}
                    <!-- Warn before the click, not only in the confirm dialog. -->
                    <Badge tone="red">{$_("app.patches.saveBreakBadge")}</Badge>
                  {/if}
                </div>
              {/if}
            </div>
            <button class="ui-link small" onclick={() => openPatchNotes(patch.name, patch.notes)}>{$_("ui.versions.patches.notes")}</button>
            {#if patch.is_next}
              <UiButton
                size="sm"
                variant={patch.breaks_saves ? "outline-danger" : "secondary"}
                icon={Download}
                disabled={busy}
                loading={!!installing}
                onclick={() => requestPatch(name, patch)}>
                {installing ? $_("app.patches.installing") : $_("app.patches.install")}
              </UiButton>
            {:else}
              <span class="ui-dim small nowrap">{$_("app.patches.installNextFirst")}</span>
            {/if}
          </div>
          {#if patch.is_next && showProgress && progress}
            <!-- Install progress of the next patch -->
            <div class="progress">
              {#if progress.stage === "download" && dlInfo}
                {@const d = dlInfo}
                <div class="stage">{$_("app.patches.stageDownload")} — {d.file}</div>
                <div class="ui-dim small">
                  {fmtBytes($_, d.bytes) || "0"} / {fmtBytes($_, d.totalBytes)} · {d.speedValue} {d.sfxValue}
                </div>
                <ProgressBar value={(d.bytes / Math.max(d.totalBytes, 1)) * 100} />
              {:else if progress.stage === "engine"}
                <!-- The patch pins a new engine build: its byte progress comes as engine-download-progress. -->
                <div class="stage">{$_("app.patches.stageEngine", { values: { version: progress.file } })}</div>
                {#if ep}
                  <div class="ui-dim small">
                    {ep.stage === "extract" ? $_("app.engine.stageExtract") : $_("app.engine.stageDownload")}
                    — {ep.file} ({ep.file_index + 1}/{ep.file_count})
                  </div>
                  <ProgressBar value={engineProgressPercent(ep)} />
                {:else}
                  <ProgressBar value={null} />
                {/if}
              {:else}
                <div class="stage">{stageText(progress)}{#if progress.file}{" — "}{progress.file}{/if}</div>
                <ProgressBar value={progress.total_progress} />
              {/if}
              {#if progress.stage === "download"}
                <div class="btns">
                  <UiButton size="sm" variant="ghost" icon={Pause} onclick={() => pauseInstallPatch(name)}>{$_("ui.versions.patches.pause")}</UiButton>
                  <span class="ui-dim small">{$_("ui.versions.patches.pauseHint")}</span>
                </div>
              {:else if progress.stage === "engine"}
                <div><UiButton size="sm" variant="ghost" icon={X} onclick={() => cancelInstallPatch(name)}>{$_("app.patches.cancel")}</UiButton></div>
              {/if}
            </div>
          {:else if patch.is_next && paused && paused.patch === patch.name && !installing}
            <!-- A paused download of this patch: "Install" continues it. -->
            <div class="progress">
              <div class="stage">
                {$_("ui.versions.patches.paused", {
                  values: { done: fmtBytes($_, paused.bytes), total: patch.size ? fmtBytes($_, patch.size) : "?" },
                })}
              </div>
              <ProgressBar value={patch.size ? (paused.bytes / patch.size) * 100 : null} />
              <div class="btns">
                <button class="ui-link small" disabled={busy} onclick={() => discardPatchDownload(name, patch.name)}>
                  {$_("ui.versions.patches.discard")}
                </button>
              </div>
            </div>
          {/if}
        {/each}
      </div>
    {/if}
  </Panel>

  <Panel title={$_("ui.versions.patches.installedN", { values: { n: installedList.length } })}>
    {#if installedList.length === 0}
      <div class="empty ui-muted">{$_("ui.versions.patches.noneInstalled")}</div>
    {:else}
      <div class="list">
        {#each installedVisible as patch (patch.name)}
          <div class="row">
            <div class="main">
              <div class="line">
                <b>{patch.name}</b>
                <span class="ui-dim">{formatInstalledDate(patch.installed_at)}</span>
              </div>
              <div class="links">
                <button class="ui-link small" onclick={() => openPatchNotes(patch.name, patch.notes ?? null)}>
                  <FileText size={12} />{$_("ui.versions.patches.notes")}
                </button>
                <!-- The patch changed faction editor settings: the fragment stays on disk and can be applied any time. -->
                {#if patch.fe_fields.length}
                  <button class="ui-link small" onclick={() => offerPatchSettings(name, patch.name)}>
                    <SlidersHorizontal size={12} />{$_("ui.versions.patches.applySettings")}
                  </button>
                  {#if patch.fe_applied_at}
                    <span class="ui-dim small">{$_("app.factionSettings.patchAlreadyApplied")}</span>
                  {/if}
                {/if}
              </div>
            </div>
          </div>
        {/each}
        {#if installedList.length > INSTALLED_LIMIT}
          <button class="ui-link small more" onclick={() => (showAllInstalled = !showAllInstalled)}>
            {showAllInstalled ? $_("ui.common.hide") : $_("ui.versions.patches.showAll", { values: { n: installedList.length } })}
          </button>
        {/if}
      </div>
    {/if}
  </Panel>
</div>

<style>
  .head {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    font-size: var(--fs-sm);
    margin-bottom: 12px;
  }
  .head .ui-link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .sp {
    flex: 1;
  }
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
    gap: 16px;
    align-items: start;
    margin-top: 12px;
  }
  .list {
    display: flex;
    flex-direction: column;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 0;
    border-top: 1px solid var(--c-line-soft);
  }
  .row:first-child {
    border-top: none;
    padding-top: 2px;
  }
  .row.next b {
    color: var(--c-amber-hi);
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
  }
  .line b {
    font-weight: 600;
  }
  .line span {
    font-size: var(--fs-sm);
  }
  .tags,
  .links {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 12px;
    align-items: center;
  }
  .tags {
    gap: 6px;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .ui-link.small {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }
  .nowrap {
    white-space: nowrap;
  }
  .more {
    align-self: flex-start;
    margin-top: 6px;
  }
  .empty {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-sm);
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px 10px;
    margin-bottom: 4px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--c-line-soft);
  }
  .stage {
    font-size: var(--fs-sm);
    color: var(--c-text);
  }
  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
  .btns {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
</style>
