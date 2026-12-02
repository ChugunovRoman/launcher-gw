<script lang="ts">
  // The author mode of the addon catalog (plans/addons_api_support/11-catalog-distribution.md §9 "Режим автора", R18,
  // stage K8): "Publish a version" — the working folder of the addon -> the local check (the rules of the catalog
  // validator) -> packing into <id>-<ver>.zip or .part<N>.zip -> the release v<version> of the repo on GitHub (a draft
  // until every asset is uploaded and verified) -> publishing. A re-run continues an interrupted publication; a
  // published release is changed only when the author allows it (the catalog yanks a version whose asset changed).
  // Backend: src-tauri/src/handlers/addon_author.rs.
  //
  // A packing or publication runs in the backend, not in this view: leaving the view does not stop it. The backend
  // keeps the running operation and then its result (author_get_operation); the view, opened again, restores it —
  // the form it was started with, the progress and the stop button, then the result — until a new operation starts or
  // the author drops the result (hides it, changes the folder or the options).
  import { _ } from "svelte-i18n";
  import { onDestroy, onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
  import { open as openUrl } from "@tauri-apps/plugin-shell";

  import { UiButton, Panel, PageHeader, ProgressBar } from "../ui";
  import { ArrowLeft } from "lucide-svelte";
  import { goBack } from "../store/menu";
  import {
    authorCancel,
    authorCheck,
    authorCheckAccess,
    authorDismissOperation,
    authorError,
    authorGetOperation,
    authorPack,
    authorPlan,
    authorPublish,
    authorSetToken,
    authorTokenState,
    formatBytes,
    officialRepo,
    onAuthorOperation,
    onAuthorProgress,
    type AuthorOperation,
    type AuthorProgress,
    type Compression,
    type Finding,
    type FolderCheck,
    type PackResult,
    type PlanView,
    type PublishReport,
    type PublishRequest,
    type RepoInfo,
    type TokenState,
  } from "../lib/addonAuthor";

  const FOLDER_KEY = "gw.addonAuthor.folder";
  const CATALOG_KEY = "gw.addonAuthor.catalog";
  const REPO_KEY = "gw.addonAuthor.repo";
  /** The catalog folder and the repo of each working folder: another addon does not inherit the previous one's. */
  const PER_FOLDER_KEY = "gw.addonAuthor.perFolder";
  const PER_FOLDER_MAX = 20;

  type FolderMemo = { catalog: string; repo: string };

  function stored(key: string): string {
    try {
      return localStorage.getItem(key) ?? "";
    } catch {
      return "";
    }
  }
  function remember(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      // not essential
    }
  }

  /** Paths on Windows: the case and a trailing slash do not make another folder. */
  function folderKey(f: string): string {
    return f.trim().replace(/[\\/]+$/, "").toLowerCase();
  }
  function memos(): Record<string, FolderMemo> {
    try {
      const v = JSON.parse(localStorage.getItem(PER_FOLDER_KEY) ?? "{}");
      return v && typeof v === "object" && !Array.isArray(v) ? v : {};
    } catch {
      return {};
    }
  }
  function memoOf(f: string): FolderMemo | null {
    const m = memos()[folderKey(f)];
    return m && typeof m.catalog === "string" && typeof m.repo === "string" ? m : null;
  }
  function rememberFolder(f: string, memo: FolderMemo) {
    const key = folderKey(f);
    if (!key) return;
    try {
      const all = memos();
      delete all[key];
      all[key] = memo;
      // The oldest go first (insertion order)
      const keys = Object.keys(all);
      for (const k of keys.slice(0, Math.max(0, keys.length - PER_FOLDER_MAX))) delete all[k];
      localStorage.setItem(PER_FOLDER_KEY, JSON.stringify(all));
    } catch {
      // not essential
    }
  }

  const initialFolder = stored(FOLDER_KEY);
  const initialMemo = memoOf(initialFolder);
  let folder = $state(initialFolder);
  let catalogFolder = $state(initialMemo ? initialMemo.catalog : stored(CATALOG_KEY));
  let repo = $state(initialMemo ? initialMemo.repo : stored(REPO_KEY));
  /** The working folder whose catalog folder and repo the fields hold. */
  let memoFolder = initialFolder;
  let compression = $state<Compression>("deflate");
  let outDir = $state("");

  let check = $state<FolderCheck | null>(null);
  let packed = $state<PackResult | null>(null);
  let plan = $state<PlanView | null>(null);
  /** The request the shown plan was made for: the publication runs with its options, not with later clicks. */
  let plannedRequest: PublishRequest | null = null;
  let report = $state<PublishReport | null>(null);

  let tokenState = $state<TokenState | null>(null);
  let tokenInput = $state("");
  let rememberToken = $state(true);
  let useLauncherToken = $state(false);

  let notes = $state("");
  let prerelease = $state(false);
  let keepDraft = $state(false);
  let allowChangePublished = $state(false);

  /** The answer of "Check access" for the repo in the field (dropped when the repo or the token changes). */
  let access = $state<RepoInfo | null>(null);

  let busy = $state<"" | "check" | "pack" | "plan" | "publish" | "token" | "access">("");
  let error = $state("");
  let progress = $state<AuthorProgress | null>(null);
  let cancelling = $state(false);

  // The operation of the backend (see the top of the file)
  /** The operation whose result the view shows (own or restored); null — not known (dismissed as "the ended one"). */
  let opId: number | null = null;
  /** The view shows the result of an operation that the backend still keeps. */
  let opResult = false;
  /** The shown error is the result of that operation. */
  let errorFromOp = $state(false);
  /** A restored running operation: its end comes as the event addon-author-operation. */
  let watching = $state<AuthorOperation | null>(null);
  /** The last operation that ended (an end can come before the restored state, see restoreOperation). */
  let lastEnded: AuthorOperation | null = null;
  /** An operation started by this view: its own call brings the result. */
  let ownRun = false;

  let unlisten: (() => void) | null = null;
  let destroyed = false;
  onMount(async () => {
    const offProgress = await onAuthorProgress((p) => (progress = p));
    const offOperation = await onAuthorOperation(onOperation);
    if (destroyed) {
      offProgress();
      offOperation();
      return;
    }
    unlisten = () => {
      offProgress();
      offOperation();
    };
    loadTokenState();
    // After the listeners: an end that comes later is not missed
    await restoreOperation();
  });
  onDestroy(() => {
    destroyed = true;
    unlisten?.();
  });

  async function loadTokenState() {
    try {
      tokenState = await authorTokenState();
      if (!tokenState.encrypted) rememberToken = false;
      if (!tokenState.hasToken && tokenState.launcherToken) useLauncherToken = true;
    } catch (e) {
      showError(e);
    }
  }

  function showError(e: unknown, fromOp = false) {
    const info = authorError(e);
    error = info.detail ? `${$_(info.key)} ${info.detail}` : $_(info.key);
    errorFromOp = fromOp;
  }

  function isBusyError(e: unknown): boolean {
    return authorError(e).key === "app.addonAuthor.errors.AUTHOR_ERR_BUSY";
  }

  /** The running operation or the last result of the backend, into the view (the view was left and opened again). */
  async function restoreOperation() {
    try {
      const op = await authorGetOperation();
      if (op && !destroyed && !busy) applyOperation(op);
    } catch (e) {
      showError(e);
    }
  }

  function applyOperation(op: AuthorOperation) {
    opId = op.id;
    // The form the operation was started with; the fields it does not name come from the memory of its folder, not
    // from the folder the view opened with
    const opFolder = op.packParams?.folder || op.packed?.folder || "";
    if (opFolder && folderKey(opFolder) !== folderKey(memoFolder)) {
      const memo = memoOf(opFolder);
      catalogFolder = memo?.catalog ?? "";
      repo = memo?.repo ?? "";
      check = null;
    }
    if (opFolder) folder = opFolder;
    const p = op.packParams;
    if (p) {
      folder = p.folder;
      catalogFolder = p.catalogFolder ?? "";
      if (p.repo) repo = p.repo;
      compression = p.compression;
      outDir = p.outputDir ?? "";
    }
    const r = op.publishRequest;
    if (r) {
      repo = r.repo;
      useLauncherToken = r.useLauncherToken;
      keepDraft = r.options.keepDraft;
      prerelease = r.options.prerelease;
      notes = r.options.notes;
      allowChangePublished = r.options.allowChangePublished;
    }
    if (op.packed) packed = op.packed;
    memoFolder = folder;
    if (!op.running) {
      endOperation(op);
    } else if (lastEnded?.id === op.id) {
      endOperation(lastEnded);
    } else {
      watching = op;
      busy = op.kind;
      progress = op.progress;
      cancelling = op.cancelRequested;
      error = "";
    }
  }

  /** The result of an ended operation (restored or awaited through the event). */
  function endOperation(op: AuthorOperation) {
    watching = null;
    busy = "";
    progress = null;
    cancelling = false;
    opId = op.id;
    opResult = true;
    error = "";
    if (op.kind === "pack") {
      packed = op.packView?.pack ?? null;
      if (op.packView) {
        check = op.packView.check;
        if (!repo.trim() && check.manifest?.id) repo = officialRepo(check.manifest.id);
      }
    } else if (op.report) {
      report = op.report;
      plan = null;
      plannedRequest = null;
      allowChangePublished = false;
    }
    if (op.error) showError(op.error, true);
  }

  function onOperation(op: AuthorOperation | null) {
    if (!op || destroyed) return;
    if (op.running) {
      if (ownRun) opId = op.id;
      return;
    }
    lastEnded = op;
    if (watching?.id === op.id) endOperation(op);
  }

  /** The view drops the result of the last operation: the backend forgets it too (the view opens clean next time). */
  function forgetResult() {
    if (!opResult) return;
    opResult = false;
    errorFromOp = false;
    const id = opId;
    opId = null;
    authorDismissOperation(id).catch((e) => console.error("addon author: dismiss", e));
  }

  function hideError() {
    if (errorFromOp) forgetResult();
    error = "";
    errorFromOp = false;
  }

  function hideReport() {
    report = null;
    forgetResult();
  }

  function cancelOperation() {
    cancelling = true;
    authorCancel().catch((e) => showError(e));
  }

  function findingText(f: Finding): string {
    return $_(`app.addonAuthor.codes.${f.code}`, { default: f.code });
  }

  let errorsOf = $derived(check?.findings.filter((f) => f.level === "error") ?? []);
  let warningsOf = $derived(check?.findings.filter((f) => f.level === "warning") ?? []);
  let notesOf = $derived(check?.findings.filter((f) => f.level === "note") ?? []);
  let percent = $derived(progress && progress.total > 0 ? (progress.done / progress.total) * 100 : 0);

  function request(): PublishRequest {
    return {
      repo: repo.trim(),
      useLauncherToken,
      options: { keepDraft, prerelease, notes, allowChangePublished },
    };
  }

  async function pickFolder(which: "folder" | "catalog" | "out") {
    if (busy) return;
    const picked = await openDialog({ directory: true, multiple: false });
    if (busy || typeof picked !== "string" || !picked) return;
    if (which === "folder") {
      folder = picked;
      switchFolder(picked);
    } else if (which === "catalog") catalogFolder = picked;
    else outDir = picked;
    invalidate();
  }

  /** Another working folder: its own catalog folder and repo (remembered for it), not the previous addon's. */
  function switchFolder(next: string) {
    if (folderKey(next) === folderKey(memoFolder)) return;
    if (memoFolder.trim()) rememberFolder(memoFolder, { catalog: catalogFolder.trim(), repo: repo.trim() });
    const memo = memoOf(next);
    catalogFolder = memo?.catalog ?? "";
    repo = memo?.repo ?? "";
    memoFolder = next;
    check = null;
    access = null;
  }

  /** Another repo: the plan and the access answer were for the old one, and so was the finding "the id is not the
   *  name of the repo" (the next check or packing compares the id with the new repo, the plan checks it as well). */
  function repoChanged() {
    plan = null;
    access = null;
    if (check?.findings.some((f) => f.code === "manifest_id_mismatch")) {
      const findings = check.findings.filter((f) => f.code !== "manifest_id_mismatch");
      check = { ...check, findings, errors: findings.filter((f) => f.level === "error").length };
    }
  }

  /** The packing, the plan and the report of the previous folder or options do not hold. */
  function clearResults() {
    packed = null;
    plan = null;
    report = null;
    allowChangePublished = false;
  }

  /** The folder or the options changed: the results are dropped, in the backend too. */
  function invalidate() {
    forgetResult();
    clearResults();
  }

  async function runCheck() {
    if (busy || !folder.trim()) return;
    busy = "check";
    error = "";
    invalidate();
    try {
      remember(FOLDER_KEY, folder.trim());
      remember(CATALOG_KEY, catalogFolder.trim());
      switchFolder(folder);
      check = await authorCheck(folder.trim(), catalogFolder.trim(), repo.trim());
      if (!repo.trim() && check.manifest?.id) repo = officialRepo(check.manifest.id);
      rememberFolder(folder, { catalog: catalogFolder.trim(), repo: repo.trim() });
    } catch (e) {
      showError(e);
    } finally {
      busy = "";
    }
  }

  async function runPack() {
    if (busy || !folder.trim()) return;
    busy = "pack";
    error = "";
    progress = null;
    cancelling = false;
    // The new operation replaces the result of the previous one in the backend
    opResult = false;
    opId = null;
    clearResults();
    ownRun = true;
    let attach = false;
    try {
      const view = await authorPack(folder.trim(), catalogFolder.trim(), repo.trim(), compression, outDir.trim());
      check = view.check;
      packed = view.pack;
      if (!repo.trim() && check.manifest?.id) repo = officialRepo(check.manifest.id);
    } catch (e) {
      // Another operation runs (started before the view was opened again): show it instead
      attach = isBusyError(e);
      if (!attach) showError(e, true);
    } finally {
      ownRun = false;
      busy = "";
      progress = null;
      cancelling = false;
      opResult = !attach;
    }
    if (attach) await restoreOperation();
  }
  async function saveToken() {
    if (busy || !tokenInput.trim()) return;
    busy = "token";
    error = "";
    try {
      tokenState = await authorSetToken(tokenInput.trim(), rememberToken);
      tokenInput = "";
      useLauncherToken = false;
      access = null;
    } catch (e) {
      showError(e);
    } finally {
      busy = "";
    }
  }

  async function forgetToken() {
    if (busy) return;
    busy = "token";
    error = "";
    try {
      tokenState = await authorSetToken("", false);
      access = null;
    } catch (e) {
      showError(e);
    } finally {
      busy = "";
    }
  }

  /** Before packing: the token sees the repo, may create releases there, and the repo is named as the addon. */
  async function runCheckAccess() {
    if (busy || !repo.trim()) return;
    busy = "access";
    error = "";
    access = null;
    try {
      access = await authorCheckAccess(request(), check?.manifest?.id ?? "");
    } catch (e) {
      showError(e);
    } finally {
      busy = "";
    }
  }

  async function runPlan() {
    if (busy || !packed || !repo.trim()) return;
    busy = "plan";
    // A new plan replaces the report or the error of the last publication: the backend forgets them too
    if (report || errorFromOp) forgetResult();
    error = "";
    plan = null;
    report = null;
    try {
      remember(REPO_KEY, repo.trim());
      rememberFolder(folder, { catalog: catalogFolder.trim(), repo: repo.trim() });
      const req = request();
      plan = await authorPlan(req);
      plannedRequest = req;
    } catch (e) {
      showError(e);
    } finally {
      busy = "";
    }
  }

  async function runPublish() {
    if (busy || !plan || !plannedRequest || plan.plan.blocked || plan.plan.upToDate) return;
    // The notes and the beta flag do not change the plan; everything else is what the plan was made for
    const req: PublishRequest = { ...plannedRequest, options: { ...plannedRequest.options, notes, prerelease } };
    // A published release is changed only after a separate confirmation (the catalog yanks a checked version whose
    // asset changed)
    const changesPublished = plan.plan.release === "published" && plan.plan.steps.some((s) => s.action !== "skip");
    if (changesPublished) {
      busy = "publish";
      const yes = await ask($_("app.addonAuthor.publish.confirmChange", { values: { tag: plan.plan.tag } }), {
        title: $_("app.addonAuthor.publish.confirmChangeTitle"),
        kind: "warning",
      }).catch(() => false);
      busy = "";
      if (!yes) return;
    }
    busy = "publish";
    error = "";
    progress = null;
    cancelling = false;
    // The new operation replaces the result of the previous one in the backend
    opResult = false;
    opId = null;
    ownRun = true;
    let attach = false;
    try {
      report = await authorPublish(req);
      plan = null;
      plannedRequest = null;
      allowChangePublished = false;
    } catch (e) {
      attach = isBusyError(e);
      if (!attach) {
        showError(e, true);
        // The state of the release changed (a draft, uploaded parts): show the new plan for a re-run
        try {
          plan = await authorPlan(req);
        } catch {
          plan = null;
        }
      }
    } finally {
      ownRun = false;
      busy = "";
      progress = null;
      cancelling = false;
      opResult = !attach;
    }
    // Another operation runs (started before the view was opened again): show it instead
    if (attach) await restoreOperation();
  }

  function openLink(url: string) {
    if (/^https:\/\//i.test(url)) openUrl(url).catch((e) => console.error("addon author: open", url, e));
  }

  async function openFolder(path: string) {
    try {
      await invoke("open_explorer", { path });
    } catch (e) {
      error = String(e);
    }
  }

  function stageText(p: AuthorProgress): string {
    return $_(`app.addonAuthor.stage.${p.stage}`, { default: p.stage });
  }
</script>

<div class="page">
  <PageHeader
    back
    crumbs={[{ label: $_("app.addons.title"), onclick: () => goBack() }, { label: $_("app.addonAuthor.title") }]}
    title={$_("app.addonAuthor.title")}
    subtitle={$_("app.addonAuthor.intro")}>
    {#snippet actions()}
      <UiButton icon={ArrowLeft} onclick={() => goBack()}>{$_("app.addonAuthor.back")}</UiButton>
    {/snippet}
  </PageHeader>

  <div class="sections">
    {#if error}
      <p class="error">{error} <button class="ui-link link" onclick={hideError}>{$_("app.addonAuthor.dismiss")}</button></p>
    {/if}

    <!-- 1. The addon -->
    <Panel title={$_("app.addonAuthor.addon.title")}>
    <div class="field">
      <label for="author-folder">{$_("app.addonAuthor.addon.folder")}</label>
      <div class="row">
        <input id="author-folder" class="ui-input" bind:value={folder} oninput={invalidate} onchange={() => switchFolder(folder)} disabled={!!busy} placeholder="D:\mods\my_addon" />
        <UiButton size="sm" disabled={!!busy} onclick={() => pickFolder("folder")}>{$_("app.addonAuthor.browse")}</UiButton>
      </div>
      <p class="muted small">{$_("app.addonAuthor.addon.folderHint")}</p>
    </div>
    <div class="field">
      <label for="author-catalog">{$_("app.addonAuthor.addon.catalog")}</label>
      <div class="row">
        <input id="author-catalog" class="ui-input" bind:value={catalogFolder} oninput={invalidate} disabled={!!busy} placeholder="D:\repos\my_addon\catalog" />
        <UiButton size="sm" disabled={!!busy} onclick={() => pickFolder("catalog")}>{$_("app.addonAuthor.browse")}</UiButton>
      </div>
      <p class="muted small">{$_("app.addonAuthor.addon.catalogHint")}</p>
    </div>
    <div class="field">
      <label for="author-repo">{$_("app.addonAuthor.addon.repo")}</label>
      <div class="row">
        <input id="author-repo" class="ui-input" bind:value={repo} oninput={repoChanged} disabled={!!busy} placeholder="Global-War-Addons/my_addon" />
        <UiButton size="sm" disabled={!!busy || !repo.trim()} onclick={runCheckAccess}>
          {busy === "access" ? $_("app.addonAuthor.access.checking") : $_("app.addonAuthor.access.check")}
        </UiButton>
      </div>
      <p class="muted small">{$_("app.addonAuthor.addon.repoHint")}</p>
      {#if access}
        <p class="ok small">{$_("app.addonAuthor.access.ok", { values: { repo: access.fullName } })}</p>
        {#if access.private}<p class="warn small">{$_("app.addonAuthor.access.private")}</p>{/if}
      {/if}
    </div>
    <div class="row">
      <UiButton size="sm" variant="primary" disabled={!!busy || !folder.trim()} onclick={runCheck}>
        {busy === "check" ? $_("app.addonAuthor.checking") : $_("app.addonAuthor.check")}
      </UiButton>
    </div>

    {#if check}
      <div class="box">
        {#if check.manifest}
          <p>
            <b>{check.manifest.id}</b>
            {check.manifest.version || "?"} · {check.manifest.typeName || "?"}
            {#if check.tag}· {$_("app.addonAuthor.addon.tag", { values: { tag: check.tag } })}{/if}
          </p>
          <p class="muted small">
            {$_("app.addonAuthor.addon.apiMin")}: {check.manifest.apiMin || $_("app.addonAuthor.addon.notSet")}
            {#if check.manifest.depends}· {$_("app.addonAuthor.addon.depends")}: {check.manifest.depends}{/if}
            {#if check.manifest.caps.length > 0}· [capabilities]: {check.manifest.caps.join(", ")}{/if}
          </p>
        {/if}
        <p class="muted small">
          {$_("app.addonAuthor.addon.files", { values: { count: check.fileCount, size: formatBytes(check.totalSize) } })}
          {#if check.excluded.length > 0}· {$_("app.addonAuthor.addon.excluded", { values: { list: check.excluded.join(", ") } })}{/if}
        </p>
        {#if check.card}
          <p class="muted small">
            {$_("app.addonAuthor.addon.card")}: {Object.values(check.card.name)[0] ?? "?"} — {Object.values(check.card.summary)[0] ?? "?"}
            · {check.card.license}
            · {$_("app.addonAuthor.addon.cardMedia", { values: { descriptions: check.card.descriptions.length, screenshots: check.card.screenshots } })}
            {#if check.card.icon}· icon.png{/if}
          </p>
        {/if}

        {#if check.errors === 0}
          <p class="ok">{$_("app.addonAuthor.findings.noErrors")}</p>
        {:else}
          <p class="error">{$_("app.addonAuthor.findings.errors", { values: { count: check.errors } })}</p>
        {/if}
        {#each [{ list: errorsOf, cls: "error" }, { list: warningsOf, cls: "warn" }, { list: notesOf, cls: "muted" }] as group}
          {#each group.list as f}
            <div class="finding {group.cls}">
              <span class="code mono">{f.code}</span>
              <span>{findingText(f)}</span>
              {#if f.path}<span class="mono small path">{f.path}</span>{/if}
              <div class="muted small detail">{f.message}</div>
            </div>
          {/each}
        {/each}
      </div>
    {/if}

    </Panel>

    <!-- 2. Packing -->
    <Panel title={$_("app.addonAuthor.pack.title")}>
    <div class="row">
      <label for="author-compression">{$_("app.addonAuthor.pack.compression")}</label>
      <select id="author-compression" class="ui-select" bind:value={compression} onchange={invalidate} disabled={!!busy}>
        <option value="deflate">{$_("app.addonAuthor.pack.deflate")}</option>
        <option value="zstd">{$_("app.addonAuthor.pack.zstd")}</option>
        <option value="stored">{$_("app.addonAuthor.pack.stored")}</option>
      </select>
    </div>
    <p class="muted small">{$_("app.addonAuthor.pack.compressionHint")}</p>
    <div class="field">
      <label for="author-out">{$_("app.addonAuthor.pack.outDir")}</label>
      <div class="row">
        <input id="author-out" class="ui-input" bind:value={outDir} oninput={invalidate} disabled={!!busy} placeholder={$_("app.addonAuthor.pack.outDirDefault")} />
        <UiButton size="sm" disabled={!!busy} onclick={() => pickFolder("out")}>{$_("app.addonAuthor.browse")}</UiButton>
      </div>
      <p class="muted small">{$_("app.addonAuthor.pack.outDirHint")}</p>
    </div>
    <div class="row">
      <UiButton size="sm" disabled={!!busy || !folder.trim()} onclick={runPack}>
        {busy === "pack" ? $_("app.addonAuthor.pack.packing") : $_("app.addonAuthor.pack.pack")}
      </UiButton>
      {#if busy === "pack" || busy === "publish"}
        <UiButton size="sm" variant="outline-danger" disabled={cancelling} onclick={cancelOperation}>
          {cancelling ? $_("app.addonAuthor.cancelling") : $_("app.addonAuthor.cancel")}
        </UiButton>
      {/if}
    </div>
    {#if watching}
      <p class="small">
        {$_(`app.addonAuthor.operation.${watching.kind}`, {
          values: { addon: watching.addon || watching.folder, time: new Date(watching.startedAt).toLocaleTimeString() },
        })}
      </p>
    {/if}
    {#if progress && (busy === "pack" || busy === "publish")}
      <p class="small">{stageText(progress)} <span class="mono">{progress.asset}</span></p>
      <ProgressBar value={percent} />
    {/if}
    {#if check && !packed && busy !== "pack" && check.errors > 0}
      <p class="muted small">{$_("app.addonAuthor.pack.fixErrors")}</p>
    {/if}
    {#if packed}
      <div class="box">
        <p>
          {packed.reused ? $_("app.addonAuthor.pack.reused") : $_("app.addonAuthor.pack.done")}
          <button class="ui-link link" onclick={() => packed && openFolder(packed.outDir)}>{$_("app.addonAuthor.pack.openFolder")}</button>
        </p>
        {#if packed.assets.length > 1}
          <p class="muted small">{$_("app.addonAuthor.pack.parts", { values: { count: packed.assets.length } })}</p>
        {/if}
        {#each packed.assets as a}
          <div class="asset">
            <span class="mono">{a.name}</span>
            <span class="muted small">{formatBytes(a.size)} · {$_("app.addonAuthor.pack.filesCount", { values: { count: a.files } })} · sha256 {a.sha256.slice(0, 12)}…</span>
          </div>
        {/each}
      </div>
    {/if}

    </Panel>

    <!-- 3. Publishing -->
    <Panel title={$_("app.addonAuthor.publish.title")}>
    <div class="box">
      <p class="small">
        {#if tokenState?.hasToken}
          {$_("app.addonAuthor.token.current", { values: { token: tokenState.masked } })}
          {tokenState.saved
            ? $_(tokenState.encrypted ? "app.addonAuthor.token.saved" : "app.addonAuthor.token.savedObfuscated")
            : $_("app.addonAuthor.token.session")}
          <button class="ui-link link" onclick={forgetToken}>{$_("app.addonAuthor.token.forget")}</button>
        {:else}
          {$_("app.addonAuthor.token.none")}
          <!-- A saved token that cannot be decrypted (another user, another machine) can still be removed -->
          {#if tokenState?.saved}<button class="ui-link link" onclick={forgetToken}>{$_("app.addonAuthor.token.forget")}</button>{/if}
        {/if}
      </p>
      <div class="row">
        <input class="ui-input" type="password" autocomplete="off" bind:value={tokenInput} placeholder={$_("app.addonAuthor.token.placeholder")} />
        <UiButton size="sm" disabled={!!busy || !tokenInput.trim()} onclick={saveToken}>{$_("app.addonAuthor.token.set")}</UiButton>
      </div>
      <label class="ui-check toggle small"
        ><input type="checkbox" bind:checked={rememberToken} />
        {$_(tokenState && !tokenState.encrypted ? "app.addonAuthor.token.rememberObfuscated" : "app.addonAuthor.token.remember")}</label
      >
      {#if tokenState?.launcherToken}
        <label class="ui-check toggle small"><input type="checkbox" bind:checked={useLauncherToken} onchange={() => { plan = null; access = null; }} disabled={!!busy} /> {$_("app.addonAuthor.token.useLauncher")}</label>
      {/if}
      <p class="muted small">{$_("app.addonAuthor.token.hint")}</p>
    </div>

    <div class="field">
      <label for="author-notes">{$_("app.addonAuthor.publish.notes")}</label>
      <textarea id="author-notes" class="ui-input notes" rows="4" bind:value={notes} placeholder={$_("app.addonAuthor.publish.notesPlaceholder")}></textarea>
      <p class="muted small">{$_("app.addonAuthor.publish.notesHint")}</p>
    </div>
    <label class="ui-check toggle small"><input type="checkbox" bind:checked={prerelease} /> {$_("app.addonAuthor.publish.prerelease")}</label>
    <label class="ui-check toggle small"><input type="checkbox" bind:checked={keepDraft} onchange={() => (plan = null)} disabled={!!busy} /> {$_("app.addonAuthor.publish.keepDraft")}</label>
    <label class="ui-check toggle small warn"
      ><input type="checkbox" bind:checked={allowChangePublished} onchange={() => (plan = null)} disabled={!!busy} /> {$_("app.addonAuthor.publish.allowChange")}</label>

    <div class="row">
      <UiButton size="sm" disabled={!!busy || !packed || !repo.trim()} onclick={runPlan}>
        {busy === "plan" ? $_("app.addonAuthor.publish.planning") : $_("app.addonAuthor.publish.plan")}
      </UiButton>
      <UiButton size="sm" variant="primary" disabled={!!busy || !plan || !!plan.plan.blocked || plan.plan.upToDate} onclick={runPublish}>
        {busy === "publish" ? $_("app.addonAuthor.publish.publishing") : $_("app.addonAuthor.publish.publish")}
      </UiButton>
    </div>
    {#if !packed}
      <p class="muted small">{$_("app.addonAuthor.publish.packFirst")}</p>
    {/if}

    {#if plan}
      <div class="box">
        <p>
          <b>{plan.repo.fullName}</b> · {plan.plan.tag} ·
          {$_(`app.addonAuthor.release.${plan.plan.release}`)}
          {#if plan.plan.releaseUrl}<button class="ui-link link" onclick={() => plan && openLink(plan.plan.releaseUrl)}>{$_("app.addonAuthor.publish.openRelease")}</button>{/if}
        </p>
        {#if plan.repo.private}<p class="warn small">{$_("app.addonAuthor.access.private")}</p>{/if}
        {#if plan.plan.release === "published" && plan.plan.releasePrerelease !== null && plan.plan.releasePrerelease !== prerelease}
          <p class="warn small">
            {$_(plan.plan.releasePrerelease ? "app.addonAuthor.publish.prereleaseKeptBeta" : "app.addonAuthor.publish.prereleaseKeptStable")}
          </p>
        {/if}
        {#each plan.plan.steps as s}
          <div class="asset" class:warn={s.action === "conflict"}>
            <span class="mono">{s.name}</span>
            <span class="small">{$_(`app.addonAuthor.action.${s.action}`)}</span>
            <span class="muted small">{$_(`app.addonAuthor.reason.${s.reason}`, { default: s.reason })}</span>
          </div>
        {/each}
        {#if plan.plan.otherAssets.length > 0}
          <p class="muted small">{$_("app.addonAuthor.publish.otherAssets", { values: { list: plan.plan.otherAssets.join(", ") } })}</p>
        {/if}
        {#if plan.plan.upToDate}
          <p class="ok">{$_("app.addonAuthor.publish.upToDate")}</p>
        {:else if plan.plan.blocked}
          <p class="error">{$_(`app.addonAuthor.errors.${plan.plan.blocked}`)}</p>
        {:else}
          <p class="small">
            {$_("app.addonAuthor.publish.uploadSize", { values: { size: formatBytes(plan.plan.uploadBytes) } })}
            · {plan.plan.willPublish ? $_("app.addonAuthor.publish.willPublish") : $_("app.addonAuthor.publish.staysDraft")}
          </p>
        {/if}
      </div>
    {/if}

    {#if report}
      <div class="box">
        <p class="ok">
          {report.published
            ? $_("app.addonAuthor.report.published", { values: { tag: report.tag } })
            : report.draft
              ? $_("app.addonAuthor.report.draft", { values: { tag: report.tag } })
              : $_("app.addonAuthor.report.updated", { values: { tag: report.tag } })}
          {#if report.releaseUrl}<button class="ui-link link" onclick={() => report && openLink(report.releaseUrl)}>{$_("app.addonAuthor.publish.openRelease")}</button>{/if}
        </p>
        {#if report.uploaded.length > 0}<p class="small">{$_("app.addonAuthor.report.uploaded")}: {report.uploaded.join(", ")}</p>{/if}
        {#if report.replaced.length > 0}<p class="small">{$_("app.addonAuthor.report.replaced")}: {report.replaced.join(", ")}</p>{/if}
        {#if report.deleted.length > 0}<p class="small">{$_("app.addonAuthor.report.deleted")}: {report.deleted.join(", ")}</p>{/if}
        {#if report.skipped.length > 0}<p class="muted small">{$_("app.addonAuthor.report.skipped")}: {report.skipped.join(", ")}</p>{/if}
        <!-- The CI never sees a draft: it checks the release only once it is published -->
        <p class="muted small">
          {report.draft ? $_("app.addonAuthor.report.nextDraft") : $_("app.addonAuthor.report.next")}
          <button class="ui-link link" onclick={hideReport}>{$_("app.addonAuthor.dismiss")}</button>
        </p>
      </div>
    {/if}
    </Panel>
  </div>
</div>

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 24px 28px;
    max-width: 1100px;
  }
  .sections {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  p {
    margin: 0 0 6px 0;
    color: var(--c-text);
    font-size: var(--fs-md);
  }
  .field {
    margin-bottom: 12px;
  }
  .field > label {
    display: block;
    margin-bottom: 4px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-bottom: 8px;
  }
  .row > label {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .ui-input {
    flex: 1;
    min-width: 260px;
  }
  .notes {
    width: 100%;
    height: auto;
    min-height: 84px;
    padding: 8px 10px;
    resize: vertical;
    font-family: inherit;
  }
  .box {
    padding: 10px 14px;
    margin: 8px 0 10px 0;
    background: var(--c-panel-2);
    border-left: 2px solid var(--c-line-2);
  }
  .finding {
    padding: 4px 0 4px 10px;
    margin: 4px 0;
    border-left: 2px solid var(--c-line-2);
  }
  .finding.error {
    border-left-color: var(--c-red);
  }
  .finding.warn {
    border-left-color: var(--c-amber);
  }
  .finding .code {
    margin-right: 6px;
    color: var(--c-text-3);
  }
  .finding .path {
    margin-left: 6px;
    color: var(--c-text-3);
  }
  .detail {
    word-break: break-word;
  }
  .asset {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: baseline;
    margin: 2px 0;
  }
  .toggle {
    display: flex;
    margin-bottom: 6px;
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    color: var(--c-text);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .muted {
    color: var(--c-text-3);
  }
  .error,
  .finding.error > span:not(.code) {
    color: var(--c-red-hi);
  }
  .warn,
  .warn > span {
    color: var(--c-amber-hi);
  }
  .ok {
    color: var(--c-green);
  }
  .link {
    margin-left: 6px;
    font-size: inherit;
  }
</style>
