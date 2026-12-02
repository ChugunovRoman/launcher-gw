<script lang="ts">
  // The tab "Sources" of the view "Addons" (plans/addons_api_support/11-catalog-distribution.md §7, §9, stage K10):
  // the official catalog first (built in: not removed, not switched off, not moved), then the third-party catalogs of
  // the player in their order — on / off, up / down, read again, remove, reset the protection against a rollback of
  // the index; when each was read last, a saved copy shown while it is unreachable, its error. "Add" is two steps
  // (decision 61/3): "Check" takes a GitHub organization or an https:// address of index.json, the backend reads and
  // checks the index and the dialog shows what it found (the name, the id, the address, the number of addons, the time
  // of the index, the remarks) beside the warning about third-party catalogs (§7.4); "Add" saves the checked one.
  // Entries of the config that do not read are listed with their error and can be removed (decision 61/2).
  // Backend: src-tauri/src/handlers/addon_sources.rs.
  import { _ } from "svelte-i18n";
  import { ArrowUp, ArrowDown, Plus, RefreshCw, ShieldOff, Trash2 } from "lucide-svelte";
  import Modal from "../../Dialogs/Base.svelte";
  import { UiButton, Panel, Badge, Alert, Toggle } from "../../ui";
  import {
    addSource,
    addonsError,
    checkSource,
    removeBrokenSource,
    refreshSource,
    removeSource,
    resetSourceProtection,
    setSourceEnabled,
    setSourceOrder,
    sourceLabel,
    type BrokenSourceView,
    type SourceCheck,
    type SourceView,
  } from "../../lib/addons";

  let {
    sources,
    brokenSources = [],
    versionName,
    busy,
    onChanged,
  }: {
    /** The official one first, then the third-party ones in their order. */
    sources: SourceView[];
    /** The entries of the config that do not read. */
    brokenSources?: BrokenSourceView[];
    versionName: string;
    /** The view reads its state or runs an operation. */
    busy: boolean;
    /** A source changed: the view reads its state again. */
    onChanged: () => void | Promise<void>;
  } = $props();

  let working = $state(false);
  let error = $state("");
  let notice = $state("");
  let confirmRemove = $state<string | null>(null);

  let showAdd = $state(false);
  let addInput = $state("");
  let addUnderstood = $state(false);
  let addBusy = $state(false);
  let addError = $state("");
  /** The result of "Check" for `checkedInput`; "Add" is offered only for it. */
  let check = $state<SourceCheck | null>(null);
  let checkedInput = $state("");

  let thirdParty = $derived(sources.filter((s) => !s.official));
  let officialName = $derived($_("app.addons.sources.officialName"));

  function errorText(e: unknown): string {
    const info = addonsError(e);
    return `${$_(info.key)} ${info.detail}`.trim();
  }

  function dateText(value: string | null | undefined): string {
    if (!value) return "?";
    const d = new Date(value);
    return isNaN(d.getTime()) ? value : d.toLocaleString();
  }

  /** One change of the sources: its error shown, the state read again. */
  async function act(action: () => Promise<unknown>, done?: string) {
    if (working || busy) return;
    working = true;
    error = "";
    notice = "";
    try {
      try {
        await action();
        if (done) notice = done;
      } catch (e) {
        console.error("addons: sources", e);
        error = errorText(e);
      }
      // Locked until the state is read again: a broken entry is removed by its place in the list, a click on the old
      // list would remove another one
      await onChanged();
    } finally {
      working = false;
    }
  }

  function move(id: string, delta: number) {
    const ids = thirdParty.map((s) => s.id);
    const from = ids.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= ids.length) return;
    [ids[from], ids[to]] = [ids[to], ids[from]];
    act(() => setSourceOrder(ids));
  }

  function remove(s: SourceView) {
    if (confirmRemove !== s.id) {
      confirmRemove = s.id;
      return;
    }
    confirmRemove = null;
    act(() => removeSource(s.id));
  }

  function openAdd() {
    addInput = "";
    addUnderstood = false;
    addError = "";
    check = null;
    checkedInput = "";
    showAdd = true;
  }

  /** The check is of the input the field holds now (else "Check" again before "Add"). */
  let checkCurrent = $derived(!!check && checkedInput === addInput.trim());

  /** The first step: the index read and checked, nothing saved. */
  async function runCheck() {
    const input = addInput.trim();
    if (addBusy || !input) return;
    addBusy = true;
    addError = "";
    check = null;
    addUnderstood = false;
    try {
      check = await checkSource(input, versionName || undefined);
      checkedInput = input;
    } catch (e) {
      console.error("addons: check source", e);
      addError = errorText(e);
    } finally {
      addBusy = false;
    }
  }

  /** The second step: the checked source saved (the backend re-reads it; changed meanwhile — check again). */
  async function add() {
    if (addBusy || !addUnderstood || !check || !checkCurrent) return;
    addBusy = true;
    addError = "";
    try {
      const added = await addSource(check, versionName || undefined);
      showAdd = false;
      notice = $_("app.addons.sources.added", { values: { name: sourceLabel(added, officialName), count: added.addons } });
      await onChanged();
    } catch (e) {
      console.error("addons: add source", e);
      addError = errorText(e);
      if (addonsError(e).code === "ADDONS_ERR_SOURCE_CHANGED") {
        check = null;
        addUnderstood = false;
      }
    } finally {
      addBusy = false;
    }
  }

  function onInputKey(e: KeyboardEvent) {
    if (e.key !== "Enter") return;
    if (checkCurrent && addUnderstood) add();
    else if (!checkCurrent) runCheck();
  }

  function warningText(code: string, detail: string): string {
    return $_(`app.addons.sources.checkWarnings.${code}`, { default: code, values: { detail, date: dateText(detail) } });
  }
</script>


<div class="sources">
  <div class="toolbar">
    <UiButton size="sm" icon={Plus} disabled={busy || working} onclick={openAdd}>{$_("app.addons.sources.add")}</UiButton>
    <span class="hint">{$_("app.addons.sources.hint")}</span>
  </div>
  {#if error}
    <Alert tone="error" text={error} compact />
  {/if}
  {#if notice}
    <Alert tone="ok" text={notice} compact />
  {/if}

  {#each brokenSources as b (b.index)}
    <Panel tone="danger" pad={true}>
      <div class="row">
        <div class="row-main">
          <div class="head">
            <b>{$_("app.addons.sources.broken")}</b>
            <Badge tone="red">{$_("app.addons.sources.brokenTag")}</Badge>
          </div>
          <p class="mono dim">{b.raw}</p>
          <p class="error">{b.error}</p>
          <p class="dim">{$_("app.addons.sources.brokenHint")}</p>
        </div>
        <div class="row-actions">
          <UiButton size="sm" variant="outline-danger" icon={Trash2} disabled={busy || working} onclick={() => act(() => removeBrokenSource(b.index))}>
            {$_("app.addons.sources.remove")}
          </UiButton>
        </div>
      </div>
    </Panel>
  {/each}

  <!-- Keyed by the place: an entry of the config edited by hand may repeat an id (it is shown with its error) -->
  {#each sources as s, i (i)}
    {@const pos = thirdParty.findIndex((x) => x.id === s.id)}
    <Panel pad={true} class={s.enabled ? "" : "off"}>
      <div class="row">
        <div class="order">
          {#if !s.official}
            <button class="arrow" disabled={busy || working || pos <= 0} onclick={() => move(s.id, -1)} title={$_("app.addons.order.up")}>
              <ArrowUp size={14} />
            </button>
            <button class="arrow" disabled={busy || working || pos >= thirdParty.length - 1} onclick={() => move(s.id, 1)} title={$_("app.addons.order.down")}>
              <ArrowDown size={14} />
            </button>
          {/if}
        </div>
        <Toggle
          checked={s.enabled}
          disabled={s.official || busy || working}
          title={s.official ? $_("app.addons.sources.officialHint") : $_("app.addons.sources.enableHint")}
          onchange={(v) => act(() => setSourceEnabled(s.id, v))} />
        <div class="row-main">
          <div class="head">
            <b class="name">{sourceLabel(s, officialName)}</b>
            <span class="mono dim">{s.id}</span>
            {#if s.official}
              <Badge tone="green">{$_("app.addons.sources.official")}</Badge>
            {:else}
              <Badge tone="amber">{$_("app.addons.sources.thirdParty")}</Badge>
            {/if}
            {#if !s.enabled}
              <Badge>{$_("app.addons.sources.off")}</Badge>
            {:else if s.loaded}
              <Badge tone="blue">{$_("app.addons.sources.count", { values: { count: s.addons } })}</Badge>
            {/if}
          </div>
          <p class="mono dim">{s.url}</p>
          {#if s.enabled}
            {#if s.error}
              <p class="error">{$_("app.addons.sources.failed")} {errorText(s.error)}</p>
            {:else if s.stale}
              <p class="notice">{$_("app.addons.sources.stale", { values: { date: dateText(s.fetchedAt) } })}</p>
            {:else if s.loaded}
              <p class="dim">
                {$_("app.addons.sources.updated", { values: { fetched: dateText(s.fetchedAt), generated: dateText(s.generatedAt) } })}
              </p>
            {/if}
          {/if}
          {#if s.protectedAt}
            <p class="dim">{$_("app.addons.sources.protected", { values: { date: dateText(s.protectedAt) } })}</p>
          {/if}
          {#if s.error?.code === "ADDONS_ERR_CATALOG_ROLLBACK"}
            <p class="notice">{$_("app.addons.sources.resetHint")}</p>
          {/if}
          {#if !s.official && s.addedAt}
            <p class="dim">{$_("app.addons.sources.addedAt", { values: { date: dateText(s.addedAt) } })}</p>
          {/if}
          {#if confirmRemove === s.id}
            <p class="notice">{$_("app.addons.sources.removeHint")}</p>
          {/if}
        </div>
        <div class="row-actions">
          {#if s.enabled}
            <UiButton size="sm" icon={RefreshCw} disabled={busy || working} onclick={() => act(() => refreshSource(s.id, versionName || undefined))}>{$_("app.addons.sources.refresh")}</UiButton>
          {/if}
          {#if s.protectedAt || s.error?.code === "ADDONS_ERR_CATALOG_ROLLBACK"}
            <UiButton
              size="sm"
              icon={ShieldOff}
              disabled={busy || working}
              onclick={() => act(() => resetSourceProtection(s.id, versionName || undefined), $_("app.addons.sources.resetDone"))}>
              {$_("app.addons.sources.reset")}
            </UiButton>
          {/if}
          {#if !s.official}
            <UiButton size="sm" variant="outline-danger" icon={Trash2} disabled={busy || working} onclick={() => remove(s)}>
              {confirmRemove === s.id ? $_("app.addons.sources.removeConfirm") : $_("app.addons.sources.remove")}
            </UiButton>
          {/if}
        </div>
      </div>
    </Panel>
  {/each}
</div>

<Modal bind:showModal={showAdd} onClose={() => (showAdd = false)} maxWidth="640px">
  {#snippet header()}
    <span class="title">{$_("app.addons.sources.addTitle")}</span>
  {/snippet}
  <div class="body">
    <Alert tone="error" title={$_("app.addons.sources.warningTitle")} text={$_("app.addons.sources.warning")} />
    <p>{$_("app.addons.sources.addHint")}</p>
    <input
      class="ui-input"
      type="text"
      placeholder={$_("app.addons.sources.addPlaceholder")}
      bind:value={addInput}
      disabled={addBusy}
      onkeydown={onInputKey} />
    {#if addBusy}
      <p class="dim">{$_("app.addons.sources.checking")}</p>
    {/if}
    {#if check && checkCurrent}
      <div class="found">
        <div class="head">
          <b class="name">{check.name || check.id}</b>
          <span class="mono dim">{check.id}</span>
          <Badge tone="blue">{$_("app.addons.sources.count", { values: { count: check.addons } })}</Badge>
        </div>
        <p class="mono dim">{check.url}</p>
        {#if check.generatedAt}
          <p class="dim">{$_("app.addons.sources.checkIndexDate", { values: { date: dateText(check.generatedAt) } })}</p>
        {/if}
        {#if check.homepage}
          <p class="mono dim">{check.homepage}</p>
        {/if}
        {#each check.warnings as w (w.code)}
          <p class="notice">{warningText(w.code, w.detail)}</p>
        {/each}
      </div>
      <label class="ui-check">
        <input type="checkbox" bind:checked={addUnderstood} disabled={addBusy} />
        {$_("app.addons.sources.understood")}
      </label>
    {:else if check}
      <p class="notice">{$_("app.addons.sources.checkAgain")}</p>
    {/if}
    {#if addError}
      <p class="error">{addError}</p>
    {/if}
  </div>
  {#snippet footer()}
    <UiButton size="sm" disabled={addBusy || !addInput.trim() || checkCurrent} onclick={runCheck}>{$_("app.addons.sources.check")}</UiButton>
    <UiButton size="sm" variant="primary" disabled={addBusy || !addUnderstood || !checkCurrent} onclick={add}>{$_("app.addons.sources.addConfirm")}</UiButton>
    <UiButton size="sm" disabled={addBusy} onclick={() => (showAdd = false)}>{$_("app.addons.cancel")}</UiButton>
  {/snippet}
</Modal>

<style>
  .sources {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .hint {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  p {
    margin: 2px 0 0 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    word-break: break-word;
  }
  .title {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--c-text);
  }
  .body {
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .row {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  :global(.ui-panel.off) .row-main {
    opacity: 0.6;
  }
  .row-main {
    flex: 1;
    min-width: 0;
  }
  .row-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    justify-content: flex-end;
    max-width: 340px;
  }
  .order {
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 40px;
    padding-top: 2px;
  }
  .arrow {
    background: none;
    border: 1px solid transparent;
    color: var(--c-text-2);
    cursor: pointer;
    padding: 2px;
    display: flex;
  }
  .arrow:hover:not(:disabled) {
    color: var(--c-amber-hi);
    border-color: var(--c-line-2);
  }
  .arrow:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 2px;
  }
  .name {
    color: var(--c-text);
    font-weight: 600;
  }
  .found {
    padding: 8px 12px;
    border-left: 2px solid var(--c-amber);
    background: var(--c-panel-2);
  }
  .ui-input {
    width: 100%;
  }
  .dim {
    color: var(--c-text-3);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    word-break: break-all;
  }
  .error {
    color: var(--c-red-hi);
  }
  .notice {
    color: var(--c-amber-hi);
  }
</style>