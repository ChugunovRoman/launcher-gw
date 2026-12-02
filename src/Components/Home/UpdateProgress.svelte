<script lang="ts">
  // SY-D5: patch install progress on the home screen (replaces the problem stack while installing).
  import { _ } from "svelte-i18n";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { UiButton, ProgressBar } from "../../ui";
  import { patchInstallProgress } from "../../store/main";
  import { engineProgress } from "../../store/engine";
  import { patchChecks, missingPatches } from "../../lib/patchCheck";
  import { patchDownloadInfo, cancelInstallPatch, pauseInstallPatch } from "../../lib/patchInstall";
  import { formatBytes } from "../../lib/startup";

  let { version, patch }: { version: string; patch: string } = $props();

  const STAGES = ["download", "unpack", "delete", "engine"] as const;
  const STAGE_KEYS: Record<string, string> = {
    download: "app.patches.stageDownload",
    unpack: "app.patches.stageUnpack",
    delete: "app.patches.stageDelete",
    engine: "ui.home.update.stageEngine",
  };

  let progress = $derived($patchInstallProgress?.version === version ? $patchInstallProgress : null);
  let stage = $derived(progress?.stage ?? "download");
  let pct = $derived(Math.round(progress?.total_progress ?? 0));
  let missing = $derived(missingPatches($patchChecks.get(version)));
  let index = $derived(Math.max(0, missing.findIndex((p) => p.name === patch)));
  let total = $derived(Math.max(1, missing.length));
  let following = $derived(missing[index + 1] ?? null);
  let dl = $derived($patchDownloadInfo);
  let engine = $derived($engineProgress.get(version));
  let cancelling = $state(false);

  async function cancel() {
    cancelling = true;
    try {
      await cancelInstallPatch(version);
    } catch (e) {
      console.error("cancel_install_patch:", e);
    } finally {
      cancelling = false;
    }
  }
  async function pause() {
    cancelling = true;
    try {
      await pauseInstallPatch(version);
    } catch (e) {
      console.error("pause patch install:", e);
    } finally {
      cancelling = false;
    }
  }
</script>

<section class="upd ui-chamfer" in:fly={{ y: 12, duration: 220, easing: cubicOut }}>
  <header>
    <h3 class="ui-caption">{$_("ui.home.update.title", { values: { version, index: index + 1, total } })}</h3>
  </header>
  <div class="head">
    <b class="patch">{patch}</b>
    <span class="pct">{pct}%</span>
  </div>
  <ProgressBar value={pct} height={6} />
  <div class="meta">
    {#if stage === "download" && dl}
      <span>{$_("ui.home.update.bytes", { values: { done: formatBytes(dl.bytes), total: formatBytes(dl.totalBytes) } })} · {dl.speedValue} {dl.sfxValue}</span>
    {:else if stage === "engine" && engine}
      <span>{$_("app.patches.stageEngine", { values: { version: progress?.file ?? "" } })}</span>
    {:else if progress?.file}
      <span class="file">{progress.file}</span>
    {:else}
      <span></span>
    {/if}
  </div>
  <div class="stages">
    {#each STAGES as s}
      <span class="st" class:on={s === stage} class:done={STAGES.indexOf(s) < STAGES.indexOf(stage as any)}>{$_(STAGE_KEYS[s])}</span>
    {/each}
  </div>
  <footer>
    <span class="next">
      {#if following}
        {$_("ui.home.update.next", { values: { patch: following.name } })}{following.size ? ` · ${formatBytes(following.size)}` : ""}
      {/if}
    </span>
    {#if stage === "download"}
      <UiButton size="sm" loading={cancelling} onclick={pause} title={$_("ui.home.update.pauseHint")}>{$_("ui.home.update.pause")}</UiButton>
    {:else if stage === "engine"}
      <UiButton size="sm" loading={cancelling} onclick={cancel}>{$_("ui.home.update.cancel")}</UiButton>
    {/if}
  </footer>
</section>

<style>
  .upd {
    --_fill: rgba(20, 22, 23, 0.9);
    --_cut: 0px;
    padding: 14px 18px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    backdrop-filter: blur(6px);
  }
  header {
    display: flex;
    justify-content: space-between;
  }
  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 16px;
  }
  .patch {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-xl);
    color: var(--c-blue);
  }
  .pct {
    font-family: var(--f-head);
    font-weight: 600;
    font-size: 30px;
    color: var(--c-text);
  }
  .meta {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    min-height: 16px;
  }
  .file {
    font-family: var(--f-mono);
  }
  .stages {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .st {
    padding: 3px 10px;
    border: 1px solid var(--c-line);
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .st.done {
    color: var(--c-text-2);
    border-color: var(--c-line-2);
  }
  .st.on {
    color: var(--c-amber-hi);
    border-color: var(--c-amber);
    background: var(--c-amber-bg);
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-top: 8px;
    border-top: 1px solid var(--c-line-soft);
  }
  .next {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }
</style>
