// Dev mock of `@tauri-apps/api/app` (vite --mode mock only).
export const MOCK_APP_VERSION = "0.3.7";

export async function getVersion(): Promise<string> {
  return MOCK_APP_VERSION;
}

export async function getName(): Promise<string> {
  return "gw-launcher";
}

export async function getTauriVersion(): Promise<string> {
  return "2.0.0";
}

export async function getIdentifier(): Promise<string> {
  return "com.globalwar.launcher";
}

export async function show(): Promise<void> {}
export async function hide(): Promise<void> {}
