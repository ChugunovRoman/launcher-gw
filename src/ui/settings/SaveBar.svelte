<script lang="ts">
  import { _ } from "svelte-i18n";
  import { CheckCircle2, AlertTriangle, XCircle, Info } from "lucide-svelte";
  import UiButton from "../Button.svelte";
  import type { DirtyItem, SaveStatus } from "./context.svelte";

  // Bottom save line of a SettingsPage.
  // explicit: "Unsaved: N" + list + Revert + Save (Ctrl+S); auto / immediate: where and when changes are written.
  let {
    mode = "explicit",
    dirty = [],
    onSave = undefined,
    onRevert = undefined,
    saving = false,
    disabled = false,
    status = null,
    title = undefined,
    text = undefined,
  }: {
    mode?: "explicit" | "auto" | "immediate";
    dirty?: DirtyItem[];
    onSave?: () => void;
    onRevert?: () => void;
    saving?: boolean;
    disabled?: boolean;
    status?: SaveStatus;
    /** auto / immediate: the bold part ("Changes are saved immediately") */
    title?: string;
    /** auto / immediate: the detail (where and when it takes effect) */
    text?: string;
  } = $props();

  const icons = { ok: CheckCircle2, warn: AlertTriangle, error: XCircle, info: Info };
  let isDirty = $derived(mode === "explicit" && dirty.length > 0);
  let list = $derived(dirty.map((d) => d.label).join(", "));
</script>

<div class="sb" class:dirty={isDirty}>
  <span class="mk" aria-hidden="true"></span>
  <div class="tx">
    {#if isDirty}
      <b>{$_("ui.service.save.unsaved", { values: { count: dirty.length } })}</b>
      <span class="list" title={list}>{list}</span>
    {:else if mode === "explicit" && status}
      {@const Icon = icons[status.tone]}
      <span class="st {status.tone}"><Icon size={15} strokeWidth={1.8} />{status.text}</span>
    {:else if mode === "explicit"}
      <span class="muted">{$_("ui.service.save.clean")}</span>
    {:else}
      {#if title}<b>{title}</b>{/if}
      {#if text}<span class="list wrap">{text}</span>{/if}
    {/if}
  </div>
  {#if mode !== "explicit" && status}
    {@const Icon = icons[status.tone]}
    <span class="st {status.tone} right"><Icon size={15} strokeWidth={1.8} />{status.text}</span>
  {/if}
  {#if mode === "explicit"}
    {#if isDirty && status}
      {@const Icon = icons[status.tone]}
      <span class="st {status.tone} side" title={status.text}><Icon size={15} strokeWidth={1.8} /></span>
    {/if}
    <span class="hk">Ctrl+S</span>
    <UiButton size="sm" variant="secondary" disabled={!isDirty || saving || disabled} onclick={() => onRevert?.()}>
      {$_("ui.service.save.revert")}
    </UiButton>
    <UiButton size="sm" variant="primary" loading={saving} disabled={!isDirty || disabled} onclick={() => onSave?.()}>
      {$_("app.save.1")}
    </UiButton>
  {/if}
</div>

<style>
  .sb {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 44px;
    padding: 6px 12px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    flex: none;
  }
  .sb.dirty {
    border-color: var(--c-line-2);
  }
  .mk {
    width: 6px;
    height: 6px;
    flex: none;
    background: var(--c-line-2);
  }
  .dirty .mk {
    background: var(--c-text);
  }
  .tx {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 10px;
    font-size: var(--fs-md);
  }
  b {
    color: var(--c-text);
    font-weight: 600;
    white-space: nowrap;
  }
  .list {
    color: var(--c-text-2);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .list.wrap {
    white-space: normal;
  }
  .muted {
    color: var(--c-text-3);
  }
  .st {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--c-text-2);
  }
  .st :global(svg) {
    flex: none;
  }
  .st.ok {
    color: var(--c-green);
  }
  .st.warn {
    color: var(--c-yellow);
  }
  .st.error {
    color: var(--c-red-hi);
  }
  .st.info {
    color: var(--c-blue);
  }
  .st.right {
    flex: none;
    max-width: 45%;
    font-size: var(--fs-sm);
  }
  .hk {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: nowrap;
  }
</style>
