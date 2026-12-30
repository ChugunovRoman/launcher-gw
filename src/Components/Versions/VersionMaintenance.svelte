<script lang="ts">
  // "Maintenance" section: integrity check (report, repair files, repair engine),
  // folders (game, logs, crash reports), move with progress, delete.
  import { _ } from "svelte-i18n";
  import { ShieldCheck, Wrench, FolderOpen, FileText, Bug, MoveRight, Trash2, CheckCircle2 } from "lucide-svelte";
  import { Panel, UiButton, ProgressBar, Alert } from "../../ui";
  import { appConfig, moveProgress, removeVersion, removeVersionInProcess, gameStatus } from "../../store/main";
  import { isVersionBusy, engineOps } from "../../store/engine";
  import {
    fmtBytes,
    shortPath,
    verifying,
    verifyProgress,
    verifyReports,
    verifyErrors,
    repairing,
    repairProgress,
    versionActionErrors,
    verifyIntegrity,
    repairFiles,
    cancelDownload,
    repairEngine,
    openGameDir,
    openLogDir,
    openCrashReportsDir,
    moveVersion,
    deleteVersion,
  } from "../../lib/versionActions";
  import { onMount } from "svelte";
  import { locale } from "svelte-i18n";
  import { formatDateTime } from "../../lib/news";
  import { versionStats, statsFor, initVersionStats } from "../../lib/versionStats";

  let { version }: { version: Version } = $props();

  const GROUP_LIMIT = 20;

  let name = $derived(version.name);
  let busy = $derived($isVersionBusy(name));
  let isVerifying = $derived($verifying === name);
  let vp = $derived($verifyProgress);
  let repairPending = $derived(!!$appConfig.progress_download?.[name]?.repair);
  let isRepairing = $derived($repairing === name);
  let rp = $derived($repairProgress);
  let report = $derived($verifyReports.get(name));
  let verr = $derived($verifyErrors.get(name));
  let actionErr = $derived($versionActionErrors.get(name));
  let move = $derived($moveProgress.get(name));
  let engineRepairing = $derived($engineOps.get(name) === "update");
  let deleting = $derived($removeVersionInProcess && $removeVersion?.name === name);
  let gameRunning = $derived($gameStatus.running && $gameStatus.version_name === name);
  let badCount = $derived(report ? report.missing.length + report.size_mismatch.length + report.hash_mismatch.length : 0);
  // Stage 9 A4: outcome of the last check, kept by the backend across restarts.
  let lastVerify = $derived.by(() => {
    const saved = statsFor($versionStats, version)?.last_verify;
    return saved?.ok && saved.total === 0 ? null : saved;
  });
  onMount(initVersionStats);

  let expanded = $state<Record<string, boolean>>({});
  let groups = $derived(
    report
      ? [
          { id: "missing", title: $_("app.verify.missing"), files: report.missing },
          { id: "size", title: $_("app.verify.sizeMismatch"), files: report.size_mismatch },
          { id: "hash", title: $_("app.verify.hashMismatch"), files: report.hash_mismatch },
        ].filter((g) => g.files.length > 0)
      : [],
  );
</script>

<div class="cols">
  <Panel title={$_("app.verify.title")}>
    {#snippet actions()}
      <UiButton size="sm" icon={ShieldCheck} disabled={busy} loading={isVerifying} title={$_("app.verify.zipNote")} onclick={() => verifyIntegrity(name)}>
        {isVerifying ? $_("app.verify.checking") : $_("app.verify.run")}
      </UiButton>
    {/snippet}

    <p class="ui-dim small note">{$_("app.verify.zipNote")}</p>

    {#if lastVerify && !isVerifying}
      <div class="small last">
        <span class="ui-muted">{$_("ui.versions.maint.lastCheck", { values: { date: formatDateTime(lastVerify.at, $locale) } })}</span>
        {" · "}
        {#if lastVerify.ok}
          <span class="ui-ok">{$_("ui.versions.maint.lastCheckOk")}</span>
        {:else}
          <span class="ui-danger">{$_("ui.versions.maint.lastCheckBad", { values: { broken: lastVerify.broken, missing: lastVerify.missing } })}</span>
        {/if}
      </div>
    {/if}

    {#if isVerifying && vp}
      <div class="progress">
        <div class="ui-dim small file" title={vp.file}>{vp.file}</div>
        <ProgressBar value={vp.total > 0 ? (vp.done / vp.total) * 100 : 0} />
      </div>
    {/if}

    {#if repairPending && !isRepairing}
      <UiButton icon={Wrench} disabled={busy} onclick={() => repairFiles(name)}>
        {$_("app.verify.resumeRepair")}
      </UiButton>
      <UiButton variant="ghost" disabled={busy} onclick={() => cancelDownload(name)}>
        {$_("app.verify.discardRepair")}
      </UiButton>
    {/if}

    {#if isRepairing}
      <div class="progress">
        <div class="small">{$_("app.verify.repairing")}</div>
        <ProgressBar value={rp ?? 0} />
      </div>
    {/if}

    {#if verr}
      <Alert tone="error" text={verr} compact />
    {/if}

    {#if report}
      {#if report.checked === 0}
        {#if !lastVerify && !report.engine_needs_update && report.engine_files.length === 0}
          <div class="small ui-muted">{$_("app.verify.nothingToCheck")}</div>
        {/if}
      {:else if badCount === 0}
        <div class="small ui-ok ok"><CheckCircle2 size={14} /> {$_("app.verify.ok")}: {report.ok}/{report.checked}</div>
        {#if report.skipped_no_hash > 0}
          <div class="small ui-dim">{$_("app.verify.skippedNoHash")}: {report.skipped_no_hash}</div>
        {/if}
      {:else}
        <div class="small">
          {$_("app.verify.ok")}: {report.ok}/{report.checked}
          {#if report.skipped_no_hash > 0}
            {" · "}<span class="ui-dim">{$_("app.verify.skippedNoHash")}: {report.skipped_no_hash}</span>
          {/if}
        </div>
        {#each groups as g (g.id)}
          {@const open = !!expanded[g.id]}
          <div class="group">
            <div class="gtitle ui-danger">{g.title} · {g.files.length}</div>
            {#each open ? g.files : g.files.slice(0, GROUP_LIMIT) as f}
              <div class="frow ui-mono" title={f}>{f}</div>
            {/each}
            {#if g.files.length > GROUP_LIMIT}
              <button class="ui-link small" onclick={() => (expanded = { ...expanded, [g.id]: !open })}>
                {open ? $_("ui.common.hide") : $_("ui.versions.maint.showAllFiles", { values: { n: g.files.length } })}
              </button>
            {/if}
          </div>
        {/each}
        {#if !repairPending}<div><UiButton size="sm" icon={Wrench} disabled={busy} loading={isRepairing} onclick={() => repairFiles(name)}>
          {isRepairing ? $_("app.verify.repairing") : $_("app.verify.repair")}
        </UiButton></div>{/if}
      {/if}
      <!-- Engine part of the check: repaired by repair_engine (the engine section shows its progress). -->
      {#if report.engine_files.length > 0 || report.engine_needs_update}
        <div class="group">
          <div class="gtitle">{$_("app.verify.engineTitle")}</div>
          {#if report.engine_needs_update}
            <div class="small ui-muted">{$_("app.verify.engineNeedsUpdate")}</div>
          {/if}
          {#each report.engine_files as f}
            <div class="frow ui-mono" title={f}>{f}</div>
          {/each}
        </div>
        <div><UiButton size="sm" icon={Wrench} disabled={busy} loading={engineRepairing} onclick={() => repairEngine(name)}>
          {engineRepairing ? $_("app.verify.repairing") : $_("app.verify.repairEngine")}
        </UiButton></div>
      {/if}
    {:else if !isVerifying && !verr && !lastVerify}
      <div class="small ui-muted">{$_("ui.versions.maint.notChecked")}</div>
    {/if}
  </Panel>

  <Panel title={$_("ui.versions.maint.folders")}>
    <div class="path ui-mono" title={version.installed_path}>{shortPath(version.installed_path, 60)}</div>
    <div class="btns">
      <UiButton size="sm" icon={FolderOpen} onclick={() => openGameDir(version)}>{$_("ui.versions.page.gameFolder")}</UiButton>
      <UiButton size="sm" icon={FileText} onclick={() => openLogDir(version)}>{$_("ui.versions.maint.logs")}</UiButton>
      <UiButton size="sm" icon={Bug} onclick={() => openCrashReportsDir(version)}>{$_("ui.versions.maint.crashReports")}</UiButton>
    </div>

    <hr class="ui-hr" />
    <div class="ctl">
      <div class="small ui-muted">{$_("ui.versions.maint.moveHint")}</div>
      <UiButton size="sm" icon={MoveRight} disabled={busy || gameRunning} onclick={() => moveVersion(version)}>{$_("app.releases.move")}</UiButton>
    </div>
    {#if move}
      <div class="progress">
        <div class="small">
          {$_("app.releases.moving")}
          {#if move.percentage !== 100}
            <span class="ui-dim file" title={move.file_name}>{move.file_name}</span>
            <span class="ui-dim">{fmtBytes($_, move.bytes_moved) || "0"} / {fmtBytes($_, move.total_bytes)}</span>
          {:else}
            <span class="ui-ok">{$_("app.releases.movingCompleted")}</span>
          {/if}
        </div>
        <ProgressBar value={move.percentage} />
      </div>
    {/if}
    {#if actionErr}
      <Alert tone="error" text={actionErr} compact onclose={() => versionActionErrors.delItem(name)} />
    {/if}

    <hr class="ui-hr" />
    <div class="ctl">
      <div class="small ui-muted">{$_("ui.versions.maint.deleteHint")}</div>
      <UiButton size="sm" variant="outline-danger" icon={Trash2} disabled={busy || gameRunning} loading={deleting} onclick={() => deleteVersion(version)}>
        {deleting ? $_("app.releases.deleting") : $_("app.releases.delete")}
      </UiButton>
    </div>
    {#if gameRunning}
      <div class="small ui-dim">{$_("ui.versions.maint.closeGame")}</div>
    {/if}
  </Panel>
</div>

<style>
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .cols :global(.ui-panel) {
    gap: 10px;
  }
  .note {
    margin: 0;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .ok {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px 10px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--c-line-soft);
  }
  .file {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    display: inline-block;
    max-width: 100%;
    vertical-align: bottom;
  }
  .group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .gtitle {
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    letter-spacing: 0.1em;
    text-transform: uppercase;
    margin-bottom: 2px;
  }
  .frow {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--c-text-2);
    font-size: var(--fs-xs);
  }
  .path {
    color: var(--c-text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .btns {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .ctl {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .ui-hr {
    margin: 2px 0;
  }
  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
</style>
