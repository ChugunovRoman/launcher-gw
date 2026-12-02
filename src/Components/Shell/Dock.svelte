<script lang="ts">
  // Launch dock (plan §4, concept B4): full 108px on home, compact 64px elsewhere with the problem strip (SY-D3).
  import { _ } from "svelte-i18n";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { TriangleAlert, RefreshCw } from "lucide-svelte";
  import { openSection } from "../../store/menu";
  import { selectedVersion } from "../../store/upload";
  import VersionPicker from "../Home/VersionPicker.svelte";
  import QuickActions from "../Home/QuickActions.svelte";
  import LaunchButton from "../Home/LaunchButton.svelte";
  import { problems, stackCollapsed } from "../../lib/startup";
  import { patchInstallFor } from "../../lib/patchInstall";

  let { compact = false }: { compact?: boolean } = $props();

  let inst = $derived($patchInstallFor($selectedVersion));

  function showProblems() {
    stackCollapsed.set(false);
    openSection("home");
  }
</script>

<div class="dock-wrap">
  {#if compact && inst}
    <button class="strip upd" onclick={() => openSection("home")} transition:fly={{ y: 10, duration: 180, easing: cubicOut }}>
      <RefreshCw size={14} />
      <b>{$_("ui.home.strip.updating", { values: { patch: inst.patch, pct: Math.round(inst.progress) } })}</b>
      <span class="ui-link">{$_("ui.common.show")}</span>
    </button>
  {:else if compact && $problems.length > 0}
    <button class="strip" onclick={showProblems} transition:fly={{ y: 10, duration: 180, easing: cubicOut }}>
      <TriangleAlert size={14} strokeWidth={1.8} />
      <b>{$_("ui.home.strip.title", { values: { count: $problems.length } })}</b>
      <span class="list">{$problems.map((p) => p.title).join(" · ")}</span>
      <span class="ui-link show">{$_("ui.common.show")} ▴</span>
    </button>
  {/if}

  <div class="dock" class:compact>
    <div class="cell card"><VersionPicker {compact} /></div>
    <div class="cell actions"><QuickActions {compact} /></div>
    <div class="cell launch"><LaunchButton {compact} /></div>
  </div>
</div>

<style>
  .dock-wrap {
    position: relative;
    z-index: 10;
    flex: none;
  }
  .dock {
    position: relative;
    height: var(--dock-h);
    display: grid;
    grid-template-columns: minmax(240px, 1fr) minmax(310px, 1.2fr) minmax(250px, 1fr);
    align-items: center;
    gap: 16px;
    padding: 0 20px;
    border-top: 1px solid var(--c-amber-line);
    background:
      linear-gradient(180deg, rgba(255, 255, 255, 0.02), rgba(0, 0, 0, 0.2)),
      rgba(11, 12, 13, 0.96);
  }
  .dock.compact {
    height: var(--dock-h-compact);
    /* Flexible card and launch: a capped card column (minmax(.., 400px)) is grown before the fr track and squeezed the
       launch button at the default 1200px window. */
    grid-template-columns: minmax(200px, 1fr) auto minmax(330px, 1.1fr);
    border-top-color: var(--c-line);
  }
  .cell {
    min-width: 0;
  }
  .compact .launch {
    justify-self: end;
    width: 100%;
    max-width: 380px;
  }

  .strip {
    width: 100%;
    height: 30px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 20px;
    background: linear-gradient(90deg, rgba(70, 24, 18, 0.95), rgba(40, 18, 16, 0.95));
    border: none;
    border-top: 1px solid var(--c-red-line);
    color: var(--c-red-hi);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    cursor: pointer;
  }
  .strip b {
    flex: none;
    font-weight: 600;
  }
  .strip .list {
    flex: 1;
    min-width: 0;
    color: var(--c-text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .strip .ui-link {
    flex: none;
    margin-left: auto;
  }
  .strip.upd {
    background: linear-gradient(90deg, rgba(60, 42, 14, 0.95), rgba(30, 24, 14, 0.95));
    border-top-color: var(--c-amber-line);
    color: var(--c-amber-hi);
  }
</style>
