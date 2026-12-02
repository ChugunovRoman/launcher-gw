<script lang="ts">
  import { _ } from "svelte-i18n";
  import { open } from "@tauri-apps/plugin-dialog";
  import { fetchLocalVersions, localVersions, showDlgAddVersion } from "../store/main";

  import Modal from "./Base.svelte";
  import { FolderOpen, FileSearch, X } from "lucide-svelte";
  import { UiButton } from "../ui";
  import { join, dirname } from "@tauri-apps/api/path";
  import { invoke } from "@tauri-apps/api/core";
  import { selectedVersion } from "../store/upload";
  import { warnIfTempPath } from "../lib/main";
  import { get } from "svelte/store";

  let { maxWidth = "560px" } = $props();

  let newVersionName = $state<string>("");
  let newVersionPath = $state<string>("");
  let newVersionBinPath = $state<string>("");
  let newVersionBinPathCheck = $state<boolean>(false);
  let newVersionFsgamePath = $state<string>("");
  let newVersionFsgamePathCheck = $state<boolean>(false);
  let newVersionUserltxPath = $state<string>("");
  let newVersionUserltxPathCheck = $state<boolean>(false);

  function handleClose() {
    console.log("Dlg was closed");
  }
  function clearHandler() {
    newVersionName = "";
  }
  async function handleAdd() {
    if (!newVersionName.trim() || !newVersionPath.trim()) return;

    try {
      await invoke("add_installed_version_from_ui", {
        name: newVersionName,
        path: newVersionPath,
        enginePath: newVersionBinPath,
        fsgamePath: newVersionFsgamePath,
        userltxPath: newVersionUserltxPath,
      });

      if (localVersions.size() === 0) {
        selectedVersion.set(undefined);
      }

      await fetchLocalVersions();

      if (!get(selectedVersion)) {
        selectedVersion.set([...get(localVersions).keys()][0]);
        await invoke<void>("set_current_game_version", { versionName: get(selectedVersion) });
      }

      $showDlgAddVersion = false;
    } catch (e) {
      console.error("handleAdd failed:", e);
    }
  }
  async function exists(path: string) {
    return !!path && (await invoke<boolean>("check_file_exists", { path }).catch(() => false));
  }

  /**
   * Where a file dialog opens: the folder of the path already in the field (filled from the game folder), else the
   * game folder itself — the player does not have to look for the game a second time.
   */
  async function startDir(current: string): Promise<string | undefined> {
    if (current) {
      const dir = await dirname(current).catch(() => "");
      if (await exists(dir)) return dir;
    }
    return (await exists(newVersionPath)) ? newVersionPath : undefined;
  }

  async function choosePathHandler() {
    const selected = await open({
      directory: true,
      multiple: false,
      defaultPath: (await exists(newVersionPath)) ? newVersionPath : undefined,
    });
    if (!selected) {
      return;
    }

    newVersionPath = selected;
    // Warn (do not block) when the local version lives in a temp folder.
    await warnIfTempPath(selected);
    // The engine is in <game>\bin; a player who picked the bin folder itself gets it from there.
    const binExe = await join(newVersionPath, "bin", "xrEngine.exe");
    const ownExe = await join(newVersionPath, "xrEngine.exe");
    newVersionBinPath = !(await exists(binExe)) && (await exists(ownExe)) ? ownExe : binExe;
    newVersionBinPathCheck = !(await exists(newVersionBinPath));
    newVersionFsgamePath = await join(newVersionPath, "fsgame.ltx");
    newVersionFsgamePathCheck = !(await exists(newVersionFsgamePath));
    newVersionUserltxPath = await join(newVersionPath, "appdata", "user.ltx");
    newVersionUserltxPathCheck = !(await exists(newVersionUserltxPath));
  }
  async function chooseExeHandler() {
    const selected = await open({
      directory: false,
      multiple: false,
      defaultPath: await startDir(newVersionBinPath),
      filters: [
        {
          name: "*.exe",
          extensions: ["exe"],
        },
      ],
    });
    if (!selected) {
      return;
    }

    newVersionBinPath = selected;
    newVersionBinPathCheck = false;
  }
  async function chooseFsgameHandler() {
    const selected = await open({
      directory: false,
      multiple: false,
      defaultPath: await startDir(newVersionFsgamePath),
      filters: [
        {
          name: "fsgame.ltx",
          extensions: ["ltx"],
        },
      ],
    });
    if (!selected) {
      return;
    }

    newVersionFsgamePath = selected;
    newVersionFsgamePathCheck = false;
  }
  async function chooseUserltxHandler() {
    const selected = await open({
      directory: false,
      multiple: false,
      defaultPath: await startDir(newVersionUserltxPath),
      filters: [
        {
          name: "user.ltx",
          extensions: ["ltx"],
        },
      ],
    });
    if (!selected) {
      return;
    }

    newVersionUserltxPath = selected;
    newVersionUserltxPathCheck = false;
  }
</script>

<Modal bind:showModal={$showDlgAddVersion} onClose={handleClose} {maxWidth}>
  {#snippet header()}
    <span class="ui-caption">{$_("app.dlg.addVersionTitle")}</span>
  {/snippet}

  <div class="form">
    <label class="field">
      <span class="lbl">{$_("app.labels.newVersionName")}</span>
      <div class="row">
        <input type="text" class="ui-input" bind:value={newVersionName} placeholder={$_("app.labels.newVersionName")} />
        <UiButton icon={X} title={$_("app.btn.clear")} onclick={clearHandler} />
      </div>
    </label>

    <div class="field">
      <span class="lbl">{$_("app.labels.newVersionPath")}</span>
      <div class="row">
        <input readonly type="text" class="ui-input" bind:value={newVersionPath} placeholder={$_("app.labels.newVersionPath")} title={newVersionPath} />
        <UiButton icon={FolderOpen} onclick={choosePathHandler}>{$_("app.btn.choose")}</UiButton>
      </div>
    </div>

    <div class="field">
      <span class="lbl">{$_("app.labels.newVersionBinPath")}</span>
      <div class="row">
        <input readonly type="text" class="ui-input" class:invalid={newVersionBinPathCheck} bind:value={newVersionBinPath} placeholder={$_("app.labels.newVersionBinPath")} title={newVersionBinPath} />
        <UiButton icon={FileSearch} onclick={chooseExeHandler}>{$_("app.btn.choose")}</UiButton>
      </div>
      {#if newVersionBinPathCheck}
        <span class="err">{$_("app.input.checks.newVersionBinPathExists")}</span>
      {/if}
    </div>

    <div class="field">
      <span class="lbl">{$_("app.labels.newVersionFsgamePath")}</span>
      <div class="row">
        <input readonly type="text" class="ui-input" class:invalid={newVersionFsgamePathCheck} bind:value={newVersionFsgamePath} placeholder={$_("app.labels.newVersionFsgamePath")} title={newVersionFsgamePath} />
        <UiButton icon={FileSearch} onclick={chooseFsgameHandler}>{$_("app.btn.choose")}</UiButton>
      </div>
      {#if newVersionFsgamePathCheck}
        <span class="err">{$_("app.input.checks.newVersionFsgamePathExists")}</span>
      {/if}
    </div>

    <div class="field">
      <span class="lbl">{$_("app.labels.newVersionUserltxPath")}</span>
      <div class="row">
        <input readonly type="text" class="ui-input" class:invalid={newVersionUserltxPathCheck} bind:value={newVersionUserltxPath} placeholder={$_("app.labels.newVersionUserltxPath")} title={newVersionUserltxPath} />
        <UiButton icon={FileSearch} onclick={chooseUserltxHandler}>{$_("app.btn.choose")}</UiButton>
      </div>
      {#if newVersionUserltxPathCheck}
        <span class="err">{$_("app.input.checks.newVersionUserltxPathExists")}</span>
      {/if}
    </div>
  </div>

  {#snippet footer()}
    <UiButton variant="ghost" onclick={() => ($showDlgAddVersion = false)}>{$_("app.dlg.cancel")}</UiButton>
    <UiButton variant="primary" disabled={!newVersionName.trim() || !newVersionPath.trim()} onclick={handleAdd}>{$_("app.dlg.add")}</UiButton>
  {/snippet}
</Modal>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 14px;
    text-align: left;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .lbl {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .row input {
    flex: 1;
    min-width: 0;
  }
  .err {
    font-size: var(--fs-sm);
    color: var(--c-red-hi);
  }
</style>