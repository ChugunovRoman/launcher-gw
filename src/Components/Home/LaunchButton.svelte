<script lang="ts">
  // The big amber launch button of the dock and its states (concept B4 / SY-D5):
  // Play · Update and play · In game 00:42 · Install N% · Download N% · Download · busy. F5 = the button.
  import { _ } from "svelte-i18n";
  import { Play, Download, RefreshCw, Lock, Gamepad2 } from "lucide-svelte";
  import { UiButton } from "../../ui";
  import { gameStatus, moveProgress } from "../../store/main";
  import { selectedVersion } from "../../store/upload";
  import { versionTasks, engineOps } from "../../store/engine";
  import { openSection } from "../../store/menu";
  import { patchChecks, missingPatches, missingSize } from "../../lib/patchCheck";
  import { updateAndPlay, patchInstallFor, patchDownloadInfo, pausedNext } from "../../lib/patchInstall";
  import { launchApp, launchableVersions, selectedBusy, gameStartedAt } from "../../lib/launch";
  import { formatBytes, versionDownload } from "../../lib/startup";

  let { compact = false }: { compact?: boolean } = $props();

  type Mode = "download" | "downloading" | "running" | "installing" | "busy" | "update" | "play";

  let sel = $derived($selectedVersion);
  let hasVersions = $derived($launchableVersions.length > 0);
  let inst = $derived($patchInstallFor(sel));
  let check = $derived(sel ? $patchChecks.get(sel) : undefined);
  let missing = $derived(missingPatches(check));
  let size = $derived(missingSize(check));

  let mode = $derived.by<Mode>(() => {
    if (!hasVersions || !sel) return $versionDownload ? "downloading" : "download";
    if ($gameStatus.running) return "running";
    if (inst) return "installing";
    if ($selectedBusy) return "busy";
    if (missing.length > 0) return "update";
    return "play";
  });

  let pct = $derived(
    mode === "installing" ? Math.round(inst?.progress ?? 0) : mode === "downloading" ? Math.round($versionDownload?.downloadProgress ?? 0) : 0,
  );

  // Session timer of "In game".
  let now = $state(Date.now());
  $effect(() => {
    if (mode !== "running") return;
    const id = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(id);
  });
  let elapsed = $derived.by(() => {
    const s = Math.max(0, Math.floor((now - ($gameStartedAt ?? now)) / 1000));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const ss = s % 60;
    const p = (n: number) => String(n).padStart(2, "0");
    return h > 0 ? `${h}:${p(m)}:${p(ss)}` : `${p(m)}:${p(ss)}`;
  });

  let busyTask = $derived(sel ? ($versionTasks.get(sel) ?? ($engineOps.get(sel) ? "engine" : "other")) : "other");
  let movePct = $derived(sel ? $moveProgress.get(sel)?.percentage : undefined);

  let label = $derived.by(() => {
    switch (mode) {
      case "download":
        return $_("ui.home.launch.download");
      case "downloading":
        return $_("ui.home.launch.downloading", { values: { pct } });
      case "running":
        return $_("ui.home.launch.inGame", { values: { time: elapsed } });
      case "installing":
        return $_("ui.home.launch.installing", { values: { pct } });
      case "busy":
        return $_("ui.home.launch.busy");
      case "update":
        return $_("ui.home.launch.update");
      default:
        return $_("ui.home.launch.play");
    }
  });

  let subText = $derived.by(() => {
    switch (mode) {
      case "downloading":
        return $versionDownload?.name ?? "";
      case "installing": {
        const dl = $patchDownloadInfo;
        return [inst?.patch, dl ? `${dl.speedValue} ${dl.sfxValue}` : ""].filter(Boolean).join(" · ");
      }
      case "busy":
        return $_(`ui.home.dock.busy.${busyTask}`) + (movePct != null && busyTask === "move" ? ` ${Math.round(movePct)}%` : "");
      case "update": {
        const p = $pausedNext(sel);
        if (p) return $_("ui.home.launch.paused", { values: { done: formatBytes(p.bytes) } });
        return [$_("ui.home.launch.patches", { values: { count: missing.length } }), size ? formatBytes(size) : ""].filter(Boolean).join(" · ");
      }
      case "play":
        return compact ? "" : (sel ?? "");
      default:
        return "";
    }
  });

  let icon = $derived(
    mode === "download" ? Download : mode === "running" ? Gamepad2 : mode === "busy" ? Lock : mode === "installing" || mode === "downloading" ? RefreshCw : Play,
  );
  let disabled = $derived(mode === "running" || mode === "busy");
  let showFill = $derived(mode === "installing" || mode === "downloading");

  function primary() {
    switch (mode) {
      case "download":
        openSection("versions");
        break;
      case "downloading":
      case "installing":
        openSection("home");
        break;
      case "update":
        if (sel) void updateAndPlay(sel);
        break;
      case "play":
        void launchApp();
        break;
    }
  }

  // "Play without the update" — with a confirmation.
  let confirmSkip = $state(false);
  function skipUpdate() {
    confirmSkip = false;
    void launchApp();
  }

  // F5 = the button (not while typing and not under an open modal dialog).
  function onKey(e: KeyboardEvent) {
    if (e.key !== "F5") return;
    const t = e.target as HTMLElement | null;
    const typing = !!t && (t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName));
    e.preventDefault();
    if (typing || disabled || e.repeat || document.querySelector("dialog[open]")) return;
    primary();
  }
</script>

<svelte:window onkeydown={onKey} />

{#snippet subSnip()}{subText}{/snippet}

<div class="lb" class:compact>
  {#if compact && mode === "update"}
    <span class="skip-c">
      {#if confirmSkip}
        <span class="ui-muted">{$_("ui.home.launch.skipConfirm")}</span>
        <span class="row">
          <button class="ui-link" onclick={skipUpdate}>{$_("ui.home.launch.skipYes")}</button>
          <button class="ui-link" onclick={() => (confirmSkip = false)}>{$_("ui.home.launch.skipNo")}</button>
        </span>
      {:else}
        <button class="ui-link" onclick={() => (confirmSkip = true)}>{$_("ui.home.launch.skip")}</button>
      {/if}
    </span>
  {/if}
  <div class="btn-wrap" style="--p:{pct}%">
    <UiButton variant="primary" size={compact ? "md" : "lg"} full {icon} {disabled} onclick={primary} class="launch {mode}" sub={subText ? subSnip : undefined}>
      {label}
    </UiButton>
    {#if showFill}<span class="unfilled"></span>{/if}
  </div>

  {#if !compact}
    <div class="under">
      {#if mode === "update"}
        {#if confirmSkip}
          <span class="confirm">
            {$_("ui.home.launch.skipConfirm")}
            <button class="ui-link" onclick={skipUpdate}>{$_("ui.home.launch.skipYes")}</button>
            <button class="ui-link" onclick={() => (confirmSkip = false)}>{$_("ui.home.launch.skipNo")}</button>
          </span>
        {:else}
          <button class="ui-link" onclick={() => (confirmSkip = true)}>{$_("ui.home.launch.skip")}</button>
        {/if}
      {:else if mode === "installing"}
        <span class="ui-dim">{$_("ui.home.launch.afterInstall")}</span>
      {:else}
        <span></span>
      {/if}
      {#if !disabled && mode !== "installing" && mode !== "downloading"}
        <span class="ui-dim hk">{$_(mode === "download" ? "ui.home.launch.hotkeyDownload" : "ui.home.launch.hotkey")}</span>
      {/if}
    </div>
  {/if}
</div>

<style>
  .lb {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .btn-wrap {
    position: relative;
  }
  .lb :global(.launch.lg) {
    height: 60px;
    font-size: 22px;
    letter-spacing: 0.08em;
  }
  .lb :global(.launch .sub) {
    font-family: var(--f-body);
    font-size: var(--fs-sm);
    font-weight: 600;
    letter-spacing: 0.02em;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .compact :global(.launch.md) {
    height: 44px;
    font-size: var(--fs-lg);
    --_cut: 8px;
  }
  .compact :global(.launch .sub) {
    font-size: var(--fs-xs);
  }
  .unfilled {
    position: absolute;
    top: 0;
    bottom: 0;
    right: 0;
    left: var(--p);
    background: rgba(70, 72, 74, 0.78);
    pointer-events: none;
    clip-path: polygon(0 0, 100% 0, 100% calc(100% - 12px), calc(100% - 12px) 100%, 0 100%);
    transition: left 0.3s var(--ease);
  }
  .compact .unfilled {
    clip-path: polygon(0 0, 100% 0, 100% calc(100% - 8px), calc(100% - 8px) 100%, 0 100%);
  }
  .under {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: var(--fs-md);
    min-height: 18px;
    white-space: nowrap;
  }
  .confirm {
    display: inline-flex;
    gap: 8px;
    color: var(--c-text-2);
  }
  .hk {
    margin-left: auto;
  }
  .compact {
    flex-direction: row;
    align-items: center;
    gap: 14px;
  }
  .compact .btn-wrap {
    flex: 1;
    min-width: 0;
  }
  .skip-c {
    flex: none;
    max-width: 120px;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
    font-size: var(--fs-sm);
    text-align: right;
    line-height: 1.25;
  }
  .skip-c .row {
    display: flex;
    gap: 8px;
  }
</style>
