// Dev mock of `@tauri-apps/api/path` (vite --mode mock only): Windows-style paths.
const SEP = "\\";

export function sep(): string {
  return SEP;
}

export function delimiter(): string {
  return ";";
}

export async function join(...paths: string[]): Promise<string> {
  return paths
    .filter((p) => p !== undefined && p !== null && p !== "")
    .map((p, i) => (i === 0 ? String(p).replace(/[\\/]+$/, "") : String(p).replace(/^[\\/]+|[\\/]+$/g, "")))
    .join(SEP);
}

export async function normalize(path: string): Promise<string> {
  return path.replace(/\//g, SEP);
}

export async function resolve(...paths: string[]): Promise<string> {
  return join(...paths);
}

export async function dirname(path: string): Promise<string> {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i > 0 ? path.slice(0, i) : path;
}

export async function basename(path: string, ext?: string): Promise<string> {
  const name = path.split(/[\\/]/).pop() ?? path;
  return ext && name.endsWith(ext) ? name.slice(0, -ext.length) : name;
}

export async function extname(path: string): Promise<string> {
  const name = path.split(/[\\/]/).pop() ?? "";
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1) : "";
}

export async function isAbsolute(path: string): Promise<boolean> {
  return /^[a-zA-Z]:[\\/]/.test(path) || path.startsWith("\\\\");
}

const dir = (p: string) => async () => p;
export const appDataDir = dir("C:\\Users\\Player\\AppData\\Roaming\\gw-launcher");
export const appLocalDataDir = dir("C:\\Users\\Player\\AppData\\Local\\gw-launcher");
export const appConfigDir = dir("C:\\Users\\Player\\AppData\\Roaming\\gw-launcher");
export const appCacheDir = dir("C:\\Users\\Player\\AppData\\Local\\gw-launcher\\cache");
export const appLogDir = dir("C:\\Users\\Player\\AppData\\Local\\gw-launcher\\logs");
export const homeDir = dir("C:\\Users\\Player");
export const documentDir = dir("C:\\Users\\Player\\Documents");
export const downloadDir = dir("C:\\Users\\Player\\Downloads");
export const desktopDir = dir("C:\\Users\\Player\\Desktop");
export const tempDir = dir("C:\\Users\\Player\\AppData\\Local\\Temp");
export const resourceDir = dir("C:\\Games\\GW");
export const executableDir = dir("C:\\Games\\GW");
