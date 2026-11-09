<script lang="ts">
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { gameStatus, launchError, localVersions, showDlgLaunchError } from "../store/main";
  import { currentView } from "../store/menu";
  import { mainVersion, selectedVersion } from "../store/upload";
  import { normalizeLaunchError } from "../lib/main";
  import { isVersionBusy } from "../store/engine";
  import { getMergeWarning, type MergeWarning } from "../lib/merge";
  import { getAddonsWarning, type AddonsWarning } from "../lib/addons";
  import { addonsOpenTab, addonsRevision } from "../store/addons";

  // Game liveness is owned by the backend GameTracker ($gameStatus mirrors it);
  // the button only sends run_game and shows errors.
  // All startup state (selected version, main version, upload restore) is
  // filled by bootstrap() in lib/bootstrap.ts.

  // An operation of the selected version (engine, patch, verify, move,
  // removal) blocks the launch: the game must not run on half-written files.
  let busy = $derived(!!$selectedVersion && $isVersionBusy($selectedVersion));

  // The unresolved conflicts of the merge of the addons in the report of the last start (15-merge-implementation.md
  // §5.4): read for the selected version, again when the game exits (it rewrites the report) and after every change
  // in the view "Addons" (a rule of [conflicts] written there makes the counts of the report out of date).
  let mergeWarning = $state<MergeWarning | null>(null);
  // Only the last read counts: an older answer does not overwrite a newer one
  let mergeWarningSeq = 0;
  $effect(() => {
    const version = $selectedVersion;
    void $addonsRevision;
    const seq = ++mergeWarningSeq;
    if ($gameStatus.running || !version) {
      mergeWarning = null;
      return;
    }
    getMergeWarning(version)
      .then((w) => {
        if (seq === mergeWarningSeq) mergeWarning = w;
      })
      .catch((e) => {
        console.error("merge warning:", e);
        if (seq === mergeWarningSeq) mergeWarning = null;
      });
  });

  // Addons that will not work at the next start (11 §9): failed at the last start, a broken folder, another API
  // major; local plugins waiting for the consent of the player; addons their catalog revoked or blocked. Read for the
  // selected version, again when the game exits and after every change in the view "Addons".
  let addonsWarning = $state<AddonsWarning | null>(null);
  let addonsProblems = $derived(
    addonsWarning ? new Set([...addonsWarning.failed, ...addonsWarning.needsConsent, ...addonsWarning.revoked]).size : 0,
  );
  // Files of several enabled addons decided only by their order (11 §8.5, K7): not merged, no rule of the player
  let fileConflicts = $derived(addonsWarning?.fileConflicts ?? 0);
  // No gw_merge plan (gw_merge missing, too old, it failed): the conflicts of files are not known, the counts above are
  // 0 — said instead of nothing. noBase is not told here: it is the state before the first start, the start fixes it
  // (the "Conflicts" tab explains it)
  const CONFLICTS_UNAVAILABLE_SHOWN = ["noTool", "tooOld", "failed"];
  let conflictsUnavailable = $derived(
    CONFLICTS_UNAVAILABLE_SHOWN.includes(addonsWarning?.fileConflictsUnavailable ?? "") ? addonsWarning!.fileConflictsUnavailable : "",
  );

  function openConflicts() {
    addonsOpenTab.set("conflicts");
    currentView.select("addons");
  }

  // Only the last read counts: an older answer (before a change of addons) does not overwrite a newer one
  let addonsWarningSeq = 0;
  $effect(() => {
    const version = $selectedVersion;
    void $addonsRevision;
    const seq = ++addonsWarningSeq;
    if ($gameStatus.running || !version) {
      addonsWarning = null;
      return;
    }
    getAddonsWarning(version)
      .then((w) => {
        if (seq === addonsWarningSeq) addonsWarning = w;
      })
      .catch((e) => {
        console.error("addons warning:", e);
        if (seq === addonsWarningSeq) addonsWarning = null;
      });
  });

  const launchApp = async () => {
    if (!$mainVersion && !$selectedVersion) {
      currentView.select("versions");
      return;
    }
    if ($gameStatus.running) return;
    // The span has no real disabled state: the handler re-checks.
    if (busy) return;

    // Only treat the launch as "main version" when the selection IS the main
    // version — otherwise run the explicitly selected installed version.
    const useMain = !!$mainVersion && $selectedVersion === $mainVersion.name;
    const versionName = useMain ? null : $selectedVersion;
    if (!useMain && !versionName) {
      currentView.select("versions");
      return;
    }
    if (!useMain && versionName && !$localVersions.get(versionName)) {
      console.error("Selected version not found in localVersions:", versionName);
      return;
    }

    try {
      await invoke<GameStatus>("run_game", { versionName, useMain });
    } catch (e) {
      launchError.set(normalizeLaunchError(e));
      showDlgLaunchError.set(true);
    }
  };
</script>

{#if !$gameStatus.running && ((mergeWarning && mergeWarning.unresolved > 0) || (addonsWarning && addonsProblems > 0) || fileConflicts > 0 || conflictsUnavailable)}
  <div class="launch-warnings">
    {#if addonsWarning && addonsProblems > 0}
      <span
        role="button"
        tabindex="0"
        class="merge-warning"
        class:merge-warning-strict={addonsWarning.failed.length > 0 || addonsWarning.revoked.length > 0}
        onclick={() => currentView.select("addons")}
        onkeydown={(e) => e.key === "Enter" && currentView.select("addons")}>
        {$_("app.addons.launchWarning.title", { values: { count: addonsProblems } })}
        {#if addonsWarning.failed.length > 0}
          <br />{$_("app.addons.launchWarning.failed", { values: { list: addonsWarning.failed.join(", ") } })}
        {/if}
        {#if addonsWarning.needsConsent.length > 0}
          <br />{$_("app.addons.launchWarning.needsConsent", { values: { list: addonsWarning.needsConsent.join(", ") } })}
        {/if}
        {#if addonsWarning.revoked.length > 0}
          <br />{$_("app.addons.launchWarning.revoked", { values: { list: addonsWarning.revoked.join(", ") } })}
        {/if}
      </span>
    {/if}
    {#if addonsWarning && fileConflicts > 0}
      <span
        role="button"
        tabindex="0"
        class="merge-warning"
        onclick={openConflicts}
        onkeydown={(e) => e.key === "Enter" && openConflicts()}>
        {$_("app.addons.launchWarning.fileConflicts", { values: { count: fileConflicts } })}
        {#if addonsWarning.mergeFiles > 0}
          <br />{$_("app.addons.launchWarning.mergeFiles", { values: { count: addonsWarning.mergeFiles } })}
        {/if}
      </span>
    {/if}
    {#if conflictsUnavailable}
      <span
        role="button"
        tabindex="0"
        class="merge-warning"
        onclick={openConflicts}
        onkeydown={(e) => e.key === "Enter" && openConflicts()}>
        {$_(`app.addons.launchWarning.conflictsUnavailable.${conflictsUnavailable}`)}
      </span>
    {/if}
    {#if mergeWarning && mergeWarning.unresolved > 0}
      <span
        role="button"
        tabindex="0"
        class="merge-warning"
        class:merge-warning-strict={mergeWarning.strictLaunch}
        onclick={() => currentView.select("merge")}
        onkeydown={(e) => e.key === "Enter" && currentView.select("merge")}>
        {$_("app.merge.launchWarning", { values: { count: mergeWarning.unresolved } })}
        {#if mergeWarning.strictLaunch}
          <br />{$_("app.merge.launchWarningStrict")}
        {/if}
        {#if mergeWarning.rulesChangedAfterReport}
          <br />{$_("app.merge.launchWarningRulesChanged")}
        {/if}
      </span>
    {/if}
  </div>
{/if}

<span
  role="button"
  tabindex="0"
  class="launchbtn"
  class:launchbtn_inactive={$gameStatus.running || busy}
  aria-disabled={$gameStatus.running || busy}
  title={busy && !$gameStatus.running ? $_("app.launch.busy") : undefined}
  onclick={launchApp}>
  {#if !$gameStatus.running}
    {#if $selectedVersion}
      {$_("app.launch.start")} {$selectedVersion}
    {:else}
      {$_("app.launch.download")}
    {/if}
  {:else}
    {$_("app.launch.inGame")}
  {/if}
</span>

<style>
  .launchbtn {
    position: absolute;
    bottom: 50px;
    right: 140px;
    padding: 10px 40px;
    background-color: rgba(61, 93, 236, 0.8);
    transition: background-color 0.15s ease;
    border-radius: 3px;
    -webkit-app-region: no-drag;
  }
  .launchbtn:hover {
    cursor: pointer;
    background-color: rgba(61, 93, 236, 1);
  }
  .launchbtn_inactive {
    cursor: default;
    background-color: rgba(0, 0, 0, 0.8);
  }
  .launchbtn_inactive:hover {
    background-color: rgba(0, 0, 0, 0.8);
  }
  /* The warnings above the button: the addons (view "Addons") and the merge conflicts (view "Merge") */
  .launch-warnings {
    position: absolute;
    bottom: 100px;
    right: 140px;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
  }
  .merge-warning {
    max-width: 420px;
    padding: 6px 12px;
    font-size: 0.9em;
    text-align: right;
    color: #f5c858;
    background-color: rgba(0, 0, 0, 0.6);
    border-radius: 3px;
    cursor: pointer;
    -webkit-app-region: no-drag;
  }
  .merge-warning-strict {
    color: #f55858;
  }
</style>
