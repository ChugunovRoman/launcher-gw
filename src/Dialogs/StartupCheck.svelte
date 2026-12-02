<script lang="ts">
  // SY-D1 "Before you play": readiness checklist shown at start while a critical problem exists (lib/startup.ts).
  import { _, locale } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { X, Check, RefreshCw } from "lucide-svelte";
  import Modal from "./Base.svelte";
  import { UiButton } from "../ui";
  import { startupState, launcherDwnNeedUpdate, launcherDwnProgress, launcherDwnVersion, gameStatus } from "../store/main";
  import { selectedVersion } from "../store/upload";
  import { missingPatches, missingSize } from "../lib/patchCheck";
  import { installNextPatch, patchInstallFor } from "../lib/patchInstall";
  import { addonsWarning, addonsProblems, mergeWarning, fileConflicts, openAddons, openMerge, openConflicts, launchApp } from "../lib/launch";
  import { launcherUpdateError, retryLauncherUpdate } from "../lib/launcherUpdate";
  import {
    showStartupCheck,
    selectedPatchCheck,
    launcherReady,
    criticalProblems,
    lastCheckAt,
    retryChecks,
    setSnooze,
    isSnoozed,
    formatBytes,
  } from "../lib/startup";

  type RowState = "fail" | "warn" | "ok" | "pending";
  type Row = { id: string; state: RowState; title: string; text: string; action?: { label: string; run: () => void; disabled?: boolean } };

  let snooze = $state(false);
  $effect(() => {
    if ($showStartupCheck) snooze = isSnoozed($selectedVersion);
  });

  let sel = $derived($selectedVersion ?? "");
  let installing = $derived(!!$patchInstallFor(sel));
  let missing = $derived(missingPatches($selectedPatchCheck));
  let size = $derived(missingSize($selectedPatchCheck));

  function close() {
    $showStartupCheck = false;
  }
  function onClose() {
    setSnooze($selectedVersion, snooze);
  }
  function updateNow() {
    close();
    if (sel) void installNextPatch(sel);
  }
  function restart() {
    invoke("restart_app");
  }
  function go(fn: () => void) {
    close();
    fn();
  }

  let rows = $derived.by<Row[]>(() => {
    const out: Row[] = [];
    // Patches of the selected version
    const pc = $selectedPatchCheck;
    if (missing.length) {
      out.push({
        id: "patches",
        state: "fail",
        title: $_("ui.home.check.patches"),
        text: $_("ui.home.check.patchesMissing", {
          values: { count: missing.length, list: missing.map((p) => p.name).join(", ") + (size ? ` · ${formatBytes(size)}` : "") },
        }),
        action: { label: $_("ui.home.check.updateNow"), run: updateNow, disabled: $gameStatus.running || installing },
      });
    } else if (pc?.state === "error") {
      out.push({
        id: "patches",
        state: "warn",
        title: $_("ui.home.check.patches"),
        text: $_("ui.home.check.failed", { values: { error: pc.error ?? "" } }),
        action: { label: $_("ui.common.retry"), run: retryChecks },
      });
    } else if (!pc || pc.state === "checking") {
      out.push({ id: "patches", state: "pending", title: $_("ui.home.check.patches"), text: $_("ui.home.check.checking") });
    } else {
      out.push({ id: "patches", state: "ok", title: $_("ui.home.check.patches"), text: $_("ui.home.check.patchesOk") });
    }

    // Launcher
    if ($launcherReady) {
      out.push({
        id: "launcher",
        state: "fail",
        title: $_("ui.home.check.launcher"),
        text: $_(installing ? "ui.home.check.launcherDeferred" : "ui.home.check.launcherReady", { values: { version: $launcherDwnVersion ?? "" } }),
        action: { label: $_("ui.home.problem.launcher.action"), run: restart, disabled: installing },
      });
    } else if ($launcherDwnNeedUpdate) {
      out.push({
        id: "launcher",
        state: "pending",
        title: $_("ui.home.check.launcher"),
        text: $_("ui.home.check.launcherDownloading", { values: { version: $launcherDwnVersion ?? "", pct: Math.round($launcherDwnProgress) } }),
      });
    } else if ($launcherUpdateError && $startupState.providers.status !== "error") {
      out.push({
        id: "launcher",
        state: "warn",
        title: $_("ui.home.check.launcher"),
        text: $_(`ui.titlebar.launcher.failed.${$launcherUpdateError.stage}`),
        action: { label: $_("ui.common.retry"), run: () => void retryLauncherUpdate() },
      });
    } else if ($launcherDwnVersion) {
      out.push({ id: "launcher", state: "ok", title: $_("ui.home.check.launcher"), text: $_("ui.home.check.launcherOk", { values: { version: $launcherDwnVersion } }) });
    } else if ($startupState.providers.status === "error") {
      out.push({ id: "launcher", state: "warn", title: $_("ui.home.check.launcher"), text: $_("ui.home.check.launcherUnknown") });
    } else {
      out.push({ id: "launcher", state: "pending", title: $_("ui.home.check.launcher"), text: $_("ui.home.check.checking") });
    }

    // Update server
    const ps = $startupState.providers.status;
    out.push({
      id: "server",
      state: ps === "ok" ? "ok" : ps === "error" ? "warn" : "pending",
      title: $_("ui.home.check.server"),
      text: ps === "ok" ? $_("ui.home.check.serverOk") : ps === "error" ? $_("ui.home.check.serverError") : $_("ui.home.check.checking"),
      action: ps === "error" ? { label: $_("ui.common.retry"), run: retryChecks } : undefined,
    });

    // Addons
    const aw = $addonsWarning;
    if (aw && $addonsProblems > 0) {
      const parts: string[] = [];
      if (aw.failed.length) parts.push($_("app.addons.launchWarning.failed", { values: { list: aw.failed.join(", ") } }));
      if (aw.needsConsent.length) parts.push($_("app.addons.launchWarning.needsConsent", { values: { list: aw.needsConsent.join(", ") } }));
      if (aw.revoked.length) parts.push($_("app.addons.launchWarning.revoked", { values: { list: aw.revoked.join(", ") } }));
      out.push({
        id: "addons",
        state: "warn",
        title: $_("ui.home.check.addons"),
        text: parts.join("; "),
        action: { label: $_("ui.common.open"), run: () => go(openAddons) },
      });
    } else {
      out.push({ id: "addons", state: aw ? "ok" : "pending", title: $_("ui.home.check.addons"), text: aw ? $_("ui.home.check.addonsOk") : $_("ui.home.check.checking") });
    }

    // Merge
    const mw = $mergeWarning;
    if (mw && mw.unresolved > 0) {
      out.push({
        id: "merge",
        state: "warn",
        title: $_("ui.home.check.merge"),
        text: $_("app.merge.launchWarning", { values: { count: mw.unresolved } }),
        action: { label: $_("ui.common.open"), run: () => go(openMerge) },
      });
    } else if ($fileConflicts > 0) {
      out.push({
        id: "merge",
        state: "warn",
        title: $_("ui.home.check.merge"),
        text: $_("app.addons.launchWarning.fileConflicts", { values: { count: $fileConflicts } }),
        action: { label: $_("ui.home.problem.conflicts.action"), run: () => go(openConflicts) },
      });
    } else {
      out.push({ id: "merge", state: mw ? "ok" : "pending", title: $_("ui.home.check.merge"), text: mw ? $_("ui.home.check.mergeOk") : $_("ui.home.check.checking") });
    }
    return out;
  });

  let okCount = $derived(rows.filter((r) => r.state === "ok").length);
  let critical = $derived($criticalProblems.length);
  let checkedAt = $derived(
    $lastCheckAt ? new Intl.DateTimeFormat($locale ?? "ru", { hour: "2-digit", minute: "2-digit" }).format(new Date($lastCheckAt)) : "",
  );
</script>

<Modal bind:showModal={$showStartupCheck} {onClose} maxWidth="640px">
  {#snippet header()}
    <div class="head">
      <span class="over">{$_("ui.home.check.overline")}</span>
      <span class="title">{critical ? $_("ui.home.check.title", { values: { version: sel } }) : $_("ui.home.check.titleOk")}</span>
      <span class="lead">
        {critical ? $_("ui.home.check.lead", { values: { count: critical } }) : $_("ui.home.check.leadOk")}
      </span>
    </div>
  {/snippet}

  <div class="sc">
    <div class="cap">
      <h4 class="ui-caption">{$_("ui.home.check.readiness")}</h4>
      <span class="ui-dim">
        {$_("ui.home.check.summary", { values: { ok: okCount, total: rows.length } })}{#if checkedAt}
          · {$_("ui.home.check.checkedAt", { values: { time: checkedAt } })}{/if}
        · <button class="ui-link" onclick={retryChecks}>{$_("ui.home.check.again")}</button>
      </span>
    </div>
    <div class="rows">
      {#each rows as r (r.id)}
        <div class="row {r.state}">
          <span class="mark">
            {#if r.state === "fail"}<X size={15} strokeWidth={2} />{:else if r.state === "warn"}!{:else if r.state === "ok"}<Check
                size={15}
                strokeWidth={2} />{:else}<RefreshCw size={13} class="spin" />{/if}
          </span>
          <span class="txt">
            <b>{r.title}</b>
            <span>{r.text}</span>
          </span>
          {#if r.action}
            <UiButton size="sm" variant="outline-danger" disabled={r.action.disabled} onclick={r.action.run}>{r.action.label}</UiButton>
          {/if}
        </div>
      {/each}
    </div>
    <label class="ui-check snooze">
      <input type="checkbox" bind:checked={snooze} />
      {$_("ui.home.check.snooze")}
    </label>
  </div>

  {#snippet footer()}
    <span class="hint ui-dim">{$_("ui.home.check.laterHint")}</span>
    <UiButton variant="ghost" onclick={close}>{$_("ui.common.later")}</UiButton>
    {#if $launcherReady}
      <UiButton onclick={restart} disabled={installing}>{$_("ui.home.problem.launcher.action")}</UiButton>
    {/if}
    {#if missing.length}
      <UiButton variant="primary" onclick={updateNow} disabled={$gameStatus.running || installing}>
        {size ? $_("ui.home.check.updateNowSize", { values: { size: formatBytes(size) } }) : $_("ui.home.check.updateNow")}
      </UiButton>
    {:else if !critical}
      <UiButton variant="primary" onclick={() => go(() => void launchApp())}>{$_("ui.home.launch.play")}</UiButton>
    {/if}
  {/snippet}
</Modal>

<style>
  .head {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 0 0 0 12px;
    border-left: 3px solid var(--c-red);
    font-family: var(--f-body);
    font-weight: 400;
    text-transform: none;
    letter-spacing: normal;
    text-align: left;
  }
  .over {
    font-family: var(--f-head);
    font-size: var(--fs-sm);
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--c-red-hi);
  }
  .title {
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-2xl);
    line-height: 1.15;
    color: var(--c-text);
  }
  .lead {
    color: var(--c-text-2);
    font-size: var(--fs-md);
  }
  .sc {
    display: flex;
    flex-direction: column;
    gap: 8px;
    color: var(--c-text);
    text-align: left;
  }
  .cap {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--c-line);
    font-size: var(--fs-sm);
  }
  .rows {
    display: flex;
    flex-direction: column;
    max-height: 46vh;
    overflow-y: auto;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 8px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .row.fail,
  .row.warn {
    background: rgba(70, 22, 17, 0.35);
  }
  .mark {
    width: 24px;
    height: 24px;
    flex: none;
    display: inline-grid;
    place-items: center;
    border: 1px solid var(--c-line-2);
    font-weight: 700;
  }
  .fail .mark {
    border-color: var(--c-red);
    background: rgba(212, 72, 58, 0.25);
    color: var(--c-red-hi);
  }
  .warn .mark {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .ok .mark {
    color: var(--c-green);
  }
  .pending .mark {
    color: var(--c-text-3);
  }
  .mark :global(.spin) {
    animation: spin 1.2s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .txt {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .txt b {
    font-weight: 600;
  }
  .txt span {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }
  .snooze {
    margin-top: 4px;
    font-size: var(--fs-sm);
  }
  .hint {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-sm);
    line-height: 1.3;
    white-space: normal;
  }
</style>
