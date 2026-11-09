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
  import { ArrowUp, ArrowDown } from "lucide-svelte";
  import Modal from "../../Dialogs/Base.svelte";
  import Button from "../Button.svelte";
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

<div class="toolbar">
  <Button size="slim" isDisabled={busy || working} onclick={openAdd}>{$_("app.addons.sources.add")}</Button>
</div>
<p class="muted small">{$_("app.addons.sources.hint")}</p>
{#if error}
  <p class="error">{error}</p>
{/if}
{#if notice}
  <p class="ok small">{notice}</p>
{/if}

{#each brokenSources as b (b.index)}
  <div class="row">
    <div class="row-main">
      <div class="head">
        <b>{$_("app.addons.sources.broken")}</b>
        <span class="tag tag-bad">{$_("app.addons.sources.brokenTag")}</span>
      </div>
      <p class="small muted mono">{b.raw}</p>
      <p class="small error">{b.error}</p>
      <p class="small muted">{$_("app.addons.sources.brokenHint")}</p>
    </div>
    <div class="row-actions">
      <Button size="slim" isRed={true} isDisabled={busy || working} onclick={() => act(() => removeBrokenSource(b.index))}>
        {$_("app.addons.sources.remove")}
      </Button>
    </div>
  </div>
{/each}

<!-- Keyed by the place: an entry of the config edited by hand may repeat an id (it is shown with its error) -->
{#each sources as s, i (i)}
  {@const pos = thirdParty.findIndex((x) => x.id === s.id)}
  <div class="row" class:row-off={!s.enabled}>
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
    <input
      class="enable"
      type="checkbox"
      checked={s.enabled}
      disabled={s.official || busy || working}
      title={s.official ? $_("app.addons.sources.officialHint") : $_("app.addons.sources.enableHint")}
      onchange={(e) => act(() => setSourceEnabled(s.id, (e.currentTarget as HTMLInputElement).checked))} />
    <div class="row-main">
      <div class="head">
        <b>{sourceLabel(s, officialName)}</b>
        <span class="mono muted">{s.id}</span>
        {#if s.official}
          <span class="tag tag-ok">{$_("app.addons.sources.official")}</span>
        {:else}
          <span class="tag tag-warn">{$_("app.addons.sources.thirdParty")}</span>
        {/if}
        {#if !s.enabled}
          <span class="tag tag-muted">{$_("app.addons.sources.off")}</span>
        {:else if s.loaded}
          <span class="tag tag-muted">{$_("app.addons.sources.count", { values: { count: s.addons } })}</span>
        {/if}
      </div>
      <p class="small muted mono">{s.url}</p>
      {#if s.enabled}
        {#if s.error}
          <p class="small error">{$_("app.addons.sources.failed")} {errorText(s.error)}</p>
        {:else if s.stale}
          <p class="small notice">{$_("app.addons.sources.stale", { values: { date: dateText(s.fetchedAt) } })}</p>
        {:else if s.loaded}
          <p class="small muted">
            {$_("app.addons.sources.updated", { values: { fetched: dateText(s.fetchedAt), generated: dateText(s.generatedAt) } })}
          </p>
        {/if}
      {/if}
      {#if s.protectedAt}
        <p class="small muted">{$_("app.addons.sources.protected", { values: { date: dateText(s.protectedAt) } })}</p>
      {/if}
      {#if s.error?.code === "ADDONS_ERR_CATALOG_ROLLBACK"}
        <p class="small notice">{$_("app.addons.sources.resetHint")}</p>
      {/if}
      {#if !s.official && s.addedAt}
        <p class="small muted">{$_("app.addons.sources.addedAt", { values: { date: dateText(s.addedAt) } })}</p>
      {/if}
    </div>
    <div class="row-actions">
      {#if s.enabled}
        <Button size="slim" isDisabled={busy || working} onclick={() => act(() => refreshSource(s.id, versionName || undefined))}>{$_("app.addons.sources.refresh")}</Button>
      {/if}
      {#if s.protectedAt || s.error?.code === "ADDONS_ERR_CATALOG_ROLLBACK"}
        <Button
          size="slim"
          isDisabled={busy || working}
          onclick={() => act(() => resetSourceProtection(s.id, versionName || undefined), $_("app.addons.sources.resetDone"))}>
          {$_("app.addons.sources.reset")}
        </Button>
      {/if}
      {#if !s.official}
        <Button size="slim" isRed={true} isDisabled={busy || working} onclick={() => remove(s)}>
          {confirmRemove === s.id ? $_("app.addons.sources.removeConfirm") : $_("app.addons.sources.remove")}
        </Button>
      {/if}
    </div>
  </div>
  {#if confirmRemove === s.id}
    <p class="small notice">{$_("app.addons.sources.removeHint")}</p>
  {/if}
{/each}

<Modal bind:showModal={showAdd} onClose={() => (showAdd = false)} maxWidth="640px">
  {#snippet header()}
    <span class="title">{$_("app.addons.sources.addTitle")}</span>
  {/snippet}
  <div class="body">
    <div class="banner banner-bad">
      <b>{$_("app.addons.sources.warningTitle")}</b>
      <p>{$_("app.addons.sources.warning")}</p>
    </div>
    <p class="small">{$_("app.addons.sources.addHint")}</p>
    <input
      class="input"
      type="text"
      placeholder={$_("app.addons.sources.addPlaceholder")}
      bind:value={addInput}
      disabled={addBusy}
      onkeydown={onInputKey} />
    {#if addBusy}
      <p class="muted small">{$_("app.addons.sources.checking")}</p>
    {/if}
    {#if check && checkCurrent}
      <div class="banner">
        <div class="head">
          <b>{check.name || check.id}</b>
          <span class="mono muted">{check.id}</span>
          <span class="tag tag-muted">{$_("app.addons.sources.count", { values: { count: check.addons } })}</span>
        </div>
        <p class="small muted mono">{check.url}</p>
        {#if check.generatedAt}
          <p class="small muted">{$_("app.addons.sources.checkIndexDate", { values: { date: dateText(check.generatedAt) } })}</p>
        {/if}
        {#if check.homepage}
          <p class="small muted mono">{check.homepage}</p>
        {/if}
        {#each check.warnings as w (w.code)}
          <p class="small notice">{warningText(w.code, w.detail)}</p>
        {/each}
      </div>
      <label class="toggle">
        <input type="checkbox" bind:checked={addUnderstood} disabled={addBusy} />
        {$_("app.addons.sources.understood")}
      </label>
    {:else if check}
      <p class="small notice">{$_("app.addons.sources.checkAgain")}</p>
    {/if}
    {#if addError}
      <p class="error">{addError}</p>
    {/if}
  </div>
  {#snippet footer()}
    <Button size="slim" isDisabled={addBusy || !addInput.trim() || checkCurrent} onclick={runCheck}>{$_("app.addons.sources.check")}</Button>
    <Button size="slim" isDisabled={addBusy || !addUnderstood || !checkCurrent} onclick={add}>{$_("app.addons.sources.addConfirm")}</Button>
    <Button size="slim" isDisabled={addBusy} onclick={() => (showAdd = false)}>{$_("app.addons.cancel")}</Button>
  {/snippet}
</Modal>

<style>
  p,
  div,
  label,
  span,
  b {
    color: white;
  }
  p {
    margin: 0 0 6px 0;
  }
  .title {
    font-weight: bold;
  }
  .body {
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-bottom: 0.8rem;
    -webkit-app-region: no-drag;
  }
  .row {
    -webkit-app-region: no-drag;
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px 12px;
    margin-bottom: 8px;
    border-radius: 6px;
    background-color: rgba(40, 40, 40, 0.6);
  }
  .row-off {
    opacity: 0.75;
  }
  .row-main {
    flex: 1;
    min-width: 0;
    text-align: left;
  }
  .row-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    justify-content: flex-end;
    max-width: 330px;
  }
  .order {
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 40px;
  }
  .arrow {
    background: none;
    border: none;
    color: white;
    cursor: pointer;
    padding: 2px;
    display: flex;
  }
  .arrow:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .enable {
    margin-top: 5px;
    cursor: pointer;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 4px;
  }
  .tag {
    font-size: 0.8em;
    padding: 1px 8px;
    border-radius: 10px;
    white-space: nowrap;
    background-color: rgba(61, 93, 236, 0.6);
  }
  .tag-muted {
    background-color: rgba(120, 120, 120, 0.5);
  }
  .tag-ok {
    background-color: rgba(60, 150, 90, 0.7);
  }
  .tag-warn {
    background-color: rgba(200, 150, 40, 0.7);
  }
  .tag-bad {
    background-color: rgba(200, 60, 60, 0.7);
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
    background-color: rgba(0, 0, 0, 0.35);
    border-left: 3px solid #f5c858;
  }
  .banner-bad {
    border-left-color: #f55858;
    background-color: rgba(120, 30, 30, 0.45);
  }
  .input {
    -webkit-app-region: no-drag;
    padding: 0.3rem 0.5rem;
    font-size: 0.95rem;
    border: 1px solid #ccc;
    border-radius: 4px;
    background-color: rgba(255, 255, 255, 0.85);
    color: black;
  }
  .toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }
  .error {
    color: #f55858;
  }
  .notice {
    color: #f5c858;
  }
  .ok {
    color: #7fd99a;
  }
  .muted {
    opacity: 0.7;
  }
  .small {
    font-size: 0.88em;
  }
  .mono {
    font-family: monospace;
    font-size: 0.9em;
    word-break: break-all;
  }
</style>
