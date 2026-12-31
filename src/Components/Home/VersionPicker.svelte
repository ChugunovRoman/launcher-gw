<script lang="ts">
  // Version card of the dock: cover, name ▾ (drop-up list of every launchable version), patch, path, status.
  import { _ } from "svelte-i18n";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { ChevronDown, TriangleAlert, RefreshCw, Check, LayoutGrid } from "lucide-svelte";
  import { Cover, ProgressBar } from "../../ui";
  import { selectedVersion } from "../../store/upload";
  import { moveProgress } from "../../store/main";
  import { versionTasks, engineOps, isVersionBusy } from "../../store/engine";
  import { openSection } from "../../store/menu";
  import { patchChecks, missingPatches } from "../../lib/patchCheck";
  import { patchInstallFor } from "../../lib/patchInstall";
  import { launchableVersions, selectedVersionInfo, chooseVersion } from "../../lib/launch";
  import { lastInstalledPatch, onboardingTarget } from "../../lib/startup";
  import { mediaOf } from "../../lib/media";

  let { compact = false }: { compact?: boolean } = $props();

  let open = $state(false);
  let root = $state<HTMLDivElement>();

  let v = $derived($selectedVersionInfo);
  let last = $derived(lastInstalledPatch(v));
  let check = $derived(v ? $patchChecks.get(v.name) : undefined);
  let missing = $derived(missingPatches(check).length);
  let inst = $derived($patchInstallFor(v?.name));
  let busyTask = $derived.by(() => {
    if (!v || !$isVersionBusy(v.name)) return null;
    return $versionTasks.get(v.name) ?? ($engineOps.get(v.name) ? "engine" : "other");
  });
  let movePct = $derived(v ? $moveProgress.get(v.name)?.percentage : undefined);

  type Status = { tone: "ok" | "red" | "amber" | "dim"; text: string };
  function statusOf(name: string): Status {
    const i = $patchInstallFor(name);
    if (i) return { tone: "amber", text: $_("ui.home.dock.status.loading", { values: { pct: Math.round(i.progress) } }) };
    if ($isVersionBusy(name)) return { tone: "dim", text: $_("ui.home.dock.status.busy") };
    const pc = $patchChecks.get(name);
    if (!pc) return { tone: "dim", text: "" };
    if (pc.state === "checking") return { tone: "dim", text: $_("ui.home.dock.status.checking") };
    const n = missingPatches(pc).length;
    if (n > 0) return { tone: "red", text: $_("ui.home.dock.status.patches", { values: { count: n } }) };
    if (pc.state === "error") return { tone: "dim", text: $_("ui.home.dock.status.unchecked") };
    return { tone: "ok", text: $_("ui.home.dock.status.actual") };
  }

  async function pick(name: string) {
    open = false;
    if (name === $selectedVersion) return;
    try {
      await chooseVersion(name);
    } catch (e) {
      console.error("set_current_game_version:", e);
    }
  }

  function onWindowClick(e: MouseEvent) {
    if (open && root && !root.contains(e.target as Node)) open = false;
  }
  function onKey(e: KeyboardEvent) {
    if (open && e.key === "Escape") open = false;
  }
</script>

<svelte:window onclick={onWindowClick} onkeydown={onKey} />

<div class="vp" class:compact class:empty={!v} bind:this={root}>
  {#if v}
    <button class="card" class:open onclick={() => (open = !open)} aria-haspopup="listbox" aria-expanded={open}>
      <Cover kind="cover" path={$mediaOf(v.name)?.cover} seed={v.name} class="cov" />
      <span class="info">
        <span class="name"><b title={v.name}>{v.name}</b><ChevronDown size={compact ? 14 : 16} /></span>
        {#if compact}
          <span class="line">
            <span class="ui-value">{last?.name ?? v?.manifest?.snapshot_tag ?? $_("ui.home.dock.noPatches")}</span>
            {#if inst}
              <span class="amber"><RefreshCw size={12} /> {Math.round(inst.progress)}%</span>
            {:else if missing > 0}
              <span class="red"><TriangleAlert size={12} /> {$_("ui.home.dock.status.patches", { values: { count: missing } })}</span>
            {:else if check?.state === "ok"}
              <span class="ui-dim">· {$_("ui.home.dock.status.actual")}</span>
            {/if}
          </span>
        {:else}
          <span class="line">
            <span class="ui-value">{last?.name ?? v?.manifest?.snapshot_tag ?? $_("ui.home.dock.noPatches")}</span>
            <span class="ui-dim path" title={v.installed_path}>· {v.installed_path}</span>
          </span>
          {#if inst}
            <span class="line amber"><RefreshCw size={13} />{$_("ui.home.dock.updating", { values: { patch: inst.patch, pct: Math.round(inst.progress) } })}</span>
          {:else if busyTask}
            <span class="line ui-muted">
              {$_(`ui.home.dock.busy.${busyTask}`)}{movePct != null && busyTask === "move" ? ` ${Math.round(movePct)}%` : ""}
            </span>
          {:else if missing > 0}
            <span class="line red"><TriangleAlert size={13} />{$_("ui.home.dock.missing", { values: { count: missing } })}</span>
          {:else if check?.state === "ok"}
            <span class="line ok"><Check size={13} />{$_("ui.home.dock.status.actual")}</span>
          {:else if check?.state === "checking"}
            <span class="line ui-dim">{$_("ui.home.dock.status.checking")}</span>
          {:else if check?.state === "error"}
            <span class="line ui-dim">{$_("ui.home.dock.status.unchecked")}</span>
          {/if}
        {/if}
      </span>
      {#if inst}
        <span class="bar"><ProgressBar value={inst.progress} height={3} /></span>
      {/if}
    </button>

    {#if open}
      <div class="menu ui-chamfer" role="listbox" transition:fly={{ y: 8, duration: 160, easing: cubicOut }}>
        {#each $launchableVersions as item (item.name)}
          {@const st = statusOf(item.name)}
          {@const lp = lastInstalledPatch(item)}
          <button class="opt" class:cur={item.name === $selectedVersion} role="option" aria-selected={item.name === $selectedVersion} onclick={() => pick(item.name)}>
            <Cover kind="cover" path={$mediaOf(item.name)?.cover} seed={item.name} class="mini" />
            <span class="opt-t">
              <b>{item.name}</b>
              <span class="ui-dim">{lp?.name ?? item.manifest?.snapshot_tag ?? $_("ui.home.dock.noPatches")}</span>
            </span>
            {#if st.text}<span class="st {st.tone}">{st.text}</span>{/if}
          </button>
        {/each}
        <button class="opt all" onclick={() => ((open = false), openSection("versions"))}>
          <LayoutGrid size={16} />
          <span>{$_("ui.home.dock.allVersions")}</span>
        </button>
      </div>
    {/if}
  {:else}
    <div class="card none">
      <span class="cov ph"></span>
      <span class="info">
        <span class="name"><b>{$_("ui.home.dock.noVersion")}</b></span>
        {#if !compact}
          <span class="line ui-dim">{$_("ui.home.dock.noInstalled")}</span>
          {#if $onboardingTarget}
            <span class="line ui-muted">{$_("ui.home.dock.toDownload", { values: { name: $onboardingTarget.name } })}</span>
          {/if}
        {/if}
      </span>
    </div>
  {/if}
</div>

<style>
  .vp {
    position: relative;
    min-width: 0;
  }
  .card {
    position: relative;
    width: 100%;
    height: 84px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 14px 0 0;
    background: rgba(20, 22, 23, 0.85);
    border: 1px solid var(--c-line);
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    overflow: hidden;
    clip-path: polygon(10px 0, 100% 0, 100% calc(100% - 10px), calc(100% - 10px) 100%, 0 100%, 0 10px);
    transition: border-color var(--t-fast);
  }
  .card:hover,
  .card.open {
    border-color: var(--c-line-2);
  }
  .card.none {
    cursor: default;
    border-style: dashed;
  }
  .card :global(.cov) {
    flex: none;
    height: 100%;
    width: auto;
    aspect-ratio: 3 / 4;
    border-right: 1px solid var(--c-line);
  }
  .ph {
    background: repeating-linear-gradient(45deg, rgba(255, 255, 255, 0.03) 0 6px, transparent 6px 12px);
  }
  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--c-text);
    min-width: 0;
  }
  .name b {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: 19px;
    letter-spacing: 0.02em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-md);
    white-space: nowrap;
    overflow: hidden;
    min-width: 0;
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* text-only lines: plain block so the ellipsis works */
  .line.ui-muted,
  .line.ui-dim {
    display: block;
    text-overflow: ellipsis;
  }
  .red {
    color: var(--c-red-hi);
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .amber {
    color: var(--c-amber-hi);
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .ok {
    color: var(--c-green);
  }
  .bar {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
  }

  .compact .card {
    height: 44px;
    clip-path: polygon(6px 0, 100% 0, 100% calc(100% - 6px), calc(100% - 6px) 100%, 0 100%, 0 6px);
  }
  .compact .info {
    flex-direction: row;
    align-items: center;
    gap: 12px;
  }
  .compact .name {
    flex: none;
    max-width: 55%;
  }
  .compact .name b {
    font-size: var(--fs-lg);
  }
  .compact .line {
    font-size: var(--fs-sm);
  }

  .menu {
    --_fill: rgba(18, 20, 21, 0.98);
    --_line: var(--c-line-2);
    --_cut: 8px;
    position: absolute;
    left: 0;
    bottom: calc(100% + 6px);
    width: max(100%, 340px);
    max-height: 420px;
    overflow-y: auto;
    padding: 6px;
    z-index: 40;
    box-shadow: 0 -8px 28px rgba(0, 0, 0, 0.5);
  }
  .opt {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    background: none;
    border: none;
    border-left: 2px solid transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .opt:hover {
    background: var(--c-hover);
  }
  .opt.cur {
    background: var(--c-active-row);
    border-left-color: var(--c-amber);
  }
  .opt :global(.mini) {
    flex: none;
    width: 30px;
    border: 1px solid var(--c-line);
  }
  .opt-t {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .opt-t b {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .opt-t span {
    font-size: var(--fs-sm);
  }
  .st {
    flex: none;
    font-size: var(--fs-sm);
  }
  .st.ok {
    color: var(--c-green);
  }
  .st.red {
    color: var(--c-red-hi);
  }
  .st.amber {
    color: var(--c-amber-hi);
  }
  .st.dim {
    color: var(--c-text-3);
  }
  .opt.all {
    margin-top: 4px;
    border-top: 1px solid var(--c-line-soft);
    padding-top: 10px;
    color: var(--c-text-2);
  }
  .opt.all:hover {
    color: var(--c-amber-hi);
  }
</style>
