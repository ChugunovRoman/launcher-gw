<script lang="ts">
  // The history of versions of an addon page (moved from AddonDetailsDialog): beta / breaks saves / yanked / revoked /
  // will be installed / installed, the date, depends, the changelog (markdown, folded per row), "Put this version" or
  // "Roll back" (the rollback pins). A click on a version selects it in the "What will happen" panel.
  import { _ } from "svelte-i18n";
  import { Badge, Panel, UiButton } from "../../../ui";
  import CompatTag from "../CompatTag.svelte";
  import { addonMarkdown, cmpVersions, type AddonDetails, type InstalledView } from "../../../lib/addons";
  import { errorLine, installable, onMarkdownClick } from "../../../lib/addonPage";

  let {
    details,
    installed,
    locked,
    lockReason = "",
    fromCatalog,
    selected = $bindable(""),
    onInstall,
    onRollback,
  }: {
    details: AddonDetails;
    installed: InstalledView | null;
    locked: boolean;
    lockReason?: string;
    /** The addon is installed from this catalog: its versions can be put instead (rollback pins). */
    fromCatalog: boolean;
    selected?: string;
    onInstall: (version: string) => void;
    onRollback: (version: string) => void;
  } = $props();

  const FIRST = 5;
  let all = $state(false);
  let openNotes = $state<Record<string, boolean>>({});
  let rows = $derived(all ? details.versions : details.versions.slice(0, FIRST));
</script>

<Panel title={`${$_("app.addons.card.versions")} · ${details.versions.length}`}>
  {#snippet actions()}
    {#if details.versions.length > FIRST}
      <button class="ui-link small" onclick={() => (all = !all)}>
        {all ? $_("ui.addons.page.collapse") : $_("ui.addons.page.allVersions", { values: { count: details.versions.length } })}
      </button>
    {/if}
  {/snippet}
  {#if details.historyError}
    <p class="dim">{$_("app.addons.card.historyError")} {errorLine(details.historyError)}</p>
  {/if}
  <div class="list">
    {#each rows as v (v.v)}
      <div class="row" class:sel={selected === v.v}>
        <div class="head">
          <button class="ver" onclick={() => (selected = v.v)} title={$_("ui.addons.page.selectVersion")}>{v.v}</button>
          {#if v.date}<span class="date">{v.date}</span>{/if}
          <CompatTag compat={v.compat} games={v.games} />
          {#if v.pre}<Badge tone="amber">{$_("app.addons.beta")}</Badge>{/if}
          {#if v.breaksSaves}<Badge tone="red">{$_("app.addons.breaksSaves")}</Badge>{/if}
          {#if v.yanked}<Badge tone="red">{$_("app.addons.yanked")}</Badge>{/if}
          {#if v.revoked}<Badge tone="red">{$_("app.addons.status.revoked")}</Badge>{/if}
          {#if v.v === details.recommended}<Badge tone="blue">{$_("app.addons.card.recommended")}</Badge>{/if}
          {#if installed && v.v === installed.version}
            <Badge tone="green">{$_("app.addons.card.current")}</Badge>
            {#if installed.pinned}<Badge>{$_("app.addons.pinned")}</Badge>{/if}
          {/if}
          <span class="spacer"></span>
          {#if v.notes}
            <button class="ui-link small" onclick={() => (openNotes[v.v] = !openNotes[v.v])}>
              {openNotes[v.v] ? $_("app.addons.hide") : $_("app.addons.whatsNew")}
            </button>
          {/if}
          {#if installable(v)}
            {#if fromCatalog && installed && v.v !== installed.version}
              <UiButton size="sm" disabled={locked} title={lockReason || undefined} onclick={() => onRollback(v.v)}>
                {cmpVersions(v.v, installed.version ?? "") < 0
                  ? $_("ui.addons.page.rollbackTo", { values: { version: v.v } })
                  : $_("app.addons.card.installThis")}
              </UiButton>
            {:else if !installed}
              <UiButton size="sm" disabled={locked} title={lockReason || undefined} onclick={() => onInstall(v.v)}>{$_("app.addons.card.installThis")}</UiButton>
            {/if}
          {/if}
        </div>
        {#if v.depends}<div class="dep">{$_("app.addons.card.depends")} <span class="mono">{v.depends}</span></div>{/if}
        {#if v.games}<div class="dep">{$_("app.addons.card.games", { values: { games: v.games } })}</div>{/if}
        {#if v.notes && openNotes[v.v]}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div class="notes" onclick={onMarkdownClick} onauxclick={onMarkdownClick}>{@html addonMarkdown(v.notes)}</div>
        {/if}
      </div>
    {/each}
  </div>
  {#if fromCatalog}
    <p class="dim hint">{$_("app.addons.card.rollbackHint")}</p>
  {/if}
</Panel>

<style>
  .list {
    display: flex;
    flex-direction: column;
  }
  .row {
    padding: 7px 8px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .row:last-child {
    border-bottom: none;
  }
  .row.sel {
    background: var(--c-amber-bg);
    box-shadow: inset 2px 0 0 var(--c-amber);
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .ver {
    padding: 0;
    background: none;
    border: none;
    font-family: var(--f-mono);
    font-size: var(--fs-md);
    font-weight: 600;
    color: var(--c-text);
    cursor: pointer;
  }
  .ver:hover {
    color: var(--c-amber-hi);
  }
  .date {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .spacer {
    flex: 1;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .dep {
    margin-top: 3px;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .mono {
    font-family: var(--f-mono);
    color: var(--c-text-2);
  }
  .notes {
    margin-top: 6px;
    padding: 6px 10px;
    border-left: 2px solid var(--c-line-2);
    font-size: var(--fs-sm);
    line-height: 1.45;
    color: var(--c-text-2);
    word-break: break-word;
  }
  .notes :global(a) {
    color: var(--c-amber-hi);
  }
  .notes :global(p),
  .notes :global(ul) {
    margin: 0 0 6px;
  }
  .dim {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .hint {
    margin-top: 8px;
  }
</style>
