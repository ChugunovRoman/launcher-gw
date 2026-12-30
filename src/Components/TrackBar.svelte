<script lang="ts">
  import { onDestroy } from "svelte";

  let { value = $bindable(0), min = 0, max = 100, step = 1 } = $props();

  let isDragging = $state(false);
  let barElement: HTMLDivElement | undefined = $state();

  // Вычисляем процент заполнения для позиционирования кружка
  let percentage = $derived(max > min ? Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100)) : 0);

  function setValue(next: number) {
    const snapped = step > 0 ? min + Math.round((next - min) / step) * step : next;
    value = Math.max(min, Math.min(max, snapped));
  }

  function onKeyDown(e: KeyboardEvent) {
    switch (e.key) {
      case "Home": setValue(min); break;
      case "End": setValue(max); break;
      case "ArrowRight":
      case "ArrowUp": setValue(value + step); break;
      case "ArrowLeft":
      case "ArrowDown": setValue(value - step); break;
      default: return;
    }
    e.preventDefault();
  }

  function updateValue(clientX: number) {
    if (!barElement) return;

    const rect = barElement.getBoundingClientRect();
    if (!rect.width) return;
    const offsetX = clientX - rect.left;
    const rawPercentage = Math.max(0, Math.min(1, offsetX / rect.width));

    setValue(min + rawPercentage * (max - min));
  }

  function onMouseDown(e: MouseEvent) {
    if (e.button !== 0) return;
    barElement?.focus();
    isDragging = true;
    updateValue(e.clientX);

    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
  }

  function onMouseMove(e: MouseEvent) {
    if (isDragging) updateValue(e.clientX);
  }

  function onMouseUp() {
    isDragging = false;
    window.removeEventListener("mousemove", onMouseMove);
    window.removeEventListener("mouseup", onMouseUp);
  }
  onDestroy(onMouseUp);
</script>

<div class="track-container">
  <div class="track-bar" bind:this={barElement} role="slider" tabindex="0"
    aria-valuemin={min} aria-valuemax={max} aria-valuenow={value} onkeydown={onKeyDown} onmousedown={onMouseDown}>
    <div class="track-line"></div>

    <div class="track-thumb" style:left="{percentage}%" class:active={isDragging}></div>
  </div>
</div>

<style>
  .track-container {
    width: 100%;
    padding: 14px 0;
    user-select: none;
  }
  .track-bar {
    position: relative;
    width: 100%;
    height: 4px;
    cursor: pointer;
    display: flex;
    align-items: center;
  }
  .track-line {
    position: absolute;
    width: 100%;
    height: 100%;
    background: rgba(255, 255, 255, 0.1);
  }
  .track-thumb {
    position: absolute;
    width: 12px;
    height: 12px;
    background: var(--c-amber-hi);
    transform: translate(-50%, 0) rotate(45deg);
    transition: transform 0.1s ease, box-shadow 0.1s ease;
    z-index: 2;
  }
  .track-thumb:hover,
  .track-thumb.active {
    transform: translate(-50%, 0) rotate(45deg) scale(1.2);
    box-shadow: 0 0 8px rgba(212, 138, 28, 0.5);
  }
</style>
