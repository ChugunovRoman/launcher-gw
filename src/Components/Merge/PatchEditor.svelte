<script lang="ts">
  // The editor of a local compatibility patch (plans/addons_api_support/15-merge-implementation.md §6.1, 13 §4.7;
  // stage M11): one fragment merge\gamedata\<file> of addons\patch_<A>_<B> ([addon] patches = A, B). The variants of the
  // atom (the base and every addon of the conflict, from gw_merge) side by side, the fragment the player edits, the
  // preview (the fragment checked alone, the file merged with it), the save (the folder, merge\targets.ltx, the line of
  // appdata\addons.ltx — trust = local, enabled). The addons themselves are never changed.
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import Modal from "../../Dialogs/Base.svelte";
  import Button from "../Button.svelte";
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

  let show = $state(false);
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
        show = true;
        load(r);
      });
    } else {
      show = false;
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
    onClosed();
  }

  function close() {
    if (busy) return;
    show = false;
    onClose();
  }
</script>

<Modal bind:showModal={show} {onClose} maxWidth="1200px">
  {#snippet header()}
    <span class="title">{$_("app.merge.patchEditor.title", { values: { id: editor?.id ?? "" } })}</span>
  {/snippet}

  {#if loading}
    <p class="muted">{$_("app.merge.patchEditor.loading")}</p>
  {/if}
  {#if error}
    <p class="error">{error}</p>
  {/if}

  {#if editor}
    <p class="small">{$_("app.merge.patchEditor.hint")}</p>
    <p class="small">
      {$_("app.merge.patchEditor.fileLine", { values: { file: editor.file, targets: editor.targets.join(", ") } })}
      {#if editor.atom}<br />{$_("app.merge.patchEditor.atomLine", { values: { atom: editor.atom } })}{/if}
    </p>
    {#if editor.sides.length > 0}
      <p class="small muted">{$_("app.merge.patchEditor.sides", { values: { list: editor.sides.join(", ") } })}</p>
    {/if}
    {#if editor.fragmentState}
      {@const status = fragmentStatusText(editor.fragmentState, $_("app.merge.winnerCore"))}
      <p class="small" class:notice={editor.fragmentState.status !== "ok"}>
        {$_(status.key, { values: status.values, default: editor.fragmentState.status })}
      </p>
    {/if}
    {#if editor.unavailable}
      {@const notice = unavailableText(editor.unavailableReason, editor.unavailableDetail)}
      <p class="notice small" title={editor.unavailableDetail}>{$_(notice.key, { values: notice.values })}</p>
      <p class="muted small">{$_("app.merge.patchEditor.unavailable")}</p>
    {/if}
    {#if editor.gameTooOld}
      <p class="error small">{$_("app.addons.errors.ADDONS_ERR_GAME_TOO_OLD")} {editor.gameTooOld}</p>
    {/if}
    {#if editor.ruleWinner}
      <p class="notice small">{$_("app.merge.patchEditor.ruleWins", { values: { winner: editor.ruleWinner === MERGE_CORE ? $_("app.merge.winnerCore") : editor.ruleWinner } })}</p>
    {/if}

    <label class="name-row">
      <span class="small">{$_("app.merge.patchEditor.name")}</span>
      <input class="input" type="text" maxlength="200" bind:value={name} disabled={busy} />
    </label>

    {#if editor.atom}
      <h4>{$_("app.merge.patchEditor.variantsTitle")}</h4>
      {#if editor.variantsError}
        <p class="notice small">{variantsErrorText(editor.variantsError)}</p>
      {:else if editor.variants}
        {#if editor.variants.withoutBase}
          <p class="muted small">{$_("app.merge.patchEditor.withoutBase")}</p>
        {/if}
        <div class="variants" style="grid-template-columns: repeat({Math.min(variants.length, 4)}, minmax(0, 1fr));">
          {#each variants as v (v.owner)}
            <div class="variant">
              <div class="variant-head">
                <span class="mono">{ownerLabel(v)}</span>
                <Button size="slim" isDisabled={busy || !v.present} onclick={() => take(v)}>{$_("app.merge.patchEditor.take")}</Button>
              </div>
              {#if v.present}
                <textarea class="code" rows="10" readonly value={v.text}></textarea>
              {:else}
                <p class="muted small">{v.base ? $_("app.merge.patchEditor.noBaseAtom") : $_("app.merge.patchEditor.deleted")}</p>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    {/if}

    <h4>{$_("app.merge.patchEditor.fragmentTitle", { values: { file: editor.file } })}</h4>
    <p class="muted small">{$_(`app.merge.patchEditor.fragmentHint.${editor.kind}`, { default: $_("app.merge.patchEditor.fragmentHint.other") })}</p>
    <textarea class="code fragment" rows="14" spellcheck="false" bind:value={fragment} disabled={busy}></textarea>
    {#if notice}
      <p class="notice small">{notice}</p>
    {/if}

    {#if preview}
      <div class="preview" class:preview-old={previewOld}>
        <h4>{$_("app.merge.patchEditor.previewTitle")}</h4>
        {#if previewOld}
          <p class="muted small">{$_("app.merge.patchEditor.previewOld")}</p>
        {/if}
        {#if preview.fragmentChecked}
          {#if preview.fragmentError}
            <p class="error small">{$_("app.merge.patchEditor.fragmentBad", { values: { error: preview.fragmentError } })}</p>
          {:else}
            <p class="ok small">{$_("app.merge.patchEditor.fragmentOk")}</p>
          {/if}
        {/if}
        {#if preview.state === "merged"}
          <p class="small">
            {$_("app.merge.patchEditor.mergedLine", {
              values: { status: $_(`app.merge.status.${preview.status}`, { default: preview.status }), unresolved: preview.unresolved },
            })}
          </p>
          {#if editor.atom}
            {#if !preview.atomFound}
              <p class="muted small">{$_("app.merge.patchEditor.atomNoConflict", { values: { atom: editor.atom } })}</p>
            {:else if preview.atomResolvedBy === "patch"}
              <p class="ok small">{$_("app.merge.patchEditor.atomByPatch", { values: { atom: editor.atom } })}</p>
            {:else}
              <p class="notice small">
                {$_("app.merge.patchEditor.atomNotByPatch", {
                  values: { atom: editor.atom, by: $_(`app.merge.resolvedBy.${preview.atomResolvedBy}`, { default: preview.atomResolvedBy }) },
                })}
              </p>
            {/if}
          {/if}
          {#if editor.kind === "script"}
            <p class="small" class:muted={preview.luaChecked} class:notice={!preview.luaChecked}>
              {preview.luaChecked ? $_("app.merge.patchEditor.luaChecked") : $_("app.merge.patchEditor.luaNotChecked")}
            </p>
          {/if}
          {#if preview.error}
            <p class="error small">{preview.error}</p>
          {/if}
          {#each preview.conflicts as c}
            <p class="small mono" class:notice={c.unresolved}>
              {c.atom} — {c.addons.join(", ")} → {c.winner === MERGE_CORE ? $_("app.merge.winnerCore") : c.winner} ({$_(`app.merge.resolvedBy.${c.resolvedBy}`, { default: c.resolvedBy })})
            </p>
          {/each}
          <button class="link" onclick={() => (showMerged = !showMerged)}>
            {showMerged ? $_("app.merge.patchEditor.hideMerged") : $_("app.merge.patchEditor.showMerged")}
          </button>
          {#if showMerged}
            <textarea class="code" rows="14" readonly value={preview.merged}></textarea>
            {#if preview.mergedTruncated}
              <p class="muted small">{$_("app.merge.patchEditor.mergedTruncated")}</p>
            {/if}
          {/if}
        {:else if preview.state === "failed"}
          <p class="error small">{$_("app.merge.patchEditor.previewStates.failed", { values: { error: preview.error } })}</p>
        {:else if preview.state === "notMerged"}
          <p class="notice small">
            {$_(`app.merge.patchEditor.previewStates.notMerged.${preview.reason === "patchFile" ? "patchFile" : "fileRule"}`, {
              values: { winner: preview.error === MERGE_CORE ? $_("app.merge.winnerCore") : preview.error },
            })}
          </p>
        {:else}
          <p class="notice small">{$_(`app.merge.patchEditor.previewStates.${preview.state}`, { values: { error: preview.error }, default: preview.state })}</p>
        {/if}
      </div>
    {/if}

    {#if saved}
      <p class="ok small">{$_("app.merge.patchEditor.saved", { values: { id: editor.id } })}</p>
      {#each warnings as w}
        <p class="notice small">{$_(w.id, { values: { addon: w.addon, detail: w.detail }, default: w.id })} {w.detail}</p>
      {/each}
    {/if}
  {/if}

  {#snippet footer()}
    <Button size="slim" isDisabled={!editor || busy || loading || !fragment.trim()} onclick={runPreview}>{$_("app.merge.patchEditor.preview")}</Button>
    <Button size="slim" isDisabled={!canSave} onclick={save}>{$_("app.merge.patchEditor.save")}</Button>
    <Button size="slim" isDisabled={busy} onclick={close}>{$_("app.merge.patchEditor.close")}</Button>
  {/snippet}
</Modal>

<style>
  .title,
  p,
  span,
  h4,
  label {
    color: white;
  }
  p {
    margin: 0 0 8px 0;
    text-align: left;
    word-break: break-word;
  }
  h4 {
    margin: 12px 0 6px 0;
    text-align: left;
  }
  .small {
    font-size: 0.9em;
  }
  .muted {
    opacity: 0.7;
  }
  .notice {
    color: #f5c858;
  }
  .error {
    color: #f55858;
  }
  .ok {
    color: #7bd88f;
  }
  .mono {
    font-family: monospace;
  }
  .name-row {
    -webkit-app-region: no-drag;
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 6px 0;
  }
  .input {
    flex: 1;
    padding: 0.3rem 0.5rem;
    font-size: 0.95rem;
    border: 1px solid #ccc;
    border-radius: 4px;
    background-color: rgba(255, 255, 255, 0.85);
    color: black;
  }
  .variants {
    display: grid;
    gap: 8px;
  }
  .variant {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .variant-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .code {
    -webkit-app-region: no-drag;
    width: 100%;
    box-sizing: border-box;
    font-family: monospace;
    font-size: 0.85em;
    tab-size: 2;
    white-space: pre;
    overflow: auto;
    resize: vertical;
    border: 1px solid #888;
    border-radius: 4px;
    background-color: rgba(0, 0, 0, 0.45);
    color: white;
  }
  .fragment {
    background-color: rgba(0, 0, 0, 0.6);
  }
  .preview {
    margin-top: 10px;
    padding: 8px 10px;
    border-left: 3px solid rgba(123, 216, 143, 0.8);
    background-color: rgba(0, 0, 0, 0.2);
  }
  .preview-old {
    border-left-color: rgba(120, 120, 120, 0.7);
  }
  .link {
    -webkit-app-region: no-drag;
    background: none;
    border: none;
    padding: 0;
    margin: 4px 0;
    color: rgba(150, 170, 255, 1);
    cursor: pointer;
    font-size: 0.9em;
  }
</style>
