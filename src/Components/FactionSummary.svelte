<script lang="ts">
  import { _ } from "svelte-i18n";
  import { factionWarningKey, factionMessageDetail } from "../lib/factionSettings";

  // Summary of a faction editor bundle as a key / value list (profile card, apply confirmation).
  let {
    manifest,
    warnings = [],
    meta = true,
  }: { manifest: FactionBundleManifest; warnings?: string[]; meta?: boolean } = $props();

  const yes = () => $_("ui.service.page.yes");
  const no = () => $_("ui.service.page.no");
  let s = $derived(manifest.summary);
</script>

<dl class="summary">
  {#if meta && manifest.author}
    <div><dt>{$_("app.factionSettings.author")}</dt><dd>{manifest.author}</dd></div>
  {/if}
  {#if meta && manifest.created_at}
    <div><dt>{$_("app.factionSettings.createdAt")}</dt><dd>{new Date(manifest.created_at).toLocaleString()}</dd></div>
  {/if}
  <div><dt>{$_("app.factionSettings.summary.factions")}</dt><dd class="v">{s.factions_created}/{s.factions_total}</dd></div>
  <div>
    <dt>{$_("app.factionSettings.summary.armament")}</dt>
    <dd class:v={s.custom_armament.length > 0}>{s.custom_armament.length ? s.custom_armament.join(", ") : no()}</dd>
  </div>
  <div>
    <dt>{$_("app.factionSettings.summary.squadSizes")}</dt>
    <dd class:v={s.custom_squad_sizes.length > 0}>{s.custom_squad_sizes.length ? s.custom_squad_sizes.join(", ") : no()}</dd>
  </div>
  <div><dt>{$_("app.factionSettings.summary.relations")}</dt><dd class:v={s.has_relations}>{s.has_relations ? yes() : no()}</dd></div>
  <div><dt>{$_("app.factionSettings.summary.population")}</dt><dd class:v={s.has_population}>{s.has_population ? yes() : no()}</dd></div>
  <div><dt>{$_("app.factionSettings.summary.pointTypes")}</dt><dd class:v={s.has_point_types}>{s.has_point_types ? yes() : no()}</dd></div>
</dl>

{#if warnings.length}
  <ul class="warnings">
    {#each warnings as w}
      <li>
        {$_(factionWarningKey(w))}
        {#if factionMessageDetail(w)}: {factionMessageDetail(w)}{/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .summary {
    display: flex;
    flex-direction: column;
    margin: 10px 0;
    font-size: var(--fs-md);
  }
  .summary > div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 0;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .summary > div:last-child {
    border-bottom: none;
  }
  dt {
    color: var(--c-text-2);
  }
  dd {
    margin: 0;
    color: var(--c-text-3);
    text-align: right;
    overflow-wrap: anywhere;
  }
  dd.v {
    color: var(--c-text);
    font-weight: 600;
  }
  .warnings {
    margin: 0 0 10px 0;
    padding-left: 20px;
    color: var(--c-yellow);
    font-size: var(--fs-sm);
  }
</style>
