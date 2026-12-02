import { writable, derived, get, type Writable } from 'svelte/store';

/**
 * Navigation with a browser-like history.
 *
 * - `openSection(view)`  — top-level jump from the sidebar;
 * - `navigate(view, p)`  — go deeper (version page, addon page, dev tab);
 * - `goBack()` / `goForward()` — walk the history (titlebar arrows, mouse X1/X2, Alt+←/→); back falls back to "home".
 * - `currentView.select(view)` is kept for older call sites and behaves like `navigate`.
 *
 * Every jump pushes the current page to the back stack and clears the forward stack, as in a browser.
 * Detail views read their parameters from `routeParams`.
 */
export type RouteParams = Record<string, any>;
type Entry = { view: string; params: RouteParams };

const HISTORY_MAX = 50;

export const routeParams = writable<RouteParams>({});
const backStack = writable<Entry[]>([]);
const forwardStack = writable<Entry[]>([]);
export const canGoBack = derived(backStack, (h) => h.length > 0);
/** The page "back" leads to (null when the history is empty). */
export const backTarget = derived(backStack, (h): Readonly<Entry> | null => h[h.length - 1] ?? null);
export const canGoForward = derived(forwardStack, (h) => h.length > 0);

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

function current(): Entry {
  return { view: get(currentView), params: get(routeParams) };
}

function push(dir: 'forward' | 'section', view: string, params: RouteParams) {
  const cur = current();
  if (cur.view === view && sameParams(cur.params, params)) return;
  backStack.update((h) => [...h.slice(-(HISTORY_MAX - 1)), cur]);
  forwardStack.set([]);
  navDirection.set(dir);
  go(view, params);
}

export function navigate(view: string, params: RouteParams = {}) {
  push('forward', view, params);
}

export function openSection(view: string, params: RouteParams = {}) {
  push('section', view, params);
}

export function goBack() {
  const h = get(backStack);
  navDirection.set('back');
  if (h.length === 0) {
    if (get(currentView) !== "home") push('section', "home", {});
    return;
  }
  const last = h[h.length - 1];
  backStack.set(h.slice(0, -1));
  forwardStack.update((f) => [...f, current()]);
  go(last.view, last.params);
}

export function goForward() {
  const f = get(forwardStack);
  if (f.length === 0) return;
  const next = f[f.length - 1];
  forwardStack.set(f.slice(0, -1));
  backStack.update((h) => [...h.slice(-(HISTORY_MAX - 1)), current()]);
  navDirection.set('forward');
  go(next.view, next.params);
}

/** Replace params of the current view without touching history (e.g. switching tabs inside a page). */
export function setRouteParams(params: RouteParams) {
  routeParams.set(params ?? {});
}
