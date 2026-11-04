<script lang="ts">
  import { _ } from "svelte-i18n";
  import Modal from "./Base.svelte";
  import Button from "../Components/Button.svelte";
  import Progress from "../Components/Progress.svelte";
  import Spin from "../Components/Spin.svelte";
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

  // <Button isDisabled> only changes the look: every handler re-checks.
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
    <span>{$_("app.enginePublish.title")}</span>
  {/snippet}

  <div class="engine-publish-body">
    <div class="target-line">{$_("app.enginePublish.target", { values: { name: $enginePublish.releaseName } })}</div>
    <div class="target-line">
      {$_("app.enginePublish.provider", { values: { provider: $_(`app.servers.${$radioApiProvider}`), id: $radioApiProvider } })}
    </div>
    <div class="hint-line">{$_("app.enginePublish.hint")}</div>

    <div class="versions-header">
      <span class="versions-title">{$_("app.enginePublish.versionsTitle")}</span>
      <Button size="slim" isDisabled={!canRefresh} onclick={handleRefresh}>{$_("app.enginePublish.refresh")}</Button>
    </div>

    {#if $enginePublish.status === "loading"}
      <div class="status-line"><Spin size={14} /> {$_("app.enginePublish.loading")}</div>
    {:else if $enginePublish.status === "loadFailed"}
      <div class="status-line error-text">
        {$_("app.enginePublish.loadFailed")}
        {#if $enginePublish.error}<div class="error-detail">{$enginePublish.error}</div>{/if}
      </div>
    {:else if $enginePublish.versions.length === 0}
      <div class="status-line">{$_("app.enginePublish.noVersions")}</div>
    {:else}
      <div class="versions-list">
        {#each $enginePublish.versions as v (v.version)}
          <label class="version-row">
            <input
              type="radio"
              name="engine-publish-version"
              value={v.version}
              bind:group={$enginePublish.selectedVersion}
              disabled={running} />
            <span class="version-tag">{v.version}</span>
            <span class="version-assets">{$_("app.enginePublish.assetsCount", { values: { count: v.assets.length } })}</span>
          </label>
        {/each}
      </div>
    {/if}

    {#each PHASES as phase (phase)}
      {@const ps = $enginePublish[phase]}
      {#if ps.total > 0}
        <div class="phase-block">
          <div class="phase-title">
            {$_(`app.enginePublish.phase.${phase}`)}
            <span>{$_("app.enginePublish.filesCount", { values: { done: ps.done, total: ps.total } })}</span>
          </div>
          {#each [...ps.files.entries()] as [name, f] (name)}
            <div class="phase-file">
              <span class="phase-file-name" title={name}>{name}</span>
              <Progress height={10} progress={percent(f.bytes_done, f.bytes_total)} showPercents={false} style="margin: 0;" />
            </div>
          {/each}
        </div>
      {/if}
    {/each}

    {#if running}
      <div class="status-line"><Spin size={14} /> {$_("app.enginePublish.running")}</div>
    {:else if $enginePublish.status === "done"}
      <div class="status-line ok-text">{$_("app.enginePublish.doneOk")}</div>
      {#if $enginePublish.indexRepublished === true}
        <div class="status-line ok-text">{$_("app.enginePublish.indexRepublished")}</div>
      {:else if $enginePublish.indexRepublished === false}
        <div class="status-line error-text">
          {$_("app.enginePublish.indexRepublishFailed")}
          {#if $enginePublish.indexError}<div class="error-detail">{$enginePublish.indexError}</div>{/if}
        </div>
      {/if}
    {:else if $enginePublish.status === "cancelled"}
      <div class="status-line">{$_("app.backendErrors.USER_CANCELLED")}</div>
    {:else if $enginePublish.status === "failed"}
      <div class="status-line error-text">
        {$_("app.enginePublish.doneFailed")}
        {#if $enginePublish.error}<div class="error-detail">{translateBackendError($enginePublish.error, $_)}</div>{/if}
      </div>
    {/if}

    {#if $enginePublish.log.length > 0}
      <div class="log-box">
        {#each $enginePublish.log as line}
          <div>{line}</div>
        {/each}
      </div>
    {/if}
  </div>

  {#snippet footer()}
    {#if running}
      <Button isRed onclick={handleCancel}>{$_("app.enginePublish.cancel")}</Button>
    {:else}
      <Button isDisabled={!canPublish} onclick={handlePublish}>{$_("app.enginePublish.confirm")}</Button>
    {/if}
    <Button onclick={() => ($showDlgEnginePublish = false)}>{$_("app.enginePublish.close")}</Button>
  {/snippet}
</Modal>

<style>
  span,
  .engine-publish-body {
    color: white;
  }
  .engine-publish-body {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  .target-line {
    font-size: 13px;
  }
  .hint-line {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.7);
  }
  .versions-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }
  .versions-title {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.7);
  }
  .versions-list {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    max-height: 200px;
    overflow-y: auto;
  }
  .version-row {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-size: 13px;
    cursor: pointer;
  }
  .version-tag {
    font-weight: 600;
  }
  .version-assets {
    color: rgba(255, 255, 255, 0.6);
    font-size: 11px;
  }
  .status-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem;
    font-size: 13px;
  }
  .error-text {
    color: #ff6b6b;
  }
  .ok-text {
    color: #81c784;
  }
  .error-detail {
    width: 100%;
    font-size: 11px;
    color: rgba(255, 255, 255, 0.8);
    word-break: break-all;
  }
  .phase-block {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }
  .phase-title {
    display: flex;
    justify-content: space-between;
    font-size: 12px;
    color: rgba(255, 255, 255, 0.8);
  }
  .phase-file {
    display: grid;
    grid-template-columns: 55% 1fr;
    align-items: center;
    gap: 0.5rem;
  }
  .phase-file-name {
    font-size: 11px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .log-box {
    max-height: 160px;
    overflow-y: auto;
    padding: 0.4rem;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.3);
    font-family: monospace;
    font-size: 11px;
    color: rgba(255, 255, 255, 0.8);
    word-break: break-all;
  }
</style>
