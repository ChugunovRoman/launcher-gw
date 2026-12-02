<script lang="ts">
  let {
    progress = $bindable(0),
    width = $bindable<number | undefined>(),
    maxWidth = $bindable<string | undefined>(),
    height = $bindable<number | undefined>(),
    showPercents = true,
    style = "",
  } = $props();
</script>

<div class="progress-container" style="width: {width}px; max-width: {maxWidth}; height: {height}px; {style}">
  <div class="progress-bar" style="width: {Math.min(100, Math.max(0, Number(progress.toFixed(2))))}%;"></div>
  {#if showPercents}
    <span class="progress-text">{Number(progress.toFixed(2))}%</span>
  {/if}
</div>

<style>
  .progress-container {
    width: 100%;
    height: 6px;
    background: rgba(255, 255, 255, 0.07);
    overflow: hidden;
    position: relative;
    margin: 6px 0;
  }
  .progress-bar {
    height: 100%;
    background: linear-gradient(90deg, var(--c-amber-lo), var(--c-amber-hi));
    transition: width 0.2s ease;
  }
  .progress-text {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    font-size: var(--fs-xs);
    font-weight: 600;
    color: var(--c-text);
    text-shadow: 0 0 3px #000, 0 0 3px #000;
  }
</style>
