<script lang="ts">
  // 6 quick actions of the dock: game folder, logs, crash reports, integrity, launch parameters, more…
  import { _ } from "svelte-i18n";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { Folder, FileText, Bug, ShieldCheck, SlidersHorizontal, Ellipsis, FolderOpen, Info, LayoutGrid, Plus } from "lucide-svelte";
  import { isVersionBusy } from "../../store/engine";
  import { showDlgAddVersion } from "../../store/main";
  import { openSection } from "../../store/menu";
  import { selectedVersionInfo, openGameDir, openLogDir, openCrashDir, openSavesDir, openVersionPage } from "../../lib/launch";

  let { compact = false }: { compact?: boolean } = $props();

  let v = $derived($selectedVersionInfo);
  let busy = $derived(!!v && $isVersionBusy(v.name));
  let more = $state(false);
  let root = $state<HTMLDivElement>();

  function run(fn: (v: Version) => Promise<void>) {
    if (!v) return;
    fn(v).catch((e) => console.error("open_explorer:", e));
  }

  type Item = { id: string; icon: any; label: string; disabled: boolean; onclick: () => void };
  let items = $derived<Item[]>([
    { id: "folder", icon: Folder, label: $_("ui.home.actions.folder"), disabled: !v, onclick: () => run(openGameDir) },
    { id: "logs", icon: FileText, label: $_("ui.home.actions.logs"), disabled: !v, onclick: () => run(openLogDir) },
    { id: "crash", icon: Bug, label: $_("ui.home.actions.crash"), disabled: !v, onclick: () => run(openCrashDir) },
    {
      id: "integrity",
      icon: ShieldCheck,
      label: $_("ui.home.actions.integrity"),
      disabled: !v || busy,
      onclick: () => v && openVersionPage(v.name, "maintenance"),
    },
    { id: "runParams", icon: SlidersHorizontal, label: $_("ui.home.actions.runParams"), disabled: !v, onclick: () => openSection("runParams") },
    { id: "more", icon: Ellipsis, label: $_("ui.home.actions.more"), disabled: false, onclick: () => (more = !more) },
  ]);

  function onWindowClick(e: MouseEvent) {
    if (more && root && !root.contains(e.target as Node)) more = false;
  }
  function pick(fn: () => void) {
    more = false;
    fn();
  }
</script>

<svelte:window onclick={onWindowClick} onkeydown={(e) => more && e.key === "Escape" && (more = false)} />

<div class="qa" class:compact bind:this={root}>
  {#each items as it (it.id)}
    {@const Icon = it.icon}
    <button class="act" class:on={it.id === "more" && more} disabled={it.disabled} title={it.label} aria-label={it.label} onclick={it.onclick}>
      <Icon size={compact ? 17 : 16} strokeWidth={1.6} />
      {#if !compact}<span>{it.label}</span>{/if}
    </button>
  {/each}

  {#if more}
    <div class="menu ui-chamfer" transition:fly={{ y: 8, duration: 160, easing: cubicOut }}>
      {#if v}
        <button class="mi" onclick={() => pick(() => run(openSavesDir))}><FolderOpen size={15} />{$_("ui.home.actions.saves")}</button>
        <button class="mi" onclick={() => pick(() => openVersionPage(v!.name))}><Info size={15} />{$_("ui.home.actions.versionPage")}</button>
      {/if}
      <button class="mi" onclick={() => pick(() => openSection("versions"))}><LayoutGrid size={15} />{$_("ui.home.dock.allVersions")}</button>
      {#if !v}
        <button class="mi" onclick={() => pick(() => showDlgAddVersion.set(true))}><Plus size={15} />{$_("ui.home.onboarding.addManual")}</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .qa {
    position: relative;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    grid-auto-rows: 26px;
    gap: 3px 6px;
    min-width: 0;
  }
  .act {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 10px;
    min-width: 0;
    background: rgba(24, 26, 28, 0.85);
    border: 1px solid var(--c-line);
    color: var(--c-text);
    font: inherit;
    font-size: var(--fs-md);
    cursor: pointer;
    transition:
      border-color var(--t-fast),
      background var(--t-fast),
      color var(--t-fast);
  }
  .act span {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .act :global(svg) {
    flex: none;
    color: var(--c-text-2);
  }
  .act:hover:not(:disabled),
  .act.on {
    border-color: var(--c-line-2);
    background: var(--c-panel-3);
  }
  .act:hover:not(:disabled) :global(svg) {
    color: var(--c-amber-hi);
  }
  .act:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .compact {
    grid-template-columns: repeat(6, 40px);
    grid-auto-rows: 40px;
    gap: 6px;
  }
  .compact .act {
    justify-content: center;
    padding: 0;
  }
  .menu {
    --_fill: rgba(18, 20, 21, 0.98);
    --_line: var(--c-line-2);
    --_cut: 6px;
    position: absolute;
    right: 0;
    bottom: calc(100% + 6px);
    min-width: 220px;
    padding: 4px;
    z-index: 40;
    display: flex;
    flex-direction: column;
  }
  .mi {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 10px;
    background: none;
    border: none;
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
  }
  .mi:hover {
    background: var(--c-hover);
    color: var(--c-amber-hi);
  }
</style>
