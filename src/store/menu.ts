import { writable, derived, get, type Writable } from 'svelte/store';

/**
 * Navigation with a history stack.
 *
 * - `openSection(view)`  — top-level jump from the sidebar: clears history.
 * - `navigate(view, p)`  — go deeper (version page, addon page, dev tab): pushes history.
 * - `goBack()`           — pops history; falls back to "home".
 * - `currentView.select(view)` is kept for older call sites and behaves like `navigate`.
 *
 * Detail views read their parameters from `routeParams`.
 */
export type RouteParams = Record<string, any>;
type Entry = { view: string; params: RouteParams };

export const routeParams = writable<RouteParams>({});
const history = writable<Entry[]>([]);
export const canGoBack = derived(history, (h) => h.length > 0);

/** Direction of the last transition, for the view animation. */
export const navDirection = writable<'forward' | 'back' | 'section'>('section');

export function createMenuStore(init: string): Writable<string> & {
  select: (value: string, params?: RouteParams) => void;
} {
  const { subscribe, set, update } = writable<string>(init);

  return {
    subscribe,
    set,
    update,
    select: (view: string, params: RouteParams = {}) => navigate(view, params),
  };
}

export const currentView = createMenuStore("home");
export const previousView = writable("home");

function sameParams(a: RouteParams, b: RouteParams): boolean {
  return JSON.stringify(a ?? {}) === JSON.stringify(b ?? {});
}

function go(view: string, params: RouteParams) {
  previousView.set(get(currentView));
  routeParams.set(params ?? {});
  currentView.set(view);
}

export function navigate(view: string, params: RouteParams = {}) {
  const cur = get(currentView);
  const curParams = get(routeParams);
  if (cur === view && sameParams(curParams, params)) return;
  history.update((h) => [...h.slice(-30), { view: cur, params: curParams }]);
  navDirection.set('forward');
  go(view, params);
}

export function openSection(view: string, params: RouteParams = {}) {
  history.set([]);
  navDirection.set('section');
  if (get(currentView) === view && sameParams(get(routeParams), params)) return;
  go(view, params);
}

export function goBack() {
  const h = get(history);
  navDirection.set('back');
  if (h.length === 0) {
    go("home", {});
    return;
  }
  const last = h[h.length - 1];
  history.set(h.slice(0, -1));
  go(last.view, last.params);
}

/** Replace params of the current view without touching history (e.g. switching tabs inside a page). */
export function setRouteParams(params: RouteParams) {
  routeParams.set(params ?? {});
}
