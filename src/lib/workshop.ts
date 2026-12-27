import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as shellOpen } from "@tauri-apps/plugin-shell";
import { writable, get } from "svelte/store";
import { authorError } from "./addonAuthor";
import { addonsError } from "./addons";

// The addon workshop ("Мастерская"): the author's own addons — create from the built-in template, edit the card and
// the manifest, test in the game, link a repo, publish (plans/addon_workshop/plan.md, impl.md §3 — the contract of
// the backend commands). Backend: src-tauri/src/handlers/workshop.rs, src-tauri/src/service/workshop*.rs.
// Types keep the snake_case field names of the backend (impl.md §3); command arguments are camelCase (Tauri).

export type Status = "ok" | "warn" | "missing" | "unknown";
export type EnvRowId = "git" | "git_identity" | "token" | "token_rights" | "two_factor" | "github" | "root" | "game" | "api";
export type NeededFor = "create" | "publish" | "test" | "info";

export type EnvRow = { id: EnvRowId; status: Status; detail: string | null; needed_for: NeededFor };

export type EnvCheck = {
  rows: EnvRow[];
  can_create: boolean;
  can_publish: boolean;
  git_version: string | null;
  git_name: string | null;
  git_email: string | null;
  login: string | null;
  token_kind: "classic" | "fine_grained" | null;
  scopes: string[] | null;
  root: string | null;
  api_version: string;
};

export type WorkshopMode = "none" | "official" | "own" | "existing";

export type WorkshopGit = { dirty: number; ahead: number; behind: number; has_git: boolean };

export type WorkshopAddon = {
  path: string;
  exists: boolean;
  id: string;
  id_mismatch: boolean;
  name: string | null;
  version: string | null;
  type: string | null;
  /** data: URL */
  icon: string | null;
  mode: WorkshopMode;
  repo: string | null;
  issue: number | null;
  git: WorkshopGit | null;
  linked_versions: string[];
  template_update: boolean;
};

export type IdCheck = {
  format_ok: boolean;
  reserved: boolean;
  folder_taken: boolean;
  workshop_taken: boolean;
  /** null — no network */
  catalog_taken: boolean | null;
};

export type CreateRequest = {
  id: string;
  type: string;
  name: string;
  name_en: string | null;
  summary: string | null;
  description: string | null;
  authors: string | null;
  maintainer: string | null;
  license: string;
  root: string;
  game: string;
  game_version: string | null;
};

export type CreateStep = "folder" | "template" | "fill" | "git" | "list";
/** `state`: running | done | skipped | error (the backend); `detail` may be an error code (`WORKSHOP_ERR_*`). */
export type CreateProgress = { step: CreateStep | string; state: "running" | "done" | "skipped" | "error" | string; detail: string | null };

export type Card = {
  name: Record<string, string>;
  summary: Record<string, string>;
  tags: string[];
  authors: string;
  maintainers: string;
  license: string;
  permission: string;
  homepage: string;
  source: string;
  donate: string;
  /** "" — no language, "ru", "en" */
  description: Record<string, string>;
  icon: string | null;
  screenshots: string[];
};

/**
 * The images of `workshop_save_card` (the backend's `ImagesArg`): `icon` — a data: URL of a WebP to write, `""` — remove
 * the icon, `null` — keep it; `screenshots` — the final list in order (a data: URL is written, a file name of
 * `catalog/screenshots/` is kept), `null` — keep them all.
 */
export type CardImages = { icon: string | null; screenshots: string[] | null };

export type Manifest = {
  id: string;
  version: string;
  type: string;
  api_min: string | null;
  /** `[addon] game`: the releases of the game the addon is made for (`0.5*-Beta, Global-War-Dev >= patch`); null — not set. */
  game: string | null;
  depends: string[];
  load_after: string[];
  conflicts: string[];
  capabilities: string[];
  lua_entry: string | null;
};

export type TemplateFileState = "new" | "changed" | "same" | "user_changed" | "blocked";
export type TemplateDiff = {
  from: number | null;
  to: number;
  files: { path: string; state: TemplateFileState; old: string | null; new: string }[];
};

export type GitState = {
  has_git: boolean;
  branch: string | null;
  remote: string | null;
  dirty: string[];
  ahead: number;
  behind: number;
};

export type Commit = { hash: string; message: string; author: string; date: string; pushed: boolean };

export type ApplicationState = {
  issue: number | null;
  issue_state: "open" | "closed" | null;
  approved: boolean;
  rejected: boolean;
  repo_exists: boolean;
  invited: boolean;
  member: boolean;
};

export type ReleaseState = "pending" | "listed" | "rejected" | "invalid" | "yanked" | "github" | "unknown";
export type ReleaseStatus = { version: string; status: ReleaseState; reason: string | null; url: string | null; date: string | null };

// ---------------------------------------------------------------------------------------------------------------------
// Commands (impl.md §3)

export const workshopEnvCheck = () => invoke<EnvCheck>("workshop_env_check");
export const workshopGameReleases = () => invoke<string[]>("workshop_game_releases");
export const workshopSetGitIdentity = (name: string, email: string) => invoke<EnvCheck>("workshop_set_git_identity", { name, email });
export const workshopSetRoot = (path: string) => invoke<EnvCheck>("workshop_set_root", { path });
export const workshopList = () => invoke<WorkshopAddon[]>("workshop_list");
export const workshopCheckId = (id: string, root: string | null) => invoke<IdCheck>("workshop_check_id", { id, root: root || null });
export const workshopCreate = (request: CreateRequest) => invoke<WorkshopAddon>("workshop_create", { request });
export const workshopImport = (path: string) => invoke<WorkshopAddon>("workshop_import", { path });
export const workshopForget = (path: string) => invoke<void>("workshop_forget", { path });
export const workshopRelocate = (oldPath: string, newPath: string) => invoke<WorkshopAddon>("workshop_relocate", { oldPath, newPath });
export const workshopDelete = (path: string, force = false) => invoke<void>("workshop_delete", { path, force });
export const workshopReadCard = (path: string) => invoke<Card>("workshop_read_card", { path });
export const workshopSaveCard = (path: string, card: Card, images: CardImages) => invoke<Card>("workshop_save_card", { path, card, images });
export const workshopReadManifest = (path: string) => invoke<Manifest>("workshop_read_manifest", { path });
export const workshopSaveManifest = (path: string, manifest: Manifest) => invoke<Manifest>("workshop_save_manifest", { path, manifest });
export const workshopTemplateDiff = (path: string) => invoke<TemplateDiff>("workshop_template_diff", { path });
export const workshopTemplateApply = (path: string, files: string[]) => invoke<WorkshopAddon>("workshop_template_apply", { path, files });
export const workshopGitStatus = (path: string) => invoke<GitState>("workshop_git_status", { path });
export const workshopGitCommitPush = (path: string, message: string) => invoke<GitState>("workshop_git_commit_push", { path, message });
export const workshopGitPull = (path: string) => invoke<GitState>("workshop_git_pull", { path });
export const workshopGitLog = (path: string, limit: number) => invoke<Commit[]>("workshop_git_log", { path, limit });
export const workshopApplicationUrl = (path: string, maintainer: string) => invoke<string>("workshop_application_url", { path, maintainer });
export const workshopApplicationStatus = (path: string) => invoke<ApplicationState>("workshop_application_status", { path });
export const workshopAcceptInvitation = (path: string) => invoke<ApplicationState>("workshop_accept_invitation", { path });
export const workshopCreateOwnRepo = (path: string, ownIndexRepo: string | null) =>
  invoke<WorkshopAddon>("workshop_create_own_repo", { path, ownIndexRepo: ownIndexRepo || null });
export const workshopLinkRepo = (path: string, repo: string) => invoke<WorkshopAddon>("workshop_link_repo", { path, repo });
export const workshopReleaseStatus = (path: string) => invoke<ReleaseStatus[]>("workshop_release_status", { path });
export const workshopSetMode = (path: string, mode: WorkshopMode) => invoke<WorkshopAddon>("workshop_set_mode", { path, mode });
export const workshopBumpVersion = (path: string, part: "patch" | "minor" | "major") => invoke<Manifest>("workshop_bump_version", { path, part });

export function onCreateProgress(cb: (p: CreateProgress) => void): Promise<UnlistenFn> {
  return listen<CreateProgress>("workshop-create-progress", (e) => cb(e.payload));
}

// ---------------------------------------------------------------------------------------------------------------------
// Shared state

/** "My addons" (null — not loaded yet). */
export const workshopAddons = writable<WorkshopAddon[] | null>(null);
/** The last environment check (null — not checked yet). */
export const envCheck = writable<EnvCheck | null>(null);
/** The catalog side of the addons (application, releases), by path; loaded lazily, network. */
export const remoteStates = writable<Record<string, RemoteState>>({});

export type RemoteState = { application: ApplicationState | null; releases: ReleaseStatus[] | null; at: number };

export async function refreshWorkshop(): Promise<WorkshopAddon[]> {
  const list = await workshopList();
  workshopAddons.set(list);
  return list;
}

export async function refreshEnv(): Promise<EnvCheck> {
  const env = await workshopEnvCheck();
  envCheck.set(env);
  return env;
}

/** Puts a changed addon into the list (the answer of a command). */
export function putAddon(addon: WorkshopAddon, oldPath?: string) {
  workshopAddons.update((list) => {
    if (!list) return list;
    const key = samePath(oldPath ?? addon.path);
    const i = list.findIndex((a) => samePath(a.path) === key);
    if (i < 0) return [...list, addon];
    const next = list.slice();
    next[i] = addon;
    return next;
  });
}

export function dropAddon(path: string) {
  workshopAddons.update((list) => list && list.filter((a) => samePath(a.path) !== samePath(path)));
}

/** Paths on Windows: the case and a trailing slash do not make another folder. */
export function samePath(p: string): string {
  return p.trim().replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
}

const REMOTE_TTL = 5 * 60 * 1000;

/** The application and the releases of an addon (cached for a few minutes; `force` — now). */
export async function loadRemote(addon: WorkshopAddon, force = false): Promise<RemoteState> {
  const key = samePath(addon.path);
  const cached = get(remoteStates)[key];
  if (cached && !force && Date.now() - cached.at < REMOTE_TTL) return cached;
  let application: ApplicationState | null = cached?.application ?? null;
  let releases: ReleaseStatus[] | null = cached?.releases ?? null;
  if (addon.mode === "official" && !addon.repo) {
    application = await workshopApplicationStatus(addon.path).catch(() => application);
  }
  if (addon.repo) {
    releases = await workshopReleaseStatus(addon.path).catch(() => releases);
  }
  const state: RemoteState = { application, releases, at: Date.now() };
  remoteStates.update((m) => ({ ...m, [key]: state }));
  return state;
}

export function remoteOf(map: Record<string, RemoteState>, addon: WorkshopAddon): RemoteState | null {
  return map[samePath(addon.path)] ?? null;
}

// ---------------------------------------------------------------------------------------------------------------------
// Status of an addon (plan §7)

export type ChipTone = "neutral" | "amber" | "light" | "red" | "green" | "blue";
export type Chip = { key: string; values?: Record<string, string | number>; tone: ChipTone; dot?: boolean; title?: string };

/** The newest release: the backend sends the list newest version first (`date` is when the state was checked). */
export function latestRelease(list: ReleaseStatus[] | null | undefined): ReleaseStatus | null {
  return list?.[0] ?? null;
}

const RELEASE_TONE: Record<ReleaseState, ChipTone> = {
  pending: "amber",
  listed: "green",
  rejected: "red",
  invalid: "red",
  yanked: "neutral",
  github: "blue",
  unknown: "neutral",
};

export function releaseChip(r: ReleaseStatus): Chip {
  return { key: `ui.workshop.release.${r.status}`, values: { version: r.version }, tone: RELEASE_TONE[r.status] ?? "neutral", title: r.reason ?? undefined };
}

/** The main status of an addon (one chip). */
export function statusChip(a: WorkshopAddon, remote: RemoteState | null): Chip {
  if (!a.exists) return { key: "ui.workshop.status.missing", tone: "neutral" };
  if (a.repo) {
    const last = latestRelease(remote?.releases);
    if (last) return releaseChip(last);
    const dirty = !!a.git && (a.git.dirty > 0 || a.git.ahead > 0);
    return { key: "ui.workshop.status.repo", tone: "amber", dot: dirty };
  }
  if (a.mode === "official") {
    const app = remote?.application;
    if (app?.rejected) return { key: "ui.workshop.status.rejected", tone: "red" };
    if (app?.member || (app?.repo_exists && !app.invited)) return { key: "ui.workshop.status.linkRepo", tone: "light" };
    if (app?.invited) return { key: "ui.workshop.status.invited", tone: "light" };
    const issue = app?.issue ?? a.issue;
    if (issue) return { key: "ui.workshop.status.applied", values: { issue }, tone: "blue" };
    return { key: "ui.workshop.status.applying", tone: "blue" };
  }
  return { key: "ui.workshop.status.local", tone: "neutral" };
}

/** The addon needs something from the author (filter "Needs action"). */
export function needsAction(a: WorkshopAddon, remote: RemoteState | null): boolean {
  if (!a.exists || a.id_mismatch || a.template_update) return true;
  const app = remote?.application;
  if (a.mode === "official" && !a.repo && (app?.rejected || app?.invited || app?.member)) return true;
  const last = latestRelease(remote?.releases);
  return !!last && (last.status === "rejected" || last.status === "invalid");
}

export function inCatalog(remote: RemoteState | null): boolean {
  return !!remote?.releases?.some((r) => r.status === "listed");
}

// ---------------------------------------------------------------------------------------------------------------------
// Errors

/** `CODE: detail` of the backend -> the locale key (+ a fallback key) and the detail. */
export function workshopError(err: unknown): { key: string; detail: string } {
  const text = typeof err === "string" ? err : String((err as any)?.message ?? err);
  const m = /^(WORKSHOP_ERR_[A-Z0-9_]+)(?::\s?(.*))?$/s.exec(text);
  if (m?.[1] === "WORKSHOP_ERR_IMAGE" && /^catalog_icon_(bytes|format|size)$/.test(m[2] ?? "")) {
    return { key: `app.addonAuthor.codes.${m[2]}`, detail: "" };
  }
  if (m) return { key: `ui.workshop.errors.${m[1]}`, detail: m[2] ?? "" };
  if (/^(AUTHOR_ERR_|INVALID_TOKEN)/.test(text)) return authorError(text);
  if (/^ADDONS_ERR_/.test(text) || (err && typeof err === "object" && "code" in (err as any))) {
    const info = addonsError(err);
    return { key: info.key, detail: info.detail };
  }
  return { key: "ui.workshop.errors.unknown", detail: text };
}

/** The text of an error for the UI: `t` is `$_`. */
export function errorText(t: (key: string, opts?: any) => string, err: unknown): string {
  const info = workshopError(err);
  const fallback = t("ui.workshop.errors.unknown");
  const msg = t(info.key, { default: fallback });
  return info.detail ? `${msg} ${info.detail}` : msg;
}

export function errorCode(err: unknown): string {
  const text = typeof err === "string" ? err : String((err as any)?.message ?? err);
  return /^([A-Z_]+_ERR_[A-Z0-9_]+)/.exec(text)?.[1] ?? "";
}

// ---------------------------------------------------------------------------------------------------------------------
// Helpers

export const ADDON_TYPES = ["content", "graphics", "audio", "script", "ui", "localization", "library", "location"] as const;
/** Types whose manifest needs api_min (scripts). */
export const SCRIPT_TYPES = ["script", "library"];
export const LICENSES = ["CC-BY-NC-4.0", "CC-BY-4.0", "MIT"] as const;
export const CAPABILITIES = ["fs_write", "ffi", "os_exec"] as const;
export const ID_MAX = 64;
export const SCRIPT_ID_MAX = ID_MAX - "_main".length;
export const DEFAULT_GAME = "Global-War-Dev";
export const NAME_MAX = 80;
export const SUMMARY_MAX = 200;
export const TAGS_MAX = 10;
export const SHOTS_MAX = 10;
export const OFFICIAL_INDEX = "Global-War-Addons/index";

export const ID_RE = /^[a-z0-9_]{1,64}$/;

const TRANSLIT: Record<string, string> = {
  а: "a", б: "b", в: "v", г: "g", д: "d", е: "e", ё: "e", ж: "zh", з: "z", и: "i", й: "y", к: "k", л: "l", м: "m",
  н: "n", о: "o", п: "p", р: "r", с: "s", т: "t", у: "u", ф: "f", х: "h", ц: "ts", ч: "ch", ш: "sh", щ: "sch", ъ: "",
  ы: "y", ь: "", э: "e", ю: "yu", я: "ya", і: "i", ї: "yi", є: "ye", ґ: "g",
};

/** `Оружейный пак Вектор` -> `oruzheyny_pak_vektor` (a-z 0-9 _, up to 64). */
export function idFromName(name: string, type?: string): string {
  const id = Array.from(name.toLowerCase(), (ch) => TRANSLIT[ch] ?? ch)
    .join("")
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  const script = type === "script";
  const prefix = script && /^\d/.test(id) ? "mod_" : "";
  return (prefix + id).slice(0, script ? SCRIPT_ID_MAX : ID_MAX).replace(/_+$/g, "");
}

/** SemVer bump of MAJOR.MINOR.PATCH (a pre-release suffix is dropped). */
export function bumpVersion(v: string, part: "patch" | "minor" | "major"): string {
  const m = /^(\d+)\.(\d+)\.(\d+)/.exec(v.trim());
  if (!m) return v;
  let [maj, min, pat] = [Number(m[1]), Number(m[2]), Number(m[3])];
  if (part === "major") [maj, min, pat] = [maj + 1, 0, 0];
  else if (part === "minor") [min, pat] = [min + 1, 0];
  else pat += 1;
  return `${maj}.${min}.${pat}`;
}

export const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

/**
 * `[addon] game` by the grammar of the validator and the launcher (`addon_catalog::parse_games`, gwcat `parse_games`):
 * `mask [>= patch_tag]` through commas, a mask of `A-Z a-z 0-9 . _ ( ) + - *`, a patch tag without `*`; at most 32
 * items of up to 100 characters. An empty value is valid (not set). The blanks are those of the launcher's
 * `trim_blank` (space, TAB, CR, LF) — `\s` / `trim()` would let a no-break space through, the backend refuses it.
 */
export function gamesValid(value: string | null | undefined): boolean {
  const trimBlank = (s: string) => s.replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, "");
  const text = trimBlank(value ?? "");
  if (!text) return true;
  const items = text.split(",");
  const item = /^[ \t\r\n]*[A-Za-z0-9._()+*-]+[ \t\r\n]*(>=[ \t\r\n]*[A-Za-z0-9._()+-]+[ \t\r\n]*)?$/;
  return items.length <= 32 && items.every((s) => trimBlank(s).length <= 100 && item.test(s));
}

/** A line of `GitState.dirty`: `XY path` (porcelain) or a bare path. */
export function parseDirty(line: string): { code: "M" | "A" | "D" | "R"; path: string } {
  const m = /^([ MADRCU?!]{1,2})\s+(.+)$/.exec(line);
  if (!m) return { code: "M", path: line };
  const c = m[1].trim();
  const code = c.includes("?") || c.includes("A") ? "A" : c.includes("D") ? "D" : c.includes("R") ? "R" : "M";
  return { code, path: m[2] };
}

export function shortHash(h: string): string {
  return h.slice(0, 7);
}

export function folderName(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;
}

export function joinPath(root: string, name: string): string {
  if (!root) return name;
  return `${root.replace(/[\\/]+$/, "")}\\${name}`;
}

export function openLink(url: string) {
  if (/^https:\/\//i.test(url)) shellOpen(url).catch((e) => console.error("workshop: open", url, e));
}

export function githubUrl(repo: string): string {
  return `https://github.com/${repo}`;
}

export async function openFolder(path: string): Promise<void> {
  await invoke("open_explorer", { path });
}

/**
 * "Open in editor" (plan §13): a file or the folder of an addon with the application the system associates with it.
 * `rel` — a path inside the addon folder ("" — the folder); the backend refuses anything outside it.
 */
export async function openInEditor(addonPath: string, rel = ""): Promise<void> {
  await invoke("workshop_open_path", { path: addonPath, rel });
}

// ---------------------------------------------------------------------------------------------------------------------
// Card images: the icon is 256×256 WebP cropped to the center, screenshots are WebP up to 1920×1080 / 500 KB.

const LEGACY_PNG_PREFIX = "data:image/png;base64,";

export function isLegacyPng(icon: string | null | undefined): boolean {
  return icon?.startsWith(LEGACY_PNG_PREFIX) ?? false;
}

async function decodeCardImage(image: Blob | string, errorCode: string): Promise<ImageBitmap> {
  try {
    let file: Blob;
    if (typeof image === "string") {
      if (!isLegacyPng(image)) throw new Error();
      const bytes = Uint8Array.from(atob(image.slice(LEGACY_PNG_PREFIX.length)), (char) => char.charCodeAt(0));
      file = new Blob([bytes], { type: "image/png" });
    } else {
      file = image;
    }
    return await createImageBitmap(file);
  } catch {
    throw new Error(errorCode);
  }
}

function webpDataUrl(canvas: HTMLCanvasElement, quality: number): string {
  const url = canvas.toDataURL("image/webp", quality);
  if (!url.startsWith("data:image/webp;base64,")) throw new Error("WORKSHOP_ERR_IMAGE");
  return url;
}

export async function prepareIcon(image: Blob | string): Promise<string> {
  const bmp = await decodeCardImage(image, "WORKSHOP_ERR_ICON_DECODE");
  const canvas = document.createElement("canvas");
  canvas.width = 256;
  canvas.height = 256;
  try {
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error();
    const side = Math.min(bmp.width, bmp.height);
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(bmp, (bmp.width - side) / 2, (bmp.height - side) / 2, side, side, 0, 0, 256, 256);
    return webpDataUrl(canvas, 0.90);
  } catch {
    throw new Error("WORKSHOP_ERR_ICON_WEBP_UNAVAILABLE");
  } finally {
    bmp.close();
  }
}

const SHOT_MAX_BYTES = 500 * 1024;

export async function prepareScreenshot(image: Blob | string): Promise<string> {
  const bmp = await decodeCardImage(image, "WORKSHOP_ERR_IMAGE");
  try {
    const scale = Math.min(1, 1920 / bmp.width, 1080 / bmp.height);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(bmp.width * scale));
    canvas.height = Math.max(1, Math.round(bmp.height * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("WORKSHOP_ERR_IMAGE");
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(bmp, 0, 0, canvas.width, canvas.height);
    for (const q of [0.90, 0.8, 0.72, 0.62, 0.5]) {
      const url = webpDataUrl(canvas, q);
      if (dataUrlBytes(url) <= SHOT_MAX_BYTES) return url;
    }
    throw new Error("WORKSHOP_ERR_IMAGE");
  } finally {
    bmp.close();
  }
}

/** Bytes of a data: URL (for the size line under the icon). */
export function dataUrlBytes(url: string | null): number {
  if (!url || !url.startsWith("data:")) return 0;
  return Math.round((url.length - url.indexOf(",") - 1) * 0.75);
}

export function formatKb(bytes: number): string {
  return bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** The time of a date for "today 14:05" / "2 Dec 12:40" in the locale of the launcher. */
export function shortDate(iso: string | null | undefined, lang: string): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const now = new Date();
  const time = d.toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === now.toDateString()) return time;
  return `${d.toLocaleDateString(lang, { day: "numeric", month: "short" })} ${time}`;
}

/** Reads the first-entry flag of step 0 (plan §3: on the first entry and by "Details"). */
const ENV_SEEN_KEY = "gw.workshop.envSeen";
export function envSeen(): boolean {
  try {
    return localStorage.getItem(ENV_SEEN_KEY) === "1";
  } catch {
    return true;
  }
}
export function markEnvSeen() {
  try {
    localStorage.setItem(ENV_SEEN_KEY, "1");
  } catch {
    // not essential
  }
}

/** The installs a moved addon was linked to and is not linked to now (`workshop_relocate` goes on without them). */
export function lostLinks(before: WorkshopAddon, after: WorkshopAddon): string[] {
  return before.linked_versions.filter((v) => !after.linked_versions.includes(v));
}

/** A warning for the page of the addon opened next (a moved addon reopens it under its new path). */
export const workshopNotice = writable<string>("");
