import { SvelteSet } from "svelte/reactivity";

// All tiles of a grid share one observer. Keep the next row warm even when the column count changes.
type Grid = {
  observer: IntersectionObserver;
  resize: ResizeObserver;
  tiles: Map<HTMLElement, (near: boolean) => void>;
};
const grids = new WeakMap<Element, Grid>();

export function observeTile(node: HTMLElement, change: (near: boolean) => void) {
  const root = node.closest(".scroll, [data-addon-scroll]");
  if (!root || typeof IntersectionObserver === "undefined" || typeof ResizeObserver === "undefined") {
    change(true);
    return;
  }
  let grid = grids.get(root);
  if (!grid) {
    const tiles: Grid["tiles"] = new Map();
    const observe = (height: number) => new IntersectionObserver((entries) => {
      for (const entry of entries) tiles.get(entry.target as HTMLElement)?.(entry.isIntersecting);
    }, { root, rootMargin: `0px 0px ${height}px 0px` });
    let row = node.offsetHeight;
    const resize = new ResizeObserver(([entry]) => {
      const height = (entry.target as HTMLElement).offsetHeight;
      if (!grid || !tiles.size || !height || height === row) return;
      row = height;
      grid.observer.disconnect();
      grid.observer = observe(row);
      for (const tile of tiles.keys()) grid.observer.observe(tile);
    });
    grid = { observer: observe(row), resize, tiles };
    grids.set(root, grid);
  }
  const group = grid;
  group.tiles.set(node, change);
  group.observer.observe(node);
  if (group.tiles.size === 1) group.resize.observe(node);
  return {
    destroy() {
      const first = group.tiles.keys().next().value === node;
      group.observer.unobserve(node);
      group.tiles.delete(node);
      if (first) {
        group.resize.disconnect();
        const next = group.tiles.keys().next().value;
        if (next) group.resize.observe(next);
      }
      if (!group.tiles.size) {
        group.observer.disconnect();
        grids.delete(root);
      }
    },
  };
}

// Rows in the build and update lists are keyed by installed id, with no component of their own.
export function observeRows() {
  const near = new SvelteSet<string>();
  function watchRow(node: HTMLElement, id: string) {
    const handle = observeTile(node, (visible) => {
      if (visible) near.add(id);
      else near.delete(id);
    });
    return {
      destroy() {
        handle?.destroy();
        near.delete(id);
      },
    };
  }
  return { watchRow, near };
}
