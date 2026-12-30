<script lang="ts">
  // "Install" section of a not installed version (VP-B1n): sizes, paths + Browse, disk space check,
  // "add version name to path", engine edition + symbols, temp-path warning (on start),
  // Start / Pause / Continue / Cancel / Retry, overall progress, collapsible file queue with per-file retry.
  import { _ } from "svelte-i18n";
  import { Download, Pause, Play, Square, RotateCw, FolderOpen, ChevronDown, ChevronUp, Check, Loader, Clock, AlertTriangle } from "lucide-svelte";
  import { Panel, UiButton, ProgressBar, Alert } from "../../ui";
  import { expandedKey, remoteKey } from "../../store/main";
  import { ENGINE_EDITIONS, DEFAULT_ENGINE_EDITION } from "../../lib/engine";
  import { DownloadStatus } from "../../consts";
  import { getInGb } from "../../utils/dwn";
  import {
    fmtBytes,
    isVersionErrored,
    getStatusText,
    fileErrorText,
    downloadSpeedText,
    downloadErrors,
    startDownload,
    continueDownload,
    pauseDownload,
    cancelDownload,
    applyAddNamePath,
    chooseInstallPath,
    chooseDownloadDataPath,
    type DiskCheck,
  } from "../../lib/versionActions";

  let { version }: { version: Version } = $props();

  let name = $derived(version.name);
  let addVersionName = $state(true);
  let engineEdition = $state<string>(DEFAULT_ENGINE_EDITION);
  let engineSymbols = $state(false);
  let check = $state<DiskCheck | null>(null);
  let starting = $state(false);
  let confirmCancel = $state(false);
  let queueFilter = $state<"all" | "active" | "errors">("all");

  let errored = $derived(isVersionErrored(version));
  let active = $derived(!!version.inProgress || !!version.isStoped || errored);
  let paused = $derived(!!version.isStoped && !errored);
  let m = $derived(version.manifest);
  let err = $derived($downloadErrors.get(name));
  let queueOpen = $derived($expandedKey === remoteKey(name));
  let pct = $derived(version.downloadProgress ?? 0);

  type FileRow = { name: string; p: VersionFileDownload };
  let files = $derived<FileRow[]>(version.filesProgress ? [...version.filesProgress].map(([n, p]) => ({ name: n, p })) : []);
  let retrying = $derived(files.find((f) => f.p.retry && f.p.status === 1));
  let failed = $derived(files.find((f) => f.p.status === 5));
  let counts = $derived({
    all: files.length,
    active: files.filter((f) => [1, 2, 4].includes(f.p.status)).length,
    errors: files.filter((f) => f.p.status === 5).length,
  });
  let shownFiles = $derived(
    queueFilter === "active" ? files.filter((f) => [1, 2, 4].includes(f.p.status)) : queueFilter === "errors" ? files.filter((f) => f.p.status === 5) : files,
  );

  async function start() {
    starting = true;
    check = null;
    try {
      check = await startDownload(name, engineEdition, engineSymbols);
    } finally {
      starting = false;
    }
  }
  async function doCancel() {
    if (!confirmCancel) {
      confirmCancel = true;
      return;
    }
    confirmCancel = false;
    await cancelDownload(name);
  }
  function toggleQueue() {
    $expandedKey = queueOpen ? null : remoteKey(name);
  }
</script>

<div class="cols">
  <Panel title={$_("ui.versions.dl.params")}>
    <div class="sizes">
      <div class="box">
        <span class="ui-dim">{$_("ui.versions.dl.sizeDownload")}</span>
        <b>{m?.compressed_size ? fmtBytes($_, m.compressed_size) : "…"}</b>
      </div>
      <div class="box">
        <span class="ui-dim">{$_("ui.versions.dl.sizeDisk")}</span>
        <b>{m?.total_size ? fmtBytes($_, m.total_size) : "…"}</b>
      </div>
      <div class="box">
        <span class="ui-dim">{$_("ui.versions.dl.sizeTotal")}</span>
        <b>{m?.total_size ? fmtBytes($_, (m.compressed_size ?? 0) + m.total_size) : "…"}</b>
      </div>
    </div>

    <fieldset disabled={active}>
      <label class="ui-check">
        <input type="checkbox" bind:checked={addVersionName} onchange={() => applyAddNamePath(version, addVersionName)} />
        {$_("app.download.addVersionName")}
      </label>

      <div class="field">
        <span class="lbl">{$_("app.download.installPath")}</span>
        <div class="row">
          <input class="ui-input" readonly value={version.installed_path} title={version.installed_path} />
          <UiButton icon={FolderOpen} onclick={() => chooseInstallPath(version, addVersionName)}>{$_("ui.versions.dl.browse")}</UiButton>
        </div>
        {#if check?.input1Checks}
          <span class="ui-danger small">{$_(`app.input.checks.${check.input1Checks}`)} {getInGb(check.input1Needed)}{$_("app.common.gbSfx")}</span>
        {/if}
      </div>

      <div class="field">
        <span class="lbl">{$_("app.download.downloadDataPath")}</span>
        <div class="row">
          <input class="ui-input" readonly value={version.download_path} title={version.download_path} />
          <UiButton icon={FolderOpen} onclick={() => chooseDownloadDataPath(version)}>{$_("ui.versions.dl.browse")}</UiButton>
        </div>
        {#if check?.input2Checks}
          <span class="ui-danger small">{$_(`app.input.checks.${check.input2Checks}`)} {getInGb(check.input2Needed)}{$_("app.common.gbSfx")}</span>
        {/if}
      </div>

      {#if m?.engine?.version}
        <!-- The release pins an engine build: edition and debug symbols are installed together with the game. -->
        <div class="engine">
          <span class="lbl">{$_("app.engine.edition")}</span>
          <select class="ui-select" bind:value={engineEdition}>
            {#each ENGINE_EDITIONS as ed}
              <option value={ed}>{$_(`app.engine.editions.${ed}`)}</option>
            {/each}
          </select>
          <label class="ui-check">
            <input type="checkbox" bind:checked={engineSymbols} />
            {$_("app.engine.withSymbolsDownload")}
          </label>
        </div>
      {/if}
    </fieldset>

    {#if active}
      <div class="locked ui-dim small">{$_("ui.versions.dl.locked")}</div>
    {:else}
      <div class="ui-dim small">{$_("ui.versions.dl.spaceHint")}</div>
    {/if}
  </Panel>

  <Panel title={$_("ui.versions.dl.title")}>
    {#if err}
      <Alert tone="error" text={err} compact onclose={() => downloadErrors.delItem(name)} />
    {/if}

    {#if !active}
      <p class="ui-muted small idle">{$_("ui.versions.dl.idle")}</p>
      {#if m}
        <UiButton variant="primary" icon={Download} loading={starting} onclick={start}>
          {$_("ui.versions.tile.download")}{m.compressed_size ? ` · ${fmtBytes($_, m.compressed_size)}` : ""}
        </UiButton>
      {:else}
        <UiButton icon={Loader} disabled>{$_("app.download.wait")}</UiButton>
      {/if}
    {:else}
      <div class="status">
        <b>{getStatusText($_, version.status as DownloadStatus)}</b>
        <span class="ui-value">{pct.toFixed(1)}%</span>
      </div>
      <ProgressBar value={pct} tone={errored ? "red" : "amber"} height={6} />
      {#if version.status !== DownloadStatus.Unpacking}
        <div class="ui-muted small">
          {$_("app.download.status.files")} {version.downloadedFilesCnt ?? 0}/{version.totalFileCount ?? 0}
          · {$_("app.download.status.speed")} {downloadSpeedText(version)}
        </div>
      {/if}
      {#if version.inProgress && retrying?.p.retry}
        {@const retry = retrying.p.retry}
        <div class="small" role="status">
          {retrying.name} — {fileErrorText($_, retry.code)}.
          {$_("app.download.verifyRetry", { values: { attempt: retry.attempt, limit: retry.limit } })}
        </div>
      {:else if errored && failed}
        <div class="small ui-danger">{failed.name} — {fileErrorText($_, failed.p.errorCode)}</div>
      {/if}
      <div class="btns">
        {#if paused}
          <UiButton variant="primary" icon={Play} onclick={() => continueDownload(version)}>{$_("app.download.continue")}</UiButton>
        {:else if version.inProgress}
          <!-- Tied to the download being ACTIVE, not to one status: the backend flips Verifying/Unpacking
               after every file, Pause/Stop must not blink. -->
          <UiButton icon={Pause} onclick={() => pauseDownload(name)}>{$_("ui.versions.dl.pause")}</UiButton>
        {:else if errored}
          <UiButton variant="outline-danger" icon={RotateCw} onclick={() => continueDownload(version)}>{$_("app.download.retryFailed")}</UiButton>
        {/if}
        {#if version.inProgress || paused || errored}
          <UiButton variant={confirmCancel ? "danger" : "ghost"} icon={Square} onclick={doCancel}>
            {confirmCancel ? $_("ui.versions.dl.cancelConfirm") : $_("ui.versions.dl.cancel")}
          </UiButton>
          {#if confirmCancel}
            <UiButton variant="ghost" onclick={() => (confirmCancel = false)}>{$_("app.dlg.no")}</UiButton>
          {:else}
            <span class="ui-dim small">{$_("ui.versions.dl.cancelHint")}</span>
          {/if}
        {/if}
      </div>

      <div class="queue">
        <div class="qhead">
          <span class="ui-caption">{$_("ui.versions.dl.queue")}</span>
          {#if queueOpen}
            <div class="seg">
              {#each [["all", counts.all], ["active", counts.active], ["errors", counts.errors]] as [id, n]}
                <button class:on={queueFilter === id} onclick={() => (queueFilter = id as typeof queueFilter)}>
                  {$_(`ui.versions.dl.filter.${id}`)} <em>{n}</em>
                </button>
              {/each}
            </div>
          {/if}
          <span class="sp"></span>
          <button class="ui-link small tog" onclick={toggleQueue}>
            {#if queueOpen}{$_("ui.versions.dl.collapse")}<ChevronUp size={13} />{:else}{$_("ui.versions.dl.expand", { values: { n: counts.all } })}<ChevronDown size={13} />{/if}
          </button>
        </div>
        {#if queueOpen}
          <div class="files">
            {#each shownFiles as f (f.name)}
              {@const p = f.p}
              <div class="frow" class:bad={p.status === 5}>
                <span class="ic">
                  {#if p.status === 0}
                    <Clock size={13} />
                  {:else if p.status === 3}
                    <Check size={13} class="okc" />
                  {:else if p.status === 5}
                    {#if version.inProgress}
                      <!-- Other files are still downloading: a retry would hit DOWNLOAD_ALREADY_RUNNING. -->
                      <span class="ui-danger" title={fileErrorText($_, p.errorCode)}><AlertTriangle size={13} /></span>
                    {:else}
                      <button class="retry" title={fileErrorText($_, p.errorCode)} onclick={() => continueDownload(version)}>
                        <RotateCw size={12} />
                      </button>
                    {/if}
                  {:else}
                    <span class="spin"><Loader size={13} /></span>
                  {/if}
                </span>
                <span class="fname" title={p.status === 5 ? `${f.name} — ${fileErrorText($_, p.errorCode)}` : f.name}>{f.name}</span>
                <div class="bars">
                  <ProgressBar value={p.downloadProgress} height={3} />
                  {#if p.downloadProgress >= 100}
                    <ProgressBar value={p.unpackProgress} height={2} tone="blue" />
                  {/if}
                </div>
                <span class="ui-dim size">{fmtBytes($_, p.downloadedFileBytes) || "0"} / {fmtBytes($_, p.totalFileBytes)}</span>
                <span class="ui-dim speed">{p.speedValue ? `${p.speedValue} ${p.sfxValue}` : ""}</span>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </Panel>
</div>

<style>
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .cols :global(.ui-panel) {
    gap: 12px;
  }
  .sizes {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }
  .box {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 8px 10px;
    border: 1px solid var(--c-line);
    background: rgba(0, 0, 0, 0.2);
    font-size: var(--fs-xs);
    min-width: 0;
  }
  .box b {
    font-size: var(--fs-lg);
    color: var(--c-blue);
    white-space: nowrap;
  }
  fieldset {
    border: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }
  fieldset:disabled {
    opacity: 0.6;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .lbl {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .row input {
    flex: 1;
    min-width: 0;
  }
  .engine {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .locked {
    padding: 8px 10px;
    border: 1px dashed var(--c-line-2);
  }
  .idle {
    margin: 0;
  }
  .status {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 8px;
  }
  .btns {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .queue {
    display: flex;
    flex-direction: column;
    gap: 8px;
    border-top: 1px solid var(--c-line-soft);
    padding-top: 10px;
  }
  .qhead {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .qhead .ui-caption {
    font-size: var(--fs-sm);
  }
  .sp {
    flex: 1;
  }
  .tog {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }
  .seg {
    display: flex;
    border: 1px solid var(--c-line);
  }
  .seg button {
    background: none;
    border: none;
    border-left: 1px solid var(--c-line);
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-xs);
    padding: 2px 8px;
    cursor: pointer;
  }
  .seg button:first-child {
    border-left: none;
  }
  .seg button.on {
    background: var(--c-panel-3);
    color: var(--c-text);
  }
  .seg em {
    font-style: normal;
    color: var(--c-text-3);
  }
  .files {
    max-height: 340px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
  }
  .frow {
    display: grid;
    grid-template-columns: 18px minmax(0, 1fr) 90px 120px 70px;
    align-items: center;
    gap: 8px;
    padding: 4px 2px;
    border-top: 1px solid var(--c-line-soft);
    font-size: var(--fs-xs);
    /* Cheap virtualization: the queue can hold thousands of entries. */
    content-visibility: auto;
    contain-intrinsic-size: auto 26px;
  }
  .frow.bad {
    background: rgba(110, 28, 20, 0.2);
  }
  .ic {
    display: inline-flex;
    color: var(--c-text-3);
  }
  .ic :global(.okc) {
    color: var(--c-green);
  }
  .spin {
    display: inline-flex;
    color: var(--c-amber-hi);
    animation: spin 1.2s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .retry {
    display: inline-flex;
    padding: 2px;
    background: none;
    border: 1px solid var(--c-red-line);
    color: var(--c-red-hi);
    cursor: pointer;
  }
  .fname {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--c-text);
  }
  .bars {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .size,
  .speed {
    text-align: right;
    white-space: nowrap;
  }
  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
</style>
