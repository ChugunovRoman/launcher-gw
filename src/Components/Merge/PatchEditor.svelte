<script lang="ts">
  // The editor of a local compatibility patch (plans/addons_api_support/15-merge-implementation.md §6.1, 13 §4.7;
  // stage M11): one fragment merge\gamedata\<file> of addons\patch_<A>_<B> ([addon] patches = A, B). The variants of the
  // atom (the base and every addon of the conflict, from gw_merge) side by side, the fragment the player edits, the
  // preview (the fragment checked alone, the file merged with it), the save (the folder, merge\targets.ltx, the line of
  // appdata\addons.ltx — trust = local, enabled). The addons themselves are never changed.
  // Shown as a sub-page of the "Merge" screen (was a modal): "Back" returns to the report.
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { ArrowLeft, Eye, Save, ArrowDownToLine } from "lucide-svelte";
  import { UiButton } from "../../ui";
  import { Section, Callout } from "../../ui/settings";
  import { unavailableText, type AddonWarning } from "../../lib/addons";
  import { MERGE_CORE } from "../../lib/merge";
  import {
    VARIANT_ERRORS,
    fragmentStatusText,
    fragmentWithAtom,
    openPatchEditor,
    patchError,
    previewPatch,
    savePatch,
    type AtomVariant,
    type PatchEditorRequest,
    type PatchEditorState,
    type PatchListView,
    type PatchPreview,
  } from "../../lib/mergePatch";

  let {
    request,
    versionName,
    onSaved,
    onClosed,
  }: {
    request: PatchEditorRequest | null;
    versionName: string;
    /** A save went through: the list of the patches now. */
    onSaved: (list: PatchListView) => void;
    onClosed: () => void;
  } = $props();

  let loading = $state(false);
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");
  let editor = $state<PatchEditorState | null>(null);
  let name = $state("");
  let fragment = $state("");
  let preview = $state<PatchPreview | null>(null);
  let previewFor = $state("");
  let showMerged = $state(false);
  let saved = $state(false);
  let warnings = $state<AddonWarning[]>([]);
  let closed = false;
  // The request the editor is loaded for: a load answered after another request (a fast switch, a close) is dropped
  let loadSeq = 0;

  let variants = $derived(editor?.variants?.variants ?? []);
  let previewOld = $derived(!!preview && previewFor !== fragment);
  // No gw_merge plan: the sides of the targets (their fingerprints) are not known — no save (the backend refuses it too)
  let canSave = $derived(!!editor && !busy && !loading && !editor.gameTooOld && !editor.unavailable && fragment.trim().length > 0);

  $effect(() => {
    const r = request;
    if (r) {
      untrack(() => {
        closed = false;
        load(r);
      });
    } else {
      loadSeq++;
    }
  });

  function errorText(e: unknown): string {
    console.error("merge patch:", e);
    const { key, detail } = patchError(e);
    return `${$_(key)} ${detail}`.trim();
  }

  async function load(r: PatchEditorRequest) {
    const seq = ++loadSeq;
    loading = true;
    error = "";
    notice = "";
    editor = null;
    preview = null;
    previewFor = "";
    showMerged = false;
    saved = false;
    warnings = [];
    try {
      const state = await openPatchEditor(r, versionName);
      if (seq !== loadSeq) return;
      editor = state;
      fragment = state.fragment;
      name = state.name || $_("app.merge.patchEditor.defaultName", { values: { addons: state.targets.join(" + ") } });
    } catch (e) {
      if (seq === loadSeq) error = errorText(e);
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  function ownerLabel(v: AtomVariant): string {
    return v.base ? $_("app.merge.patchEditor.baseVariant") : v.owner;
  }

  function variantsErrorText(code: string): string {
    return VARIANT_ERRORS.includes(code) ? $_(`app.merge.patchEditor.variantsErrors.${code}`) : $_("app.merge.patchEditor.variantsErrors.failed", { values: { error: code } });
  }

  // The variant is placed into the fragment as it is when the answer comes: text typed (or another variant taken)
  // meanwhile is not overwritten — the variant is placed again into the newer text
  async function take(v: AtomVariant) {
    const state = editor;
    const seq = loadSeq;
    if (!state?.atom || !v.present || busy) return;
    notice = "";
    try {
      for (;;) {
        const before = fragment;
        const result = await fragmentWithAtom(state.file, before, state.atom, v.text, state.variants?.ltxHeader ?? null);
        if (seq !== loadSeq) return; // another patch is open now (or the editor is closed)
        if (fragment === before) {
          fragment = result;
          return;
        }
      }
    } catch (e) {
      if (seq === loadSeq) notice = errorText(e);
    }
  }

  async function runPreview() {
    const state = editor;
    const seq = loadSeq;
    if (!state || busy || !fragment.trim()) return;
    busy = true;
    error = "";
    const text = fragment;
    try {
      const result = await previewPatch(state, text, versionName);
      if (seq !== loadSeq) return; // another patch is open now (or the editor is closed)
      preview = result;
      previewFor = text;
      showMerged = false;
    } catch (e) {
      if (seq === loadSeq) error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function save() {
    const state = editor;
    const seq = loadSeq;
    if (!state || !canSave) return;
    busy = true;
    error = "";
    try {
      const result = await savePatch(state, name, fragment, versionName);
      onSaved(result.list);
      if (seq !== loadSeq) return; // another patch is open now (or the editor is closed): only the list is new
      editor = { ...state, exists: true, fragmentExists: true, fragmentState: result.fragmentState };
      warnings = result.warnings;
      saved = true;
    } catch (e) {
      if (seq === loadSeq) error = errorText(e);
    } finally {
      busy = false;
    }
  }

  function onClose() {
    if (closed) return;
    closed = true;
    loadSeq++;
    onClosed();
  }

  function close() {
    if (busy) return;
    onClose();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && !(e.target instanceof HTMLTextAreaElement) && !(e.target instanceof HTMLInputElement)) close();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="pe">
  <div class="head">
    <button class="back" disabled={busy} onclick={close}><ArrowLeft size={14} />{$_("ui.service.mg.backToReport")}</button>
    <div class="titles">
      <div class="over">{$_("ui.nav.merge")}</div>
      <h1>{$_("app.merge.patchEditor.title", { values: { id: editor?.id ?? "" } })}</h1>
      <div class="sub">{$_("app.merge.patchEditor.hint")}</div>
    </div>
  </div>

  <div class="scroll">
    <div class="col">
      {#if loading}
        <div class="skel"></div>
        <p class="dim">{$_("app.merge.patchEditor.loading")}</p>
      {/if}
      {#if error}
        <Callout tone="error" text={error} />
      {/if}

      {#if editor}
        <Section id="pe-info" title={$_("ui.service.mg.patchInfo")} filterable={false}>
          <p class="line">
            {$_("app.merge.patchEditor.fileLine", { values: { file: editor.file, targets: editor.targets.join(", ") } })}
            {#if editor.atom}<br />{$_("app.merge.patchEditor.atomLine", { values: { atom: editor.atom } })}{/if}
          </p>
          {#if editor.sides.length > 0}
            <p class="dim">{$_("app.merge.patchEditor.sides", { values: { list: editor.sides.join(", ") } })}</p>
          {/if}
          {#if editor.fragmentState}
            {@const status = fragmentStatusText(editor.fragmentState, $_("app.merge.winnerCore"))}
            <p class:warn={editor.fragmentState.status !== "ok"} class:ok={editor.fragmentState.status === "ok"}>
              {$_(status.key, { values: status.values, default: editor.fragmentState.status })}
            </p>
          {/if}
          {#if editor.unavailable}
            {@const un = unavailableText(editor.unavailableReason, editor.unavailableDetail)}
            <Callout tone="warn" title={$_(un.key, { values: un.values })} text={$_("app.merge.patchEditor.unavailable")} />
          {/if}
          {#if editor.gameTooOld}
            <Callout tone="error" text={`${$_("app.addons.errors.ADDONS_ERR_GAME_TOO_OLD")} ${editor.gameTooOld}`} />
          {/if}
          {#if editor.ruleWinner}
            <Callout
              tone="warn"
              text={$_("app.merge.patchEditor.ruleWins", { values: { winner: editor.ruleWinner === MERGE_CORE ? $_("app.merge.winnerCore") : editor.ruleWinner } })} />
          {/if}
          <label class="name-row">
            <span class="lbl">{$_("app.merge.patchEditor.name")}</span>
            <input class="ui-input" type="text" maxlength="200" bind:value={name} disabled={busy} />
          </label>
        </Section>

        {#if editor.atom}
          <Section id="pe-variants" title={$_("app.merge.patchEditor.variantsTitle")} filterable={false}>
            {#if editor.variantsError}
              <p class="warn">{variantsErrorText(editor.variantsError)}</p>
            {:else if editor.variants}
              {#if editor.variants.withoutBase}
                <p class="dim">{$_("app.merge.patchEditor.withoutBase")}</p>
              {/if}
              <div class="variants" style="grid-template-columns: repeat({Math.min(variants.length, 3)}, minmax(0, 1fr));">
                {#each variants as v (v.owner)}
                  <div class="variant">
                    <div class="variant-head">
                      <span class="mono">{ownerLabel(v)}</span>
                      <UiButton size="sm" icon={ArrowDownToLine} disabled={busy || !v.present} onclick={() => take(v)}>{$_("app.merge.patchEditor.take")}</UiButton>
                    </div>
                    {#if v.present}
                      <textarea class="code" rows="10" readonly value={v.text}></textarea>
                    {:else}
                      <p class="dim">{v.base ? $_("app.merge.patchEditor.noBaseAtom") : $_("app.merge.patchEditor.deleted")}</p>
                    {/if}
                  </div>
                {/each}
              </div>
            {/if}
          </Section>
        {/if}

        <Section id="pe-fragment" title={$_("app.merge.patchEditor.fragmentTitle", { values: { file: editor.file } })} filterable={false}>
          <p class="dim">{$_(`app.merge.patchEditor.fragmentHint.${editor.kind}`, { default: $_("app.merge.patchEditor.fragmentHint.other") })}</p>
          <textarea class="code fragment" rows="14" spellcheck="false" bind:value={fragment} disabled={busy}></textarea>
          {#if notice}
            <p class="warn">{notice}</p>
          {/if}
        </Section>

        {#if preview}
          <Section id="pe-preview" title={$_("app.merge.patchEditor.previewTitle")} filterable={false}>
            <div class="preview" class:preview-old={previewOld}>
              {#if previewOld}
                <p class="dim">{$_("app.merge.patchEditor.previewOld")}</p>
              {/if}
              {#if preview.fragmentChecked}
                {#if preview.fragmentError}
                  <p class="err">{$_("app.merge.patchEditor.fragmentBad", { values: { error: preview.fragmentError } })}</p>
                {:else}
                  <p class="ok">{$_("app.merge.patchEditor.fragmentOk")}</p>
                {/if}
              {/if}
              {#if preview.state === "merged"}
                <p>
                  {$_("app.merge.patchEditor.mergedLine", {
                    values: { status: $_(`app.merge.status.${preview.status}`, { default: preview.status }), unresolved: preview.unresolved },
                  })}
                </p>
                {#if editor.atom}
                  {#if !preview.atomFound}
                    <p class="dim">{$_("app.merge.patchEditor.atomNoConflict", { values: { atom: editor.atom } })}</p>
                  {:else if preview.atomResolvedBy === "patch"}
                    <p class="ok">{$_("app.merge.patchEditor.atomByPatch", { values: { atom: editor.atom } })}</p>
                  {:else}
                    <p class="warn">
                      {$_("app.merge.patchEditor.atomNotByPatch", {
                        values: { atom: editor.atom, by: $_(`app.merge.resolvedBy.${preview.atomResolvedBy}`, { default: preview.atomResolvedBy }) },
                      })}
                    </p>
                  {/if}
                {/if}
                {#if editor.kind === "script"}
                  <p class:dim={preview.luaChecked} class:warn={!preview.luaChecked}>
                    {preview.luaChecked ? $_("app.merge.patchEditor.luaChecked") : $_("app.merge.patchEditor.luaNotChecked")}
                  </p>
                {/if}
                {#if preview.error}
                  <p class="err">{preview.error}</p>
                {/if}
                {#each preview.conflicts as c}
                  <p class="mono" class:warn={c.unresolved}>
                    {c.atom} — {c.addons.join(", ")} → {c.winner === MERGE_CORE ? $_("app.merge.winnerCore") : c.winner} ({$_(`app.merge.resolvedBy.${c.resolvedBy}`, {
                      default: c.resolvedBy,
                    })})
                  </p>
                {/each}
                <button class="ui-link small" onclick={() => (showMerged = !showMerged)}>
                  {showMerged ? $_("app.merge.patchEditor.hideMerged") : $_("app.merge.patchEditor.showMerged")}
                </button>
                {#if showMerged}
                  <textarea class="code" rows="14" readonly value={preview.merged}></textarea>
                  {#if preview.mergedTruncated}
                    <p class="dim">{$_("app.merge.patchEditor.mergedTruncated")}</p>
                  {/if}
                {/if}
              {:else if preview.state === "failed"}
                <p class="err">{$_("app.merge.patchEditor.previewStates.failed", { values: { error: preview.error } })}</p>
              {:else if preview.state === "notMerged"}
                <p class="warn">
                  {$_(`app.merge.patchEditor.previewStates.notMerged.${preview.reason === "patchFile" ? "patchFile" : "fileRule"}`, {
                    values: { winner: preview.error === MERGE_CORE ? $_("app.merge.winnerCore") : preview.error },
                  })}
                </p>
              {:else}
                <p class="warn">{$_(`app.merge.patchEditor.previewStates.${preview.state}`, { values: { error: preview.error }, default: preview.state })}</p>
              {/if}
            </div>
          </Section>
        {/if}
      {/if}
    </div>
  </div>

  <div class="bar">
    <div class="status">
      {#if saved && editor}
        <span class="ok">{$_("app.merge.patchEditor.saved", { values: { id: editor.id } })}</span>
        {#each warnings as w}
          <span class="warn">{$_(w.id, { values: { addon: w.addon, detail: w.detail }, default: w.id })} {w.detail}</span>
        {/each}
      {:else}
        <span class="dim">{$_("ui.service.mg.patchSaveHint")}</span>
      {/if}
    </div>
    <UiButton size="sm" variant="ghost" disabled={busy} onclick={close}>{$_("app.merge.patchEditor.close")}</UiButton>
    <UiButton size="sm" icon={Eye} disabled={!editor || busy || loading || !fragment.trim()} onclick={runPreview}>{$_("app.merge.patchEditor.preview")}</UiButton>
    <UiButton size="sm" variant="primary" icon={Save} loading={busy && !!editor} disabled={!canSave} onclick={save}>{$_("app.merge.patchEditor.save")}</UiButton>
  </div>
</div>

<style>
  .pe {
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 18px 24px 12px;
  }
  .head,
  .scroll,
  .bar {
    width: 100%;
    max-width: 1440px;
  }
  .back {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    cursor: pointer;
    margin-bottom: 6px;
  }
  .back:hover:not(:disabled) {
    color: var(--c-amber-hi);
  }
  .over {
    font-size: var(--fs-xs);
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  h1 {
    margin: 0;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-2xl);
    line-height: 1.15;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--c-text);
    overflow-wrap: anywhere;
  }
  .sub {
    color: var(--c-text-2);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding-right: 6px;
  }
  .col {
    max-width: 1100px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-bottom: 8px;
  }
  p {
    margin: 4px 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    overflow-wrap: anywhere;
  }
  .line {
    color: var(--c-text);
    font-size: var(--fs-md);
  }
  .dim {
    color: var(--c-text-3);
  }
  .warn {
    color: var(--c-yellow);
  }
  .err {
    color: var(--c-red-hi);
  }
  .ok {
    color: var(--c-green);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .name-row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 10px 0 4px;
  }
  .name-row input {
    flex: 1;
    min-width: 0;
  }
  .lbl {
    color: var(--c-text-2);
    white-space: nowrap;
  }
  .variants {
    display: grid;
    gap: 8px;
    margin-top: 6px;
  }
  .variant {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .variant-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .code {
    width: 100%;
    box-sizing: border-box;
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    tab-size: 2;
    white-space: pre;
    overflow: auto;
    resize: vertical;
    padding: 8px;
    border: 1px solid var(--c-line-2);
    background: #0d0f10;
    color: var(--c-text);
    outline: none;
  }
  .code:focus {
    border-color: var(--c-amber);
  }
  .fragment {
    margin-top: 6px;
    background: #0a0b0c;
  }
  .preview {
    padding: 4px 0 4px 10px;
    border-left: 2px solid var(--c-green);
  }
  .preview-old {
    border-left-color: var(--c-line-2);
  }
  .skel {
    height: 140px;
    border: 1px solid var(--c-line);
    background: linear-gradient(90deg, var(--c-panel) 0%, var(--c-panel-2) 50%, var(--c-panel) 100%);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 44px;
    padding: 6px 12px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    flex: none;
  }
  .status {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: var(--fs-sm);
  }
</style>
