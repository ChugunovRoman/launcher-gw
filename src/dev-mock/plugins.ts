// Dev mocks of the Tauri plugins (vite --mode mock only): shell, dialog, clipboard-manager, window-state.
// One file, aliased several times in vite.config.js: every export any of them needs lives here.

// --- @tauri-apps/plugin-shell -----------------------------------------------------------------------------------------

/** shell `open(url)`: a browser tab (headless: nothing). Dialog `open(options)`: no file picked. */
export async function open(arg?: unknown, _openWith?: string): Promise<null> {
  if (typeof arg === "string") {
    console.info("[mock] open:", arg);
    try {
      if (/^https?:\/\//.test(arg) && !navigator.webdriver) window.open(arg, "_blank", "noopener");
    } catch {
      /* no-op */
    }
    return null;
  }
  console.info("[mock] dialog open:", arg);
  return null;
}

export class Command {
  static create() {
    return new Command();
  }
  static sidecar() {
    return new Command();
  }
  async execute() {
    return { code: 0, signal: null, stdout: "", stderr: "" };
  }
  async spawn() {
    return { pid: 0, write: async () => {}, kill: async () => {} };
  }
  on() {
    return this;
  }
  stdout = { on: () => this.stdout };
  stderr = { on: () => this.stderr };
}

// --- @tauri-apps/plugin-dialog ----------------------------------------------------------------------------------------

export async function save(options?: unknown): Promise<null> {
  console.info("[mock] dialog save:", options);
  return null;
}

/** Confirmations answer "no": nothing destructive happens in the mock. */
export async function ask(message: string, _options?: unknown): Promise<boolean> {
  console.info("[mock] dialog ask:", message);
  return false;
}

export async function confirm(message: string, _options?: unknown): Promise<boolean> {
  console.info("[mock] dialog confirm:", message);
  return false;
}

export async function message(text: string, _options?: unknown): Promise<void> {
  console.info("[mock] dialog message:", text);
}

// --- @tauri-apps/plugin-clipboard-manager -----------------------------------------------------------------------------

export async function writeText(text: string): Promise<void> {
  try {
    await navigator.clipboard?.writeText(text);
  } catch (e) {
    console.info("[mock] clipboard write refused:", e);
  }
}

export async function readText(): Promise<string> {
  try {
    return (await navigator.clipboard?.readText()) ?? "";
  } catch {
    return "";
  }
}

export async function clear(): Promise<void> {}

// --- @tauri-apps/plugin-window-state / tauri-plugin-window-state-api ---------------------------------------------------

export enum StateFlags {
  SIZE = 1,
  POSITION = 2,
  MAXIMIZED = 4,
  VISIBLE = 8,
  DECORATIONS = 16,
  FULLSCREEN = 32,
  ALL = 63,
}

export async function saveWindowState(_flags?: StateFlags): Promise<void> {}
export async function restoreState(_label?: string, _flags?: StateFlags): Promise<void> {}
export async function restoreStateCurrent(_flags?: StateFlags): Promise<void> {}
export async function filename(): Promise<string> {
  return ".window-state.json";
}
