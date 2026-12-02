<script lang="ts">
  // Zoom and pan of an image in a lightbox: the wheel zooms smoothly around the cursor (1x..max), the left button
  // drags the view while zoomed, a double click toggles between 1x and DBL_ZOOM. The content never leaves an empty gap
  // inside the frame. Key the component on the image (`{#key}`) to start every image at 1x.
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";

  let {
    children,
    max = 8,
    class: cls = "",
    style = "",
  }: { children: Snippet; max?: number; class?: string; style?: string } = $props();

  const DBL_ZOOM = 2.5;
  /** Wheel sensitivity: the scale changes by exp(-deltaY * WHEEL_K), about x1.1 per notch of a mouse wheel. */
  const WHEEL_K = 0.0008;
  /** Time constant of the zoom easing, ms: the scale covers ~63 % of the way to the target in this time. */
  const EASE_MS = 70;

  let el = $state<HTMLDivElement>();
  let s = $state(1);
  let x = $state(0);
  let y = $state(0);
  let drag = $state<{ id: number; sx: number; sy: number; ox: number; oy: number } | null>(null);

  /** The scale the animation runs to, and the point of the frame (p) with the point of the content (c) kept under it. */
  let target = 1;
  let anchor = { px: 0, py: 0, cx: 0, cy: 0 };
  let raf = 0;
  let lastT = 0;

  /** The translation kept so the scaled content still covers the whole frame. */
  function clampPan(nx: number, ny: number, ns: number): [number, number] {
    if (!el) return [0, 0];
    const w = el.clientWidth;
    const h = el.clientHeight;
    return [Math.min(0, Math.max(w - w * ns, nx)), Math.min(0, Math.max(h - h * ns, ny))];
  }

  /** Starts (or retargets) the eased zoom to `ns`, keeping the point (px, py) of the frame under the cursor. */
  function zoomAt(px: number, py: number, ns: number) {
    ns = Math.min(max, Math.max(1, ns));
    if (Math.abs(ns - 1) < 0.01) ns = 1;
    anchor = { px, py, cx: (px - x) / s, cy: (py - y) / s };
    target = ns;
    if (!raf) {
      lastT = performance.now();
      raf = requestAnimationFrame(tick);
    }
  }

  function tick(now: number) {
    const k = 1 - Math.exp(-Math.max(0, now - lastT) / EASE_MS);
    lastT = now;
    s += (target - s) * k;
    if (Math.abs(target - s) < 0.001) s = target;
    [x, y] = clampPan(anchor.px - anchor.cx * s, anchor.py - anchor.cy * s, s);
    raf = s === target ? 0 : requestAnimationFrame(tick);
  }

  function stopZoom() {
    cancelAnimationFrame(raf);
    raf = 0;
    target = s;
  }
  $effect(() => stopZoom);

  function point(e: MouseEvent): [number, number] {
    const r = el!.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  }

  // A wheel listener of a Svelte attribute may be passive; this one has to cancel the page scroll.
  $effect(() => {
    const node = el;
    if (!node) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const dy = e.deltaY * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? node.clientHeight : 1);
      const [px, py] = point(e);
      // From the target, not the animated scale: fast wheel notches add up instead of being lost mid-animation.
      zoomAt(px, py, target * Math.exp(-dy * WHEEL_K));
    };
    node.addEventListener("wheel", onWheel, { passive: false });
    return () => node.removeEventListener("wheel", onWheel);
  });

  function down(e: PointerEvent) {
    if (e.button !== 0 || (s === 1 && target === 1)) return;
    stopZoom();
    e.preventDefault();
    try {
      el!.setPointerCapture(e.pointerId);
    } catch {
      // no such active pointer (a synthetic event): the drag still works while the cursor stays inside
    }
    drag = { id: e.pointerId, sx: e.clientX, sy: e.clientY, ox: x, oy: y };
  }
  function move(e: PointerEvent) {
    if (!drag || e.pointerId !== drag.id) return;
    [x, y] = clampPan(drag.ox + e.clientX - drag.sx, drag.oy + e.clientY - drag.sy, s);
  }
  function up(e: PointerEvent) {
    if (drag && e.pointerId === drag.id) drag = null;
  }
  function dbl(e: MouseEvent) {
    const [px, py] = point(e);
    zoomAt(px, py, target > 1 ? 1 : DBL_ZOOM);
  }
</script>

<svelte:window onresize={() => ([x, y] = clampPan(x, y, s))} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  bind:this={el}
  class="zp {cls}"
  class:zoomed={s > 1}
  class:dragging={!!drag}
  {style}
  title={$_("ui.common.zoomHint")}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  ondblclick={dbl}
  ondragstart={(e) => e.preventDefault()}>
  <div class="zp-in" style="transform: translate({x}px, {y}px) scale({s});">
    {@render children()}
  </div>
  {#if s > 1}
    <span class="zp-level">{$_("ui.common.zoomLevel", { values: { value: Math.round(s * 100) } })}</span>
  {/if}
</div>

<style>
  .zp {
    position: relative;
    overflow: hidden;
    cursor: zoom-in;
    touch-action: none;
    user-select: none;
  }
  .zp.zoomed {
    cursor: grab;
  }
  .zp.dragging {
    cursor: grabbing;
  }
  .zp-in {
    transform-origin: 0 0;
    will-change: transform;
  }
  .zp-level {
    position: absolute;
    left: 10px;
    top: 10px;
    padding: 2px 8px;
    font-size: var(--fs-xs);
    color: var(--c-text-2);
    background: rgba(10, 11, 12, 0.8);
    border: 1px solid var(--c-line-2);
    pointer-events: none;
  }
</style>
