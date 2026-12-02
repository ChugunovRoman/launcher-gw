<script lang="ts">
  let { value = $bindable(0), min = 0, max = 100, step = 1 } = $props();

  let isDragging = $state(false);
  let barElement: HTMLDivElement | undefined = $state();

  // Вычисляем процент заполнения для позиционирования кружка
  let percentage = $derived(((value - min) / (max - min)) * 100);

  function updateValue(clientX: number) {
    if (!barElement) return;

    const rect = barElement.getBoundingClientRect();
    const offsetX = clientX - rect.left;
    const rawPercentage = Math.max(0, Math.min(1, offsetX / rect.width));

    let newValue = min + rawPercentage * (max - min);

    // Применяем шаг
    value = Math.round(newValue / step) * step;
  }

  function onMouseDown(e: MouseEvent) {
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
</script>

<div class="track-container">
  <div class="track-bar" bind:this={barElement} onmousedown={onMouseDown}>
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
