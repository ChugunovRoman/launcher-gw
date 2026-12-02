<script lang="ts">
  import { _ } from "svelte-i18n";
  import { RefreshCw } from "lucide-svelte";
  import UiButton from "../Button.svelte";

  // Game version picker in the page header (FE, SL, MG) with an optional "Refresh".
  // The caller preselects the version chosen in the dock (selectedVersion).
  let {
    value,
    options,
    onchange,
    onRefresh = undefined,
    busy = false,
    label = undefined,
  }: {
    value: string;
    options: string[];
    onchange: (name: string) => void;
    onRefresh?: () => void;
    busy?: boolean;
    label?: string;
  } = $props();
</script>

<div class="vc">
  <span class="lbl">{label ?? $_("ui.service.page.version")}</span>
  <select class="ui-select sel" disabled={busy || options.length === 0} {value} onchange={(e) => onchange((e.currentTarget as HTMLSelectElement).value)}>
    {#each options as name (name)}
      <option value={name}>{name}</option>
    {/each}
  </select>
  {#if onRefresh}
    <UiButton size="md" icon={RefreshCw} loading={busy} disabled={!value} onclick={onRefresh}>{$_("ui.service.page.refresh")}</UiButton>
  {/if}
</div>

<style>
  .vc {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .lbl {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .sel {
    width: 220px;
  }
</style>
