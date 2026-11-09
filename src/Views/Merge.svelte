<script lang="ts">
  // "Addon conflicts": the report of the merge of the last start (<$logs$>\addons_report.json) and the choices of the
  // player in appdata\addons.ltx [conflicts] — atom:, file:, pair: (plans/addons_api_support/15-merge-implementation.md
  // §4.4, §5.3–5.4, stage M11); the local compatibility patches addons\patch_<A>_<B> (§6.1): the editor of an atom
  // conflict and the list of the patches with their state (patch_stale).
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { RefreshCw } from "lucide-svelte";

  import Scroll from "../Components/Scroll.svelte";
  import Bg from "../Components/Bg.svelte";
  import Button from "../Components/Button.svelte";
  import PatchEditor from "../Components/Merge/PatchEditor.svelte";

  import { localVersions } from "../store/main";
  import { addonsRevision } from "../store/addons";
  import { selectedVersion as launchVersion } from "../store/upload";
  import {
    ancestorKind,
    getMergeReport,
    mergeError,
    removePair,
    setAtomWinner,
    setFileWinner,
    setPair,
    MERGE_CORE,
    type MergeFile,
    type MergeReportState,
    type AtomConflict,
  } from "../lib/merge";
  import { fragmentStatusText, listPatches, ownPatchOf, patchError, type PatchEditorRequest, type PatchListView } from "../lib/mergePatch";
  import { unavailableText } from "../lib/addons";

  let versionName = $state("");
  let mergeState = $state<MergeReportState | null>(null);
  let busy = $state(false);
  let opError = $state("");
  let onlyProblems = $state(true);
  let showFiles = $state(false);
  let showPatches = $state(false);
  let pairWinner = $state("");
  let pairLoser = $state("");
  let patchList = $state<PatchListView | null>(null);
  let patchListError = $state("");
  let editorRequest = $state<PatchEditorRequest | null>(null);

  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));
  let report = $derived(mergeState?.report ?? null);
  let summary = $derived(report?.mergeSummary ?? null);
  let merges = $derived((report?.merges ?? []).filter((m) => !onlyProblems || hasProblem(m)));
  let hiddenMerges = $derived((report?.merges.length ?? 0) - merges.length);
  let pairRules = $derived((mergeState?.rules ?? []).filter((r) => r.kind === "pair"));
  let addonIds = $derived((report?.addons ?? []).map((a) => a.id).sort((a, b) => a.localeCompare(b)));
  let failedRules = $derived((report?.rules ?? []).filter((r) => !r.applied));
  let mergedFiles = $derived(new Set((report?.merges ?? []).map((m) => m.file)));
  let canWrite = $derived(!busy && !!mergeState && mergeState.addonsLtxError === null);

  // The version list arrives asynchronously: preselect the version chosen for launching, else the first one.
  $effect(() => {
    const names = versionOptions;
    if (names.length === 0 || untrack(() => versionName)) return;
    const launch = get(launchVersion);
    versionName = (launch && names.find((n) => n === launch)) || names[0];
  });

  // Reload whenever the version changes.
  $effect(() => {
    const name = versionName;
    if (name) untrack(() => load(name));
  });

  function hasProblem(m: MergeFile): boolean {
    return (
      m.status === "fallback" ||
      m.conflicts.length > 0 ||
      m.rebaseConflicts.length > 0 ||
      m.patches.some((p) => p.status === "stale") ||
      Object.values(m.ancestors).some((a) => a === "stale_delta" || a === "current_base_guessed")
    );
  }

  function showError(e: unknown) {
    console.error("merge:", e);
    const { key, detail } = mergeError(e);
    opError = `${$_(key)} ${detail}`.trim();
  }

  async function load(name: string) {
    opError = "";
    busy = true;
    try {
      mergeState = await getMergeReport(name);
    } catch (e) {
      mergeState = null;
      showError(e);
    } finally {
      busy = false;
    }
    await loadPatches(name);
  }

  // The compatibility patches of the install: a failure here leaves the report on the screen. A list answered after a
  // newer request (another version chosen meanwhile, a rule written) is dropped
  let patchSeq = 0;
  async function loadPatches(name: string) {
    const seq = ++patchSeq;
    patchListError = "";
    try {
      const list = await listPatches(name);
      if (seq === patchSeq) patchList = list;
    } catch (e) {
      console.error("merge patches:", e);
      if (seq !== patchSeq) return;
      patchList = null;
      const { key, detail } = patchError(e);
      patchListError = `${$_(key)} ${detail}`.trim();
    }
  }

  /** A conflict a compatibility patch can decide: left to the order, decided by a stale patch or by a patch. */
  function patchable(c: AtomConflict): boolean {
    return c.unresolved || c.patchStale || c.resolvedBy === "patch";
  }

  function openConflictEditor(file: string, c: AtomConflict) {
    if (busy) return;
    editorRequest = { file, atom: c.atom, addons: c.addons };
  }

  function openPatchFile(file: string, patchId: string) {
    if (busy) return;
    editorRequest = { file, patchId };
  }

  async function write(action: () => Promise<MergeReportState>) {
    if (busy) return;
    opError = "";
    busy = true;
    try {
      mergeState = await action();
      // The warning of the launch button reads the report again (the counts are of the rules before the change)
      addonsRevision.update((n) => n + 1);
    } catch (e) {
      showError(e);
      // A select already shows the refused option: show what the file says again
      try {
        mergeState = await getMergeReport(versionName);
      } catch (reloadError) {
        console.error("merge:", reloadError);
      }
    } finally {
      busy = false;
    }
    // A file: rule decides whether the engine merges the file: the states of the patch fragments follow it
    await loadPatches(versionName);
  }

  function addPair() {
    if (!pairWinner || !pairLoser || pairWinner === pairLoser) return;
    const [w, l] = [pairWinner, pairLoser];
    write(() => setPair(w, l, versionName));
  }

  /** A known value of the report through the locale, an unknown one as is. */
  function label(group: string, value: string): string {
    if (!value) return "";
    return $_(`app.merge.${group}.${value}`, { default: value });
  }

  function winnerLabel(id: string): string {
    if (id === MERGE_CORE || id === "base") return $_("app.merge.winnerCore");
    if (id === "merged") return $_("app.merge.winnerMerged");
    return id;
  }

  function writtenAt(seconds: number): string {
    return seconds > 0 ? new Date(seconds * 1000).toLocaleString() : "?";
  }
</script>

<div class="merge_view">
  <h2>{$_("app.merge.title")}</h2>

  <div class="version-row">
    <span class="version-label">{$_("app.merge.version")}</span>
    <select
      class="version-select"
      disabled={busy || versionOptions.length === 0}
      value={versionName}
      onchange={(e) => (versionName = (e.currentTarget as HTMLSelectElement).value)}>
      {#each versionOptions as name}
        <option value={name}>{name}</option>
      {/each}
    </select>
    <Button size="slim" isDisabled={busy || !versionName} onclick={() => load(versionName)}>
      <RefreshCw size={16} style="vertical-align: -3px; margin-right: 6px;" />{$_("app.merge.refresh")}
    </Button>
  </div>

  {#if versionOptions.length === 0}
    <p class="error">{$_("app.merge.errors.MERGE_ERR_NO_VERSION")}</p>
  {/if}
  {#if opError}
    <p class="error">{opError}</p>
  {/if}

  {#if mergeState}
    <Scroll value={430}>
      <p class="muted small">{$_("app.merge.hint", { values: { path: mergeState.addonsLtxPath } })}</p>
      {#if !mergeState.reportExists}
        <p class="notice">{$_("app.merge.noReport", { values: { path: mergeState.reportPath } })}</p>
      {:else if mergeState.reportError}
        <p class="error">{$_("app.merge.reportError", { values: { error: mergeState.reportError } })}</p>
      {/if}
      {#if mergeState.addonsLtxError}
        <p class="error">{$_("app.merge.addonsLtxError", { values: { error: mergeState.addonsLtxError } })}</p>
      {/if}
      {#if mergeState.gameRunning}
        <p class="notice">{$_("app.merge.gameRunning")}</p>
      {/if}

      {#if report}
        <p class="muted">
          {$_("app.merge.written", { values: { date: writtenAt(report.written), when: report.when } })}
        </p>
        {#if mergeState.reportNewer}
          <p class="notice small">{$_("app.merge.reportNewer")}</p>
        {/if}
        {#if report.unread > 0}
          <p class="error small">{$_("app.merge.reportUnread", { values: { count: report.unread } })}</p>
        {/if}
        {#if mergeState.rulesChangedAfterReport}
          <p class="notice small">{$_("app.merge.rulesChanged")}</p>
        {/if}
        {#if mergeState.contentNotBuilt}
          <p class="notice small">{$_("app.merge.contentNotBuilt")}</p>
        {/if}

        {#if summary}
          <p>
            {$_("app.merge.summary", {
              values: { files: summary.files, merged: summary.merged, fallback: summary.fallback, unresolved: summary.unresolved, stale: summary.patchStale },
            })}
          </p>
        {:else}
          <p class="muted">{$_("app.merge.noMergeInEngine")}</p>
        {/if}
        {#if summary && summary.guessedAddons > 0}
          <p class="notice small">{$_("app.merge.guessedAddons", { values: { count: summary.guessedAddons } })}</p>
        {/if}
        {#if mergeState.unresolved > 0}
          <p class={mergeState.strictLaunch ? "error" : "notice"}>
            {mergeState.strictLaunch ? $_("app.merge.strictOn", { values: { count: mergeState.unresolved } }) : $_("app.merge.strictOff", { values: { count: mergeState.unresolved } })}
          </p>
        {:else if mergeState.strictLaunch}
          <p class="muted small">{$_("app.merge.strictOnClean")}</p>
        {/if}

        <!-- The files several addons replace -->
        <h3>{$_("app.merge.mergesTitle")}</h3>
        <label class="toggle">
          <input type="checkbox" bind:checked={onlyProblems} />
          {$_("app.merge.onlyProblems")}
          {#if onlyProblems && hiddenMerges > 0}
            <span class="muted">({$_("app.merge.hiddenCount", { values: { count: hiddenMerges } })})</span>
          {/if}
        </label>
        {#if merges.length === 0}
          <p class="muted">{(report.merges.length ?? 0) === 0 ? $_("app.merge.noMerges") : $_("app.merge.noProblems")}</p>
        {/if}
        {#each merges as m (m.file)}
          <Bg>
            <div class="head">
              <span class="file">{m.file}</span>
              <span class="tag">{m.kind}</span>
              <span class="tag" class:tag-bad={m.status === "fallback"}>{label("status", m.status)}</span>
              {#if m.note}
                <span class="tag tag-muted">{label("notes", m.note)}</span>
              {/if}
              {#if m.cached}
                <span class="tag tag-muted">{$_("app.merge.cached")}</span>
              {/if}
            </div>
            <p class="small">{$_("app.merge.addons", { values: { list: m.addons.join(", ") } })}</p>
            {#if m.atomsMerged > 0 || m.adjacent > 0}
              <p class="small muted">{$_("app.merge.atoms", { values: { merged: m.atomsMerged, adjacent: m.adjacent } })}</p>
            {/if}
            {#if m.status === "fallback"}
              <p class="small error">{$_("app.merge.fallbackHint", { values: { error: m.error || m.note } })}</p>
            {/if}
            {#if m.status === "skipped" && m.note === "file_rule"}
              <p class="small muted">{$_("app.merge.fileRuleHint")}</p>
            {/if}

            {#each m.addons.filter((a) => (m.ancestors[a] ?? "base") !== "base") as addon}
              {@const ancestor = ancestorKind(m.ancestors[addon])}
              <p class="small" class:notice={ancestor.key !== "delta"}>
                {$_(`app.merge.ancestors.${ancestor.key}`, { values: { addon, tag: ancestor.tag } })}
              </p>
            {/each}

            {#each m.patches as patch (patch.id)}
              <p class="small" class:notice={patch.status !== "applied"}>
                {$_("app.merge.patch", { values: { id: patch.id, targets: patch.targets.join(", "), status: label("patchStatus", patch.status) } })}
                {#if patch.staleTargets.length > 0}
                  — {$_("app.merge.patchStale", { values: { list: patch.staleTargets.join(", ") } })}
                {/if}
                {#if patch.note}<span class="muted"> ({patch.note})</span>{/if}
              </p>
            {/each}

            {#if m.rebaseConflicts.length > 0}
              <p class="small notice">{$_("app.merge.rebaseTitle")}</p>
              <!-- atom:<file>|<atom> = core takes the base variant, = <addon> keeps the addon edit (the engine reads
                   "@gap X" and "X" as one atom; the backend writes "X"). When the rebase itself served the base
                   (addonChoosable false) the addon edit has no place in it: only core resolves the conflict -->
              {#each m.rebaseConflicts as rc}
                <div class="conflict" class:conflict-open={rc.unresolved}>
                  <div class="head">
                    <span class="mono">{rc.atom}</span>
                    <span class="muted small-inline">{rc.addon}</span>
                    {#if rc.unresolved}
                      <span class="tag tag-bad">{$_("app.merge.unresolved")}</span>
                    {/if}
                  </div>
                  <p class="small">
                    {$_("app.merge.rebaseLine", {
                      values: { reason: label("rebase", rc.reason), winner: winnerLabel(rc.winner), by: label("resolvedBy", rc.resolvedBy) },
                    })}
                    {#if rc.note}<span class="muted"> ({rc.note})</span>{/if}
                  </p>
                  {#if rc.choosable}
                    <div class="choose-row">
                      <span class="small">{$_("app.merge.chooseAtom")}</span>
                      <select
                        class="winner-select"
                        disabled={!canWrite}
                        value={rc.playerWinner ?? ""}
                        onchange={(e) => {
                          const value = (e.currentTarget as HTMLSelectElement).value;
                          write(() => setAtomWinner(m.file, rc.atom, value, versionName));
                        }}>
                        <option value="">{rc.addonChoosable ? $_("app.merge.byRebase") : $_("app.merge.byRebaseBase")}</option>
                        <option value={MERGE_CORE}>{$_("app.merge.rebaseBase")}</option>
                        {#if rc.addonChoosable || rc.playerWinner === rc.addon}
                          <option value={rc.addon}>{$_("app.merge.rebaseAddon", { values: { addon: rc.addon } })}</option>
                        {/if}
                        {#if rc.playerWinner && rc.playerWinner !== MERGE_CORE && rc.playerWinner !== rc.addon}
                          <option value={rc.playerWinner}>{rc.playerWinner}</option>
                        {/if}
                      </select>
                    </div>
                    {#if !rc.addonChoosable}
                      <p class="small muted">{$_("app.merge.rebaseAddonNoPlace")}</p>
                    {/if}
                  {/if}
                </div>
              {/each}
            {/if}

            <!-- Keyed by the position too: two conflicts of one file may carry the same label (the report repeats it) -->
            {#each m.conflicts as c, i (`${i}:${c.atom}`)}
              <div class="conflict" class:conflict-open={c.unresolved}>
                <div class="head">
                  <span class="mono">{c.atom}</span>
                  {#if c.baseLine > 0}
                    <span class="muted small-inline">{$_("app.merge.baseLine", { values: { line: c.baseLine } })}</span>
                  {:else}
                    <span class="muted small-inline">{$_("app.merge.newAtom")}</span>
                  {/if}
                  {#if c.unresolved}
                    <span class="tag tag-bad">{$_("app.merge.unresolved")}</span>
                  {/if}
                  {#if c.patchStale}
                    <span class="tag tag-bad">{$_("app.merge.patchStaleTag")}</span>
                  {/if}
                </div>
                <p class="small">
                  {$_("app.merge.conflictLine", {
                    values: { addons: c.addons.join(", "), winner: winnerLabel(c.winner), by: label("resolvedBy", c.resolvedBy) },
                  })}
                  {#if c.lost.length > 0}
                    {$_("app.merge.lost", { values: { list: c.lost.join(", ") } })}
                  {/if}
                </p>
                <div class="choose-row">
                  <span class="small">{$_("app.merge.chooseAtom")}</span>
                  <select
                    class="winner-select"
                    disabled={!canWrite}
                    value={c.playerWinner ?? ""}
                    onchange={(e) => {
                      const value = (e.currentTarget as HTMLSelectElement).value;
                      write(() => setAtomWinner(m.file, c.atom, value, versionName));
                    }}>
                    <option value="">{$_("app.merge.byOrder")}</option>
                    {#each c.addons as addon}
                      <option value={addon}>{addon}</option>
                    {/each}
                    <option value={MERGE_CORE}>{$_("app.merge.winnerCore")}</option>
                    {#if c.playerWinner && c.playerWinner !== MERGE_CORE && !c.addons.includes(c.playerWinner)}
                      <option value={c.playerWinner}>{c.playerWinner}</option>
                    {/if}
                  </select>
                </div>
                {#if patchable(c)}
                  <div class="choose-row">
                    <!-- The editor needs the plan of gw_merge (the sides of the targets): none — the reason is told below -->
                    <Button size="slim" isDisabled={busy || !!patchList?.unavailable} onclick={() => openConflictEditor(m.file, c)}>
                      {ownPatchOf(patchList, c.addons) ? $_("app.merge.patchList.edit") : $_("app.merge.patchList.create")}
                    </Button>
                    <span class="small muted">{$_("app.merge.patchList.createHint")}</span>
                  </div>
                {/if}
              </div>
            {/each}
          </Bg>
        {/each}

        <!-- Compatibility patches ([addon] patches): their fragments and patch_stale; the launcher's ones can be edited -->
        <h3>{$_("app.merge.patchList.title")}</h3>
        <p class="muted small">{$_("app.merge.patchList.hint")}</p>
        {#if patchListError}
          <p class="error small">{patchListError}</p>
        {/if}
        {#if patchList}
          {#if patchList.unavailable}
            {@const notice = unavailableText(patchList.unavailableReason, patchList.unavailableDetail)}
            <p class="notice small" title={patchList.unavailableDetail}>{$_(notice.key, { values: notice.values })}</p>
            <p class="muted small">{$_("app.merge.patchList.unavailable")}</p>
          {/if}
          {#if patchList.gameTooOld}
            <p class="error small">{$_("app.addons.errors.ADDONS_ERR_GAME_TOO_OLD")} {patchList.gameTooOld}</p>
          {/if}
          {#if patchList.patches.length === 0}
            <p class="muted small">{$_("app.merge.patchList.none")}</p>
          {/if}
          {#each patchList.patches as p (p.id)}
            <div class="conflict" class:conflict-open={p.files.some((f) => f.status !== "ok")}>
              <div class="head">
                <span class="mono">{p.id}</span>
                {#if p.name}<span class="small-inline">{p.name}</span>{/if}
                <span class="tag" class:tag-muted={!p.enabled}>{p.enabled ? $_("app.merge.patchList.enabled") : $_("app.merge.patchList.disabled")}</span>
                <span class="tag tag-muted">{p.own ? $_("app.merge.patchList.own") : $_("app.merge.patchList.foreign")}</span>
              </div>
              <p class="small">{$_("app.merge.patchList.targets", { values: { list: p.targets.join(", ") } })}</p>
              {#if p.files.length === 0}
                <p class="small muted">{$_("app.merge.patchList.noFragments")}</p>
              {/if}
              {#each p.files as f (f.file)}
                {@const status = fragmentStatusText(f, $_("app.merge.winnerCore"))}
                <div class="choose-row">
                  <span class="mono small-inline">{f.file}</span>
                  <span class="small" class:notice={f.status !== "ok"}>
                    {$_(status.key, { values: status.values, default: f.status })}
                  </span>
                  <!-- A patch file mod_* is never merged: the editor refuses it -->
                  {#if p.own && f.reason !== "patchFile"}
                    <Button size="slim" isDisabled={busy || patchList.unavailable} onclick={() => openPatchFile(f.file, p.id)}>{$_("app.merge.patchList.editFile")}</Button>
                  {/if}
                </div>
              {/each}
            </div>
          {/each}
        {/if}

        <!-- Pairs of addons: pair:<winner> = <loser> -->
        <h3>{$_("app.merge.pairsTitle")}</h3>
        <p class="muted small">{$_("app.merge.pairsHint")}</p>
        {#each pairRules as rule (rule.target)}
          {#each rule.value.split(", ").filter((l) => l) as loser}
            <div class="pair-row">
              <span>{$_("app.merge.pairLine", { values: { winner: rule.target, loser } })}</span>
              <Button size="slim" isDisabled={!canWrite} onclick={() => write(() => removePair(rule.target, loser, versionName))}>
                {$_("app.merge.remove")}
              </Button>
            </div>
          {/each}
        {/each}
        {#if addonIds.length > 1}
          <div class="pair-row">
            <select class="winner-select" disabled={!canWrite} bind:value={pairWinner}>
              <option value="">{$_("app.merge.pairWinner")}</option>
              {#each addonIds as id}
                <option value={id}>{id}</option>
              {/each}
            </select>
            <span>{$_("app.merge.pairOver")}</span>
            <select class="winner-select" disabled={!canWrite} bind:value={pairLoser}>
              <option value="">{$_("app.merge.pairLoser")}</option>
              {#each addonIds.filter((id) => id !== pairWinner) as id}
                <option value={id}>{id}</option>
              {/each}
            </select>
            <Button size="slim" isDisabled={!canWrite || !pairWinner || !pairLoser} onclick={addPair}>{$_("app.merge.add")}</Button>
          </div>
        {/if}

        {#if failedRules.length > 0}
          <h3>{$_("app.merge.rulesTitle")}</h3>
          <ul class="list">
            {#each failedRules as rule}
              <li class="notice">
                <span class="mono">
                  {rule.kind}:{rule.kind === "pair" ? `${rule.winner} = ${rule.loser}` : rule.kind === "atom" ? `${rule.file}|${rule.atom} = ${rule.winner}` : `${rule.file} = ${rule.winner}`}
                </span>
                {#if rule.note}— {rule.note}{/if}
              </li>
            {/each}
          </ul>
        {/if}

        <!-- Every file several layers give: file:<file> = <winner> -->
        {#if report.fileConflicts.length > 0}
          <button class="link" onclick={() => (showFiles = !showFiles)}>
            {$_("app.merge.fileConflicts", { values: { count: report.fileConflicts.length } })}
          </button>
          {#if showFiles}
            <p class="muted small">{$_("app.merge.fileRuleWarning")}</p>
            {#each report.fileConflicts as fc (fc.file)}
              <div class="file-row">
                <span class="mono">{fc.file}</span>
                <span class="small muted">
                  {$_("app.merge.fileLine", { values: { addons: fc.addons.join(", "), winner: winnerLabel(fc.winner), by: label("resolvedBy", fc.resolvedBy) } })}
                </span>
                <select
                  class="winner-select"
                  disabled={!canWrite}
                  value={fc.playerWinner ?? ""}
                  onchange={(e) => {
                    const value = (e.currentTarget as HTMLSelectElement).value;
                    write(() => setFileWinner(fc.file, value, versionName));
                  }}>
                  <option value="">{mergedFiles.has(fc.file) ? $_("app.merge.byMerge") : $_("app.merge.byOrder")}</option>
                  {#each fc.addons as addon}
                    <option value={addon}>{addon}</option>
                  {/each}
                  <option value={MERGE_CORE}>{$_("app.merge.winnerCore")}</option>
                  {#if fc.playerWinner && fc.playerWinner !== MERGE_CORE && !fc.addons.includes(fc.playerWinner)}
                    <option value={fc.playerWinner}>{fc.playerWinner}</option>
                  {/if}
                </select>
              </div>
            {/each}
          {/if}
        {/if}

        <!-- DLTX / XMLOverride patches on one atom: informational -->
        {#if report.patchConflicts.length > 0}
          <button class="link" onclick={() => (showPatches = !showPatches)}>
            {$_("app.merge.patchConflicts", { values: { count: report.patchConflicts.length } })}
          </button>
          {#if showPatches}
            <ul class="list">
              {#each report.patchConflicts as pc}
                <li>
                  <span class="mono">{pc.file} {pc.atom}</span> — {pc.addons.join(", ")} → {pc.winner}
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      {/if}
    </Scroll>
  {/if}
</div>

<PatchEditor
  request={editorRequest}
  {versionName}
  onSaved={(list) => {
    patchList = list;
    // The patch is put into addons.ltx and switched on: the warnings of the launch button read again
    addonsRevision.update((n) => n + 1);
  }}
  onClosed={() => (editorRequest = null)} />

<style>
  .merge_view {
    padding: 1.5rem;
    font-family: system-ui, sans-serif;
  }

  h2,
  h3,
  p,
  div,
  label,
  li,
  span {
    color: white;
  }

  h2 {
    margin: 0 0 1.5rem 0;
  }
  h3 {
    margin: 1.2rem 0 0.5rem 0;
    font-size: 1.05em;
  }

  .version-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 1rem;
  }
  .version-label {
    opacity: 0.85;
  }
  .version-select,
  .winner-select {
    -webkit-app-region: no-drag;
    padding: 0.3rem 0.5rem;
    font-size: 0.95rem;
    border: 1px solid #ccc;
    border-radius: 4px;
    background-color: rgba(255, 255, 255, 0.8);
    color: black;
  }
  .version-select {
    min-width: 240px;
  }
  .winner-select {
    min-width: 200px;
  }
  .version-select:disabled,
  .winner-select:disabled {
    opacity: 0.6;
  }

  .error {
    color: #f55858;
  }
  .notice {
    color: #f5c858;
  }
  .muted {
    opacity: 0.7;
  }
  .small {
    font-size: 0.9em;
    margin: 4px 0 0 0;
  }
  .small-inline {
    font-size: 0.85em;
  }
  .mono,
  .file {
    font-family: monospace;
  }
  .file {
    font-weight: bold;
  }

  .toggle {
    -webkit-app-region: no-drag;
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0.3rem 0 0.8rem 0;
    cursor: pointer;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
  }
  .tag {
    font-size: 0.8em;
    padding: 1px 8px;
    border-radius: 10px;
    background-color: rgba(61, 93, 236, 0.6);
  }
  .tag-muted {
    background-color: rgba(120, 120, 120, 0.5);
  }
  .tag-bad {
    background-color: rgba(200, 70, 70, 0.7);
  }

  .conflict {
    margin-top: 10px;
    padding: 8px 10px;
    border-left: 3px solid rgba(120, 120, 120, 0.7);
    background-color: rgba(0, 0, 0, 0.2);
  }
  .conflict-open {
    border-left-color: #f5c858;
  }
  .choose-row,
  .pair-row,
  .file-row {
    -webkit-app-region: no-drag;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-top: 6px;
  }
  .file-row {
    margin-bottom: 6px;
  }

  .list {
    font-size: 0.9em;
    padding-left: 1.2rem;
    margin: 4px 0;
  }

  .link {
    -webkit-app-region: no-drag;
    display: block;
    background: none;
    border: none;
    padding: 0;
    margin-top: 0.8rem;
    color: rgba(150, 170, 255, 1);
    cursor: pointer;
    font-size: 0.9em;
  }
</style>
