<!-- Stage grid + live detail of an upload (patch now, full release later).
     Stage names and code hints come from the `stageLabelKeys` / `hintKeys`
     maps, so the markup has no knowledge of a particular upload kind.
     plans/launcher/patch-upload-status-plan.md, stage 2.2; restyled for concept DV-D1 (stages 2×4). -->
<script lang="ts">
  import { _ } from "svelte-i18n";
  import { Check, Minus, X, TriangleAlert, Square, LoaderCircle } from "lucide-svelte";
  import { ProgressBar } from "../ui";
  import { translateBackendError } from "../lib/errorCodes";
  import { parseBytes } from "../utils/dwn";
  import { isPatchUploadActive, type PatchUploadState } from "../store/patchUpload";

  let {
    state: ust,
    stageOrder,
    stageLabelKeys,
    hintKeys = {},
    doneKey = "app.releases.patch.uploaded",
    uploadStage = "upload",
    packStage = "packing",
    tagStage = "tag_repos",
  }: {
    state: PatchUploadState;
    stageOrder: readonly string[];
    stageLabelKeys: Record<string, string>;
    hintKeys?: Record<string, string>;
    doneKey?: string;
    uploadStage?: string;
    packStage?: string;
    tagStage?: string;
  } = $props();

  const PACK_STATUS_KEYS: Record<number, string> = {
    0: "app.pack.addFiles",
    1: "app.pack.compressing",
    2: "app.pack.hashing",
    3: "app.pack.buildingSnapshot",
  };

  const FILE_STATUS_KEYS: Record<string, string> = {
    uploading: "app.releases.patch.fileStatus.uploading",
    waiting_server: "app.releases.patch.fileStatus.waitingServer",
    verifying: "app.releases.patch.fileStatus.verifying",
    retrying: "app.releases.patch.fileStatus.retrying",
    done: "app.releases.patch.fileStatus.done",
  };

  const active = $derived(isPatchUploadActive(ust));
  const hasAnything = $derived(ust.status !== "idle" || Object.keys(ust.stages).length > 0);
  const overallProgress = $derived(ust.totalSize > 0 ? (ust.totalUploaded / ust.totalSize) * 100 : 0);
  const lastLog = $derived(ust.log.length > 0 ? ust.log[ust.log.length - 1] : "");
  // Grid: stages flow top-down in two columns.
  const rows = $derived(Math.ceil(stageOrder.length / 2));

  let showLog = $state(false);

  function stageState(stage: string): string {
    return (ust.stages as Record<string, { state: string } | undefined>)[stage]?.state ?? "pending";
  }

  function stageInfo(stage: string): { state: string; message?: string; code?: string } | undefined {
    return (ust.stages as Record<string, { state: string; message?: string; code?: string } | undefined>)[stage];
  }

  /// The current step keeps its spinner while the upload runs, even after an
  /// intermediate warning of that step.
  function isSpinning(stage: string): boolean {
    if (!active || ust.currentStage !== stage) return false;
    const st = stageState(stage);
    return st === "running" || st === "warning";
  }

  function stageLabel(stage: string | null): string {
    if (!stage) return "";
    const key = stageLabelKeys[stage];
    return key ? $_(key) : stage;
  }

  function hintFor(code: string | null | undefined): string {
    if (!code) return "";
    const key = hintKeys[code];
    return key ? $_(key) : "";
  }

  function bytes(value: number): string {
    const [v, sfx] = parseBytes(value);
    return `${v} ${$_(`app.common.${sfx}`)}`;
  }

  function speed(data: UploadFileData): string {
    if (!data.speedValue || !data.sfxValue) return "";
    return $_("app.releases.patch.speed", { values: { value: data.speedValue, unit: $_(`app.common.${data.sfxValue}`) } });
  }

  function fileStatusText(name: string): string {
    const st = ust.fileStatus.get(name);
    if (!st || st === "uploading") return "";
    const key = FILE_STATUS_KEYS[st];
    return key ? $_(key) : "";
  }

  function stageDone(stage: string): boolean {
    const st = stageState(stage);
    return st !== "pending";
  }

  /// Right-hand state text of a stage row (running stage: live pack percent when known).
  function stateText(stage: string): string {
    const st = stageState(stage);
    if (isSpinning(stage) && stage === packStage && ust.pack) {
      return `${$_("app.releases.patch.stageState.running")} ${Math.round(ust.pack.percentage)}%`;
    }
    return $_(`app.releases.patch.stageState.${st}`);
  }
</script>

{#if hasAnything}
  <div class="upload-status">
    <div class="grid" style="grid-template-rows: repeat({rows}, auto)">
      {#each stageOrder as stage}
        {@const st = stageState(stage)}
        {@const info = stageInfo(stage)}
        <div class="step {st}" class:current={active && ust.currentStage === stage}>
          <span class="ic">
            {#if isSpinning(stage)}
              <span class="sp"><LoaderCircle size={13} /></span>
            {:else if st === "done"}
              <Check size={13} />
            {:else if st === "skipped"}
              <Minus size={13} />
            {:else if st === "warning"}
              <TriangleAlert size={13} />
            {:else if st === "failed"}
              <X size={13} />
            {:else}
              <Square size={11} />
            {/if}
          </span>
          <span class="lbl" title={info?.message ?? ""}>
            {stageLabel(stage)}
            {#if stage === uploadStage && ust.filesTotal > 0}
              <span class="extra">{ust.filesDone} / {ust.filesTotal}</span>
            {/if}
          </span>
          <span class="state">{stateText(stage)}</span>
        </div>
      {/each}
    </div>

    <!-- Messages and hints of finished stages (failed: the error is shown below). -->
    {#each stageOrder as stage}
      {@const st = stageState(stage)}
      {@const info = stageInfo(stage)}
      {#if info?.message && st !== "running" && st !== "failed"}
        <div class="msg" class:warn={st === "warning"}><b>{stageLabel(stage)}:</b> {info.message}</div>
      {/if}
      {#if (st === "warning" || st === "skipped") && hintFor(info?.code)}
        <div class="msg hint">{hintFor(info?.code)}</div>
      {/if}
    {/each}

    <!-- Packing: status, current file, progress, sizes. -->
    {#if active && ust.currentStage === packStage && ust.pack}
      <div class="detail">
        <div class="row">
          <span>{PACK_STATUS_KEYS[ust.pack.status] ? $_(PACK_STATUS_KEYS[ust.pack.status]) : ""}</span>
          <span class="mono">{bytes(ust.pack.processed_size)} / {bytes(ust.pack.total_size)}</span>
        </div>
        <ProgressBar value={ust.pack.percentage} height={4} />
        {#if ust.pack.current_file}
          <span class="file mono" title={ust.pack.current_file}>{ust.pack.current_file}</span>
        {/if}
      </div>
    {/if}

    <!-- Upload: overall progress, files counter, per-file rows. -->
    {#if stageDone(uploadStage) && ust.files.size > 0}
      <div class="detail">
        <div class="row">
          <span>{$_("app.releases.patch.overall")}</span>
          <span class="mono">
            {$_("app.releases.patch.filesCount", { values: { done: ust.filesDone, total: ust.filesTotal } })}
            · {bytes(ust.totalUploaded)} / {bytes(ust.totalSize)}
          </span>
        </div>
        <ProgressBar value={overallProgress} height={4} />
        {#each [...ust.files] as [name, file] (name)}
          {@const fst = fileStatusText(name)}
          <div class="fline">
            <span class="fname mono" title={name}>{name}</span>
            <ProgressBar value={file.progress} height={3} tone={ust.fileStatus.get(name) === "done" ? "green" : "amber"} />
            <span class="fsize mono">{bytes(file.file_uploaded_size)} / {bytes(file.file_total_size)}{active && speed(file) ? ` · ${speed(file)}` : ""}</span>
            {#if ust.fileStatus.get(name) === "done"}
              <span class="fok"><Check size={12} /></span>
            {:else if fst}
              <span class="fst">{fst}</span>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    <!-- Tags: one row per processed repo, as they come. -->
    {#if ust.repos.length > 0}
      <div class="detail">
        <div class="row"><span>{stageLabel(tagStage)}</span></div>
        {#each ust.repos as repo (repo.repo_rel_path)}
          <div class="repo">
            <span class="mono path">{repo.repo_rel_path || "(root)"}</span>
            <span class={repo.skipped ? "ui-dim" : repo.pushed ? "ui-ok" : "ui-danger"}>
              {#if repo.skipped}
                {$_("app.releases.patch.tagSkipped")}
              {:else if repo.pushed}
                {$_("app.releases.patch.tagOk")}
              {:else}
                {$_("app.releases.patch.tagFail")}{repo.message ? `: ${repo.message}` : ""}
              {/if}
            </span>
          </div>
        {/each}
      </div>
    {/if}

    {#if active && lastLog}
      <span class="last mono" title={lastLog}>{lastLog}</span>
    {/if}

    {#if ust.status === "cancelling"}
      <div class="terminal muted">{$_("app.releases.patch.cancelling")}</div>
    {:else if ust.status === "done"}
      <div class="terminal ok"><Check size={15} /> {$_(doneKey)}</div>
    {:else if ust.status === "failed" && ust.error}
      <div class="terminal err">
        <div>
          {#if ust.error.stage}
            {$_("app.releases.patch.failedAt", { values: { stage: stageLabel(ust.error.stage) } })}
          {:else}
            {$_("app.releases.patch.failedUnknown")}
          {/if}
          {ust.error.message ? `: ${translateBackendError(ust.error.message, $_)}` : ""}
        </div>
        {#if hintFor(ust.error.code)}
          <div class="terminal-hint">{hintFor(ust.error.code)}</div>
        {/if}
      </div>
    {:else if ust.status === "cancelled"}
      <div class="terminal muted">{$_("app.releases.patch.cancelled")}</div>
    {/if}

    {#if ust.warnings.length > 0}
      <div class="warnings">
        <span class="wt">{$_("app.releases.patch.warningsTitle")}</span>
        {#each ust.warnings as w}
          <span class="wl">{w}</span>
        {/each}
      </div>
    {/if}

    {#if ust.log.length > 0}
      <button class="ui-link loglink" onclick={() => (showLog = !showLog)}>
        {showLog ? $_("ui.common.hide") : $_("app.releases.patch.showLog")} ({ust.log.length})
      </button>
      {#if showLog}
        <div class="log mono">
          {#each ust.log as text}
            <span>{text}</span>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .upload-status {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  .grid {
    display: grid;
    grid-auto-flow: column;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 3px 18px;
  }
  .step {
    display: grid;
    grid-template-columns: 16px minmax(0, 1fr) auto;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    padding: 3px 0;
  }
  .step.current {
    color: var(--c-text);
  }
  .ic {
    display: inline-flex;
    justify-content: center;
    color: var(--c-text-3);
  }
  .done .ic {
    color: var(--c-green);
  }
  .warning .ic {
    color: var(--c-amber-hi);
  }
  .failed .ic {
    color: var(--c-red-hi);
  }
  .running .ic {
    color: var(--c-amber-hi);
  }
  .lbl {
    min-width: 0;
    line-height: 1.25;
  }
  .extra {
    margin-left: 4px;
    color: var(--c-blue);
    font-family: var(--f-mono);
  }
  .state {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: nowrap;
  }
  .running .state,
  .current .state {
    color: var(--c-amber-hi);
  }
  .warning .state {
    color: var(--c-amber-hi);
  }
  .failed .state {
    color: var(--c-red-hi);
  }
  .sp {
    display: inline-flex;
    animation: pus-spin 1s linear infinite;
  }
  @keyframes pus-spin {
    to {
      transform: rotate(360deg);
    }
  }
  .msg {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    white-space: pre-wrap;
    word-break: break-word;
  }
  .msg.warn,
  .msg.hint {
    color: var(--c-amber-hi);
  }
  .detail {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 8px 10px;
    border: 1px solid var(--c-line);
    background: rgba(0, 0, 0, 0.2);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .row {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    color: var(--c-text);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-2);
  }
  .file,
  .last {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .last {
    color: var(--c-text-3);
  }
  .fline {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 90px auto 16px;
    align-items: center;
    gap: 8px;
  }
  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fsize {
    white-space: nowrap;
  }
  .fok {
    color: var(--c-green);
    display: inline-flex;
  }
  .fst {
    grid-column: 1 / -1;
    font-size: var(--fs-xs);
    color: var(--c-amber-hi);
    font-style: italic;
  }
  .repo {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 10px;
  }
  .repo .path {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .terminal {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-weight: 600;
    font-size: var(--fs-md);
  }
  .terminal.ok {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    color: var(--c-green);
  }
  .terminal.err {
    color: var(--c-red-hi);
    padding: 8px 10px;
    border: 1px solid var(--c-red-line);
    background: rgba(56, 20, 16, 0.55);
    word-break: break-word;
  }
  .terminal.muted {
    color: var(--c-text-3);
  }
  .terminal-hint {
    color: var(--c-text-2);
    font-weight: normal;
    font-size: var(--fs-sm);
  }
  .warnings {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 8px 10px;
    border: 1px solid var(--c-amber-line);
    background: var(--c-amber-bg);
    font-size: var(--fs-sm);
  }
  .wt {
    color: var(--c-amber-hi);
    font-weight: 600;
  }
  .wl {
    color: var(--c-text);
    white-space: pre-wrap;
    word-break: break-word;
  }
  .loglink {
    align-self: flex-start;
    font-size: var(--fs-sm);
  }
  .log {
    display: flex;
    flex-direction: column;
    max-height: 220px;
    overflow-y: auto;
    padding: 8px 10px;
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid var(--c-line);
    user-select: text;
    word-break: break-all;
  }
</style>
