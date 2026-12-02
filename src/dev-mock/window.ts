// Dev mock of `@tauri-apps/api/window` (vite --mode mock only): a window whose methods do nothing.
import type { UnlistenFn } from "./event";

const noop = async () => {};
const unlisten = async (): Promise<UnlistenFn> => () => {};

class MockWindow {
  label = "main";
  minimize = noop;
  unminimize = noop;
  maximize = noop;
  unmaximize = noop;
  toggleMaximize = noop;
  show = noop;
  hide = noop;
  close = noop;
  destroy = noop;
  setFocus = noop;
  setTitle = noop;
  setSize = noop;
  setPosition = noop;
  setAlwaysOnTop = noop;
  setDecorations = noop;
  setResizable = noop;
  center = noop;
  startDragging = noop;
  isMaximized = async () => false;
  isMinimized = async () => false;
  isFullscreen = async () => false;
  isVisible = async () => true;
  isFocused = async () => true;
  isDecorated = async () => false;
  isResizable = async () => true;
  scaleFactor = async () => window.devicePixelRatio || 1;
  innerSize = async () => ({ width: window.innerWidth, height: window.innerHeight });
  outerSize = async () => ({ width: window.outerWidth, height: window.outerHeight });
  innerPosition = async () => ({ x: 0, y: 0 });
  outerPosition = async () => ({ x: 0, y: 0 });
  title = async () => document.title;
  onResized = unlisten;
  onMoved = unlisten;
  onCloseRequested = unlisten;
  onFocusChanged = unlisten;
  onScaleChanged = unlisten;
  onThemeChanged = unlisten;
  onDragDropEvent = unlisten;
  listen = unlisten;
  once = unlisten;
  emit = noop;
}

const current = new MockWindow();

export function getCurrentWindow(): MockWindow {
  return current;
}

export function getCurrent(): MockWindow {
  return current;
}

export async function getAllWindows(): Promise<MockWindow[]> {
  return [current];
}

export const Window = MockWindow;
