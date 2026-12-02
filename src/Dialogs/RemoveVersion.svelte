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
  import { Trash2 } from "lucide-svelte";
  import { UiButton } from "../ui";
  import { invoke } from "@tauri-apps/api/core";
  import { mainVersion, selectedVersion } from "../store/upload";
  import { loadVersions } from "../lib/versions";

  let removeError = $state("");

  function handleClose() {
    console.log("Dlg was closed");
    removeError = "";
  }

  async function yesHandler() {
    $removeVersionInProcess = true;
    removeError = "";

    try {
      const version = $removeVersion!;
      await invoke<void>("delete_installed_version", { versionName: version.path });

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
      $showDlgRemoveVersion = false;
    } catch (e) {
      removeError = `${$_("app.dlg.removeVersionFailed")}${e}`;
    } finally {
      $removeVersionInProcess = false;
    }
  }
</script>

<Modal bind:showModal={$showDlgRemoveVersion} onClose={handleClose}>
  {#snippet header()}
    <span class="ui-caption danger">{$_("app.dlg.attention")}</span>
  {/snippet}

  <p class="q">{$_("app.dlg.removeVersion")} <b>{$removeVersion?.name}</b>?</p>
  {#if $removeVersion?.installed_path}
    <p class="path ui-mono" title={$removeVersion.installed_path}>{$removeVersion.installed_path}</p>
  {/if}

  {#if removeError}
    <p class="error-text">{removeError}</p>
  {/if}

  {#snippet footer()}
    <UiButton variant="ghost" disabled={$removeVersionInProcess} onclick={() => ($showDlgRemoveVersion = false)}>{$_("app.dlg.no")}</UiButton>
    <UiButton variant="danger" icon={Trash2} loading={$removeVersionInProcess} onclick={yesHandler}>{$_("app.dlg.yes")}</UiButton>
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
  .error-text {
    color: var(--c-red-hi);
    font-size: var(--fs-sm);
  }
</style>