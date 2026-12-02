<script lang="ts">
  // Thin flat progress bar. value: 0..100, or null for indeterminate.
  let {
    value = null,
    tone = "amber",
    height = 4,
    label = undefined,
  }: {
    value?: number | null;
    tone?: "amber" | "blue" | "red" | "green";
    height?: number;
    label?: string;
  } = $props();

  let pct = $derived(value === null ? 0 : Math.max(0, Math.min(100, value)));
</script>

<div
  class="ui-progress {tone}"
  class:indet={value === null}
  style="height:{height}px"
  role="progressbar"
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={value === null ? undefined : Math.round(pct)}>
  <div class="fill" style="width:{value === null ? 35 : pct}%"></div>
</div>

<style>
  .ui-progress {
    position: relative;
    width: 100%;
    overflow: hidden;
    background: rgba(255, 255, 255, 0.07);
  }
  .fill {
    height: 100%;
    background: linear-gradient(90deg, var(--c-amber-lo), var(--c-amber-hi));
    transition: width 0.3s var(--ease);
  }
  .blue .fill {
    background: linear-gradient(90deg, #3d6f9e, var(--c-blue));
  }
  .red .fill {
    background: var(--c-red);
  }
  .green .fill {
    background: var(--c-green);
  }
  .indet .fill {
    position: absolute;
    animation: ui-indet 1.2s ease-in-out infinite;
  }
  @keyframes ui-indet {
    from {
      left: -35%;
    }
    to {
      left: 100%;
    }
  }
</style>
