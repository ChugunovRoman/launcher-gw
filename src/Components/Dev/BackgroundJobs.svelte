<script lang="ts">
  // "Background jobs" block of the hub submenu: long dev operations read from the global stores,
  // so they stay visible on any hub page (pack, release upload, patch uploads, engine publish, unpack).
  import { _ } from "svelte-i18n";
  import { ProgressBar } from "../../ui";
  import { patchUploads, isPatchUploadActive } from "../../store/patchUpload";
  import { PATCH_UPLOAD_STAGES, PATCH_STAGE_LABEL_KEYS, patchStageIndex } from "../../lib/patchUpload";
  import { showUploading, inProcess, releaseName, totalFiles, uploadedFiles } from "../../store/upload";
  import { isInProcess as packRunning, progress as packProgress, status as packStatus } from "../../store/pack";
  import { isInProcess as unpackRunning, progress as unpackProgress } from "../../store/unpack";
  import { enginePublish, showDlgEnginePublish } from "../../store/enginePublish";
  import { releasesFocus, type DevTab } from "./devState";

  let { onselect }: { onselect: (t: DevTab) => void } = $props();

  type Job = { key: string; title: string; sub: string; pct: number | null; tone: "amber" | "red"; open: () => void };

  const PACK_STATUS = ["app.pack.addFiles", "app.pack.compressing", "app.pack.hashing"];

  function openRelease(focus: string) {
    releasesFocus.set(focus);
    onselect("releases");
  }

  let jobs = $derived.by(() => {
    const list: Job[] = [];
    for (const [name, s] of $patchUploads) {
      if (isPatchUploadActive(s)) {
        const idx = patchStageIndex(s.currentStage);
        list.push({
          key: `patch:${name}`,
          title: $_("ui.dev.jobs.patch", { values: { name: s.uploadName || s.patchTag || "" } }),
          sub: `${name} · ${s.currentStage ? $_(PATCH_STAGE_LABEL_KEYS[s.currentStage]) : ""} ${Math.max(idx + 1, 0)}/${PATCH_UPLOAD_STAGES.length}`,
          pct: ((Math.max(idx, 0) + 0.5) / PATCH_UPLOAD_STAGES.length) * 100,
          tone: "amber",
          open: () => openRelease(name),
        });
      } else if (s.status === "failed") {
        list.push({
          key: `patch:${name}`,
          title: $_("app.releases.patch.headerFailed"),
          sub: name,
          pct: null,
          tone: "red",
          open: () => openRelease(name),
        });
      }
    }
    if ($showUploading) {
      list.push({
        key: "release-upload",
        title: $inProcess ? $_("app.releases.uploading") : $_("app.releases.stoped"),
        sub: `${$releaseName} · ${$uploadedFiles} / ${$totalFiles}`,
        pct: $totalFiles > 0 ? ($uploadedFiles / $totalFiles) * 100 : $inProcess ? null : 0,
        tone: $inProcess ? "amber" : "red",
        open: () => openRelease("__uploading__"),
      });
    }
    if ($enginePublish.status === "running") {
      const ph = $enginePublish.upload.total > 0 ? $enginePublish.upload : $enginePublish.download;
      list.push({
        key: "engine",
        title: $_("app.enginePublish.title"),
        sub: `${$enginePublish.releaseName} · ${ph.done} / ${ph.total}`,
        pct: ph.total > 0 ? (ph.done / ph.total) * 100 : null,
        tone: "amber",
        open: () => showDlgEnginePublish.set(true),
      });
    }
    if ($packRunning) {
      list.push({
        key: "pack",
        title: $_("ui.dev.tab.pack"),
        sub: $_(PACK_STATUS[$packStatus] ?? PACK_STATUS[0]),
        pct: $packProgress,
        tone: "amber",
        open: () => onselect("pack"),
      });
    }
    if ($unpackRunning) {
      list.push({
        key: "unpack",
        title: $_("ui.dev.tab.unpack"),
        sub: `${Math.round($unpackProgress)}%`,
        pct: $unpackProgress,
        tone: "amber",
        open: () => onselect("unpack"),
      });
    }
    return list;
  });
</script>

<div class="jobs">
  <div class="cap">{$_("ui.dev.jobs.title")} · {jobs.length}</div>
  {#if jobs.length === 0}
    <div class="none">{$_("ui.dev.jobs.none")}</div>
  {:else}
    <div class="list">
      {#each jobs as j (j.key)}
        <button class="job" class:red={j.tone === "red"} onclick={j.open}>
          <b>{j.title}</b>
          <span>{j.sub}</span>
          {#if j.pct !== null || j.tone === "amber"}<ProgressBar value={j.pct} tone={j.tone} height={3} />{/if}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .jobs {
    flex: none;
    border-top: 1px solid var(--c-line);
    padding: 10px 10px 12px;
    max-height: 45%;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .cap {
    font-size: 10px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--c-text-3);
    margin: 0 4px 6px;
  }
  .none {
    margin: 0 4px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    overflow-y: auto;
    min-height: 0;
  }
  .job {
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: 100%;
    padding: 7px 8px;
    background: var(--c-panel-2);
    border: 1px solid var(--c-line);
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .job:hover {
    border-color: var(--c-line-2);
  }
  .job.red {
    border-color: var(--c-red-line);
  }
  .job b {
    font-size: var(--fs-sm);
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .job span {
    font-size: var(--fs-xs);
    color: var(--c-text-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .job.red b {
    color: var(--c-red-hi);
  }
</style>
