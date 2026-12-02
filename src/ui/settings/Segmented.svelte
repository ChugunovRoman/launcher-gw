<script lang="ts" generics="T extends string | number">
  // 2–4 mutually exclusive options as a segmented button group.
  let {
    options,
    value = $bindable(),
    disabled = false,
    onchange = undefined,
  }: {
    options: { value: T; label: string }[];
    value?: T;
    disabled?: boolean;
    onchange?: (v: T) => void;
  } = $props();

  function pick(v: T) {
    if (disabled || v === value) return;
    value = v;
    onchange?.(v);
  }
</script>

<div class="seg" role="radiogroup" class:disabled>
  {#each options as o (o.value)}
    <button type="button" role="radio" aria-checked={o.value === value} class:on={o.value === value} {disabled} onclick={() => pick(o.value)}>
      {o.label}
    </button>
  {/each}
</div>

<style>
  .seg {
    display: inline-flex;
    border: 1px solid var(--c-line-2);
    background: #0f1112;
  }
  .disabled {
    opacity: 0.5;
  }
  button {
    height: 30px;
    padding: 0 14px;
    background: none;
    border: none;
    border-left: 1px solid var(--c-line);
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-md);
    cursor: pointer;
    white-space: nowrap;
  }
  button:first-child {
    border-left: none;
  }
  button:hover:not(:disabled):not(.on) {
    background: var(--c-hover);
    color: var(--c-text);
  }
  .on {
    background: var(--c-panel-3);
    color: var(--c-text);
    box-shadow: inset 0 -2px 0 var(--c-amber);
  }
  button:disabled {
    cursor: default;
  }
</style>
