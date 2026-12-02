<script lang="ts">
  import type { Snippet } from "svelte";
  import UiButton from "../Button.svelte";
  import type { BarAction, SelectOption } from "./context.svelte";

  // Strip of profiles / presets above the form: caption, selector (or an inline form in its place),
  // extra controls, actions; danger actions sit on the right. Any part may be omitted.
  let {
    caption,
    items = undefined,
    value = undefined,
    placeholder = undefined,
    onchange = undefined,
    disabled = false,
    selectTitle = undefined,
    actions = [],
    busy = false,
    extra = undefined,
    form = undefined,
    below = undefined,
  }: {
    caption: string;
    /** omitted -> no selector */
    items?: SelectOption[];
    value?: string;
    placeholder?: string;
    onchange?: (value: string) => void;
    disabled?: boolean;
    selectTitle?: string;
    actions?: BarAction[];
    /** an operation is running: everything is inactive */
    busy?: boolean;
    extra?: Snippet;
    /** replaces the selector (inline name input etc.) */
    form?: Snippet;
    /** line under the bar: errors, notes */
    below?: Snippet;
  } = $props();

  let left = $derived(actions.filter((a) => !a.danger));
  let right = $derived(actions.filter((a) => a.danger));
</script>

<div class="pb-wrap">
  <div class="pb">
    <span class="ui-caption cap">{caption}</span>
    {#if form}
      <div class="form">{@render form()}</div>
    {:else if items}
      <select
        class="ui-select sel"
        title={selectTitle}
        disabled={disabled || busy || items.length === 0}
        {value}
        onchange={(e) => onchange?.((e.currentTarget as HTMLSelectElement).value)}>
        {#if placeholder !== undefined}
          <option value="" disabled>{placeholder}</option>
        {/if}
        {#each items as it (it.value)}
          <option value={it.value} disabled={it.disabled}>{it.label}</option>
        {/each}
      </select>
    {/if}
    {#if extra}<div class="extra">{@render extra()}</div>{/if}
    {#if !form}
      <div class="acts">
        {#each left as a (a.id)}
          <UiButton
            size="sm"
            variant={a.primary ? "primary" : "secondary"}
            icon={a.icon}
            title={a.title}
            loading={a.loading}
            disabled={busy || a.disabled}
            onclick={a.onclick}>{a.label}</UiButton>
        {/each}
        {#if right.length}<span class="sp"></span>{/if}
        {#each right as a (a.id)}
          <UiButton size="sm" variant="outline-danger" icon={a.icon} title={a.title} loading={a.loading} disabled={busy || a.disabled} onclick={a.onclick}
            >{a.label}</UiButton>
        {/each}
      </div>
    {/if}
  </div>
  {#if below}<div class="below">{@render below()}</div>{/if}
</div>

<style>
  .pb-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .pb {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 12px;
    min-height: 46px;
    padding: 7px 12px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
  }
  .cap {
    flex: none;
    font-size: var(--fs-sm);
  }
  .sel {
    width: 230px;
    flex: 0 1 230px;
  }
  .form {
    flex: 1 1 360px;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .extra {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }
  .acts {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
  }
  .sp {
    width: 8px;
  }
  .below {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
</style>
