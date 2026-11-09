<script lang="ts">
  // "Appearance": the slots with more than one provider and the choice of the next start
  // (appdata\addons.ltx [slots]; plans/addons_api_support/13-extension-model.md §4.4, stage S6).
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { RefreshCw } from "lucide-svelte";

  import Scroll from "../Components/Scroll.svelte";
  import Bg from "../Components/Bg.svelte";
  import Button from "../Components/Button.svelte";

  import { localVersions } from "../store/main";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { getSlotsState, setSlotChoice, slotsError, SLOT_CORE_PROVIDER, type SlotsState, type SlotView, type SlotProvider } from "../lib/slots";

  let versionName = $state("");
  let slotsState = $state<SlotsState | null>(null);
  let busy = $state(false);
  let opError = $state("");
  let showAll = $state(false);
  let showWarnings = $state(false);

  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));
  let visibleSlots = $derived((slotsState?.slots ?? []).filter((s) => showAll || s.providers.length > 1));
  let hiddenCount = $derived((slotsState?.slots.length ?? 0) - visibleSlots.length);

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

  function showError(e: unknown) {
    console.error("slots:", e);
    const { key, detail } = slotsError(e);
    opError = `${$_(key)} ${detail}`.trim();
  }

  async function load(name: string) {
    opError = "";
    busy = true;
    try {
      slotsState = await getSlotsState(name);
    } catch (e) {
      slotsState = null;
      showError(e);
    } finally {
      busy = false;
    }
  }

  async function choose(slot: SlotView, provider: string) {
    if (busy) return;
    opError = "";
    busy = true;
    try {
      slotsState = await setSlotChoice(slot.id, provider, versionName);
    } catch (e) {
      showError(e);
      // The select already shows the refused option: show what the file says again
      try {
        slotsState = await getSlotsState(versionName);
      } catch (reloadError) {
        console.error("slots:", reloadError);
      }
    } finally {
      busy = false;
    }
  }

  function selectedProvider(slot: SlotView): SlotProvider | undefined {
    return slot.providers.find((p) => p.id === slot.selected);
  }

  function providerLabel(p: SlotProvider): string {
    if (p.builtin) return p.name;
    return p.version ? `${p.name} (${p.id} ${p.version})` : `${p.name} (${p.id})`;
  }
</script>

<div class="slots_view">
  <h2>{$_("app.slots.title")}</h2>

  <div class="version-row">
    <span class="version-label">{$_("app.slots.version")}</span>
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
      <RefreshCw size={16} style="vertical-align: -3px; margin-right: 6px;" />{$_("app.slots.refresh")}
    </Button>
  </div>

  {#if versionOptions.length === 0}
    <p class="error">{$_("app.slots.errors.SLOTS_ERR_NO_VERSION")}</p>
  {/if}
  {#if opError}
    <p class="error">{opError}</p>
  {/if}

  {#if slotsState}
    <p class="muted">{$_("app.slots.hint", { values: { path: slotsState.addonsLtxPath } })}</p>
    {#if slotsState.gameRunning}
      <p class="notice">{$_("app.slots.gameRunning")}</p>
    {/if}
    {#if slotsState.addonsLtxError}
      <p class="error">{$_("app.slots.addonsLtxError", { values: { error: slotsState.addonsLtxError } })}</p>
    {/if}
    {#if !slotsState.catalogFound}
      <p class="notice">{$_("app.slots.noCatalog")}</p>
    {/if}
    {#if slotsState.unknownChoices.length > 0}
      <p class="notice">
        {$_("app.slots.unknownChoices")}
        {slotsState.unknownChoices.map((c) => `${c.slot} = ${c.provider}`).join(", ")}
      </p>
    {/if}

    <label class="toggle">
      <input type="checkbox" bind:checked={showAll} />
      {$_("app.slots.showAll")}
      {#if !showAll && hiddenCount > 0}
        <span class="muted">({$_("app.slots.hiddenCount", { values: { count: hiddenCount } })})</span>
      {/if}
    </label>

    <Scroll value={380}>
      {#if visibleSlots.length === 0}
        <p class="muted">{$_("app.slots.empty")}</p>
      {/if}
      {#each visibleSlots as slot (slot.id)}
        {@const current = selectedProvider(slot)}
        <Bg>
          <div class="slot-head">
            <span class="slot-name">{slot.name}</span>
            <span class="slot-id">{slot.id}</span>
            {#if slot.owner !== SLOT_CORE_PROVIDER}
              <span class="tag">{$_("app.slots.tags.addonSlot", { values: { addon: slot.owner } })}</span>
            {/if}
            {#if slot.chooseInGame}
              <span class="tag">{$_("app.slots.tags.inGame")}</span>
            {:else if slot.saveBound}
              <span class="tag">{$_("app.slots.tags.saveBound")}</span>
            {/if}
            {#if slot.restart}
              <span class="tag">{$_("app.slots.tags.restart")}</span>
            {/if}
          </div>

          <div class="slot-row">
            <select
              class="provider-select"
              disabled={busy || slot.chooseInGame || slotsState.addonsLtxError !== null}
              value={slot.selected}
              onchange={(e) => choose(slot, (e.currentTarget as HTMLSelectElement).value)}>
              {#each slot.providers as provider (provider.id)}
                <option value={provider.id}>{providerLabel(provider)}</option>
              {/each}
            </select>
            {#if slot.storedMissing}
              <Button size="slim" isDisabled={busy} onclick={() => choose(slot, SLOT_CORE_PROVIDER)}>{$_("app.slots.reset")}</Button>
            {/if}
          </div>

          {#if slot.chooseInGame}
            <p class="muted small">{$_("app.slots.worldHint")}</p>
          {/if}
          {#if slot.storedMissing}
            <p class="notice small">{$_("app.slots.storedMissing", { values: { provider: slot.storedChoice ?? "" } })}</p>
          {/if}
          {#if current?.description}
            <p class="small">{current.description}</p>
          {/if}
          {#if current && !current.hasFiles}
            <p class="notice small">{$_("app.slots.noFiles")}</p>
          {/if}
          {#if slot.saveBound && !slot.chooseInGame}
            <p class="muted small">{$_("app.slots.saveBoundHint")}</p>
          {/if}
          {#if slot.restart}
            <p class="muted small">{$_("app.slots.restartHint")}</p>
          {/if}
        </Bg>
      {/each}

      {#if slotsState.warnings.length > 0}
        <button class="link" onclick={() => (showWarnings = !showWarnings)}>
          {$_("app.slots.warnings", { values: { count: slotsState.warnings.length } })}
        </button>
        {#if showWarnings}
          <ul class="warnings">
            {#each slotsState.warnings as line}
              <li>{line}</li>
            {/each}
          </ul>
        {/if}
      {/if}
    </Scroll>
  {/if}
</div>

<style>
  .slots_view {
    padding: 1.5rem;
    font-family: system-ui, sans-serif;
  }

  h2,
  p,
  div,
  label,
  li {
    color: white;
  }

  h2 {
    margin: 0 0 1.5rem 0;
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
  .provider-select {
    -webkit-app-region: no-drag;
    padding: 0.4rem 0.6rem;
    font-size: 1rem;
    border: 1px solid #ccc;
    border-radius: 4px;
    background-color: rgba(255, 255, 255, 0.8);
    min-width: 240px;
  }
  .provider-select {
    min-width: 360px;
  }
  .version-select:focus,
  .provider-select:focus {
    background-color: rgba(255, 255, 255, 1);
  }
  .version-select:disabled,
  .provider-select:disabled {
    opacity: 0.6;
  }

  .error {
    color: #f55858;
    margin-bottom: 1rem;
  }
  .notice {
    color: #f5c858;
  }
  .muted {
    opacity: 0.7;
  }
  .small {
    font-size: 0.9em;
    margin: 6px 0 0 0;
  }

  .toggle {
    -webkit-app-region: no-drag;
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0.5rem 0 1rem 0;
    cursor: pointer;
  }

  .slot-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 8px;
  }
  .slot-name {
    font-weight: bold;
  }
  .slot-id {
    font-family: monospace;
    font-size: 0.85em;
    opacity: 0.6;
  }
  .tag {
    font-size: 0.8em;
    padding: 1px 8px;
    border-radius: 10px;
    background-color: rgba(61, 93, 236, 0.6);
  }

  .slot-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .link {
    -webkit-app-region: no-drag;
    background: none;
    border: none;
    padding: 0;
    color: rgba(150, 170, 255, 1);
    cursor: pointer;
    font-size: 0.9em;
  }
  .warnings {
    font-family: monospace;
    font-size: 0.8em;
    opacity: 0.8;
    padding-left: 1.2rem;
  }
</style>
