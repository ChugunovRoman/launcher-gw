<script lang="ts">
  // "Publish" tab (plan §8.6, F6, F8; frames 12–13): the author mode laid out as steps — Check -> Version and notes ->
  // Packing -> Send the card (commit + push of addon.ltx / catalog, so the tag matches the package) -> Release plan ->
  // Upload -> Result (the catalog status of the release). Reuses lib/addonAuthor.ts (author_check / author_pack /
  // author_plan / author_publish, the backend operation and its progress) and its shared views (PlanBox, ReportBox);
  // the release is created with target_commitish = the commit of "Send the card".
  // A packing or a publication runs in the backend: leaving the tab does not stop it; the tab, opened again, shows the
  // operation of this folder (another addon's operation blocks the buttons).
  import { onDestroy, onMount, untrack } from "svelte";
  import { _, locale } from "svelte-i18n";
  import { Check, X, LoaderCircle, Package, Send, ListChecks, Upload, ExternalLink, FolderOpen, RefreshCw } from "lucide-svelte";
  import { UiButton, Alert, ProgressBar, Toggle } from "../../ui";
  import { Segmented } from "../../ui/settings";
  import ConfirmBox from "../Dev/ConfirmBox.svelte";
  import PlanBox from "../AddonAuthor/PlanBox.svelte";
  import ReportBox from "../AddonAuthor/ReportBox.svelte";
  import MdEditor from "./MdEditor.svelte";
  import StatusChip from "./StatusChip.svelte";
  import {
    authorCancel,
    authorDismissOperation,
    authorGetOperation,
    authorPack,
    authorPlan,
    authorPublish,
    authorError,
    formatBytes,
    onAuthorOperation,
    onAuthorProgress,
    type AuthorOperation,
    type AuthorProgress,
    type Compression,
    type FolderCheck,
    type PackResult,
    type PlanView,
    type PublishReport,
    type PublishRequest,
  } from "../../lib/addonAuthor";
  import {
    envCheck,
    loadRemote,
    refreshWorkshop,
    remoteOf,
    remoteStates,
    workshopBumpVersion,
    workshopGitCommitPush,
    workshopGitLog,
    releaseChip,
    samePath,
    shortHash,
    shortDate,
    openFolder,
    openLink,
    errorText,
    type Manifest,
    type WorkshopAddon,
  } from "../../lib/workshop";

  let {
    addon,
    manifest,
    check,
    onchecked,
    checkBusy = false,
    onrecheck,
    ontab,
    onmanifest,
  }: {
    addon: WorkshopAddon;
    manifest: Manifest | null;
    check: FolderCheck | null;
    onchecked: (result: FolderCheck) => void;
    checkBusy?: boolean;
    onrecheck: () => void;
    ontab: (tab: string) => void;
    onmanifest: (m: Manifest) => void;
  } = $props();

  let notes = $state("");
  let prerelease = $state(false);
  let breaksSaves = $state(false);
  let allowChange = $state(false);
  let compression = $state<Compression>("deflate");
  let versionOk = $state(false);
  let packed = $state<PackResult | null>(null);
  let packedManifest = $state<string | undefined>();
  let cardCommit = $state("");
  let plan = $state<PlanView | null>(null);
  let plannedRequest: PublishRequest | null = null;
  let report = $state<PublishReport | null>(null);
  let busy = $state<"" | "pack" | "push" | "plan" | "publish" | "bump" | "status">("");
  let progress = $state<AuthorProgress | null>(null);
  let cancelling = $state(false);
  let error = $state("");
  let otherOp = $state<AuthorOperation | null>(null);
  let watching = $state<AuthorOperation | null>(null);
  let confirmChange = $state(false);
  let opId: number | null = null;
  let revision = 0;

  let env = $derived($envCheck);
  let remote = $derived(remoteOf($remoteStates, addon));
  let version = $derived(check?.manifest?.version ?? manifest?.version ?? addon.version ?? "");
  let commitMsg = $derived(`Release v${version}`);
  let published = $derived(!!remote?.releases?.some((r) => r.version === version));
  let warnings = $derived(check?.findings.filter((f) => f.level === "warning").length ?? 0);
  let lang = $derived($locale ?? "ru");
  let mine = (op: AuthorOperation) => !!op.folder && samePath(op.folder) === samePath(addon.path);

  // The backend remembers the last operation even when the page is closed. A new check can arrive after it.
  $effect(() => {
    if (!check) return;
    if ((packed && (packed.version !== version || packedManifest !== check.manifestSha256)) || (report && report.tag !== check.tag)) {
      untrack(() => filesChanged(true));
    }
  });

  // The current step: the first one not done (1-based, 7 = result)
  let step = $derived.by(() => {
    if (report) return 7;
    if (busy === "publish") return 6;
    if (!check || check.errors > 0) return 1;
    if (!versionOk) return 2;
    if (!packed || packed.version !== version) return 3;
    if (!cardCommit) return 4;
    if (!plan) return 5;
    return 5;
  });
  let percent = $derived(progress && progress.total > 0 ? (progress.done / progress.total) * 100 : null);

  let offProgress: (() => void) | null = null;
  let offOperation: (() => void) | null = null;
  let destroyed = false;

  onMount(async () => {
    if (addon.repo) void loadRemote(addon).catch(() => null);
    const a = await onAuthorProgress((p) => (progress = p));
    const b = await onAuthorOperation(onOperation);
    if (destroyed) {
      a();
      b();
      return;
    }
    offProgress = a;
    offOperation = b;
    try {
      const op = await authorGetOperation();
      if (op && !destroyed && !revision) applyOperation(op);
    } catch (e) {
      error = errorText($_, e);
    }
  });
  onDestroy(() => {
    destroyed = true;
    offProgress?.();
    offOperation?.();
  });

  function applyOperation(op: AuthorOperation) {
    if (!mine(op)) {
      if (op.running) otherOp = op;
      return;
    }
    opId = op.id;
    if (op.running) {
      watching = op;
      busy = op.kind;
      progress = op.progress;
      cancelling = op.cancelRequested;
      if (op.kind === "publish") versionOk = true;
      return;
    }
    endOperation(op);
  }

  function endOperation(op: AuthorOperation) {
    const wasRunning = !!watching;
    watching = null;
    busy = "";
    progress = null;
    cancelling = false;
    opId = op.id;
    if (revision) {
      invalidateFrom(3);
      return;
    }
    if (op.kind === "pack" && op.packView) {
      // Keep the fresh page check for a restored pack, even if packing finished while we watched it.
      if (wasRunning && !op.packView.pack) onchecked(op.packView.check);
      packed = op.packView.pack;
      packedManifest = op.packView.check.manifestSha256;
      versionOk = !!packed;
    } else if (op.report) {
      report = op.report;
      versionOk = true;
    }
    if (op.error) error = authorText(op.error);
  }

  function onOperation(op: AuthorOperation | null) {
    if (!op || destroyed) return;
    if (!mine(op)) {
      otherOp = op.running ? op : null;
      return;
    }
    opId = op.id;
    if (!op.running && watching?.id === op.id) endOperation(op);
  }

  function authorText(e: unknown): string {
    const info = authorError(e);
    if (info.key === "app.addonAuthor.errors.unknown") return errorText($_, e);
    return info.detail ? `${$_(info.key)} ${info.detail}` : $_(info.key);
  }

  function finalNotes(): string {
    const body = notes.trim();
    if (!breaksSaves || /^breaks-saves\b/m.test(body.split("\n")[0] ?? "")) return body;
    return body ? `breaks-saves\n${body}` : "breaks-saves";
  }

  function request(): PublishRequest {
    return {
      repo: addon.repo ?? "",
      packSha256: packed?.assets.map((a) => a.sha256),
      useLauncherToken: false,
      options: { keepDraft: false, prerelease, notes: finalNotes(), allowChangePublished: allowChange, targetCommitish: cardCommit || null },
    };
  }

  /** Called by the page after saves and pulls, including while a previous step is still awaiting its response. */
  export function filesChanged(manifestChanged: boolean) {
    if (manifestChanged) {
      versionOk = false;
      report = null;
    }
    invalidateFrom(manifestChanged ? 3 : 4);
  }

  function invalidateFrom(n: number) {
    revision++;
    if (n <= 3) packed = null;
    if (n <= 4) cardCommit = "";
    plan = null;
    plannedRequest = null;
    confirmChange = false;
    allowChange = false;
    if (opId !== null) {
      authorDismissOperation(opId).catch(() => null);
      opId = null;
    }
  }

  async function bump(part: "patch" | "minor" | "major") {
    busy = "bump";
    error = "";
    try {
      onmanifest(await workshopBumpVersion(addon.path, part));
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busy = "";
    }
  }

  async function runPack() {
    if (busy || otherOp) return;
    busy = "pack";
    error = "";
    progress = null;
    invalidateFrom(3);
    report = null;
    const started = revision;
    try {
      const view = await authorPack(addon.path, "", addon.repo ?? "", compression, "");
      if (started !== revision) return;
      onchecked(view.check);
      packed = view.pack;
      packedManifest = view.check.manifestSha256;
    } catch (e) {
      error = authorText(e);
    } finally {
      busy = "";
      progress = null;
      cancelling = false;
    }
  }

  /** Opens the folder of the packed archives; a failure is shown, not swallowed (the folder may be gone). */
  function openArchives() {
    if (!packed) return;
    openFolder(packed.outDir).catch((e) => (error = errorText($_, e)));
  }

  async function pushCard() {
    if (busy || !packed || packed.version !== version) return;
    const started = revision;
    busy = "push";
    error = "";
    try {
      await workshopGitCommitPush(addon.path, commitMsg.trim() || `Release v${version}`);
      const head = await workshopGitLog(addon.path, 1);
      if (started !== revision) return;
      if (!head[0]) throw "WORKSHOP_ERR_GIT: no commit";
      if (!head[0].pushed) throw "WORKSHOP_ERR_NOT_PUSHED";
      cardCommit = head[0].hash;
      plan = null;
      void refreshWorkshop().catch(() => null);
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busy = "";
    }
  }

  async function runPlan() {
    if (busy || !packed || !addon.repo || !cardCommit) return;
    const started = revision;
    busy = "plan";
    error = "";
    try {
      const req = request();
      const result = await authorPlan(req);
      if (started !== revision) return;
      plan = result;
      plannedRequest = req;
    } catch (e) {
      if (started === revision) planError(e);
    } finally {
      busy = "";
    }
  }

  function planError(e: unknown): boolean {
    error = authorText(e);
    if (!["AUTHOR_ERR_MANIFEST_CHANGED", "AUTHOR_ERR_NOT_PACKED", "AUTHOR_ERR_LOCAL_CHANGED"].includes(String(e).split(":")[0])) return false;
    filesChanged(true);
    onrecheck();
    return true;
  }

  function startPublish() {
    if (!plan || plan.plan.blocked || plan.plan.upToDate) return;
    const changesPublished = plan.plan.release === "published" && plan.plan.steps.some((s) => s.action !== "skip");
    if (changesPublished) confirmChange = true;
    else void publish();
  }

  async function publish() {
    confirmChange = false;
    if (busy || !plan || !plannedRequest || !packed || !cardCommit) return;
    const started = revision;
    const req: PublishRequest = { ...plannedRequest, options: { ...plannedRequest.options, notes: finalNotes(), prerelease } };
    busy = "publish";
    error = "";
    progress = null;
    cancelling = false;
    try {
      const result = await authorPublish(req);
      void loadRemote(addon, true).catch(() => null);
      if (started !== revision) return;
      report = result;
      plan = null;
      plannedRequest = null;
    } catch (e) {
      if (started !== revision || planError(e)) return;
      try {
        const result = await authorPlan(req);
        if (started === revision) plan = result;
      } catch {
        plan = null;
      }
    } finally {
      busy = "";
      progress = null;
      cancelling = false;
    }
  }

  function cancel() {
    cancelling = true;
    authorCancel().catch((e) => (error = authorText(e)));
  }

  async function refreshStatus() {
    busy = "status";
    try {
      await loadRemote(addon, true);
    } finally {
      busy = "";
    }
  }

  function startOver() {
    report = null;
    versionOk = false;
    invalidateFrom(3);
  }

  function stageText(p: AuthorProgress): string {
    return $_(`app.addonAuthor.stage.${p.stage}`, { default: p.stage });
  }

  let thisRelease = $derived(remote?.releases?.find((r) => report && `v${r.version}` === report.tag) ?? null);
  let totalSize = $derived(packed ? packed.assets.reduce((s, a) => s + a.size, 0) : 0);
  const titles = ["check", "version", "pack", "card", "plan", "upload", "result"];
</script>

{#if confirmChange && plan}
  <ConfirmBox
    title={$_("app.addonAuthor.publish.confirmChangeTitle")}
    text={$_("app.addonAuthor.publish.confirmChange", { values: { tag: plan.plan.tag } })}
    confirmLabel={$_("app.addonAuthor.publish.publish")}
    danger
    onconfirm={publish}
    oncancel={() => (confirmChange = false)} />
{/if}

<div class="row">
  <h3 class="ui-caption">{$_("ui.workshop.publish.title")}</h3>
  <span class="ui-dim small">{addon.repo ?? $_("ui.workshop.publish.noRepoShort")}</span>
</div>

{#if busy === "pack" || busy === "publish"}
  <div class="pubbar">
    <span class="st-ic run"><span class="spin"><LoaderCircle size={13} /></span></span>
    <div class="tx">
      <b>{$_("ui.workshop.publish.barStep", { values: { n: busy === "pack" ? 3 : 6, total: 7 } })}{progress ? ` · ${stageText(progress)}` : ""}{percent !== null ? ` ${Math.round(percent)}%` : ""}</b>
      <span class="ui-muted small">{progress?.asset ?? ""} · {$_("ui.workshop.publish.canLeave")}</span>
    </div>
    <div class="pbw"><ProgressBar value={percent} /></div>
    <UiButton size="sm" variant="outline-danger" disabled={cancelling} onclick={cancel}>{cancelling ? $_("app.addonAuthor.cancelling") : $_("app.addonAuthor.cancel")}</UiButton>
  </div>
{/if}

{#if otherOp}
  <Alert tone="warn" text={$_("ui.workshop.publish.otherOp", { values: { addon: otherOp.addon || otherOp.folder } })} />
{/if}
{#if !addon.repo}
  <Alert tone="warn" title={$_("ui.workshop.publish.noRepoTitle")} text={$_("ui.workshop.publish.noRepoText")}>
    {#snippet actions()}<UiButton size="sm" onclick={() => ontab("repo")}>{$_("ui.workshop.publish.toRepo")}</UiButton>{/snippet}
  </Alert>
{:else if !env?.can_publish}
  <Alert tone="warn" title={$_("ui.workshop.publish.cannotTitle")} text={$_("ui.workshop.publish.cannotText")} />
{/if}
{#if error}
  <Alert tone="error" text={error} onclose={() => (error = "")} />
{/if}

<div class="stepper">
  {#each titles as t, i (t)}
    {@const n = i + 1}
    {@const state = n < step ? "done" : n === step ? (n === 7 ? "ok" : "cur") : "todo"}
    <div class="pstep {state}">
      <span class="node">{#if state === "done" || state === "ok"}<Check size={14} strokeWidth={2.2} />{:else}{n}{/if}</span>
      <div>
        <div class="ph">
          <h4>{$_(`ui.workshop.publish.steps.${t}`)}</h4>
          <span class="sum">
            {#if t === "check"}
              {#if check}{$_("ui.workshop.overview.checkText", { values: { errors: check.errors, warnings } })} · {$_("ui.workshop.publish.filesN", { values: { n: check.fileCount } })}{:else}{$_("ui.workshop.overview.notChecked")}{/if}
            {:else if t === "version"}
              v{version}{prerelease ? ` · ${$_("ui.workshop.publish.beta")}` : ""}{breaksSaves ? " · breaks-saves" : ""}
            {:else if t === "pack" && packed}
              {$_("ui.workshop.publish.packSum", { values: { n: packed.assets.length, size: formatBytes(totalSize) } })}
            {:else if t === "card" && cardCommit}
              {$_("ui.workshop.publish.cardSum", { values: { hash: shortHash(cardCommit) } })}
            {:else if t === "plan" && plan}
              {$_("ui.workshop.publish.planSum", { values: { size: formatBytes(plan.plan.uploadBytes) } })}
            {:else if t === "upload" && report}
              {$_("ui.workshop.publish.uploadSum", { values: { n: report.uploaded.length + report.replaced.length } })}
            {:else if n > step}
              {$_("ui.workshop.publish.later")}
            {/if}
          </span>
          {#if t === "version" && state === "done" && busy === ""}
            <button class="ui-link xs edit" onclick={() => { versionOk = false; invalidateFrom(3); }}>{$_("ui.workshop.publish.edit")}</button>
          {/if}
        </div>

        {#if n === step || (t === "check" && step === 1)}
          <div class="pb">
            {#if t === "check"}
              {#if !check}
                <div class="row"><UiButton variant="primary" icon={ListChecks} loading={checkBusy} onclick={onrecheck}>{$_("ui.workshop.check.run")}</UiButton></div>
              {:else}
                <p class="small error">{$_("app.addonAuthor.findings.errors", { values: { count: check.errors } })}</p>
                <div class="row">
                  <UiButton variant="primary" onclick={() => ontab("check")}>{$_("ui.workshop.publish.openCheck")}</UiButton>
                  <UiButton icon={RefreshCw} loading={checkBusy} onclick={onrecheck}>{$_("ui.workshop.check.again")}</UiButton>
                </div>
              {/if}
            {:else if t === "version"}
              {#if published}
                <Alert tone="warn" compact title={$_("ui.workshop.publish.alreadyTitle", { values: { version } })} text={$_("ui.workshop.publish.alreadyText")}>
                  {#snippet actions()}
                    {#each ["patch", "minor", "major"] as const as p (p)}
                      <UiButton size="sm" loading={busy === "bump"} onclick={() => bump(p)}>+{p}</UiButton>
                    {/each}
                  {/snippet}
                </Alert>
              {/if}
              <div class="vgrid">
                <div class="stack tight">
                  <div class="field">
                    <label for="ws-pub-version">{$_("ui.workshop.manifest.version")}</label>
                    <input id="ws-pub-version" class="ui-input ui-mono" value={version} disabled />
                    <span class="hint">{$_("ui.workshop.publish.versionHint", { values: { tag: `v${version}` } })}</span>
                  </div>
                  <Toggle bind:checked={prerelease} label={$_("ui.workshop.publish.prerelease")} />
                  <label class="ui-check small"><input type="checkbox" bind:checked={breaksSaves} />{$_("ui.workshop.publish.breaksSaves")}</label>
                  <span class="hint xs ui-dim">{$_("ui.workshop.publish.breaksSavesHint")}</span>
                </div>
                <MdEditor bind:value={notes} title={$_("ui.workshop.publish.notes")} file={$_("ui.workshop.publish.notesFile")} placeholder={$_("app.addonAuthor.publish.notesPlaceholder")} rows={7} />
              </div>
              <div class="row">
                <span class="ui-dim small">{$_("app.addonAuthor.publish.notesHint")}</span>
                <span class="sp"></span>
                <UiButton variant="primary" disabled={!version} onclick={() => (versionOk = true)}>{$_("ui.workshop.publish.next")}</UiButton>
              </div>
            {:else if t === "pack"}
              <div class="row">
                <span class="small ui-muted">{$_("app.addonAuthor.pack.compression")}</span>
                <Segmented
                  options={[
                    { value: "deflate", label: "deflate" },
                    { value: "zstd", label: "zstd" },
                    { value: "stored", label: $_("app.addonAuthor.pack.stored") },
                  ]}
                  bind:value={compression}
                  disabled={!!busy} />
                <span class="ui-dim xs">{$_("ui.workshop.publish.compressionHint")}</span>
              </div>
              {#if busy === "pack" && progress}
                <ProgressBar value={percent} />
              {/if}
              <div class="row">
                <UiButton variant="primary" icon={Package} loading={busy === "pack"} disabled={!!busy || !!otherOp} onclick={runPack}>{$_("app.addonAuthor.pack.pack")}</UiButton>
              </div>
            {:else if t === "card"}
              {#if packed}
                <div class="assets">
                  {#each packed.assets as a (a.name)}
                    <div class="row small"><span class="ui-mono">{a.name}</span><span class="ui-muted">{formatBytes(a.size)} · {$_("app.addonAuthor.pack.filesCount", { values: { count: a.files } })} · sha256 {a.sha256.slice(0, 12)}…</span></div>
                  {/each}
                  <div class="outdir">
                    <span class="ui-dim small">{$_("app.addonAuthor.pack.archivesIn")}</span>
                    <span class="ui-mono path" title={packed.outDir}>{packed.outDir}</span>
                    <button class="ui-link small" onclick={openArchives}><FolderOpen size={12} /> {$_("app.addonAuthor.pack.openFolder")}</button>
                  </div>
                </div>
              {/if}
              <p class="small ui-muted">{$_("ui.workshop.publish.cardText", { values: { tag: `v${version}` } })}</p>
              <div class="field">
                <label for="ws-pub-msg">{$_("ui.workshop.repo.message")}</label>
                <input id="ws-pub-msg" class="ui-input" bind:value={commitMsg} />
              </div>
              <div class="row">
                <UiButton variant="primary" icon={Send} loading={busy === "push"} disabled={!addon.repo || !!busy || !env?.can_publish} onclick={pushCard}>{$_("ui.workshop.publish.sendCard")}</UiButton>
              </div>
            {:else if t === "plan"}
              {#if cardCommit}
                <p class="small ui-muted">{$_("ui.workshop.publish.tagOn", { values: { tag: `v${version}`, hash: shortHash(cardCommit) } })}</p>
              {/if}
              {#if plan}
                <PlanBox {plan} {prerelease} onopen={openLink} />
                <label class="ui-check small warn-tx"><input type="checkbox" bind:checked={allowChange} onchange={() => (plan = null)} />{$_("app.addonAuthor.publish.allowChange")}</label>
              {/if}
              <div class="row">
                <UiButton icon={ListChecks} loading={busy === "plan"} disabled={!!busy || !packed} onclick={runPlan}>{plan ? $_("ui.workshop.publish.replan") : $_("app.addonAuthor.publish.plan")}</UiButton>
                <UiButton variant="primary" icon={Upload} disabled={!!busy || !plan || !!plan.plan.blocked || plan.plan.upToDate || !!otherOp} onclick={startPublish}>{$_("app.addonAuthor.publish.publish")}</UiButton>
              </div>
            {:else if t === "upload"}
              <div class="upl">
                <div class="top">
                  <b>{percent !== null ? `${Math.round(percent)}%` : "…"}</b>
                  <span class="ui-muted small">{progress ? stageText(progress) : ""}</span>
                </div>
                <ProgressBar value={percent} height={6} />
                {#if progress?.asset}<div class="row small"><span class="ui-mono ui-muted">{progress.asset}</span></div>{/if}
              </div>
            {:else if t === "result" && report}
              <Alert tone="ok" title={$_("ui.workshop.publish.created", { values: { tag: report.tag } })} text={report.releaseUrl}>
                {#snippet actions()}
                  {#if report?.releaseUrl}{@const url = report.releaseUrl}<UiButton size="sm" icon={ExternalLink} onclick={() => openLink(url)}>{$_("app.addonAuthor.publish.openRelease")}</UiButton>{/if}
                {/snippet}
              </Alert>
              <ReportBox {report} onopen={openLink} />
              {#if addon.mode !== "own"}
                <div class="tl">
                  <div class="ev done"><span class="st-ic ok"><Check size={12} /></span><div><b>{$_("ui.workshop.publish.evCreated")}</b></div></div>
                  <div class="ev" class:done={thisRelease?.status === "listed"}>
                    <span class="st-ic {thisRelease?.status === 'listed' ? 'ok' : thisRelease && ['rejected', 'invalid'].includes(thisRelease.status) ? 'error' : 'run'}">
                      {#if thisRelease?.status === "listed"}<Check size={12} />{:else if thisRelease && ["rejected", "invalid"].includes(thisRelease.status)}<X size={12} />{:else}<span class="spin"><LoaderCircle size={12} /></span>{/if}
                    </span>
                    <div>
                      <b>{thisRelease ? $_(releaseChip(thisRelease).key, { values: { version: thisRelease.version } }) : $_("ui.workshop.release.pending", { values: { version } })}</b>
                      <div class="d">{thisRelease?.reason ?? $_("ui.workshop.publish.ciText")}</div>
                      {#if thisRelease?.date}<div class="tm">{shortDate(thisRelease.date, lang)}</div>{/if}
                    </div>
                  </div>
                </div>
                <div class="relst">
                  <span class="ui-dim xs">{$_("ui.workshop.publish.statuses")}</span>
                  {#each ["pending", "listed", "rejected", "invalid"] as const as s (s)}
                    <StatusChip chip={{ ...releaseChip({ version, status: s, reason: null, url: null, date: null }), key: `ui.workshop.releaseShort.${s}` }} />
                  {/each}
                  <span class="sp"></span>
                  {#if addon.repo}{@const repo = addon.repo}<button class="ui-link small" title={$_("ui.workshop.publish.issuesHint")} onclick={() => openLink(`https://github.com/${repo}/issues`)}>{$_("ui.workshop.publish.issues")}</button>{/if}
                </div>
              {/if}
              <div class="row">
                <UiButton onclick={() => ontab("overview")}>{$_("ui.workshop.publish.toOverview")}</UiButton>
                <UiButton icon={RefreshCw} loading={busy === "status"} onclick={refreshStatus}>{$_("ui.workshop.publish.checkStatus")}</UiButton>
                <span class="sp"></span>
                <button class="ui-link small" onclick={startOver}>{$_("ui.workshop.publish.another")}</button>
              </div>
            {/if}
          </div>
        {/if}
      </div>
    </div>
  {/each}
</div>

<style>
  .pbw {
    width: 160px;
  }
  .vgrid {
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr);
    gap: 14px;
  }
  @media (max-width: 1100px) {
    .vgrid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .assets {
    display: flex;
    flex-direction: column;
    gap: 4px;
    align-items: flex-start;
  }
  /* The folder of the packed archives: the path is shown, so the author knows where the files are without opening it. */
  .outdir {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 4px;
  }
  .outdir .path {
    word-break: break-all;
    color: var(--c-text);
  }
  .error {
    color: var(--c-red-hi);
  }
</style>
