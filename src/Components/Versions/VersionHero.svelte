<script lang="ts">
  // Hero of the version page (VP-B1 / VP-B1n): banner, cover, name, status, path, chips, main actions.
  import { _ } from "svelte-i18n";
  import { Play, Check, RefreshCw, FolderOpen, MoreVertical, MoveRight, Trash2, Download, ChevronDown, Palette } from "lucide-svelte";
  import { navigate } from "../../store/menu";
  import { Cover, UiButton, ProgressBar } from "../../ui";
  import { selectedVersion } from "../../store/upload";
  import { gameStatus, moveProgress } from "../../store/main";
  import { isVersionBusy, versionTasks, engineOps } from "../../store/engine";
  import { patchChecks, missingPatches } from "../../lib/patchCheck";
  import {
    fmtBytes,
    shortPath,
    isVersionErrored,
    downloadSpeedText,
    chooseInstalledVersion,
    runVersion,
    checkPatches,
    openGameDir,
    moveVersion,
    deleteVersion,
  } from "../../lib/versionActions";
  import { mediaOf } from "../../lib/media";

  let {
    version,
    installed,
    isMain = false,
    manual = false,
    editable = false,
    addonsCount = null,
    onanchor,
  }: {
    version: Version;
    installed: boolean;
    isMain?: boolean;
    manual?: boolean;
    /** The player may give the version his own look (VersionMediaEdit). */
    editable?: boolean;
    addonsCount?: number | null;
    onanchor: (id: string) => void;
  } = $props();

  let name = $derived(version.name);
  let media = $derived($mediaOf(name));
  let selected = $derived(installed && $selectedVersion === name);
  let busy = $derived(installed && $isVersionBusy(name));
  let task = $derived($versionTasks.get(name) ?? ($engineOps.get(name) ? "engine" : null));
  let movePct = $derived($moveProgress.get(name)?.percentage);
  let running = $derived($gameStatus.running && $gameStatus.version_name === name);
  let otherRunning = $derived($gameStatus.running && $gameStatus.version_name !== name);
  let checkState = $derived($patchChecks.get(name));
  let missing = $derived(missingPatches(checkState));

  let lastPatch = $derived(version.installed_updates?.length ? version.installed_updates[version.installed_updates.length - 1].name : version.manifest?.snapshot_tag ?? null);
  let errored = $derived(!installed && isVersionErrored(version));
  let downloading = $derived(!installed && !!version.inProgress);
  let paused = $derived(!installed && !!version.isStoped && !errored);
  let size = $derived(version.manifest?.total_size ? fmtBytes($_, version.manifest.total_size) : "");
  let dlSize = $derived(version.manifest?.compressed_size ? fmtBytes($_, version.manifest.compressed_size) : "");

  let menuOpen = $state(false);
  function toggleMenu(e: MouseEvent) {
    e.stopPropagation();
    menuOpen = !menuOpen;
  }
  function menuAction(fn: () => void) {
    menuOpen = false;
    fn();
  }
</script>

<svelte:window onclick={() => (menuOpen = false)} />

<section class="hero" class:menu-open={menuOpen}>
  <div class="bgwrap">
    <Cover kind="banner" path={media?.banner ?? media?.cover} seed={name} placeholder="blank" class="bg" />
    <div class="shade"></div>
  </div>
  <div class="inner">
    <Cover kind="cover" path={media?.cover} seed={name} alt={name} class="cover" />
    <div class="info">
      <div class="over">
        {$_("ui.versions.page.overline")} ·
        {installed ? $_("ui.versions.tile.installed") : $_("ui.versions.tile.notInstalled")}
      </div>
      <h1 title={name}>{name}</h1>
      {#if media?.tagline}<div class="tagline" title={media.tagline}>{media.tagline}</div>{/if}
      <div class="meta">
        {#if installed}
          {#if lastPatch}<span class="ui-value">{lastPatch}</span>{" · "}{/if}
          {#if version.engine_pin}<span>{$_("ui.versions.page.engineShort")} {version.engine_pin}</span>{" · "}{/if}
          <span class="path" title={version.installed_path}>{shortPath(version.installed_path, 64)}</span>
        {:else}
          {#if version.manifest?.engine?.version}<span>{$_("ui.versions.page.engineShort")} {version.manifest.engine.version}</span>{/if}
          {#if size}<span>{" · "}{$_("ui.versions.page.onDisk")} {size}</span>{/if}
        {/if}
      </div>
      <div class="chips">
        {#if selected}
          <span class="chip light"><Check size={11} strokeWidth={2.4} />{$_("ui.versions.tile.selected")}</span>
        {/if}
        {#if busy && task}
          <span class="chip amber">
            {$_(`ui.versions.busy.${task}`)}{#if task === "move" && movePct != null}&nbsp;{Math.round(movePct)}%{/if}
          </span>
        {/if}
        {#if running}
          <span class="chip amber">{$_("app.launch.inGame")}</span>
        {/if}
        {#if missing.length > 0}
          <button class="chip red" onclick={() => onanchor("patches")}>
            <Download size={11} />{$_("ui.versions.tile.patchesMissing", { values: { n: missing.length } })}
          </button>
        {/if}
        {#if isMain}
          <span class="chip">{$_("ui.versions.tile.nearLauncher")}</span>
        {:else if manual}
          <span class="chip">{$_("ui.versions.tile.manual")}</span>
        {/if}
        {#if downloading}
          <span class="chip amber">{$_("ui.versions.tile.downloading", { values: { pct: Math.round(version.downloadProgress ?? 0) } })}</span>
        {:else if paused}
          <span class="chip">{$_("ui.versions.tile.paused")}</span>
        {:else if errored}
          <span class="chip red">{$_("ui.versions.tile.downloadError")}</span>
        {/if}
        {#if installed}
          <button class="ui-link addons" onclick={() => onanchor("addons")}>
            {addonsCount == null
              ? $_("ui.versions.page.addonsLink")
              : addonsCount > 0
                ? $_("ui.versions.page.addonsCount", { values: { n: addonsCount } })
                : $_("ui.versions.page.addonsNone")}
            <ChevronDown size={13} />
          </button>
        {:else}
          <span class="ui-dim hint">{$_("ui.versions.page.addonsAfterInstall")}</span>
        {/if}
      </div>
    </div>

    <div class="actions">
      {#if installed}
        <div class="row">
          <UiButton variant="primary" icon={Play} disabled={otherRunning || busy || running} onclick={() => runVersion(version)}>
            {running ? $_("app.launch.inGame") : $_("ui.versions.tile.play")}
          </UiButton>
          {#if !selected}
            <UiButton icon={Check} onclick={() => chooseInstalledVersion(version)}>{$_("app.releases.toSelect")}</UiButton>
          {/if}
          <div class="menu-wrap">
            <UiButton icon={MoreVertical} title={$_("ui.versions.page.more")} onclick={toggleMenu} />
            {#if menuOpen}
              <div class="menu" role="menu">
                <button role="menuitem" disabled={busy} onclick={() => menuAction(() => moveVersion(version))}>
                  <MoveRight size={14} />{$_("app.releases.move")}
                </button>
                <button role="menuitem" onclick={() => menuAction(() => openGameDir(version))}>
                  <FolderOpen size={14} />{$_("app.releases.openDir")}
                </button>
                {#if editable}
                  <button role="menuitem" onclick={() => menuAction(() => navigate("versionMedia", { name }))}>
                    <Palette size={14} />{$_("ui.versions.media.menu")}
                  </button>
                {/if}
                <button role="menuitem" class="danger" disabled={busy} onclick={() => menuAction(() => deleteVersion(version))}>
                  <Trash2 size={14} />{$_("app.releases.delete")}
                </button>
              </div>
            {/if}
          </div>
        </div>
        <div class="row">
          <UiButton size="sm" icon={RefreshCw} loading={checkState?.state === "checking"} onclick={() => checkPatches(name)}>
            {$_("app.patches.check")}
          </UiButton>
          <UiButton size="sm" icon={FolderOpen} onclick={() => openGameDir(version)}>{$_("ui.versions.page.gameFolder")}</UiButton>
        </div>
      {:else if downloading || paused || errored}
        <div class="dlbox">
          <div class="dl-top"><b>{Math.round(version.downloadProgress ?? 0)}%</b><span class="ui-muted">{downloading ? downloadSpeedText(version) : ""}</span></div>
          <ProgressBar value={version.downloadProgress ?? 0} tone={errored ? "red" : "amber"} />
          {#if version.totalFileCount}
            <span class="ui-dim">{$_("ui.versions.tile.files", { values: { done: version.downloadedFilesCnt ?? 0, total: version.totalFileCount } })}</span>
          {/if}
        </div>
      {:else}
        <UiButton icon={Download} onclick={() => onanchor("install")}>
          {$_("ui.versions.tile.download")}{dlSize ? ` · ${dlSize}` : ""}
        </UiButton>
      {/if}
    </div>
  </div>
</section>

<style>
  .hero {
    position: relative;
    min-height: 168px;
    border: 1px solid var(--c-line);
    isolation: isolate;
    z-index: 2;
  }
  .hero.menu-open {
    z-index: 30;
  }
  .bgwrap {
    position: absolute;
    inset: 0;
    overflow: hidden;
    z-index: -1;
  }
  .hero :global(.bg) {
    position: absolute !important;
    inset: 0;
    width: 100%;
    height: 100%;
    aspect-ratio: auto !important;
  }
  .shade {
    position: absolute;
    inset: 0;
    background:
      linear-gradient(90deg, rgba(12, 13, 14, 0.94) 0%, rgba(12, 13, 14, 0.82) 45%, rgba(12, 13, 14, 0.45) 100%),
      linear-gradient(0deg, rgba(12, 13, 14, 0.6), transparent 60%);
  }
  .inner {
    display: flex;
    gap: 20px;
    padding: 18px 20px;
    align-items: flex-start;
  }
  .inner :global(.cover) {
    width: 96px;
    flex: none;
    border: 1px solid var(--c-line-2);
  }
  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .over {
    font-size: var(--fs-xs);
    letter-spacing: 0.2em;
    text-transform: uppercase;
    color: var(--c-text-2);
  }
  h1 {
    margin: 0;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: 30px;
    line-height: 1.1;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tagline {
    margin-top: -2px;
    font-size: var(--fs-md);
    color: var(--c-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 8px;
    margin-top: 4px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 7px;
    font: inherit;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    white-space: nowrap;
    background: rgba(10, 11, 12, 0.8);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
  }
  button.chip {
    cursor: pointer;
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
    background: rgba(60, 18, 14, 0.9);
    color: #f3d6d1;
  }
  .addons {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: var(--fs-sm);
  }
  .hint {
    font-size: var(--fs-sm);
  }
  .actions {
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 8px;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .menu-wrap {
    position: relative;
  }
  .menu {
    position: absolute;
    right: 0;
    top: calc(100% + 4px);
    z-index: 20;
    min-width: 200px;
    display: flex;
    flex-direction: column;
    padding: 4px;
    background: var(--c-panel-solid);
    border: 1px solid var(--c-line-2);
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.5);
  }
  .menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 10px;
    background: none;
    border: none;
    color: var(--c-text);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
  }
  .menu button:hover:not(:disabled) {
    background: var(--c-hover);
  }
  .menu button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .menu button.danger {
    color: var(--c-red-hi);
  }
  .dlbox {
    width: 240px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    background: rgba(12, 13, 14, 0.85);
    border: 1px solid var(--c-line-2);
    font-size: var(--fs-sm);
  }
  .dl-top {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  .dl-top b {
    font-size: var(--fs-lg);
  }
</style>
