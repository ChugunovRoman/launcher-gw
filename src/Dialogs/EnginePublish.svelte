<script lang="ts">
  import { _ } from "svelte-i18n";
  import Modal from "./Base.svelte";
  import { UiButton, ProgressBar, Alert } from "../ui";
  import { radioApiProvider } from "../store/main";
  import { enginePublish, showDlgEnginePublish } from "../store/enginePublish";
  import { loadEngineSourceVersions, startEnginePublish, cancelEnginePublish } from "../lib/enginePublish";
  import { translateBackendError } from "../lib/errorCodes";

  // Dev flow «Залить движок» (plan §4.5): pick an xray-16 release, publish its
  // canonical engine/symbols zips into the game release's engine_1 repo on the
  // current provider. State, progress and log live in store/enginePublish.ts
  // (filled by lib/enginePublish.ts), so closing the dialog loses nothing.

  const PHASES: EnginePublishPhase[] = ["download", "upload"];

  $effect(() => {
    if ($showDlgEnginePublish && $enginePublish.status === "idle") {
      void loadEngineSourceVersions(false);
    }
  });

  let running = $derived($enginePublish.status === "running");
  let canPublish = $derived(
    !!$enginePublish.selectedVersion && ["ready", "done", "failed", "cancelled"].includes($enginePublish.status),
  );
  let canRefresh = $derived(!running && $enginePublish.status !== "loading");

  // Every handler re-checks its condition (the buttons are only disabled for the look).
  function handlePublish() {
    if (canPublish) void startEnginePublish();
  }
  function handleRefresh() {
    if (canRefresh) void loadEngineSourceVersions(true);
  }
  function handleCancel() {
    if (running) void cancelEnginePublish();
  }

  function percent(done: number, total: number): number {
    if (total <= 0) return 0;
    return Math.min(100, (done / total) * 100);
  }
</script>

<!-- Closing keeps the state: a running publish and the last result stay for the next opening. -->
<Modal bind:showModal={$showDlgEnginePublish} onClose={() => {}} maxWidth="680px">
  {#snippet header()}
    <span class="ui-caption">{$_("app.enginePublish.title")}</span>
  {/snippet}

  <div class="body">
    <div class="target">
      <div>{$_("app.enginePublish.target", { values: { name: $enginePublish.releaseName } })}</div>
      <div class="ui-muted">
        {$_("app.enginePublish.provider", { values: { provider: $_(`app.servers.${$radioApiProvider}`), id: $radioApiProvider } })}
      </div>
    </div>
    <div class="hint">{$_("app.enginePublish.hint")}</div>

    <div class="vhead">
      <span class="vtitle">{$_("app.enginePublish.versionsTitle")}</span>
      <UiButton size="sm" disabled={!canRefresh} onclick={handleRefresh}>{$_("app.enginePublish.refresh")}</UiButton>
    </div>

    {#if $enginePublish.status === "loading"}
      <div class="status">{$_("app.enginePublish.loading")}</div>
      <ProgressBar value={null} height={3} />
    {:else if $enginePublish.status === "loadFailed"}
      <Alert tone="error" compact title={$_("app.enginePublish.loadFailed")} text={$enginePublish.error ?? undefined} />
    {:else if $enginePublish.versions.length === 0}
      <div class="status ui-muted">{$_("app.enginePublish.noVersions")}</div>
    {:else}
      <div class="versions">
        {#each $enginePublish.versions as v (v.version)}
          <label class="ui-check vrow" class:on={$enginePublish.selectedVersion === v.version}>
            <input
              type="radio"
              name="engine-publish-version"
              value={v.version}
              bind:group={$enginePublish.selectedVersion}
              disabled={running} />
            <span class="vtag">{v.version}</span>
            <span class="vassets">{$_("app.enginePublish.assetsCount", { values: { count: v.assets.length } })}</span>
          </label>
        {/each}
      </div>
    {/if}

    {#each PHASES as phase (phase)}
      {@const ps = $enginePublish[phase]}
      {#if ps.total > 0}
        <div class="phase">
          <div class="ptitle">
            {$_(`app.enginePublish.phase.${phase}`)}
            <span class="ui-value">{$_("app.enginePublish.filesCount", { values: { done: ps.done, total: ps.total } })}</span>
          </div>
          {#each [...ps.files.entries()] as [name, f] (name)}
            <div class="pfile">
              <span class="pname ui-mono" title={name}>{name}</span>
              <ProgressBar value={percent(f.bytes_done, f.bytes_total)} height={3} />
            </div>
          {/each}
        </div>
      {/if}
    {/each}

    {#if running}
      <div class="status">{$_("app.enginePublish.running")}</div>
      <ProgressBar value={null} height={3} />
    {:else if $enginePublish.status === "done"}
      <Alert tone="ok" compact text={$_("app.enginePublish.doneOk")} />
      {#if $enginePublish.indexRepublished === true}
        <Alert tone="ok" compact text={$_("app.enginePublish.indexRepublished")} />
      {:else if $enginePublish.indexRepublished === false}
        <Alert tone="error" compact title={$_("app.enginePublish.indexRepublishFailed")} text={$enginePublish.indexError ?? undefined} />
      {/if}
    {:else if $enginePublish.status === "cancelled"}
      <div class="status ui-muted">{$_("app.backendErrors.USER_CANCELLED")}</div>
    {:else if $enginePublish.status === "failed"}
      <Alert
        tone="error"
        compact
        title={$_("app.enginePublish.doneFailed")}
        text={$enginePublish.error ? translateBackendError($enginePublish.error, $_) : undefined} />
    {/if}

    {#if $enginePublish.log.length > 0}
      <div class="log ui-mono">
        {#each $enginePublish.log as line}
          <div>{line}</div>
        {/each}
      </div>
    {/if}
  </div>

  {#snippet footer()}
    {#if running}
      <UiButton variant="danger" onclick={handleCancel}>{$_("app.enginePublish.cancel")}</UiButton>
    {:else}
      <UiButton variant="primary" disabled={!canPublish} onclick={handlePublish}>{$_("app.enginePublish.confirm")}</UiButton>
    {/if}
    <UiButton onclick={() => ($showDlgEnginePublish = false)}>{$_("app.enginePublish.close")}</UiButton>
  {/snippet}
</Modal>

<style>
  .body {
    display: flex;
    flex-direction: column;
    gap: 10px;
    color: var(--c-text);
    font-size: var(--fs-md);
    text-align: left;
  }
  .target {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .hint {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .vhead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 4px;
  }
  .vtitle {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .versions {
    display: flex;
    flex-direction: column;
    max-height: 200px;
    overflow-y: auto;
    border: 1px solid var(--c-line);
  }
  .vrow {
    padding: 6px 10px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .vrow.on {
    background: var(--c-active-row);
  }
  .vtag {
    font-weight: 600;
    color: var(--c-text);
  }
  .vassets {
    margin-left: auto;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .status {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .phase {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .ptitle {
    display: flex;
    justify-content: space-between;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .pfile {
    display: grid;
    grid-template-columns: 55% 1fr;
    align-items: center;
    gap: 8px;
  }
  .pname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--c-text-2);
  }
  .log {
    max-height: 160px;
    overflow-y: auto;
    padding: 8px 10px;
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid var(--c-line);
    color: var(--c-text-2);
    word-break: break-all;
    user-select: text;
  }
</style>
