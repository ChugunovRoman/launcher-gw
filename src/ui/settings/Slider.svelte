<script lang="ts">
  // Track + numeric field. The value is clamped into [min, max] and snapped to step.
  let {
    value = $bindable(0),
    min = 0,
    max = 100,
    step = 1,
    disabled = false,
    unit = undefined,
    onchange = undefined,
  }: {
    value?: number;
    min?: number;
    max?: number;
    step?: number;
    disabled?: boolean;
    unit?: string;
    onchange?: (v: number) => void;
  } = $props();

  let pct = $derived(max > min ? ((value - min) / (max - min)) * 100 : 0);

  function set(raw: number) {
    if (!Number.isFinite(raw)) return;
    const snapped = Math.round((raw - min) / step) * step + min;
    const clamped = Math.min(max, Math.max(min, Number(snapped.toFixed(6))));
    value = clamped;
    onchange?.(clamped);
  }
</script>

<div class="sl" class:disabled>
  <input
    class="range"
    type="range"
    {min}
    {max}
    {step}
    {disabled}
    {value}
    style="--pct: {pct}%"
    oninput={(e) => set(Number((e.currentTarget as HTMLInputElement).value))} />
  <input
    class="ui-input num"
    type="number"
    {min}
    {max}
    {step}
    {disabled}
    {value}
    onchange={(e) => {
      const el = e.currentTarget as HTMLInputElement;
      set(Number(el.value));
      el.value = String(value);
    }} />
  {#if unit}<span class="unit">{unit}</span>{/if}
</div>

<style>
  .sl {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    max-width: 420px;
    min-width: 220px;
  }
  .disabled {
    opacity: 0.5;
  }
  .range {
    flex: 1;
    min-width: 0;
    height: 18px;
    margin: 0;
    appearance: none;
    background: transparent;
    cursor: pointer;
  }
  .range::-webkit-slider-runnable-track {
    height: 4px;
    background: linear-gradient(90deg, var(--c-amber) var(--pct), var(--c-line-2) var(--pct));
  }
  .range::-webkit-slider-thumb {
    appearance: none;
    width: 12px;
    height: 16px;
    margin-top: -6px;
    background: var(--c-text);
    border: 1px solid var(--c-bg);
  }
  .range:focus-visible {
    outline: 1px solid var(--c-amber);
    outline-offset: 2px;
  }
  .num {
    width: 84px;
    height: 28px;
    text-align: right;
    flex: none;
  }
  .unit {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
</style>
