<script lang="ts">
  // Portrait 3:4 tile of a version (VS-B1x). Click / Enter opens the version page;
  // the buttons on the hover overlay handle their own clicks.
  import { _ } from "svelte-i18n";
  import { Play, Check, Download, Pause, RotateCw, AlertTriangle } from "lucide-svelte";
  import { Cover, UiButton } from "../../ui";
  import { navigate } from "../../store/menu";
  import { selectedVersion } from "../../store/upload";
  import { gameStatus, moveProgress, patchCheckResults } from "../../store/main";
  import { isVersionBusy, versionTasks, engineOps } from "../../store/engine";
  import { patchChecks, missingPatches, missingSize } from "../../lib/patchCheck";
  import {
    fmtBytes,
    isVersionErrored,
    downloadSpeedText,
    chooseInstalledVersion,
    runVersion,
    pauseDownload,
    continueDownload,
  } from "../../lib/versionActions";
  import PatchChain from "./PatchChain.svelte";
  import { mediaOf } from "../../lib/media";

  let {
    version,
    installed,
    isMain = false,
    manual = false,
  }: { version: Version; installed: boolean; isMain?: boolean; manual?: boolean } = $props();

  let name = $derived(version.name);
  let media = $derived($mediaOf(name));
  let selected = $derived(installed && $selectedVersion === name);
  let busy = $derived(installed && $isVersionBusy(name));
  let task = $derived($versionTasks.get(name) ?? ($engineOps.get(name) ? "engine" : null));
  let movePct = $derived($moveProgress.get(name)?.percentage);
  let running = $derived($gameStatus.running && $gameStatus.version_name === name);
  let otherRunning = $derived($gameStatus.running && $gameStatus.version_name !== name);

  let missingCount = $derived(
    installed ? (missingPatches($patchChecks.get(name)).length || ($patchCheckResults.get(name)?.count ?? 0)) : 0,
  );
  let missingBytes = $derived(installed ? missingSize($patchChecks.get(name)) : 0);

  let errored = $derived(!installed && isVersionErrored(version));
  let downloading = $derived(!installed && !!version.inProgress);
  let paused = $derived(!installed && !!version.isStoped && !errored);
  let progress = $derived(version.downloadProgress ?? 0);

  let lastPatch = $derived(version.installed_updates?.length ? version.installed_updates[version.installed_updates.length - 1].name : version.manifest?.snapshot_tag ?? null);
  let size = $derived(version.manifest?.total_size ? fmtBytes($_, version.manifest.total_size) : "");
  let dlSize = $derived(version.manifest?.compressed_size ? fmtBytes($_, version.manifest.compressed_size) : "");
  let subline = $derived(installed ? (manual ? version.installed_path : (lastPatch ?? version.engine_pin ?? "")) : size);

  function open() {
    navigate("version", { name });
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === "Enter" && e.target === e.currentTarget) open();
  }
  function stop(fn: () => void) {
    return (e: MouseEvent) => {
      e.stopPropagation();
      fn();
    };
  }
</script>

<div
  class="tile"
  class:sel={selected}
  class:err={errored}
  role="link"
  tabindex="0"
  title={name}
  onclick={open}
  onkeydown={onKey}>
  <div class="cv">
    <Cover kind="cover" path={media?.cover} seed={name} alt={name} class="art" />

    <div class="chips tl">
      {#if selected}
        <span class="chip light"><Check size={11} strokeWidth={2.4} />{$_("ui.versions.tile.selected")}</span>
      {/if}
      {#if busy && task}
        <span class="chip amber">
          {$_(`ui.versions.busy.${task}`)}{#if task === "move" && movePct != null}&nbsp;{Math.round(movePct)}%{/if}
        </span>
      {:else if downloading}
        <span class="chip amber">{$_("ui.versions.tile.downloading", { values: { pct: Math.round(progress) } })}</span>
      {:else if paused}
        <span class="chip">{$_("ui.versions.tile.paused")}</span>
      {/if}
      {#if isMain}
        <span class="chip">{$_("ui.versions.tile.nearLauncher")}</span>
      {:else if manual}
        <span class="chip">{$_("ui.versions.tile.manual")}</span>
      {/if}
    </div>

    {#if missingCount > 0 && !downloading}
      <span class="chip red bl">
        <Download size={11} strokeWidth={2} />{$_("ui.versions.tile.patchesMissing", { values: { n: missingCount } })}
      </span>
    {/if}

    {#if downloading || paused}
      <div class="strip">
        <div class="bar"><i style="width:{Math.max(0, Math.min(100, progress))}%" class:grey={paused}></i></div>
        <span>{Math.round(progress)}%{#if downloading}{" · "}{downloadSpeedText(version)}{/if}</span>
        {#if version.totalFileCount}
          <span class="ui-dim">{$_("ui.versions.tile.files", { values: { done: version.downloadedFilesCnt ?? 0, total: version.totalFileCount } })}</span>
        {/if}
      </div>
    {:else if errored}
      <div class="strip red">
        <span><AlertTriangle size={12} /> {$_("ui.versions.tile.errorAt", { values: { pct: Math.round(progress) } })}</span>
      </div>
    {/if}

    <div class="hov">
      {#if installed}
        <UiButton
          variant="primary"
          size="sm"
          icon={Play}
          disabled={otherRunning || busy || running}
          onclick={stop(() => runVersion(version))}>
          {running ? $_("app.launch.inGame") : $_("ui.versions.tile.play")}
        </UiButton>
        {#if !selected}
          <UiButton size="sm" icon={Check} onclick={stop(() => chooseInstalledVersion(version))}>{$_("app.releases.toSelect")}</UiButton>
        {/if}
      {:else if downloading}
        <UiButton size="sm" icon={Pause} onclick={stop(() => pauseDownload(name))}>{$_("ui.versions.dl.pause")}</UiButton>
      {:else if errored}
        <UiButton variant="outline-danger" size="sm" icon={RotateCw} onclick={stop(() => continueDownload(version))}>{$_("app.download.retryFailed")}</UiButton>
      {:else if paused}
        <UiButton size="sm" icon={Play} onclick={stop(() => continueDownload(version))}>{$_("app.download.continue")}</UiButton>
      {:else}
        <UiButton size="sm" icon={Download} onclick={stop(() => navigate("version", { name, anchor: "install" }))}>
          {$_("ui.versions.tile.download")}{dlSize ? ` · ${dlSize}` : ""}
        </UiButton>
      {/if}
      <span class="hint">{$_("ui.versions.tile.openHint")}</span>
    </div>
  </div>

  <div class="tbd">
    <b>{name}</b>
    {#if media?.tagline}<div class="tag" title={media.tagline}>{media.tagline}</div>{/if}
    <div class="sub ui-muted" title={subline}>
      {subline || "\u00a0"}{#if installed && missingCount > 0 && missingBytes}<span class="ui-dim">{" · "}{fmtBytes($_, missingBytes)}</span>{/if}
    </div>
    {#if installed && !manual}
      <PatchChain {version} />
    {/if}
    <div class="st" class:ui-danger={errored}>
      <span class="sd" class:o={!installed} class:r={errored}></span>
      {#if installed}
        {missingCount > 0 ? $_("ui.versions.tile.installed") : $_("ui.versions.tile.upToDate")}
      {:else if errored}
        {$_("ui.versions.tile.interrupted")}
      {:else if downloading || paused}
        {$_("ui.versions.tile.installing")}
      {:else}
        {$_("ui.versions.tile.notInstalled")}
      {/if}
    </div>
  </div>
</div>

<style>
  .tile {
    position: relative;
    display: flex;
    flex-direction: column;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    cursor: pointer;
    min-width: 0;
    transition:
      border-color var(--t-fast),
      transform var(--t-fast);
    animation: tile-in 180ms var(--ease) both;
  }
  @keyframes tile-in {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
  .tile:hover,
  .tile:focus-visible {
    border-color: var(--c-line-2);
  }
  .tile:focus-visible {
    outline: 2px solid var(--c-amber);
    outline-offset: 2px;
  }
  .tile.sel {
    outline: 2px solid var(--c-amber);
    outline-offset: -1px;
  }
  .tile.err {
    border-color: var(--c-red-line);
  }
  .cv {
    position: relative;
    aspect-ratio: 3 / 4;
    border-bottom: 1px solid var(--c-line);
    overflow: hidden;
  }
  .cv :global(.art) {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    transition: filter var(--t-fast);
  }
  .tile:hover .cv :global(.art) {
    filter: brightness(0.55);
  }
  .chips {
    position: absolute;
    left: 8px;
    top: 8px;
    right: 8px;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    z-index: 1;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 20px;
    padding: 0 6px;
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    white-space: nowrap;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    background: rgba(10, 11, 12, 0.85);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
  }
  .chip.light {
    background: var(--c-amber);
    border-color: var(--c-amber);
    color: var(--c-text-inv);
  }
  .chip.amber {
    border-color: var(--c-amber-line);
    color: var(--c-amber-hi);
  }
  .chip.red {
    border-color: var(--c-red-line);
    background: rgba(60, 18, 14, 0.92);
    color: #f3d6d1;
  }
  .bl {
    position: absolute;
    left: 8px;
    bottom: 8px;
    z-index: 1;
    max-width: calc(100% - 16px);
  }
  .strip {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 8px 7px;
    background: rgba(10, 11, 12, 0.9);
    border-top: 1px solid var(--c-line-2);
    font-size: var(--fs-xs);
    line-height: 1.3;
  }
  .strip.red {
    background: rgba(56, 20, 16, 0.94);
    border-top-color: var(--c-red-line);
    color: #f3d6d1;
  }
  .strip span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .bar {
    height: 3px;
    background: rgba(255, 255, 255, 0.1);
    margin-bottom: 3px;
  }
  .bar i {
    display: block;
    height: 100%;
    background: linear-gradient(90deg, var(--c-amber-lo), var(--c-amber-hi));
    transition: width 0.3s var(--ease);
  }
  .bar i.grey {
    background: var(--c-text-3);
  }
  .hov {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 10px;
    background: rgba(8, 9, 10, 0.55);
    opacity: 0;
    pointer-events: none;
    transition: opacity 90ms;
  }
  .tile:hover .hov,
  .tile:focus-within .hov {
    opacity: 1;
    pointer-events: auto;
  }
  .hov :global(.ui-btn) {
    min-width: 128px;
    max-width: 100%;
  }
  .hint {
    font-size: var(--fs-xs);
    color: var(--c-text-2);
    text-align: center;
  }
  .tbd {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 8px 10px 10px;
    min-width: 0;
    flex: 1;
  }
  .tbd b {
    font-size: var(--fs-md);
    font-weight: 600;
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tag {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    font-size: var(--fs-xs);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .st {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: auto;
    padding-top: 2px;
    font-size: var(--fs-xs);
    color: var(--c-text-2);
  }
  .sd {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c-green);
    flex: none;
  }
  .sd.o {
    background: transparent;
    border: 1px solid var(--c-text-3);
  }
  .sd.r {
    background: var(--c-red);
    border-color: var(--c-red);
  }
</style>
