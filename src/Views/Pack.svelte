<script lang="ts">
  // Pack the game into split archives + manifest.json (concept DV-D1p): form left, progress/result right.
  // Progress lives in store/pack, so a running pack survives leaving the page.
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy } from "svelte";
  import { FolderOpen, ArrowRight, Check, Square, CircleDot } from "lucide-svelte";

  import {
    progress,
    isInProcess,
    finish,
    completed,
    success,
    error,
    skippedFiles,
    currentFile,
    processedSize,
    packedSnapshot,
    totalSize,
    status,
  } from "../store/pack";
  import { configReady } from "../store/main";
  import { versions, releaseName, releasePath } from "../store/upload";
  import { errorText, hasErrorCode, translateBackendError, translateEngineWarning } from "../lib/errorCodes";
  import { choosePath, chooseFilePath } from "../utils/path";
  import { DEFAULT_EXCLUDE_PATTERNS } from "../consts";
  import { UiButton, ProgressBar, Alert } from "../ui";
  import SnapshotQueue from "../Components/Dev/SnapshotQueue.svelte";
  import { gameTag, isDevChannel } from "../lib/gameSnapshot";
  import DevHead from "../Components/Dev/DevHead.svelte";
  import Field from "../Components/Dev/Field.svelte";
  import { releasesFocus, devTabRequest } from "../Components/Dev/devState";

  import { getInMb, parseBytes } from "../utils/dwn";

  let packPath = $state("");
  let targetPath = $state("");
  let chunkSize = $state(2000);
  let exePath = $state("");
  // Engine build (xray-16 tag) the release is pinned to; empty = detected
  // from bin/xrCore.dll of the source (nothing detected = bundled engine).
  let engineVersion = $state("");
  // Game release the pack is for: the detected build is checked against its engine_1.
  let packReleaseName = $state("");
  let snapshotEnabled = $state(true);
  let snapshotVersion = $state("");
  let rolling = $derived(isDevChannel(packReleaseName));
  let snapshotTag = $derived(gameTag(snapshotVersion.trim() || packReleaseName));
  let snapshotInvalid = $derived(!rolling && snapshotEnabled && !snapshotTag);
  let engineDetecting = $state(false);
  let detectionRequest = 0;
  let automaticPin = "";
  let engineDetection = $state<EngineDetection | null>(null);
  let engineDetectError = $state("");
  // Addon folders the launcher installed (marker source index/zip/local) are not packed unless asked (decision 59/3).
  let includeCatalogAddons = $state(false);
  // Engine pin outcome of the last successful pack.
  let packEngineVersion = $state<string | null>(null);
  let packEngineWarnings = $state<EngineWarning[]>([]);

  async function chooseSrcPath() {
    await choosePath((selected) => {
      if (packPath !== selected) {
        exePath = "";
        if (engineVersion === automaticPin) engineVersion = "";
        automaticPin = "";
      }
      packPath = selected;
      engineDetection = null;
      engineDetectError = "";
      void detectEngine();
    });
  }

  /// Engine build of `<packPath>/bin/xrCore.dll` (fixes plan §1.2): prefills
  /// an empty pin; the pack detects it again and warns on a mismatch.
  async function detectEngine() {
    if (!packPath.trim()) return;
    const request = ++detectionRequest;
    engineDetecting = true;
    engineDetection = null;
    engineDetectError = "";
    try {
      const detection = await invoke<EngineDetection>("detect_engine_version", {
        sourcePath: packPath,
        releaseName: packReleaseName.trim(),
      });
      if (request !== detectionRequest) return;
      engineDetection = detection;
      if (!engineVersion.trim() || engineVersion === automaticPin) {
        automaticPin = detection.version || "";
        engineVersion = automaticPin;
      }
    } catch (e) {
      if (request === detectionRequest) engineDetectError = errorText(e);
    } finally {
      if (request === detectionRequest) engineDetecting = false;
    }
  }
  async function chooseTargetPath() {
    await choosePath((selected) => (targetPath = selected));
  }
  async function chooseExePath() {
    await chooseFilePath((selected) => (exePath = selected));
  }
  type PackResult = {
    snapshotTag?: string;
    skippedFiles: string[];
    totalFilesCount: number;
    engineVersion: string | null;
    engineDetection: EngineDetection | null;
    engineWarnings: EngineWarning[];
    /** Addon folders: linkedSkipped (a folder of development linked by `path`, not packed), markerUnreadable (packed). */
    addonWarnings?: PackAddonWarning[];
    /** What the release must carry: gwMergeMissing / gwMergeExcluded (bin/ has an engine without its gw_merge). */
    releaseWarnings?: PackReleaseWarning[];
  };
  type PackAddonWarning = { code: string; folder: string; detail: string };
  let packAddonWarnings = $state<PackAddonWarning[]>([]);
  const PACK_ADDON_WARNING_CODES = ["linkedSkipped", "markerUnreadable"];
  type PackReleaseWarning = { code: string; path: string };
  let packReleaseWarnings = $state<PackReleaseWarning[]>([]);
  const PACK_RELEASE_WARNING_CODES = ["gwMergeMissing", "gwMergeExcluded"];

  async function startPack() {
    if (packPath === "" || targetPath === "" || $isInProcess || snapshotInvalid) return;
    $packedSnapshot = rolling ? "Global-War-Dev" : snapshotEnabled ? snapshotTag : "";

    // chunkSize must be a positive integer (MB)
    const chunkSizeInt = Math.floor(Number(chunkSize));
    if (!Number.isFinite(chunkSizeInt) || chunkSizeInt <= 0) return;
    chunkSize = chunkSizeInt;

    $progress = 0;
    $isInProcess = true;
    $finish = false;
    $success = false;
    $error = "";
    $skippedFiles = [];
    packEngineVersion = null;
    packEngineWarnings = [];
    packAddonWarnings = [];
    packReleaseWarnings = [];

    try {
      await invoke<AppConfig>("set_pack_paths", { source: packPath, target: targetPath });

      const result = await invoke<PackResult>("create_split_archives", {
        sourceDir: packPath,
        targetPath: targetPath,
        chunkSize,
        exePath: exePath && exePath.length ? exePath : null,
        engineVersion: engineVersion === automaticPin ? null : engineVersion.trim() || null,
        releaseName: packReleaseName.trim() || null,
        excludePatterns: DEFAULT_EXCLUDE_PATTERNS,
        includeCatalogAddons,
        snapshotTag: $packedSnapshot || null,
      });
      $packedSnapshot = result.snapshotTag ?? "";
      packEngineVersion = result?.engineVersion ?? null;
      packEngineWarnings = result?.engineWarnings ?? [];
      packAddonWarnings = (result?.addonWarnings ?? []).filter((w) => PACK_ADDON_WARNING_CODES.includes(w.code));
      packReleaseWarnings = (result?.releaseWarnings ?? []).filter((w) => PACK_RELEASE_WARNING_CODES.includes(w.code));

      $progress = 100;
      // `success` survives the effect below (which immediately clears
      // `completed`), so the result message stays visible.
      $success = true;
      $skippedFiles = result?.skippedFiles ?? [];
      if ($skippedFiles.length) {
        console.warn("pack skipped files: ", $skippedFiles);
      }
      $completed = true;
    } catch (e) {
      // Every packing error (no files, file over the chunk limit, walk failure)
      // used to end up as an unhandled rejection — the user only saw the button
      // reset (item 33).
      console.error("pack failed: ", e);
      $error = translateBackendError(e, $_);
      $progress = 0;
      $isInProcess = false;
      $finish = false;
    }
  }

  function getStatusStr(st: number) {
    switch (st) {
      case 0:
        return "addFiles";
      case 1:
        return "compressing";
      case 2:
        return "hashing";
      case 3:
        return "buildingSnapshot";
    }
  }

  let finishTimers: ReturnType<typeof setTimeout>[] = [];

  $effect(() => {
    if ($configReady) {
      invoke<AppConfig>("get_config").then((config) => {
        packPath = config.pack_source_dir;
        targetPath = config.pack_target_dir;
      });
    }
    if ($completed) {
      $completed = false;

      for (const t of finishTimers) clearTimeout(t);
      finishTimers = [
        setTimeout(() => ($finish = true), 500),
        setTimeout(() => ($isInProcess = false), 1000),
        setTimeout(() => ($finish = false), 1500),
      ];
    }
  });

  onDestroy(() => {
    for (const t of finishTimers) clearTimeout(t);
  });

  // --- page actions (no new backend commands) ---
  async function openTarget() {
    if (!targetPath) return;
    try {
      await invoke("open_explorer", { path: targetPath });
    } catch (e) {
      console.error("open_explorer failed:", e);
    }
  }

  /// "Create a release from this folder": prefill the new release form in Releases.
  function createReleaseFromFolder() {
    if (!targetPath) return;
    releasePath.set(targetPath);
    if (/^\d{4}\.\d{2}\.\d{2}-Dev\.\d{9}$/.test($packedSnapshot)) releaseName.set("Global War Dev");
    else if (!$releaseName.trim()) releaseName.set(packReleaseName.trim() || $packedSnapshot);
    releasesFocus.set("__add__");
    devTabRequest.set("releases");
  }

  const STAGES = $derived(($isInProcess || $success ? $packedSnapshot : rolling || snapshotEnabled) ? [0, 1, 2, 3] : [0, 1, 2]);
  function stageState(i: number): "done" | "running" | "pending" {
    if ($success) return "done";
    if (!$isInProcess) return "pending";
    if (i < $status) return "done";
    return i === $status ? "running" : "pending";
  }

  let warnCount = $derived(
    $skippedFiles.length + packAddonWarnings.length + packReleaseWarnings.length + packEngineWarnings.length,
  );
</script>

<div class="pack-page">
  <DevHead title={$_("ui.dev.tab.pack")} note={$_("ui.dev.pack.headNote")} />

  <SnapshotQueue />
  <div class="grid">
    <div class="form">
      <h3 class="ui-caption">{$_("ui.dev.pack.sourceTitle")}</h3>
      <Field label={$_("app.pack.source.placeholder")}>
        <input type="text" readonly value={packPath} placeholder={$_("app.pack.source.placeholder")} class="ui-input" title={packPath} />
        <UiButton onclick={chooseSrcPath} disabled={$isInProcess}>{$_("app.pack.source.btn")}</UiButton>
      </Field>
      <Field label={$_("app.pack.target.placeholder")}>
        <input type="text" readonly value={targetPath} placeholder={$_("app.pack.target.placeholder")} class="ui-input" title={targetPath} />
        <UiButton onclick={chooseTargetPath} disabled={$isInProcess}>{$_("app.pack.target.btn")}</UiButton>
      </Field>
      <Field label={$_("app.pack.exePath")}>
        <input type="text" readonly value={exePath} placeholder={$_("app.pack.exePath")} class="ui-input" title={exePath} />
        <UiButton onclick={chooseExePath} disabled={$isInProcess}>{$_("app.pack.source.btn")}</UiButton>
      </Field>

      <h3 class="ui-caption sec">{$_("ui.dev.pack.engineTitle")}</h3>
      <div class="pair">
        <Field grow label={$_("app.pack.releaseName")}>
          <input
            type="text"
            list="pack-release-names"
            bind:value={packReleaseName}
            disabled={$isInProcess}
            placeholder={$_("app.pack.releaseNameHint")}
            class="ui-input" />
          <datalist id="pack-release-names">
            {#each $versions as v (v.path + "|" + v.name)}
              <option value={v.name}></option>
            {/each}
          </datalist>
        </Field>
        <div class="chunk">
          <Field label={$_("ui.dev.pack.chunkSize")}>
            <input type="number" min="1" step="1" bind:value={chunkSize} placeholder={$_("app.pack.chunkSize")} title={$_("app.pack.chunkSize")} class="ui-input" />
          </Field>
        </div>
      </div>
      <Field label={$_("app.pack.engineVersion")}>
        <input type="text" bind:value={engineVersion} disabled={$isInProcess} placeholder={$_("app.pack.engineVersionHint")} class="ui-input" />
        <UiButton onclick={detectEngine} disabled={$isInProcess || !packPath.trim()} loading={engineDetecting}>
          {$_("app.engineDetect.button")}
        </UiButton>
      </Field>
      {#if engineDetection}
        <div class="detect">
          {#if engineDetection.version}
            <span>{$_("app.engineDetect.detected", { values: { version: engineDetection.version } })}</span>
            {#if packReleaseName.trim()}
              {#if engineDetection.published}
                <span class="ui-ok">· {$_("app.engineDetect.published")}</span>
              {:else}
                <span class="ui-danger">· {$_("app.engineDetect.notPublished")}</span>
              {/if}
            {/if}
          {:else}
            <span class="ui-danger">{$_("app.engineDetect.notReleaseBuild")}</span>
          {/if}
          {#if engineDetection.commit}
            <span class="ui-mono ui-dim">· {$_("app.engineDetect.commit", { values: { commit: engineDetection.commit.slice(0, 12) } })}</span>
          {/if}
        </div>
      {:else if engineDetectError}
        <div class="detect">
          {#if hasErrorCode(engineDetectError, "ENGINE_BINARY_NOT_FOUND")}
            <span class="ui-muted">{$_("app.engineDetect.noEngine")}</span>
          {:else}
            <span class="ui-danger">{$_("app.engineDetect.failed")}: {translateBackendError(engineDetectError, $_)}</span>
          {/if}
        </div>
      {/if}

      <label class="ui-check addons">
        <input type="checkbox" checked={rolling || snapshotEnabled} onchange={(e) => snapshotEnabled = e.currentTarget.checked} disabled={$isInProcess || rolling} />
        <span>
          {$_("app.pack.snapshot")}
          <small>{$_("app.pack.snapshotHint")}</small>
        </span>
      </label>
      {#if rolling}
        <small>{$_("app.pack.rolling")}</small>
      {:else if snapshotEnabled}
        <Field label={$_("app.pack.snapshotVersion")}>
          <input type="text" bind:value={snapshotVersion} class="ui-input" maxlength="64"
            placeholder={gameTag(packReleaseName) || "0.5.6-Beta"} disabled={$isInProcess} aria-invalid={snapshotInvalid} />
        </Field>
        {#if snapshotInvalid}<small class="ui-dim">{$_("app.backendErrors.SNAPSHOT_INVALID_TAG")}</small>{/if}
      {/if}

      <label class="ui-check addons" title={$_("app.pack.includeCatalogAddonsHint")}>
        <input type="checkbox" bind:checked={includeCatalogAddons} disabled={$isInProcess} />
        <span>
          {$_("app.pack.includeCatalogAddons")}
          <small>{$_("app.pack.includeCatalogAddonsHint")}</small>
        </span>
      </label>

      <div class="go">
        <UiButton variant="primary" onclick={() => void startPack()} disabled={!packPath || !targetPath || snapshotInvalid} loading={$isInProcess}>
          {$isInProcess ? $_("app.pack.packing") + "…" : $_("app.pack.start")}
        </UiButton>
        <span class="ui-dim">{$_("ui.dev.pack.survives")}</span>
      </div>
    </div>

    <aside class="side">
      <h3 class="ui-caption">{$_("ui.dev.progressTitle")}</h3>
      <div class="state">
        {#if $isInProcess && !$success}
          <b>{$_(`app.pack.${getStatusStr($status)}`)}</b>
        {:else if $error}
          <b class="ui-danger">{$_("app.pack.failed")}</b>
        {:else if $success}
          <b class:ui-ok={warnCount === 0}>{warnCount > 0 ? $_("ui.dev.pack.doneWarn") : $_("ui.dev.pack.done")}</b>
        {:else}
          <b class="ui-dim">{$_("ui.dev.notStarted")}</b>
        {/if}
        {#if $isInProcess || $success}
          <span class="vol">
            {$_("app.pack.size")}{getInMb($processedSize)}/{getInMb($totalSize)}{$_(`app.common.${parseBytes($totalSize / 1024)[1]}`)}
          </span>
        {/if}
      </div>
      <ProgressBar value={$progress} height={6} tone={$error ? "red" : "amber"} />

      <ul class="stages">
        {#each STAGES as i (i)}
          {@const st = stageState(i)}
          <li class={st}>
            {#if st === "done"}<Check size={13} />{:else if st === "running"}<CircleDot size={13} />{:else}<Square size={11} />{/if}
            {$_(`app.pack.${getStatusStr(i)}`)}
          </li>
        {/each}
      </ul>

      {#if $success && $packedSnapshot}
        <small class="ui-ok">{$_("app.pack.prepared", { values: { tag: $packedSnapshot } })}</small>
      {/if}
      {#if $isInProcess && $currentFile}
        <div class="file ui-mono" title={$currentFile}>{$_("app.pack.file")} {$currentFile}</div>
      {/if}

      {#if $error}
        <Alert tone="error" title={$_("app.pack.failed")} text={$error}>
          {#snippet actions()}
            <UiButton size="sm" onclick={() => void startPack()}>{$_("ui.common.retry")}</UiButton>
          {/snippet}
        </Alert>
      {/if}

      {#if $success}
        <div class="res ok"><Check size={13} /> {$_("app.pack.hashesDone")}</div>
        <div class="res" class:ok={!!packEngineVersion}>
          {#if packEngineVersion}
            <Check size={13} /> {$_("app.pack.enginePinned", { values: { version: packEngineVersion } })}
          {:else}
            {$_("app.pack.engineNotPinned")}
          {/if}
        </div>
        {#if $skippedFiles.length}
          <div class="warn">{$_("app.pack.skippedFiles", { values: { count: $skippedFiles.length } })}</div>
        {/if}
        {#each packAddonWarnings as w}
          <div class="warn" title={w.detail}>{$_(`app.pack.addonWarnings.${w.code}`, { values: { folder: w.folder } })}</div>
        {/each}
        {#each packReleaseWarnings as w}
          <div class="warn">{$_(`app.pack.releaseWarnings.${w.code}`, { values: { path: w.path } })}</div>
        {/each}
        {#each packEngineWarnings as w}
          <div class="warn" title={w.message}>{translateEngineWarning(w, $_)}</div>
        {/each}
      {/if}

      <div class="side-foot">
        <UiButton full icon={FolderOpen} onclick={openTarget} disabled={!targetPath}>{$_("ui.dev.openFolder")}</UiButton>
        <UiButton full onclick={createReleaseFromFolder} disabled={!targetPath || $isInProcess}>
          {$_("ui.dev.pack.toRelease")}
          <ArrowRight size={14} />
        </UiButton>
      </div>
    </aside>
  </div>
</div>

<style>
  .pack-page {
    display: flex;
    flex-direction: column;
    min-height: 100%;
  }
  .grid {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 300px;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
    min-width: 0;
  }
  .ui-caption.sec {
    margin-top: 8px;
  }
  .pair {
    display: flex;
    gap: 12px;
    align-items: flex-end;
  }
  .chunk {
    width: 150px;
    flex: none;
  }
  .detect {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    margin-top: -4px;
  }
  .addons {
    align-items: flex-start;
    margin-top: 4px;
  }
  .addons input {
    margin-top: 2px;
  }
  .addons span {
    display: flex;
    flex-direction: column;
    gap: 2px;
    color: var(--c-text);
  }
  .addons small {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .go {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 6px;
    flex-wrap: wrap;
    font-size: var(--fs-sm);
  }
  .side {
    border-left: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.55);
    padding: 18px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }
  .state {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .state b {
    font-weight: 600;
  }
  .vol {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .stages {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--fs-sm);
  }
  .stages li {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--c-text-3);
  }
  .stages li.done {
    color: var(--c-text-2);
  }
  .stages li.done :global(svg) {
    color: var(--c-green);
  }
  .stages li.running {
    color: var(--c-text);
  }
  .stages li.running :global(svg) {
    color: var(--c-amber-hi);
  }
  .file {
    color: var(--c-text-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .res {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .res.ok :global(svg) {
    color: var(--c-green);
    flex: none;
    margin-top: 2px;
  }
  .warn {
    font-size: var(--fs-sm);
    color: var(--c-red-hi);
    padding-left: 8px;
    border-left: 2px solid var(--c-red);
    word-break: break-word;
  }
  .side-foot {
    margin-top: auto;
    padding-top: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
</style>
