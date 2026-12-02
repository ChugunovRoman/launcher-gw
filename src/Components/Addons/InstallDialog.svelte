<script lang="ts">
  // Install / update / rollback of addons of the catalog (11 §8.3): the plan first (what is installed or updated, the
  // dependencies added automatically, sizes, capabilities, warnings; conflicts and incompatibility are refused by the
  // plan with their error), then the operation with its progress (`addons-progress`), then what was done and the
  // warnings. Several ids — "update all compatible": one plan and one operation per addon, an error of one does not
  // stop the others.
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import Modal from "../../Dialogs/Base.svelte";
  import { UiButton, ProgressBar } from "../../ui";
  import CompatTag from "./CompatTag.svelte";
  import {
    addonsError,
    installAddon,
    onAddonsProgress,
    planInstall,
    rollbackAddon,
    sizeText,
    updateAddon,
    type AddonWarning,
    type InstallPlan,
    type InstallReport,
    type InstallRequest,
    type ProgressEvent,
  } from "../../lib/addons";

  let {
    request,
    versionName,
    beforeRun,
    onFinished,
  }: {
    request: InstallRequest | null;
    versionName: string;
    /** The plugin consent of the first list; false — cancelled. */
    beforeRun: () => Promise<boolean>;
    onFinished: (changed: boolean, warnings: AddonWarning[]) => void;
  } = $props();

  type Entry = { id: string; plan: InstallPlan | null; error: string; report: InstallReport | null; runError: string };

  let show = $state(false);
  let phase = $state<"planning" | "plan" | "running" | "done">("planning");
  let entries = $state<Entry[]>([]);
  let progress = $state<ProgressEvent | null>(null);
  let changed = false;
  let reported = false;
  // Closed (the cross, the backdrop) while running: reported when the operation ends
  let finishPending = false;
  // The plan of the last request: a plan still running for a closed request does not touch the new one
  let planSeq = 0;
  // Shown over a plan made again because the old one changed (ADDONS_ERR_PLAN_CHANGED)
  let planNotice = $state("");

  let t = (key: string) => $_(key);
  let runnable = $derived(entries.filter((e) => e.plan && e.plan.steps.length > 0));
  let totalDownload = $derived(runnable.reduce((s, e) => s + (e.plan?.downloadSize ?? 0), 0));
  let totalUnpacked = $derived(runnable.reduce((s, e) => s + (e.plan?.unpackedSize ?? 0), 0));
  let percent = $derived(progress && progress.total > 0 ? (progress.done / progress.total) * 100 : 0);

  $effect(() => {
    const req = request;
    if (req) {
      show = true;
      changed = false;
      reported = false;
      finishPending = false;
      // The plan writes the entries it reads: not a dependency of this effect
      untrack(() => plan(req));
    } else {
      show = false;
    }
  });

  function errorText(e: unknown): string {
    const info = addonsError(e);
    return `${$_(info.key)} ${info.detail}`.trim();
  }

  async function plan(req: InstallRequest) {
    const seq = ++planSeq;
    planNotice = "";
    phase = "planning";
    progress = null;
    entries = req.ids.map((id) => ({ id, plan: null, error: "", report: null, runError: "" }));
    for (const entry of entries) {
      try {
        entry.plan = await planInstall(entry.id, versionName, req.version, req.kind === "rollback", req.source, req.switchSource);
      } catch (e) {
        entry.error = errorText(e);
      }
      if (seq !== planSeq) return;
    }
    phase = "plan";
  }

  async function run() {
    const req = request;
    if (!req || phase !== "plan" || runnable.length === 0) return;
    // E3: what the dialog shows is what runs — every step of every plan shown (an entry of "update all" may find a
    // shared dependency done by the one before it: a step that went is no change)
    const confirmed = runnable.flatMap((e) => e.plan?.steps.map((s) => s.fingerprint) ?? []);
    let planChanged = false;
    // Taken at once: a second click does not start a second run while the consent dialog is open
    phase = "running";
    if (!(await beforeRun())) {
      phase = "plan";
      if (finishPending) finish();
      return;
    }
    // No progress events (listen failed) is not a reason to stay "running" forever
    const unlisten = await onAddonsProgress((e) => (progress = e)).catch((e) => {
      console.error("addons: progress", e);
      return null;
    });
    try {
      for (const entry of runnable) {
        progress = null;
        try {
          if (req.kind === "install") entry.report = await installAddon(entry.id, versionName, req.version, req.source, req.switchSource, confirmed);
          else if (req.kind === "update") entry.report = await updateAddon(entry.id, versionName, confirmed);
          else entry.report = await rollbackAddon(entry.id, req.version ?? "", versionName, confirmed);
          changed = true;
        } catch (e) {
          if (addonsError(e).code === "ADDONS_ERR_PLAN_CHANGED") planChanged = true;
          entry.runError = errorText(e);
          // A step before the error may be done (a dependency): the state is read again
          changed = true;
        }
      }
    } finally {
      unlisten?.();
      phase = "done";
      if (finishPending) finish();
    }
    // The catalog changed under the dialog: the new plan is shown, the player confirms it again
    if (planChanged && !finishPending && request === req) {
      await plan(req);
      planNotice = $_("app.addons.plan.changed");
    }
  }

  /** Once per request: by the buttons, the cross or the backdrop. */
  function finish() {
    if (phase === "running") {
      finishPending = true;
      return;
    }
    if (reported) return;
    reported = true;
    const warnings = entries.flatMap((e) => e.report?.warnings ?? []);
    onFinished(changed, warnings);
  }

  function close() {
    if (phase === "running") return;
    show = false;
    finish();
  }

  function onClose() {
    finish();
  }

  function warningText(w: AddonWarning): string {
    return $_(w.id, { default: w.id });
  }

  function confirmLabel(kind: InstallRequest["kind"] | undefined): string {
    if (kind === "update") return $_("app.addons.update");
    if (kind === "rollback") return $_("app.addons.rollback");
    return $_("app.addons.install");
  }
</script>

<Modal bind:showModal={show} {onClose} maxWidth="780px">
  {#snippet header()}
    <span class="title">{$_(`app.addons.plan.title.${request?.kind ?? "install"}`)}</span>
  {/snippet}

  <div class="body">
    {#if phase === "planning"}
      <p class="muted">{$_("app.addons.plan.planning")}</p>
    {/if}
    {#if planNotice && phase === "plan"}
      <p class="notice">{planNotice}</p>
    {/if}

    {#each entries as entry (entry.id)}
      {#if entry.error}
        <p class="error"><b>{entry.id}</b>: {entry.error}</p>
      {:else if entry.plan}
        {#if entry.plan.steps.length === 0}
          <p class="muted"><b>{entry.id}</b>: {$_("app.addons.plan.nothing")}</p>
        {/if}
        {#each entry.plan.steps as step (step.id)}
          <div class="step">
            <div class="head">
              <span class="action">{$_(`app.addons.action.${step.action}`)}</span>
              <b>{step.id}</b>
              <span class="mono">{step.fromVersion && step.fromVersion !== step.version ? `${step.fromVersion} → ${step.version}` : step.version}</span>
              {#if step.dependency}
                <span class="tag">{$_("app.addons.plan.dependency")}</span>
              {/if}
              <!-- Where it comes from (11 §7.3, K10): a third-party source is named -->
              {#if step.source && step.source !== "global-war-addons"}
                <span class="tag tag-warn">{$_("app.addons.sources.from", { values: { source: step.source } })}</span>
              {/if}
              {#if step.pinned}
                <span class="tag">{$_("app.addons.pinned")}</span>
              {/if}
              {#if step.pre}
                <span class="tag tag-warn">{$_("app.addons.beta")}</span>
              {/if}
              {#if step.breaksSaves}
                <span class="tag tag-bad">{$_("app.addons.breaksSaves")}</span>
              {/if}
              <CompatTag compat={step.compat} />
            </div>
            {#if step.action !== "enable"}
              <div class="small muted">
                {$_("app.addons.plan.sizes", { values: { download: sizeText(step.downloadSize, t), unpacked: sizeText(step.unpackedSize, t) } })}
              </div>
            {/if}
            {#if step.caps.length > 0}
              <div class="small notice">{$_("app.addons.capsTitle")} {step.caps.map((c) => $_(`app.addons.caps.${c}`, { default: c })).join(", ")}</div>
            {/if}
          </div>
        {/each}
        {#each entry.plan.warnings as w}
          <p class="small notice">{warningText(w)} <span class="muted mono">{w.addon} {w.detail}</span></p>
        {/each}
      {/if}
      {#if entry.runError}
        <p class="error"><b>{entry.id}</b>: {entry.runError}</p>
      {/if}
      {#if entry.report}
        <p class="ok">
          {$_("app.addons.plan.done", { values: { list: entry.report.done.map((d) => `${d.id} ${d.version}`).join(", ") || entry.id } })}
        </p>
        {#each entry.report.warnings.filter((w) => !entry.plan?.warnings.some((p) => p.id === w.id && p.addon === w.addon)) as w}
          <p class="small notice">{warningText(w)} <span class="muted mono">{w.addon} {w.detail}</span></p>
        {/each}
      {/if}
    {/each}

    {#if phase === "plan" && runnable.length > 0}
      <p class="total">
        {$_("app.addons.plan.total", { values: { download: sizeText(totalDownload, t), unpacked: sizeText(totalUnpacked, t) } })}
      </p>
    {/if}

    {#if phase === "running"}
      <p class="small">
        {#if progress}
          {$_(`app.addons.stage.${progress.stage}`, { default: progress.stage })}: {progress.id} {progress.version}
          {#if progress.file}<span class="muted mono">{progress.file}</span>{/if}
          {#if progress.stage === "download" && progress.total > 0}
            <span class="muted">({sizeText(progress.done, t)} / {sizeText(progress.total, t)})</span>
          {/if}
        {:else}
          {$_("app.addons.plan.starting")}
        {/if}
      </p>
      <ProgressBar value={percent} />
    {/if}
  </div>

  {#snippet footer()}
    {#if phase === "plan" && runnable.length > 0}
      <UiButton size="sm" variant="primary" onclick={run}>{confirmLabel(request?.kind)}</UiButton>
    {/if}
    <UiButton size="sm" disabled={phase === "running"} onclick={close}>
      {phase === "done" ? $_("app.dlg.ok") : $_("app.addons.cancel")}
    </UiButton>
  {/snippet}
</Modal>

<style>
  .title {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--c-text);
  }
  p,
  span,
  div,
  b {
    color: var(--c-text);
  }
  p {
    margin: 0 0 8px 0;
    text-align: left;
    word-break: break-word;
  }
  .tag {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 7px;
    font-size: var(--fs-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    white-space: nowrap;
    border: 1px solid var(--c-line-2);
    color: var(--c-text-2);
    background: rgba(0, 0, 0, 0.35);
  }
  .tag-warn {
    border-color: var(--c-amber-line);
    color: var(--c-amber-hi);
    background: var(--c-amber-bg);
  }
  .tag-bad {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
    background: var(--c-red-bg);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    word-break: break-all;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .muted {
    color: var(--c-text-2);
  }
  .notice {
    color: var(--c-amber-hi);
  }
  .error {
    color: var(--c-red-hi);
  }
  .ok {
    color: var(--c-green);
  }
  .body {
    text-align: left;
    max-height: 60vh;
    overflow-y: auto;
    padding-right: 6px;
  }
  .step {
    padding: 8px 12px;
    margin-bottom: 8px;
    border-left: 2px solid var(--c-amber);
    background: var(--c-panel-2);
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .action {
    color: var(--c-text-2);
  }
  .total {
    font-weight: 600;
    margin-top: 10px;
  }
</style>
