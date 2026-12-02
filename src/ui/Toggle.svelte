<script lang="ts">
  let {
    checked = $bindable(false),
    disabled = false,
    label = undefined,
    title = undefined,
    onchange = undefined,
  }: {
    checked?: boolean;
    disabled?: boolean;
    label?: string;
    title?: string;
    onchange?: (v: boolean) => void;
  } = $props();
</script>

<label class="ui-toggle" class:disabled {title}>
  <input
    type="checkbox"
    bind:checked
    {disabled}
    onchange={(e) => onchange?.((e.currentTarget as HTMLInputElement).checked)} />
  <span class="track"><span class="knob"></span></span>
  {#if label}<span class="lbl">{label}</span>{/if}
</label>

<style>
  .ui-toggle {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
    color: var(--c-text-2);
  }
  .disabled {
    opacity: 0.5;
    cursor: default;
  }
  input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }
  .track {
    position: relative;
    width: 32px;
    height: 16px;
    background: #0f1112;
    border: 1px solid var(--c-line-2);
    transition:
      background var(--t-fast),
      border-color var(--t-fast);
    flex: none;
  }
  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 10px;
    height: 10px;
    background: var(--c-text-3);
    transition:
      transform var(--t-fast) var(--ease),
      background var(--t-fast);
  }
  input:checked + .track {
    background: var(--c-amber-bg);
    border-color: var(--c-amber);
  }
  input:checked + .track .knob {
    transform: translateX(16px);
    background: var(--c-amber-hi);
  }
  input:focus-visible + .track {
    outline: 1px solid var(--c-amber);
    outline-offset: 2px;
  }
</style>
