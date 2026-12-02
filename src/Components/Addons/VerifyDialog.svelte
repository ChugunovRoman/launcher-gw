<script lang="ts">
  // "Verify files" (11 §8.2, stage K7): the files of the addons the launcher installed against their package — byte by
  // byte with the archive of the cache (full), else present and of the same size (quick: the archive is missing or
  // was damaged) — and the delta of the merge written again from the catalog. Damaged ones of the catalog are
  // installed again ("Reinstall", the same version, with its progress); a zip or a copied folder — the player installs
  // the file again.
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import Modal from "../../Dialogs/Base.svelte";
  import { UiButton, ProgressBar } from "../../ui";
  import {
    addonsError,
    onAddonsProgress,
    reinstallAddon,
    sizeText,
    verifyAddons,
    type AddonWarning,
    type ProgressEvent,
    type VerifyReport,
  } from "../../lib/addons";

  let {
    request,
    versionName,
    beforeRun,
    onFinished,
  }: {
    /** `ids` — these addons, none — every addon the launcher installed. */
    request: { ids?: string[] } | null;
    versionName: string;
    /** The plugin consent of the first list; false — cancelled. */
    beforeRun: () => Promise<boolean>;
    onFinished: (changed: boolean, warnings: AddonWarning[]) => void;
  } = $props();

  /** Longer lists start folded. */
  const OPEN_LIST = 8;

  type Entry = { report: VerifyReport; reinstalled: string; reinstallError: string; warnings: AddonWarning[] };

  let show = $state(false);
  let checking = $state(false);
  let error = $state("");
  let entries = $state<Entry[]>([]);
  let running = $state<string | null>(null);
  let progress = $state<ProgressEvent | null>(null);
  let changed = false;
  let reported = false;
  let finishPending = false;
  let seq = 0;

  let t = (key: string) => $_(key);
  let percent = $derived(progress && progress.total > 0 ? (progress.done / progress.total) * 100 : 0);
  let busy = $derived(checking || running !== null);

  $effect(() => {
    const req = request;
    if (req) {
      show = true;
      changed = false;
      reported = false;
      finishPending = false;
      untrack(() => check(req.ids));
    } else {
      show = false;
    }
  });

  function errorText(e: unknown): string {
    const info = addonsError(e);
    return `${$_(info.key)} ${info.detail}`.trim();
  }

  async function check(ids?: string[]) {
    const mySeq = ++seq;
    checking = true;
    error = "";
    entries = [];
    try {
      const reports = await verifyAddons(ids, versionName);
      if (mySeq === seq) entries = reports.map((report) => ({ report, reinstalled: "", reinstallError: "", warnings: report.delta?.warnings ?? [] }));
    } catch (e) {
      if (mySeq === seq) error = errorText(e);
    } finally {
      if (mySeq === seq) checking = false;
      // The delta of the merge may have been written again
      changed = true;
      if (finishPending) finish();
    }
  }

  function damaged(r: VerifyReport): boolean {
    return r.missing.length > 0 || r.modified.length > 0;
  }

  async function reinstall(entry: Entry) {
    if (busy) return;
    const id = entry.report.id;
    running = id;
    progress = null;
    entry.reinstallError = "";
    if (!(await beforeRun())) {
      running = null;
      if (finishPending) finish();
      return;
    }
    const unlisten = await onAddonsProgress((e) => (progress = e)).catch((e) => {
      console.error("addons: progress", e);
      return null;
    });
    try {
      const report = await reinstallAddon(id, versionName);
      changed = true;
      entry.reinstalled = report.done.map((d) => `${d.id} ${d.version}`).join(", ") || id;
      entry.warnings = [...entry.warnings, ...report.warnings];
      // The files once more: what the repair left
      const again = await verifyAddons([id], versionName);
      if (again[0]) entry.report = again[0];
    } catch (e) {
      changed = true;
      entry.reinstallError = errorText(e);
    } finally {
      unlisten?.();
      running = null;
      if (finishPending) finish();
    }
  }

  /** Once per request: by the button, the cross or the backdrop. */
  function finish() {
    if (busy) {
      finishPending = true;
      return;
    }
    if (reported) return;
    reported = true;
    onFinished(changed, entries.flatMap((e) => e.warnings));
  }

  function close() {
    if (busy) return;
    show = false;
    finish();
  }

  function warningText(w: AddonWarning): string {
    return $_(w.id, { default: w.id });
  }
</script>

<Modal bind:showModal={show} onClose={finish} maxWidth="820px">
  {#snippet header()}
    <span class="title">{$_("app.addons.verify.title")}</span>
  {/snippet}

  <div class="body">
    {#if checking}
      <p class="muted">{$_("app.addons.verify.checking")}</p>
    {/if}
    {#if error}
      <p class="error">{error}</p>
    {/if}
    {#if !checking && !error && entries.length === 0}
      <p class="muted">{$_("app.addons.verify.nothing")}</p>
    {/if}

    {#each entries as entry (entry.report.id)}
      {@const r = entry.report}
      <div class="entry" class:entry-bad={damaged(r)} class:entry-ok={!damaged(r) && r.mode !== "none"}>
        <div class="head">
          <b>{r.id}</b>
          <span class="mono">{r.version ?? ""}</span>
          {#if r.source}
            <span class="tag tag-muted">{$_(`app.addons.source.${r.source}`, { default: r.source })}</span>
          {/if}
          <span class="tag" class:tag-muted={r.mode !== "full"}>{$_(`app.addons.verify.mode.${r.mode}`, { default: r.mode })}</span>
          <span class="spacer"></span>
          {#if damaged(r) && r.canReinstall && !entry.reinstalled}
            <UiButton size="sm" variant="primary" disabled={busy} onclick={() => reinstall(entry)}>{$_("app.addons.verify.reinstall")}</UiButton>
          {/if}
        </div>

        {#if r.mode === "none"}
          <p class="small muted">{$_("app.addons.verify.noneHint")}</p>
        {:else if damaged(r)}
          <p class="small error">{$_("app.addons.verify.damaged", { values: { missing: r.missing.length, modified: r.modified.length, checked: r.checked } })}</p>
        {:else}
          <p class="small ok">{$_("app.addons.verify.ok", { values: { checked: r.checked } })}</p>
        {/if}
        {#if r.archiveDamaged}
          <p class="small notice">{$_("app.addons.verify.archiveDamaged")}</p>
        {:else if r.archiveMissing}
          <p class="small muted">{$_("app.addons.verify.archiveMissing")}</p>
        {/if}

        {#if r.missing.length > 0}
          <details open={r.missing.length <= OPEN_LIST}>
            <summary class="small">{$_("app.addons.verify.missing", { values: { count: r.missing.length } })}</summary>
            <ul class="files">{#each r.missing as f}<li class="mono">{f}</li>{/each}</ul>
          </details>
        {/if}
        {#if r.modified.length > 0}
          <details open={r.modified.length <= OPEN_LIST}>
            <summary class="small">{$_("app.addons.verify.modified", { values: { count: r.modified.length } })}</summary>
            <ul class="files">{#each r.modified as f}<li class="mono">{f}</li>{/each}</ul>
          </details>
        {/if}
        {#if r.extra.length > 0}
          <details open={r.extra.length <= OPEN_LIST}>
            <summary class="small">{$_("app.addons.verify.extra", { values: { count: r.extra.length } })}</summary>
            <ul class="files">{#each r.extra as f}<li class="mono">{f}</li>{/each}</ul>
          </details>
        {/if}

        {#if r.delta}
          {#if r.delta.written}
            <p class="small">{$_("app.addons.verify.deltaWritten")}</p>
          {/if}
          {#if r.delta.removed}
            <p class="small">{$_("app.addons.verify.deltaRemoved")}</p>
          {/if}
          {#if r.delta.skipped}
            <p class="small muted">{$_("app.addons.verify.deltaSkipped")}</p>
          {/if}
        {/if}
        {#each entry.warnings as w}
          <p class="small notice">{warningText(w)} <span class="muted mono">{w.detail}</span></p>
        {/each}

        {#if damaged(r) && r.canReinstall && !entry.reinstalled && r.extra.length > 0}
          <!-- The reinstall swaps the whole folder: the files of the player in it go with the old one -->
          <p class="small notice">{$_("app.addons.verify.reinstallDropsExtra", { values: { count: r.extra.length } })}</p>
        {/if}
        {#if damaged(r) && !r.canReinstall && !entry.reinstalled}
          {#if r.source === "zip" || r.source === "local"}
            <p class="small">{$_("app.addons.verify.installAgain")}</p>
          {:else if r.source === "index"}
            <p class="small muted">{$_("app.addons.verify.cannotReinstall")}</p>
          {/if}
        {/if}

        {#if running === r.id}
          <p class="small">
            {#if progress}
              {$_(`app.addons.stage.${progress.stage}`, { default: progress.stage })}
              {#if progress.stage === "download" && progress.total > 0}
                <span class="muted">({sizeText(progress.done, t)} / {sizeText(progress.total, t)})</span>
              {/if}
            {:else}
              {$_("app.addons.plan.starting")}
            {/if}
          </p>
          <ProgressBar value={percent} />
        {/if}
        {#if entry.reinstalled}
          <p class="small ok">{$_("app.addons.verify.reinstalled", { values: { list: entry.reinstalled } })}</p>
        {/if}
        {#if entry.reinstallError}
          <p class="small error">{entry.reinstallError}</p>
        {/if}
      </div>
    {/each}
  </div>

  {#snippet footer()}
    <UiButton size="sm" disabled={busy} onclick={() => request && check(request.ids)}>{$_("app.addons.verify.again")}</UiButton>
    <UiButton size="sm" disabled={busy} onclick={close}>{$_("app.addons.close")}</UiButton>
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
  b,
  li,
  summary {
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
  .tag-muted {
    color: var(--c-text-3);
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
  .spacer {
    flex: 1;
  }
  .body {
    text-align: left;
    max-height: 62vh;
    overflow-y: auto;
    padding-right: 6px;
  }
  p {
    margin: 4px 0;
  }
  .entry {
    padding: 8px 12px;
    margin-bottom: 10px;
    border-left: 2px solid var(--c-line-2);
    background: var(--c-panel-2);
  }
  .entry-ok {
    border-left-color: var(--c-green);
  }
  .entry-bad {
    border-left-color: var(--c-red);
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  summary {
    cursor: pointer;
    margin-top: 4px;
  }
  .files {
    margin: 4px 0;
    padding-left: 1.2rem;
    max-height: 22vh;
    overflow-y: auto;
    word-break: break-all;
  }
</style>
