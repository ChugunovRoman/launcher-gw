<script lang="ts">
  // "Addon conflicts": the report of the merge of the last start (<$logs$>\addons_report.json) and the choices of the
  // player in appdata\addons.ltx [conflicts] — atom:, file:, pair: (plans/addons_api_support/15-merge-implementation.md
  // §4.4, §5.3–5.4, stage M11); the local compatibility patches addons\patch_<A>_<B> (§6.1): the editor of an atom
  // conflict (a sub-page of this screen) and the list of the patches with their state (patch_stale).
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { Plus, X, Pencil } from "lucide-svelte";

  import PatchEditor from "../Components/Merge/PatchEditor.svelte";
  import { Badge, Toggle, UiButton, EmptyState } from "../ui";
  import { SettingsPage, Section, SummaryBar, Callout, VersionContext, type NavItem, type SaveStatus } from "../ui/settings";

  import { localVersions } from "../store/main";
  import { addonsRevision } from "../store/addons";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { openSection } from "../store/menu";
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
  let pairWinner = $state("");
  let pairLoser = $state("");
  let patchList = $state<PatchListView | null>(null);
  let patchListError = $state("");
  let editorRequest = $state<PatchEditorRequest | null>(null);
  let lastSaved = $state<SaveStatus>(null);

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
      lastSaved = { tone: "ok", text: $_("ui.service.save.savedAt", { values: { time: new Date().toLocaleTimeString() } }) };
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

  let pairCount = $derived(pairRules.reduce((n, r) => n + r.value.split(", ").filter((l) => l).length, 0));
  let patchProblems = $derived(patchList?.patches.some((p) => p.files.some((f) => f.status !== "ok")) ?? false);
  let nav = $derived<NavItem[]>(
    report
      ? [
          { id: "merges", label: $_("app.merge.mergesTitle"), count: report.merges.length, problem: (summary?.unresolved ?? 0) > 0 || (summary?.fallback ?? 0) > 0 },
          { id: "files", label: $_("ui.service.mg.files"), count: report.fileConflicts.length },
          { id: "dltx", label: $_("ui.service.mg.dltx"), count: report.patchConflicts.length },
          { id: "pairs", label: $_("app.merge.pairsTitle"), count: pairCount },
          { id: "patches", label: $_("app.merge.patchList.title"), count: patchList?.patches.length ?? 0, problem: patchProblems },
          { id: "rules", label: $_("ui.service.mg.rules"), count: failedRules.length, problem: failedRules.length > 0, hidden: failedRules.length === 0 },
        ]
      : [],
  );
  let kpis = $derived(
    summary
      ? [
          { value: summary.files, label: $_("ui.service.mg.kpi.files") },
          { value: summary.merged, label: $_("ui.service.mg.kpi.merged") },
          { value: summary.fallback, label: $_("ui.service.mg.kpi.fallback"), tone: summary.fallback > 0 ? ("red" as const) : undefined },
          { value: summary.unresolved, label: $_("ui.service.mg.kpi.unresolved"), tone: summary.unresolved > 0 ? ("red" as const) : undefined },
          { value: summary.patchStale, label: $_("ui.service.mg.kpi.stale"), tone: summary.patchStale > 0 ? ("amber" as const) : undefined },
        ]
      : [],
  );
</script>

{#if editorRequest}
  <PatchEditor
    request={editorRequest}
    {versionName}
    onSaved={(list) => {
      patchList = list;
      // The patch is put into addons.ltx and switched on: the warnings of the launch button read again
      addonsRevision.update((n) => n + 1);
    }}
    onClosed={() => (editorRequest = null)} />
{:else}
  <SettingsPage
    over={$_("ui.service.over.setup")}
    title={$_("ui.nav.merge")}
    subtitle={$_("ui.service.mg.subtitle")}
    saveMode="auto"
    {nav}
    colWidth={1000}
    saveTitle={$_("ui.service.mg.saveTitle")}
    saveText={mergeState ? $_("ui.service.mg.saveText", { values: { path: mergeState.addonsLtxPath } }) : undefined}
    status={lastSaved}
    loading={busy && !mergeState}>
    {#snippet actions()}
      <VersionContext value={versionName} options={versionOptions} {busy} onchange={(n) => (versionName = n)} onRefresh={() => load(versionName)} />
    {/snippet}

    {#snippet bar()}
      {#if report}
        <SummaryBar
          caption={$_("ui.service.mg.report")}
          note={$_("app.merge.written", { values: { date: writtenAt(report.written), when: report.when } })}
          items={kpis} />
      {/if}
    {/snippet}

    {#snippet navFooter()}
      {#if mergeState?.rulesChangedAfterReport}
        <span class="footnote">{$_("app.merge.rulesChanged")}</span>
      {/if}
    {/snippet}

    {#if versionOptions.length === 0}
      <Callout tone="error" text={$_("app.merge.errors.MERGE_ERR_NO_VERSION")} />
    {/if}
    {#if opError}
      <Callout tone="error" text={opError} onclose={() => (opError = "")} />
    {/if}

    {#if mergeState}
      <!-- Page level notices, most important first -->
      {#if report && mergeState.unresolved > 0}
        {#if mergeState.strictLaunch}
          <Callout tone="error" text={$_("app.merge.strictOn", { values: { count: mergeState.unresolved } })} />
        {:else}
          <Callout
            tone="error"
            text={$_("app.merge.strictOff", { values: { count: mergeState.unresolved } })}
            action={{ label: $_("ui.service.mg.toRunParams"), onclick: () => openSection("runParams") }} />
        {/if}
      {:else if report && mergeState.strictLaunch}
        <Callout tone="ok" text={$_("app.merge.strictOnClean")} />
      {/if}
      {#if !mergeState.reportExists}
        <Callout tone="warn" text={$_("app.merge.noReport", { values: { path: mergeState.reportPath } })} />
      {:else if mergeState.reportError}
        <Callout tone="error" text={$_("app.merge.reportError", { values: { error: mergeState.reportError } })} />
      {/if}
      {#if mergeState.addonsLtxError}
        <Callout tone="error" text={$_("app.merge.addonsLtxError", { values: { error: mergeState.addonsLtxError } })} />
      {/if}
      {#if report && report.unread > 0}
        <Callout tone="error" text={$_("app.merge.reportUnread", { values: { count: report.unread } })} />
      {/if}
      {#if mergeState.gameRunning}
        <Callout tone="info" text={$_("app.merge.gameRunning")} />
      {/if}
      {#if report && mergeState.reportNewer}
        <Callout tone="info" text={$_("app.merge.reportNewer")} />
      {/if}
      {#if report && mergeState.contentNotBuilt}
        <Callout tone="warn" text={$_("app.merge.contentNotBuilt")} />
      {/if}
      {#if report && !summary}
        <Callout tone="info" text={$_("app.merge.noMergeInEngine")} />
      {/if}
      {#if summary && summary.guessedAddons > 0}
        <Callout tone="warn" text={$_("app.merge.guessedAddons", { values: { count: summary.guessedAddons } })} />
      {/if}

      {#if report}
        <!-- 1. The files several addons replace -->
        <Section id="merges" title={$_("app.merge.mergesTitle")} count={report.merges.length} problem={(summary?.unresolved ?? 0) > 0} filterable={false} flush>
          {#snippet actions()}
            <Toggle bind:checked={onlyProblems} label={$_("app.merge.onlyProblems")} />
            {#if onlyProblems && hiddenMerges > 0}
              <span class="dim">{$_("app.merge.hiddenCount", { values: { count: hiddenMerges } })}</span>
            {/if}
          {/snippet}
          {#if merges.length === 0}
            <p class="none">{(report.merges.length ?? 0) === 0 ? $_("app.merge.noMerges") : $_("app.merge.noProblems")}</p>
          {/if}
          {#each merges as m (m.file)}
            <div class="file">
              <div class="head">
                <span class="path">{m.file}</span>
                <Badge>{m.kind}</Badge>
                <Badge tone={m.status === "fallback" ? "red" : m.status.startsWith("merged") ? "green" : "neutral"}>{label("status", m.status)}</Badge>
                {#if m.note}<Badge>{label("notes", m.note)}</Badge>{/if}
                {#if m.cached}<Badge>{$_("app.merge.cached")}</Badge>{/if}
                <span class="addons">{$_("app.merge.addons", { values: { list: m.addons.join(", ") } })}</span>
              </div>
              {#if m.atomsMerged > 0 || m.adjacent > 0}
                <p class="dim">{$_("app.merge.atoms", { values: { merged: m.atomsMerged, adjacent: m.adjacent } })}</p>
              {/if}
              {#if m.status === "fallback"}
                <p class="err">{$_("app.merge.fallbackHint", { values: { error: m.error || m.note } })}</p>
              {/if}
              {#if m.status === "skipped" && m.note === "file_rule"}
                <p class="dim">{$_("app.merge.fileRuleHint")}</p>
              {/if}

              {#each m.addons.filter((a) => (m.ancestors[a] ?? "base") !== "base") as addon}
                {@const ancestor = ancestorKind(m.ancestors[addon])}
                <p class:warn={ancestor.key !== "delta"}>
                  {$_(`app.merge.ancestors.${ancestor.key}`, { values: { addon, tag: ancestor.tag } })}
                </p>
              {/each}

              {#each m.patches as patch (patch.id)}
                <p class:warn={patch.status !== "applied"}>
                  {$_("app.merge.patch", { values: { id: patch.id, targets: patch.targets.join(", "), status: label("patchStatus", patch.status) } })}
                  {#if patch.staleTargets.length > 0}
                    — {$_("app.merge.patchStale", { values: { list: patch.staleTargets.join(", ") } })}
                  {/if}
                  {#if patch.note}<span class="dim"> ({patch.note})</span>{/if}
                </p>
              {/each}

              {#if m.rebaseConflicts.length > 0}
                <p class="warn">{$_("app.merge.rebaseTitle")}</p>
                <!-- atom:<file>|<atom> = core takes the base variant, = <addon> keeps the addon edit (the engine reads
                     "@gap X" and "X" as one atom; the backend writes "X"). When the rebase itself served the base
                     (addonChoosable false) the addon edit has no place in it: only core resolves the conflict -->
                {#each m.rebaseConflicts as rc}
                  <div class="conflict" class:open={rc.unresolved}>
                    <div class="head">
                      {#if rc.unresolved}<Badge tone="red">{$_("app.merge.unresolved")}</Badge>{/if}
                      <span class="mono">{rc.atom}</span>
                      <span class="dim">{rc.addon}</span>
                    </div>
                    <p>
                      {$_("app.merge.rebaseLine", {
                        values: { reason: label("rebase", rc.reason), winner: winnerLabel(rc.winner), by: label("resolvedBy", rc.resolvedBy) },
                      })}
                      {#if rc.note}<span class="dim"> ({rc.note})</span>{/if}
                    </p>
                    {#if rc.choosable}
                      <div class="row">
                        <span class="lbl">{$_("app.merge.chooseAtom")}</span>
                        <select
                          class="ui-select sel"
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
                        <p class="dim">{$_("app.merge.rebaseAddonNoPlace")}</p>
                      {/if}
                    {/if}
                  </div>
                {/each}
              {/if}

              <!-- Keyed by the position too: two conflicts of one file may carry the same label (the report repeats it) -->
              {#each m.conflicts as c, i (`${i}:${c.atom}`)}
                <div class="conflict" class:open={c.unresolved}>
                  <div class="head">
                    {#if c.unresolved}<Badge tone="red">{$_("app.merge.unresolved")}</Badge>{/if}
                    {#if c.patchStale}<Badge tone="red">{$_("app.merge.patchStaleTag")}</Badge>{/if}
                    <span class="mono">{c.atom}</span>
                    {#if c.baseLine > 0}
                      <span class="dim">{$_("app.merge.baseLine", { values: { line: c.baseLine } })}</span>
                    {:else}
                      <span class="dim">{$_("app.merge.newAtom")}</span>
                    {/if}
                  </div>
                  <p>
                    {$_("app.merge.conflictLine", {
                      values: { addons: c.addons.join(", "), winner: winnerLabel(c.winner), by: label("resolvedBy", c.resolvedBy) },
                    })}
                    {#if c.lost.length > 0}
                      {$_("app.merge.lost", { values: { list: c.lost.join(", ") } })}
                    {/if}
                  </p>
                  <div class="row">
                    <span class="lbl">{$_("app.merge.chooseAtom")}</span>
                    <select
                      class="ui-select sel"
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
                    {#if patchable(c)}
                      <!-- The editor needs the plan of gw_merge (the sides of the targets): none — the reason is told in the patches section -->
                      <UiButton size="sm" icon={Pencil} disabled={busy || !!patchList?.unavailable} title={$_("app.merge.patchList.createHint")} onclick={() => openConflictEditor(m.file, c)}>
                        {ownPatchOf(patchList, c.addons) ? $_("app.merge.patchList.edit") : $_("app.merge.patchList.create")}
                      </UiButton>
                    {/if}
                  </div>
                  {#if patchable(c)}<p class="dim">{$_("app.merge.patchList.createHint")}</p>{/if}
                </div>
              {/each}
            </div>
          {/each}
        </Section>

        <!-- 2. Every file several layers give: file:<file> = <winner> -->
        <Section id="files" title={$_("ui.service.mg.files")} count={report.fileConflicts.length} hint={$_("app.merge.fileRuleWarning")} filterable={false} flush>
          {#if report.fileConflicts.length === 0}
            <p class="none">{$_("ui.service.mg.noFileConflicts")}</p>
          {/if}
          {#each report.fileConflicts as fc (fc.file)}
            <div class="line">
              <div class="lt">
                <span class="mono">{fc.file}</span>
                <span class="dim">
                  {$_("app.merge.fileLine", { values: { addons: fc.addons.join(", "), winner: winnerLabel(fc.winner), by: label("resolvedBy", fc.resolvedBy) } })}
                </span>
              </div>
              <select
                class="ui-select sel"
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
        </Section>

        <!-- 3. DLTX / XMLOverride patches on one atom: informational -->
        <Section id="dltx" title={$_("ui.service.mg.dltx")} count={report.patchConflicts.length} hint={$_("ui.service.mg.dltxHint")} filterable={false} flush>
          {#if report.patchConflicts.length === 0}
            <p class="none">{$_("ui.service.mg.noDltx")}</p>
          {/if}
          {#each report.patchConflicts as pc}
            <div class="line">
              <div class="lt">
                <span class="mono">{pc.file} {pc.atom}</span>
                <span class="dim">{pc.addons.join(", ")} → {pc.winner}</span>
              </div>
            </div>
          {/each}
        </Section>

        <!-- 4. Pairs of addons: pair:<winner> = <loser> -->
        <Section id="pairs" title={$_("app.merge.pairsTitle")} count={pairCount} hint={$_("app.merge.pairsHint")} filterable={false} flush>
          {#each pairRules as rule (rule.target)}
            {#each rule.value.split(", ").filter((l) => l) as loser}
              <div class="line">
                <span>{$_("app.merge.pairLine", { values: { winner: rule.target, loser } })}</span>
                <UiButton size="sm" variant="ghost" icon={X} disabled={!canWrite} onclick={() => write(() => removePair(rule.target, loser, versionName))}>
                  {$_("app.merge.remove")}
                </UiButton>
              </div>
            {/each}
          {/each}
          {#if addonIds.length > 1}
            <div class="line add">
              <select class="ui-select sel" disabled={!canWrite} bind:value={pairWinner}>
                <option value="">{$_("app.merge.pairWinner")}</option>
                {#each addonIds as id}
                  <option value={id}>{id}</option>
                {/each}
              </select>
              <span class="dim">{$_("app.merge.pairOver")}</span>
              <select class="ui-select sel" disabled={!canWrite} bind:value={pairLoser}>
                <option value="">{$_("app.merge.pairLoser")}</option>
                {#each addonIds.filter((id) => id !== pairWinner) as id}
                  <option value={id}>{id}</option>
                {/each}
              </select>
              <UiButton size="sm" icon={Plus} disabled={!canWrite || !pairWinner || !pairLoser} onclick={addPair}>{$_("app.merge.add")}</UiButton>
            </div>
          {:else if pairRules.length === 0}
            <p class="none">{$_("ui.service.mg.noPairs")}</p>
          {/if}
        </Section>
      {/if}

      <!-- 5. Compatibility patches ([addon] patches): their fragments and patch_stale; the launcher's ones can be edited -->
      <Section id="patches" title={$_("app.merge.patchList.title")} count={patchList?.patches.length ?? 0} hint={$_("app.merge.patchList.hint")} problem={patchProblems} filterable={false}>
        {#if patchListError}
          <Callout tone="error" text={patchListError} />
        {/if}
        {#if patchList}
          {#if patchList.unavailable}
            {@const notice = unavailableText(patchList.unavailableReason, patchList.unavailableDetail)}
            <Callout tone="warn" title={$_(notice.key, { values: notice.values })} text={$_("app.merge.patchList.unavailable")} />
          {/if}
          {#if patchList.gameTooOld}
            <Callout tone="error" text={`${$_("app.addons.errors.ADDONS_ERR_GAME_TOO_OLD")} ${patchList.gameTooOld}`} />
          {/if}
          {#if patchList.patches.length === 0}
            <p class="none flat">{$_("app.merge.patchList.none")}</p>
          {/if}
          {#each patchList.patches as p (p.id)}
            <div class="conflict" class:open={p.files.some((f) => f.status !== "ok")}>
              <div class="head">
                <span class="mono">{p.id}</span>
                {#if p.name}<span>{p.name}</span>{/if}
                <Badge tone={p.enabled ? "green" : "neutral"}>{p.enabled ? $_("app.merge.patchList.enabled") : $_("app.merge.patchList.disabled")}</Badge>
                <Badge>{p.own ? $_("app.merge.patchList.own") : $_("app.merge.patchList.foreign")}</Badge>
              </div>
              <p class="dim">{$_("app.merge.patchList.targets", { values: { list: p.targets.join(", ") } })}</p>
              {#if p.files.length === 0}
                <p class="dim">{$_("app.merge.patchList.noFragments")}</p>
              {/if}
              {#each p.files as f (f.file)}
                {@const status = fragmentStatusText(f, $_("app.merge.winnerCore"))}
                <div class="row">
                  <span class="mono">{f.file}</span>
                  <span class:warn={f.status !== "ok"} class:ok={f.status === "ok"}>
                    {$_(status.key, { values: status.values, default: f.status })}
                  </span>
                  <!-- A patch file mod_* is never merged: the editor refuses it -->
                  {#if p.own && f.reason !== "patchFile"}
                    <UiButton size="sm" icon={Pencil} disabled={busy || patchList.unavailable} onclick={() => openPatchFile(f.file, p.id)}>{$_("app.merge.patchList.editFile")}</UiButton>
                  {/if}
                </div>
              {/each}
            </div>
          {/each}
        {/if}
      </Section>

      <!-- 6. Rules which did not fire -->
      {#if failedRules.length > 0}
        <Section id="rules" title={$_("app.merge.rulesTitle")} count={failedRules.length} problem filterable={false}>
          <ul class="list">
            {#each failedRules as rule}
              <li>
                <span class="mono">
                  {rule.kind}:{rule.kind === "pair" ? `${rule.winner} = ${rule.loser}` : rule.kind === "atom" ? `${rule.file}|${rule.atom} = ${rule.winner}` : `${rule.file} = ${rule.winner}`}
                </span>
                {#if rule.note}— {rule.note}{/if}
              </li>
            {/each}
          </ul>
        </Section>
      {/if}
    {:else if !busy && versionOptions.length > 0 && !opError}
      <EmptyState title={$_("ui.service.mg.noData")} />
    {/if}
  </SettingsPage>
{/if}

<style>
  .file {
    padding: 10px 12px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .file:last-child {
    border-bottom: none;
  }
  .file p,
  .conflict p {
    margin: 4px 0 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    overflow-wrap: anywhere;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 8px;
  }
  .path {
    font-family: var(--f-mono);
    font-size: var(--fs-md);
    color: var(--c-text);
    overflow-wrap: anywhere;
  }
  .addons {
    margin-left: auto;
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    color: var(--c-text);
    overflow-wrap: anywhere;
  }
  .conflict {
    margin-top: 10px;
    padding: 8px 10px;
    border-left: 2px solid var(--c-line-2);
    background: rgba(0, 0, 0, 0.18);
  }
  .conflict.open {
    border-left-color: var(--c-red);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 10px;
    margin-top: 8px;
    font-size: var(--fs-sm);
  }
  .lbl {
    color: var(--c-text-2);
  }
  .sel {
    min-width: 220px;
    max-width: 100%;
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px 12px;
    min-height: 40px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .line:last-child {
    border-bottom: none;
  }
  .line.add {
    justify-content: flex-start;
  }
  .lt {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1 1 300px;
  }
  .dim {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .warn {
    color: var(--c-yellow) !important;
  }
  .ok {
    color: var(--c-green);
  }
  .err {
    color: var(--c-red-hi) !important;
  }
  .none {
    margin: 0;
    padding: 14px 12px;
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .none.flat {
    padding: 8px 0;
  }
  .list {
    margin: 6px 0;
    padding-left: 18px;
    font-size: var(--fs-sm);
    color: var(--c-yellow);
  }
  .footnote {
    color: var(--c-yellow);
    font-size: var(--fs-sm);
    line-height: 1.35;
  }
</style>
