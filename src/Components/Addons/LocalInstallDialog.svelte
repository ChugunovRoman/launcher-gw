<script lang="ts">
  // An addon not from the catalog (11 §8.7, stage K7): a .zip (unpacked into addons\<id>, marker zip), a folder
  // (copied, marker local) or a folder of development (linked by `path`: not copied, never deleted by the launcher,
  // trust local). The plan first (what it is, compatibility, warnings, the launcher's install it replaces — the player
  // confirms, the version of the catalog with the same id — offered instead), then the operation with its progress
  // (`addons-progress`), then the result. A plugin waiting for the consent is asked by the view after the dialog.
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import Modal from "../../Dialogs/Base.svelte";
  import { UiButton, ProgressBar } from "../../ui";
  import CompatTag from "./CompatTag.svelte";
  import {
    addonsError,
    installLocal,
    onAddonsProgress,
    planLocal,
    sizeText,
    type AddonWarning,
    type InstallReport,
    type LocalKind,
    type LocalPlan,
    type ProgressEvent,
  } from "../../lib/addons";

  let {
    request,
    versionName,
    beforeRun,
    onFinished,
    onCatalogInstall,
  }: {
    request: { kind: LocalKind; path: string } | null;
    versionName: string;
    /** The plugin consent of the first list; false — cancelled. */
    beforeRun: () => Promise<boolean>;
    onFinished: (changed: boolean, warnings: AddonWarning[]) => void;
    /** "Install from the catalog instead": the dialog is closed, nothing was changed. */
    onCatalogInstall: (id: string) => void;
  } = $props();

  // Shown in their own blocks of the plan
  const OWN_BLOCKS = ["app.addons.warnings.inCatalog", "app.addons.warnings.replacesInstall"];

  let show = $state(false);
  let phase = $state<"planning" | "plan" | "running" | "done">("planning");
  let plan = $state<LocalPlan | null>(null);
  let planError = $state("");
  let confirmReplace = $state(false);
  let report = $state<InstallReport | null>(null);
  let runError = $state("");
  let progress = $state<ProgressEvent | null>(null);
  let changed = false;
  let reported = false;
  // Closed (the cross, the backdrop) while running: reported when the operation ends
  let finishPending = false;
  let planSeq = 0;

  let t = (key: string) => $_(key);
  let canRun = $derived(phase === "plan" && !!plan && (!plan.replaces || confirmReplace));
  let percent = $derived(progress && progress.total > 0 ? (progress.done / progress.total) * 100 : 0);
  let planWarnings = $derived((plan?.warnings ?? []).filter((w) => !OWN_BLOCKS.includes(w.id)));
  let newWarnings = $derived((report?.warnings ?? []).filter((w) => !plan?.warnings.some((p) => p.id === w.id && p.addon === w.addon)));
  let consentNext = $derived((report?.warnings ?? []).some((w) => w.id === "app.addons.warnings.pluginNeedsConsent"));

  $effect(() => {
    const req = request;
    if (req) {
      show = true;
      changed = false;
      reported = false;
      finishPending = false;
      untrack(() => makePlan(req));
    } else {
      show = false;
    }
  });

  function errorText(e: unknown): string {
    const info = addonsError(e);
    return `${$_(info.key)} ${info.detail}`.trim();
  }

  async function makePlan(req: { kind: LocalKind; path: string }) {
    const seq = ++planSeq;
    phase = "planning";
    plan = null;
    planError = "";
    confirmReplace = false;
    report = null;
    runError = "";
    progress = null;
    try {
      const p = await planLocal(req.kind, req.path, versionName);
      if (seq === planSeq) plan = p;
    } catch (e) {
      if (seq === planSeq) planError = errorText(e);
    }
    if (seq === planSeq) phase = "plan";
  }

  async function run() {
    const req = request;
    const p = plan;
    if (!req || !p || !canRun) return;
    // Taken at once: a second click does not start a second run while the consent dialog is open
    phase = "running";
    if (!(await beforeRun())) {
      phase = "plan";
      if (finishPending) finish();
      return;
    }
    const unlisten = await onAddonsProgress((e) => (progress = e)).catch((e) => {
      console.error("addons: progress", e);
      return null;
    });
    try {
      report = await installLocal(req.kind, req.path, !!p.replaces && confirmReplace, p.id, versionName);
      changed = true;
    } catch (e) {
      runError = errorText(e);
      // The list may be written already (the first list): the state is read again
      changed = true;
    } finally {
      unlisten?.();
      phase = "done";
      if (finishPending) finish();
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
    onFinished(changed, report?.warnings ?? []);
  }

  function close() {
    if (phase === "running") return;
    show = false;
    finish();
  }

  function fromCatalog() {
    if (!plan || phase !== "plan") return;
    const id = plan.id;
    reported = true;
    show = false;
    onCatalogInstall(id);
  }

  function warningText(w: AddonWarning): string {
    return $_(w.id, { default: w.id });
  }
</script>

<Modal bind:showModal={show} onClose={finish} maxWidth="780px">
  {#snippet header()}
    <span class="title">{$_(`app.addons.local.title.${request?.kind ?? "zip"}`)}</span>
  {/snippet}

  <div class="body">
    <p class="muted small mono">{request?.path ?? ""}</p>
    {#if phase === "planning"}
      <p class="muted">{$_("app.addons.local.reading")}</p>
    {/if}
    {#if planError}
      <p class="error">{planError}</p>
    {/if}

    {#if plan}
      <div class="meta">
        <span class="key">{$_("app.addons.local.id")}</span><span class="mono">{plan.id}</span>
        <span class="key">{$_("app.addons.local.version")}</span><span class="mono">{plan.version || "?"}</span>
        <span class="key">{$_("app.addons.local.type")}</span>
        <span>{plan.typeName ? $_(`app.addons.types.${plan.typeName}`, { default: plan.typeName }) : "?"}</span>
        <span class="key">{$_("app.addons.local.how")}</span><span>{$_(`app.addons.local.kind.${plan.kind}`)}</span>
        {#if plan.kind === "zip"}
          <span class="key">{$_("app.addons.local.root")}</span>
          <span class="mono">{plan.root || $_("app.addons.local.rootTop")}</span>
        {/if}
        <span class="key">{$_("app.addons.local.files")}</span>
        <span>{$_("app.addons.local.filesValue", { values: { count: plan.files, size: sizeText(plan.unpackedSize, t) } })}</span>
        <span class="key">{$_("app.addons.local.compat")}</span>
        <span><CompatTag compat={plan.compat} /></span>
        {#if plan.hasPlugin}
          <span class="key">{$_("app.addons.local.plugin")}</span><span class="notice">{$_("app.addons.local.pluginValue")}</span>
        {/if}
      </div>

      {#if plan.kind === "link"}
        <p class="small muted">{request?.kind === "link" ? $_("app.addons.local.linkHint") : $_("app.addons.local.insideAddons")}</p>
      {:else}
        <p class="small muted">{$_("app.addons.local.copyHint")}</p>
      {/if}

      {#each planWarnings as w}
        <p class="small notice">{warningText(w)} <span class="muted mono">{w.detail}</span></p>
      {/each}

      {#if plan.catalogVersion}
        <div class="block">
          <p class="small">{$_("app.addons.local.inCatalog", { values: { version: plan.catalogVersion } })}</p>
          {#if phase === "plan"}
            <UiButton size="sm" onclick={fromCatalog}>{$_("app.addons.local.installFromCatalog")}</UiButton>
          {/if}
        </div>
      {/if}

      {#if plan.replaces}
        <div class="block block-warn">
          <p class="small">
            {$_(plan.kind === "link" ? "app.addons.local.replacesLink" : "app.addons.local.replaces", {
              values: {
                id: plan.id,
                version: plan.replaces.version ?? "?",
                source: $_(`app.addons.source.${plan.replaces.source}`, { default: plan.replaces.source }),
              },
            })}
          </p>
          <label class="check ui-check">
            <input type="checkbox" bind:checked={confirmReplace} disabled={phase !== "plan"} />
            {$_("app.addons.local.confirmReplace")}
          </label>
        </div>
      {/if}
    {/if}

    {#if phase === "running"}
      <p class="small">
        {#if progress}
          {$_(`app.addons.stage.${progress.stage}`, { default: progress.stage })}: {progress.id} {progress.version}
          {#if progress.file}<span class="muted mono">{progress.file}</span>{/if}
        {:else}
          {$_("app.addons.plan.starting")}
        {/if}
      </p>
      <ProgressBar value={percent} />
    {/if}

    {#if runError}
      <p class="error">{runError}</p>
    {/if}
    {#if report}
      <p class="ok">
        {$_("app.addons.plan.done", { values: { list: report.done.map((d) => `${d.id} ${d.version}`).join(", ") || plan?.id || "" } })}
      </p>
      {#each newWarnings as w}
        <p class="small notice">{warningText(w)} <span class="muted mono">{w.addon} {w.detail}</span></p>
      {/each}
      {#if consentNext}
        <p class="small">{$_("app.addons.local.consentNext")}</p>
      {/if}
    {/if}
  </div>

  {#snippet footer()}
    {#if phase === "plan" && plan}
      <UiButton size="sm" variant="primary" disabled={!canRun} onclick={run}>
        {plan.kind === "link" ? $_("app.addons.local.connect") : $_("app.addons.install")}
      </UiButton>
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
  label {
    color: var(--c-text);
  }
  p {
    margin: 0 0 8px 0;
    text-align: left;
    word-break: break-word;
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
  .meta {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 14px;
    font-size: var(--fs-md);
    margin-bottom: 10px;
  }
  .key {
    color: var(--c-text-3);
  }
  .block {
    padding: 8px 12px;
    margin-bottom: 8px;
    border-left: 2px solid var(--c-blue);
    background: var(--c-panel-2);
  }
  .block-warn {
    border-left-color: var(--c-amber);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }
</style>
