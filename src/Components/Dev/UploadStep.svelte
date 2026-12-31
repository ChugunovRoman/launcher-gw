<script lang="ts">
  // Step 2 of "New patch": add the patch to the release + upload progress. Logic lives in Releases.svelte.
  import { _ } from "svelte-i18n";
  import { isPatchUploadActive, type PatchUploadState } from "../../store/patchUpload";
  import { PATCH_UPLOAD_STAGES, PATCH_STAGE_LABEL_KEYS, PATCH_HINT_KEYS } from "../../lib/patchUpload";
  import { hasErrorCode, translateBackendError, translateEngineWarning } from "../../lib/errorCodes";
  import { UiButton, Alert } from "../../ui";
  import PatchUploadStatus from "../PatchUploadStatus.svelte";
  import Field from "./Field.svelte";

  let {
    ups,
    canCancel,
    snapshotInvalid,
    dev = false,
    replacing = false,
    onchoose,
    onname,
    onengine,
    ondetect,
    onupload,
    oncancel,
  }: {
    ups: PatchUploadState;
    canCancel: boolean;
    snapshotInvalid: boolean;
    dev?: boolean;
    replacing?: boolean;
    onchoose: (e: Event) => void;
    onname: (value: string) => void;
    onengine: (value: string) => void;
    ondetect: () => void;
    onupload: (e: Event) => void;
    oncancel: (e: Event) => void;
  } = $props();

  let active = $derived(isPatchUploadActive(ups));
</script>

<div class="upload">
  <Field label={$_("app.releases.patch.dir")}>
    <input type="text" readonly value={ups.uploadPath} placeholder={$_("app.releases.patch.dir")} class="ui-input" title={ups.uploadPath} />
    <UiButton onclick={onchoose} disabled={active}>{$_("app.releases.browse")}</UiButton>
  </Field>

  <div class="pair">
    <Field label={$_("app.releases.patch.name")}>
      <input
        type="text"
        value={ups.uploadName}
        disabled={active || dev || replacing}
        oninput={(e) => onname((e.target as HTMLInputElement).value)}
        placeholder={$_(dev ? "ui.dev.rel.devPatchTag" : "app.releases.patch.name")}
        class="ui-input" />
    </Field>
    <Field label={$_("app.releases.patch.engineVersion")}>
      <input
        type="text"
        value={ups.engineVersion}
        disabled={active || replacing}
        oninput={(e) => onengine((e.target as HTMLInputElement).value)}
        placeholder={$_("app.releases.patch.engineVersionHint")}
        title={$_("app.releases.patch.engineVersionHint")}
        class="ui-input" />
      <UiButton disabled={active || replacing || !ups.uploadPath.trim()} loading={ups.engineDetecting} onclick={() => ondetect()}>
        {$_("app.engineDetect.button")}
      </UiButton>
    </Field>
  </div>

  {#if ups.engineDetection}
    <div class="detect">
      {#if ups.engineDetection.version}
        <span>{$_("app.engineDetect.detected", { values: { version: ups.engineDetection.version } })}</span>
        {#if ups.engineDetection.published}
          <span class="ui-ok">· {$_("app.engineDetect.published")}</span>
        {:else}
          <span class="ui-danger">· {$_("app.engineDetect.notPublished")}</span>
        {/if}
      {:else}
        <span class="ui-danger">{$_("app.engineDetect.notReleaseBuild")}</span>
      {/if}
      {#if ups.engineDetection.commit}
        <span class="ui-mono ui-dim">· {$_("app.engineDetect.commit", { values: { commit: ups.engineDetection.commit.slice(0, 12) } })}</span>
      {/if}
    </div>
  {:else if ups.engineDetectError}
    <div class="detect">
      {#if hasErrorCode(ups.engineDetectError, "ENGINE_BINARY_NOT_FOUND")}
        <span class="ui-muted">{$_("app.engineDetect.noEngine")}</span>
      {:else}
        <span class="ui-danger">{$_("app.engineDetect.failed")}: {translateBackendError(ups.engineDetectError, $_)}</span>
      {/if}
    </div>
  {/if}
  {#each ups.engineWarnings as w}
    <div class="warn" title={w.message}>{translateEngineWarning(w, $_)}</div>
  {/each}

  <div class="actions">
    <UiButton variant="primary" onclick={onupload} disabled={snapshotInvalid || (!dev && !ups.uploadName.trim()) || !ups.uploadPath.trim()} loading={active}>
      {$_(replacing ? "ui.dev.rel.reupload" : dev ? "ui.dev.rel.publishDev" : "app.releases.patch.add")}
    </UiButton>
    {#if active}
      <UiButton
        onclick={oncancel}
        disabled={!canCancel}
        title={canCancel || ups.status === "cancelling" ? "" : $_("app.releases.patch.cancelDisabledHint")}>
        {ups.status === "cancelling" ? $_("app.releases.patch.cancelling") : $_("ui.dev.rel.stop")}
      </UiButton>
      {#if !canCancel && ups.status !== "cancelling"}
        <span class="ui-dim hint">{$_("app.releases.patch.cancelDisabledHint")}</span>
      {/if}
    {/if}
  </div>

  {#if ups.actionError}
    <Alert tone="error" compact text={ups.actionError} />
  {/if}

  {#if ups.status !== "idle" || Object.keys(ups.stages).length > 0}
    <h4 class="ui-caption sub">{$_("ui.dev.rel.progressTitle")}</h4>
  {/if}
  <PatchUploadStatus state={ups} stageOrder={PATCH_UPLOAD_STAGES} stageLabelKeys={PATCH_STAGE_LABEL_KEYS} hintKeys={PATCH_HINT_KEYS} />
</div>

<style>
  .upload {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.2fr);
    gap: 12px;
  }
  .detect {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .warn {
    font-size: var(--fs-sm);
    color: var(--c-red-hi);
    padding-left: 8px;
    border-left: 2px solid var(--c-red);
  }
  .actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: 2px;
  }
  .hint {
    font-size: var(--fs-sm);
  }
  .ui-caption.sub {
    font-size: var(--fs-sm);
    margin-top: 6px;
  }
</style>
