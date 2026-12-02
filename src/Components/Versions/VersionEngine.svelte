<script lang="ts">
  // "Engine" section (only when engineStates.supported): edition, update, debug symbols,
  // installed / target build, running operation with progress and cancel, editions on disk.
  import { _ } from "svelte-i18n";
  import { RefreshCw, Download, Trash2, X, AlertTriangle } from "lucide-svelte";
  import { Panel, UiButton, Badge, ProgressBar, Alert } from "../../ui";
  import { engineStates, engineOps, engineProgress, engineErrors, isVersionBusy } from "../../store/engine";
  import { ENGINE_EDITIONS, cancelEngineOperation, isCancellableEngineOp, engineProgressPercent } from "../../lib/engine";
  import { translateBackendError } from "../../lib/errorCodes";
  import {
    fmtBytes,
    confirmDeleteEdition,
    changeEngineEdition,
    updateEngine,
    downloadSymbols,
    deleteSymbols,
    deleteEdition,
    ENGINE_OP_LABEL_KEYS,
  } from "../../lib/versionActions";

  let { name }: { name: string } = $props();

  let st = $derived($engineStates.get(name));
  let op = $derived($engineOps.get(name) ?? st?.busy ?? null);
  let busy = $derived($isVersionBusy(name));
  let progress = $derived($engineProgress.get(name));
  let err = $derived($engineErrors.get(name));
  let confirm = $derived($confirmDeleteEdition);
  // The pending "delete edition?" confirmation must not outlive the page.
  $effect(() => () => confirmDeleteEdition.set(null));
</script>

{#if st}
  <div class="cols">
    <Panel title={$_("app.engine.title")}>
      <div class="form">
        <label class="field">
          <span class="ui-muted">{$_("app.engine.edition")}</span>
          <select class="ui-select" disabled={busy} value={st.edition} onchange={(e) => changeEngineEdition(e.currentTarget, name, st!)}>
            {#each ENGINE_EDITIONS as ed}
              <option value={ed}>{$_(`app.engine.editions.${ed}`)}</option>
            {/each}
          </select>
        </label>
        <dl class="facts">
          <dt>{$_("app.engine.installedVersion")}</dt>
          <dd>{st.installed_version ?? $_("app.engine.notInstalled")}</dd>
          <dt>{$_("app.engine.targetVersion")}</dt>
          <dd>{st.target_version ?? "—"}</dd>
          <dt>{$_("ui.versions.engine.symbols")}</dt>
          <dd>{st.symbols ? $_("ui.versions.engine.symbolsYes") : $_("ui.versions.engine.symbolsNo")}</dd>
        </dl>
      </div>

      {#if st.needs_update && !op}
        <div class="warn"><AlertTriangle size={14} /> {$_("app.engine.needsUpdate")}</div>
      {/if}

      <div class="btns">
        {#if st.needs_update}
          <UiButton size="sm" variant="primary" icon={RefreshCw} disabled={busy} onclick={() => updateEngine(name, st!)}>
            {$_("app.engine.update")}
          </UiButton>
        {/if}
        {#if st.symbols}
          <UiButton size="sm" icon={Trash2} disabled={busy} onclick={() => deleteSymbols(name)}>{$_("app.engine.deleteSymbols")}</UiButton>
        {:else}
          <UiButton size="sm" icon={Download} disabled={busy} onclick={() => downloadSymbols(name)}>{$_("app.engine.downloadSymbols")}</UiButton>
        {/if}
      </div>

      {#if op}
        <div class="progress">
          <div class="stage">{$_(ENGINE_OP_LABEL_KEYS[op])}</div>
          {#if progress}
            <div class="ui-dim small">
              {progress.stage === "extract" ? $_("app.engine.stageExtract") : $_("app.engine.stageDownload")}
              — {progress.file} ({progress.file_index + 1}/{progress.file_count})
              {#if progress.stage === "download"}
                {" · "}{fmtBytes($_, progress.bytes) || "0"} / {fmtBytes($_, progress.total_bytes)}
              {/if}
            </div>
            <ProgressBar value={engineProgressPercent(progress)} />
          {:else}
            <ProgressBar value={null} />
          {/if}
          {#if isCancellableEngineOp(op)}
            <div><UiButton size="sm" variant="ghost" icon={X} onclick={() => cancelEngineOperation(name)}>{$_("app.engine.cancel")}</UiButton></div>
          {/if}
        </div>
      {/if}

      {#if err}
        <div class="err"><Alert tone="error" text={translateBackendError(err, $_)} compact /></div>
      {/if}
    </Panel>

    <Panel title={$_("app.engine.onDisk")}>
      {#if st.editions_on_disk.length === 0}
        <div class="ui-muted small">{$_("ui.versions.engine.noneOnDisk")}</div>
      {:else}
        <div class="list">
          {#each st.editions_on_disk as d (d.edition)}
            {@const confirming = confirm?.version === name && confirm.edition === d.edition}
            <div class="row">
              <div class="main">
                <div class="line">
                  <b>{$_(`app.engine.editions.${d.edition}`)}</b>
                  <span class="ui-dim">{d.version ?? "—"}</span>
                  {#if d.current}<Badge tone="green">{$_("app.engine.current")}</Badge>{/if}
                  {#if d.symbols}<Badge>{$_("app.engine.withSymbols")}</Badge>{/if}
                </div>
                <span class="ui-dim small">{fmtBytes($_, d.size_bytes)}</span>
              </div>
              {#if !d.current && d.deletable}
                <UiButton size="sm" variant={confirming ? "danger" : "outline-danger"} disabled={busy} onclick={() => deleteEdition(name, d.edition)}>
                  {confirming ? $_("app.engine.deleteEditionConfirm") : $_("app.engine.deleteEdition")}
                </UiButton>
                {#if confirming}
                  <UiButton size="sm" variant="ghost" onclick={() => confirmDeleteEdition.set(null)}>{$_("app.dlg.no")}</UiButton>
                {/if}
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </Panel>
  </div>
{/if}

<style>
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .form {
    display: flex;
    gap: 24px;
    flex-wrap: wrap;
    align-items: flex-start;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: var(--fs-sm);
    min-width: 200px;
  }
  .facts {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 12px;
    margin: 0;
    font-size: var(--fs-sm);
  }
  dt {
    color: var(--c-text-3);
  }
  dd {
    margin: 0;
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 12px;
    font-size: var(--fs-sm);
    color: var(--c-amber-hi);
  }
  .btns {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 14px;
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 12px;
    padding: 8px 10px 10px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--c-line-soft);
  }
  .stage {
    font-size: var(--fs-sm);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .err {
    margin-top: 12px;
  }
  .list {
    display: flex;
    flex-direction: column;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 0;
    border-top: 1px solid var(--c-line-soft);
  }
  .row:first-child {
    border-top: none;
    padding-top: 0;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .line span {
    font-size: var(--fs-sm);
  }
  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
</style>
