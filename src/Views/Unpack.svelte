<script lang="ts">
  // Unpack a split archive set (same grid as the Pack page: form left, progress right).
  import { onDestroy } from "svelte";
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { join } from "@tauri-apps/api/path";
  import { FolderOpen } from "lucide-svelte";

  import { progress, isInProcess, finish, completed } from "../store/unpack";
  import { configReady } from "../store/main";
  import { choosePath } from "../utils/path";
  import { UiButton, ProgressBar, Alert } from "../ui";
  import DevHead from "../Components/Dev/DevHead.svelte";
  import Field from "../Components/Dev/Field.svelte";

  let sourcePath = $state("");
  let targetPath = $state("");
  let unpackError = $state("");

  async function chooseSrcPath() {
    await choosePath((selected) => (sourcePath = selected));
  }
  async function chooseTargetPath() {
    await choosePath((selected) => (targetPath = selected));
  }
  async function startUnpack() {
    if (sourcePath === "" || targetPath === "" || $isInProcess) return;

    $isInProcess = true;
    $progress = 0;
    $finish = false;
    unpackError = "";

    try {
      await invoke("set_unpack_paths", { source: sourcePath, target: targetPath });

      // Pack produces a SPLIT archive set (data1.zip … dataN.zip).  Extracting
      // only the first part used to report 100% success while silently leaving
      // most of the game unpacked, so collect every part first.
      const archives: string[] = [];
      for (let i = 1; ; i++) {
        const candidate = await join(sourcePath, `data${i}.zip`);
        const exists = await invoke<boolean>("check_file_exists", { path: candidate });
        if (!exists) break;
        archives.push(candidate);
      }

      if (archives.length === 0) {
        // Fall back to a single-file archive.
        const gameZip = await join(sourcePath, "game.zip");
        const gameZipExists = await invoke<boolean>("check_file_exists", { path: gameZip });
        if (!gameZipExists) {
          throw new Error("No data1.zip / game.zip found in source folder");
        }
        archives.push(gameZip);
      }

      for (let i = 0; i < archives.length; i++) {
        await invoke("extract_archive", {
          versionName: "manual-unpack",
          archivePath: archives[i],
          outputDir: targetPath,
        });
        $progress = ((i + 1) / archives.length) * 100;
      }

      $progress = 100;
      $finish = true;
    } catch (err) {
      console.error("Unpack failed:", err);
      unpackError = typeof err === "string" ? err : String((err as any)?.message ?? err);
    } finally {
      setTimeout(() => ($isInProcess = false), 500);
      setTimeout(() => ($finish = false), 1500);
    }
  }

  // Finish animation timers (onDestroy cannot be registered inside an effect).
  let finishTimers: ReturnType<typeof setTimeout>[] = [];

  $effect(() => {
    if ($configReady) {
      invoke<AppConfig>("get_config").then((config) => {
        sourcePath = config.unpack_source_dir;
        targetPath = config.unpack_target_dir;
      });
    }
    if ($completed) {
      $completed = false;

      for (const t of finishTimers) clearTimeout(t);
      finishTimers = [
        setTimeout(() => ($finish = true), 500),
        setTimeout(() => ($isInProcess = false), 1000),
        setTimeout(() => ($finish = false), 1500),
      ];
    }
  });

  onDestroy(() => {
    for (const t of finishTimers) clearTimeout(t);
  });

  async function openTarget() {
    if (!targetPath) return;
    try {
      await invoke("open_explorer", { path: targetPath });
    } catch (e) {
      console.error("open_explorer failed:", e);
    }
  }
</script>

<div class="unpack-page">
  <DevHead title={$_("ui.dev.tab.unpack")} note={$_("ui.dev.unpack.headNote")} />

  <div class="grid">
    <div class="form">
      <h3 class="ui-caption">{$_("ui.dev.unpack.sourceTitle")}</h3>
      <Field label={$_("app.unpack.source.placeholder")}>
        <input type="text" readonly value={sourcePath} placeholder={$_("app.unpack.source.placeholder")} class="ui-input" title={sourcePath} />
        <UiButton onclick={chooseSrcPath} disabled={$isInProcess}>{$_("app.unpack.source.btn")}</UiButton>
      </Field>
      <Field label={$_("app.unpack.target.placeholder")}>
        <input type="text" readonly value={targetPath} placeholder={$_("app.unpack.target.placeholder")} class="ui-input" title={targetPath} />
        <UiButton onclick={chooseTargetPath} disabled={$isInProcess}>{$_("app.unpack.target.btn")}</UiButton>
      </Field>
      <p class="hint">{$_("ui.dev.unpack.hint")}</p>

      <div class="go">
        <UiButton variant="primary" onclick={startUnpack} disabled={!sourcePath || !targetPath} loading={$isInProcess}>
          {$isInProcess ? $_("app.unpack.unpacking") : $_("app.unpack.start")}
        </UiButton>
      </div>
    </div>

    <aside class="side">
      <h3 class="ui-caption">{$_("ui.dev.progressTitle")}</h3>
      <div class="state">
        {#if $isInProcess && !$finish}
          <b>{$_("app.unpack.unpacking")}…</b>
        {:else if $finish || (!unpackError && $progress >= 100)}
          <b class="ui-ok">{$_("ui.dev.unpack.done")}</b>
        {:else if unpackError}
          <b class="ui-danger">{$_("app.unpack.failed")}</b>
        {:else}
          <b class="ui-dim">{$_("ui.dev.notStarted")}</b>
        {/if}
        <span class="pct">{Math.round($progress)}%</span>
      </div>
      <ProgressBar value={Math.min(100, Math.max(0, $progress))} height={6} tone={unpackError ? "red" : "amber"} />

      {#if unpackError}
        <Alert tone="error" title={$_("app.unpack.failed")} text={unpackError}>
          {#snippet actions()}
            <UiButton size="sm" onclick={startUnpack}>{$_("ui.common.retry")}</UiButton>
          {/snippet}
        </Alert>
      {/if}

      <div class="side-foot">
        <UiButton full icon={FolderOpen} onclick={openTarget} disabled={!targetPath}>{$_("ui.dev.openFolder")}</UiButton>
      </div>
    </aside>
  </div>
</div>

<style>
  .unpack-page {
    display: flex;
    flex-direction: column;
    min-height: 100%;
  }
  .grid {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 300px;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 18px 20px;
    min-width: 0;
  }
  .hint {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .go {
    margin-top: 8px;
  }
  .side {
    border-left: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.55);
    padding: 18px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }
  .state {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }
  .state b {
    font-weight: 600;
  }
  .pct {
    font-family: var(--f-mono);
    color: var(--c-blue);
  }
  .side-foot {
    margin-top: auto;
  }
</style>
