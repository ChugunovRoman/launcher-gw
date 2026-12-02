<script lang="ts">
  import { _ } from "svelte-i18n";
  import {
    expandedKey,
    localVersions,
    removeLocalVersion,
    removeVersion,
    removeVersionInProcess,
    showDlgRemoveVersion,
  } from "../store/main";
  import Modal from "./Base.svelte";
  import { Trash2, ListX } from "lucide-svelte";
  import { UiButton } from "../ui";
  import { invoke } from "@tauri-apps/api/core";
  import { mainVersion, selectedVersion, versions } from "../store/upload";
  import { currentView, routeParams, openSection } from "../store/menu";
  import { loadVersions } from "../lib/versions";
  import { saveLocalMedia } from "../lib/media";
  import { hasErrorCode } from "../lib/errorCodes";

  let removeError = $state("");
  /** Which action runs (the other button is locked meanwhile). */
  let running = $state<"forget" | "delete" | null>(null);

  function handleClose() {
    console.log("Dlg was closed");
    removeError = "";
  }

  /** `keepFiles` — only from the launcher: the game folder stays on disk. */
  async function removeHandler(keepFiles: boolean) {
    $removeVersionInProcess = true;
    running = keepFiles ? "forget" : "delete";
    removeError = "";

    try {
      const version = $removeVersion!;
      // The exact folder picks the entry: a name may be shared with another install.
      await invoke<void>("delete_installed_version", { versionName: version.path, keepFiles, installedPath: version.installed_path ?? null });
      // The look the player gave the version goes with the files (by the name the view shows it under).
      if (!keepFiles) {
        await saveLocalMedia(version.name, { cover: null, banner: null, screenshots: [], description: null, tagline: null }, []).catch((e) =>
          console.warn("RemoveVersion: local media cleanup failed:", e),
        );
      }

      removeLocalVersion(version.name);

      // Only switch the selected version when the deleted one was active.
      if ($selectedVersion === version.name) {
        if ($localVersions.size) {
          const name = [...$localVersions.keys()][0];
          await invoke<void>("set_current_game_version", { versionName: name });
          selectedVersion.set(name);
        } else if ($mainVersion) {
          await invoke<void>("set_current_game_version", { versionName: $mainVersion.name });
          selectedVersion.set($mainVersion.name);
        } else {
          await invoke<void>("set_current_game_version");
          selectedVersion.set(undefined);
        }
      }

      // D3: use loadVersions instead of clear()+push() which silently
      // fails to notify Svelte subscribers.  No setTimeout needed.
      try {
        await loadVersions();
      } catch (e) {
        console.error("RemoveVersion: loadVersions failed:", e);
      }

      $expandedKey = null;

      // The page of the removed version would only say "not found": back to the list. A catalog version deleted from
      // disk keeps its page (it can be downloaded again there).
      const onItsPage = ($currentView === "version" || $currentView === "versionMedia") && [version.name, version.path].includes($routeParams.name);
      if (onItsPage && (keepFiles || !$versions.some((v) => v.name === version.name))) openSection("versions");
      $showDlgRemoveVersion = false;
    } catch (e) {
      removeError = hasErrorCode(e, "VERSION_NOT_DELETABLE") ? $_("ui.versions.remove.notDeletable") : `${$_("app.dlg.removeVersionFailed")}${e}`;
    } finally {
      $removeVersionInProcess = false;
      running = null;
    }
  }
</script>

<Modal bind:showModal={$showDlgRemoveVersion} onClose={handleClose}>
  {#snippet header()}
    <span class="ui-caption danger">{$_("app.dlg.attention")}</span>
  {/snippet}

  <p class="q">{$_("ui.versions.remove.ask")} <b>{$removeVersion?.name}</b>?</p>
  {#if $removeVersion?.installed_path}
    <p class="path ui-mono" title={$removeVersion.installed_path}>{$removeVersion.installed_path}</p>
  {/if}
  <ul class="ways">
    <li><b>{$_("ui.versions.remove.forget")}</b> — {$_("ui.versions.remove.forgetHint")}</li>
    <li><b class="danger">{$_("ui.versions.remove.delete")}</b> — {$_("ui.versions.remove.deleteHint")}</li>
  </ul>

  {#if removeError}
    <p class="error-text">{removeError}</p>
  {/if}

  {#snippet footer()}
    <UiButton variant="ghost" disabled={$removeVersionInProcess} onclick={() => ($showDlgRemoveVersion = false)}>{$_("app.dlg.cancel")}</UiButton>
    <UiButton icon={ListX} disabled={$removeVersionInProcess && running !== "forget"} loading={running === "forget"} onclick={() => removeHandler(true)}>
      {$_("ui.versions.remove.forget")}
    </UiButton>
    <UiButton variant="danger" icon={Trash2} disabled={$removeVersionInProcess && running !== "delete"} loading={running === "delete"} onclick={() => removeHandler(false)}>
      {$_("ui.versions.remove.delete")}
    </UiButton>
  {/snippet}
</Modal>

<style>
  p {
    margin: 0 0 10px;
    color: var(--c-text);
    text-align: left;
  }
  .q b {
    color: var(--c-text);
    font-weight: 600;
  }
  .path {
    color: var(--c-text-2);
    overflow-wrap: anywhere;
  }
  .ways {
    margin: 0 0 10px;
    padding-left: 18px;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    text-align: left;
    line-height: 1.5;
  }
  .ways b {
    color: var(--c-text);
    font-weight: 600;
  }
  .ways b.danger {
    color: var(--c-red-hi);
  }
  .error-text {
    color: var(--c-red-hi);
    font-size: var(--fs-sm);
  }
</style>