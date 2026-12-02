// Dev mock of `@tauri-apps/api/event` (vite --mode mock only, see ./README.md).
// An in-memory event bus: `listen` / `once` / `emit` of the app and the mock timeline share it.

export type EventName = string;
export type EventCallback<T> = (event: Event<T>) => void;
export type UnlistenFn = () => void;

export interface Event<T> {
  event: EventName;
  id: number;
  payload: T;
}

export interface Options {
  target?: unknown;
}

export enum TauriEvent {
  WINDOW_RESIZED = "tauri://resize",
  WINDOW_MOVED = "tauri://move",
  WINDOW_CLOSE_REQUESTED = "tauri://close-requested",
  WINDOW_DESTROYED = "tauri://destroyed",
  WINDOW_FOCUS = "tauri://focus",
  WINDOW_BLUR = "tauri://blur",
  WINDOW_SCALE_FACTOR_CHANGED = "tauri://scale-change",
  WINDOW_THEME_CHANGED = "tauri://theme-changed",
  WINDOW_CREATED = "tauri://window-created",
  WEBVIEW_CREATED = "tauri://webview-created",
  DRAG_ENTER = "tauri://drag-enter",
  DRAG_OVER = "tauri://drag-over",
  DRAG_DROP = "tauri://drag-drop",
  DRAG_LEAVE = "tauri://drag-leave",
}

const handlers = new Map<string, Set<EventCallback<any>>>();
let nextId = 1;

export async function listen<T>(event: EventName, handler: EventCallback<T>, _options?: Options): Promise<UnlistenFn> {
  return listenSync(event, handler);
}

export function listenSync<T>(event: EventName, handler: EventCallback<T>): UnlistenFn {
  let set = handlers.get(event);
  if (!set) {
    set = new Set();
    handlers.set(event, set);
  }
  set.add(handler);
  return () => {
    handlers.get(event)?.delete(handler);
  };
}

export async function once<T>(event: EventName, handler: EventCallback<T>, _options?: Options): Promise<UnlistenFn> {
  const off = listenSync<T>(event, (e) => {
    off();
    handler(e);
  });
  return off;
}

/** Synchronous delivery to every handler; a throwing handler does not stop the others. */
export function emitSync(event: EventName, payload?: unknown): void {
  const set = handlers.get(event);
  if (!set || set.size === 0) return;
  const message: Event<unknown> = { event, id: nextId++, payload };
  for (const h of [...set]) {
    try {
      h(message);
    } catch (e) {
      console.error(`[mock] handler of '${event}' failed:`, e);
    }
  }
}

export async function emit<T>(event: EventName, payload?: T): Promise<void> {
  emitSync(event, payload);
}

export async function emitTo<T>(_target: unknown, event: EventName, payload?: T): Promise<void> {
  emitSync(event, payload);
}

/** Names with at least one listener: handy from the console (`__mock.events()`). */
export function listenedEvents(): string[] {
  return [...handlers.entries()].filter(([, s]) => s.size > 0).map(([k]) => k);
}

const w = window as any;
w.__mock = w.__mock ?? {};
w.__mock.emit = (event: string, payload?: unknown) => emitSync(event, payload);
w.__mock.events = listenedEvents;
