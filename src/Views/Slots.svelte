<script lang="ts">
  // "Appearance": the slots with more than one provider and the choice of the next start
  // (appdata\addons.ltx [slots]; plans/addons_api_support/13-extension-model.md §4.4, stage S6).
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { RotateCcw, LayoutGrid } from "lucide-svelte";

  import { Badge, Toggle, UiButton, EmptyState } from "../ui";
  import { SettingsPage, Section, Callout, VersionContext, type NavItem, type SaveStatus } from "../ui/settings";

  import { localVersions } from "../store/main";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { getSlotsState, setSlotChoice, slotsError, SLOT_CORE_PROVIDER, type SlotsState, type SlotView, type SlotProvider } from "../lib/slots";

  let versionName = $state("");
  let slotsState = $state<SlotsState | null>(null);
  let busy = $state(false);
  let opError = $state("");
  let showAll = $state(false);
  let warningsCollapsed = $state(true);
  let lastSaved = $state<SaveStatus>(null);

  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));
  let visibleSlots = $derived((slotsState?.slots ?? []).filter((s) => showAll || s.providers.length > 1));
  let hiddenCount = $derived((slotsState?.slots.length ?? 0) - visibleSlots.length);
  // Front-end grouping by owner: slots of the game (core) and slots declared by addons.
  let gameSlots = $derived(visibleSlots.filter((s) => s.owner === SLOT_CORE_PROVIDER));
  let addonSlots = $derived(visibleSlots.filter((s) => s.owner !== SLOT_CORE_PROVIDER));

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
      lastSaved = { tone: "ok", text: $_("ui.service.save.savedAt", { values: { time: new Date().toLocaleTimeString() } }) };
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

  let nav = $derived<NavItem[]>([
    { id: "game", label: $_("ui.service.sl.game"), count: gameSlots.length, problem: gameSlots.some((s) => s.storedMissing) },
    { id: "addons", label: $_("ui.service.sl.addons"), count: addonSlots.length, problem: addonSlots.some((s) => s.storedMissing) },
    { id: "warnings", label: $_("ui.service.sl.notes"), count: slotsState?.warnings.length ?? 0, hidden: !slotsState?.warnings.length },
  ]);
</script>

<SettingsPage
  over={$_("ui.service.over.setup")}
  title={$_("ui.nav.slots")}
  subtitle={$_("ui.service.sl.subtitle")}
  saveMode="auto"
  nav={slotsState ? nav : []}
  colWidth={980}
  saveTitle={$_("ui.service.sl.saveTitle")}
  saveText={slotsState ? $_("ui.service.sl.saveText", { values: { path: slotsState.addonsLtxPath } }) : undefined}
  status={lastSaved}
  loading={busy && !slotsState}>
  {#snippet actions()}
    <VersionContext value={versionName} options={versionOptions} {busy} onchange={(n) => (versionName = n)} onRefresh={() => load(versionName)} />
  {/snippet}

  {#snippet navFooter()}
    <Toggle bind:checked={showAll} label={$_("app.slots.showAll")} />
    {#if !showAll && hiddenCount > 0}
      <span class="dim">{$_("app.slots.hiddenCount", { values: { count: hiddenCount } })}</span>
    {/if}
  {/snippet}

  {#if versionOptions.length === 0}
    <Callout tone="error" text={$_("app.slots.errors.SLOTS_ERR_NO_VERSION")} />
  {/if}
  {#if opError}
    <Callout tone="error" text={opError} onclose={() => (opError = "")} />
  {/if}

  {#if slotsState}
    {#if slotsState.addonsLtxError}
      <Callout tone="error" text={$_("app.slots.addonsLtxError", { values: { error: slotsState.addonsLtxError } })} />
    {/if}
    {#if slotsState.unknownChoices.length > 0}
      <Callout tone="error" text={`${$_("app.slots.unknownChoices")} ${slotsState.unknownChoices.map((c) => `${c.slot} = ${c.provider}`).join(", ")}`} />
    {/if}
    {#if slotsState.gameRunning}
      <Callout tone="info" text={$_("app.slots.gameRunning")} />
    {/if}
    {#if !slotsState.catalogFound}
      <Callout tone="info" text={$_("app.slots.noCatalog")} />
    {/if}

    <Section id="game" title={$_("ui.service.sl.game")} count={gameSlots.length} filterable={false} flush>
      {#if gameSlots.length === 0}
        <EmptyState icon={LayoutGrid} title={$_("ui.service.sl.noGameSlots")} text={visibleSlots.length === 0 ? $_("app.slots.empty") : undefined} />
      {:else}
        {@render table(gameSlots)}
      {/if}
    </Section>

    <Section id="addons" title={$_("ui.service.sl.addons")} count={addonSlots.length} filterable={false} flush>
      {#if addonSlots.length === 0}
        <p class="none">{$_("ui.service.sl.noAddonSlots")}</p>
      {:else}
        {@render table(addonSlots)}
      {/if}
    </Section>

    {#if slotsState.warnings.length > 0}
      <Section
        id="warnings"
        title={$_("app.slots.warnings", { values: { count: slotsState.warnings.length } })}
        collapsible
        bind:collapsed={warningsCollapsed}
        filterable={false}>
        <ul class="warnings">
          {#each slotsState.warnings as line}
            <li>{line}</li>
          {/each}
        </ul>
      </Section>
    {/if}
  {/if}
</SettingsPage>

{#snippet table(list: SlotView[])}
  <div class="tbl">
    <div class="th">
      <span>{$_("ui.service.sl.colSlot")}</span>
      <span>{$_("ui.service.sl.colChoice")}</span>
      <span>{$_("ui.service.sl.colNote")}</span>
    </div>
    {#each list as slot (slot.id)}
      {@const current = selectedProvider(slot)}
      <div class="tr" class:bad={slot.storedMissing}>
        <div class="slot">
          <b>{slot.name}</b>
          <code>{slot.id}</code>
          <div class="tags">
            {#if slot.owner !== SLOT_CORE_PROVIDER}
              <Badge tone="blue">{$_("app.slots.tags.addonSlot", { values: { addon: slot.owner } })}</Badge>
            {/if}
            {#if slot.chooseInGame}
              <Badge>{$_("app.slots.tags.inGame")}</Badge>
            {:else if slot.saveBound}
              <Badge tone="amber">{$_("app.slots.tags.saveBound")}</Badge>
            {/if}
            {#if slot.restart}
              <Badge>{$_("app.slots.tags.restart")}</Badge>
            {/if}
          </div>
        </div>
        <div class="choice">
          <select
            class="ui-select"
            disabled={busy || slot.chooseInGame || slotsState?.addonsLtxError !== null}
            value={slot.selected}
            onchange={(e) => choose(slot, (e.currentTarget as HTMLSelectElement).value)}>
            {#each slot.providers as provider (provider.id)}
              <option value={provider.id}>{providerLabel(provider)}</option>
            {/each}
          </select>
          {#if slot.storedMissing}
            <UiButton size="sm" variant="outline-danger" icon={RotateCcw} disabled={busy} onclick={() => choose(slot, SLOT_CORE_PROVIDER)}>{$_("app.slots.reset")}</UiButton>
          {/if}
        </div>
        <div class="notes">
          {#if slot.chooseInGame}<p class="dim">{$_("app.slots.worldHint")}</p>{/if}
          {#if slot.storedMissing}<p class="err">{$_("app.slots.storedMissing", { values: { provider: slot.storedChoice ?? "" } })}</p>{/if}
          {#if current?.description}<p>{current.description}</p>{/if}
          {#if current && !current.hasFiles}<p class="warn">{$_("app.slots.noFiles")}</p>{/if}
          {#if slot.saveBound && !slot.chooseInGame}<p class="dim">{$_("app.slots.saveBoundHint")}</p>{/if}
          {#if slot.restart}<p class="dim">{$_("app.slots.restartHint")}</p>{/if}
        </div>
      </div>
    {/each}
  </div>
{/snippet}

<style>
  .tbl {
    display: flex;
    flex-direction: column;
  }
  .th,
  .tr {
    display: grid;
    grid-template-columns: minmax(180px, 1fr) minmax(220px, 300px) minmax(0, 1.2fr);
    gap: 14px;
    padding: 8px 12px;
  }
  .th {
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--c-text-3);
    border-bottom: 1px solid var(--c-line);
  }
  .tr {
    position: relative;
    align-items: start;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .tr:last-child {
    border-bottom: none;
  }
  .tr.bad::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--c-red);
  }
  .slot {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .slot b {
    color: var(--c-text);
    font-weight: 600;
  }
  code {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .tags {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 2px;
  }
  .choice {
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: flex-start;
  }
  .choice select {
    width: 100%;
  }
  .notes {
    min-width: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .notes p {
    margin: 0 0 4px;
    line-height: 1.35;
  }
  .dim {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .warn {
    color: var(--c-yellow);
  }
  .err {
    color: var(--c-red-hi);
  }
  .none {
    margin: 0;
    padding: 14px 12px;
    color: var(--c-text-3);
  }
  .warnings {
    margin: 6px 0;
    padding-left: 18px;
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
</style>
