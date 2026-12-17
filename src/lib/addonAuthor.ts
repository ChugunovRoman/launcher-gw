import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

// The author mode of the addon catalog (plans/addons_api_support/11-catalog-distribution.md §9 "Режим автора", R18,
// stage K8): check the working folder of an addon, pack it into the release assets, publish them to the GitHub
// release v<version> of the repo of the addon. Backend: src-tauri/src/handlers/addon_author.rs,
// src-tauri/src/service/addon_author*.rs.

export type Level = "error" | "warning" | "note";
export type Compression = "stored" | "deflate" | "zstd";

export interface Finding {
  level: Level;
  /** The code of the catalog validator (`app.addonAuthor.codes.<code>`). */
  code: string;
  /** Details in English, shown as they are. */
  message: string;
  path: string;
}

export interface ManifestSummary {
  id: string;
  version: string;
  typeName: string;
  apiMin: string;
  depends: string;
  hasPlugin: boolean;
  luaEntry: string;
  caps: string[];
}

export interface CardSummary {
  name: Record<string, string>;
  summary: Record<string, string>;
  tags: string[];
  license: string;
  maintainers: string[];
  descriptions: string[];
  icon: boolean;
  screenshots: number;
}

export interface FolderCheck {
  folder: string;
  manifest: ManifestSummary | null;
  manifestSha256?: string;
  card: CardSummary | null;
  catalogFolder: string;
  fileCount: number;
  totalSize: number;
  excluded: string[];
  findings: Finding[];
  errors: number;
  tag: string;
}

export interface PackedAsset {
  name: string;
  path: string;
  size: number;
  sha256: string;
  files: number;
}

export interface PackResult {
  id: string;
  version: string;
  tag: string;
  compression: Compression;
  partMax: number;
  /** The working folder that was packed. */
  folder: string;
  outDir: string;
  unpackedSize: number;
  assets: PackedAsset[];
  reused: boolean;
}

export interface PackView {
  check: FolderCheck;
  pack: PackResult | null;
}

export interface TokenState {
  hasToken: boolean;
  saved: boolean;
  masked: string;
  launcherToken: boolean;
  /** A saved token is encrypted for this user (DPAPI, Windows); elsewhere it is only obfuscated. */
  encrypted: boolean;
}

export interface PublishOptions {
  keepDraft: boolean;
  prerelease: boolean;
  notes: string;
  allowChangePublished: boolean;
  /**
   * The commit the tag of a new release points to (the workshop: the commit of "Send the card", plan §8.6); none —
   * the default branch. Backend: `target_commitish` of the release (serialized as `targetCommitish`).
   */
  targetCommitish?: string | null;
}

export interface PublishRequest {
  repo: string;
  /** The workshop binds the plan and the publication to the packing it displayed. */
  packSha256?: string[];
  useLauncherToken: boolean;
  options: PublishOptions;
}

export type ReleaseAction = "create" | "draft" | "published";
export type AssetAction = "upload" | "skip" | "replace" | "delete" | "conflict";

export interface AssetStep {
  name: string;
  action: AssetAction;
  localSize: number | null;
  remoteSize: number | null;
  /** same | missing | differs | broken | unverifiable | stale */
  reason: string;
}

export interface PublishPlan {
  tag: string;
  release: ReleaseAction;
  releaseUrl: string;
  steps: AssetStep[];
  otherAssets: string[];
  willPublish: boolean;
  uploadBytes: number;
  blocked: string;
  upToDate: boolean;
  /** The beta flag of the existing release (null: no release yet); a published release keeps it. */
  releasePrerelease: boolean | null;
}

export interface RepoInfo {
  fullName: string;
  defaultBranch: string;
  private: boolean;
  canPush: boolean;
}

export interface PlanView {
  repo: RepoInfo;
  plan: PublishPlan;
  pack: PackResult;
}

export interface PublishReport {
  tag: string;
  releaseUrl: string;
  created: boolean;
  uploaded: string[];
  skipped: string[];
  replaced: string[];
  deleted: string[];
  published: boolean;
  draft: boolean;
}

export interface AuthorProgress {
  /** pack | hash | check | release | delete | upload | verify | publish */
  stage: string;
  asset: string;
  done: number;
  total: number;
}

export type OperationKind = "pack" | "publish";

/** What a packing was started with. */
export interface PackParams {
  folder: string;
  catalogFolder: string | null;
  repo: string | null;
  compression: Compression;
  outputDir: string | null;
}

/**
 * The packing or publication now running, or the last one with its result (kept by the backend until the next one
 * starts or it is dismissed): the view, opened again, restores it.
 */
export interface AuthorOperation {
  /** Grows with every operation of the session. */
  id: number;
  kind: OperationKind;
  /** The id and the version of the addon (empty until a packing reads addon.ltx). */
  addon: string;
  version: string;
  folder: string;
  /** Unix time, ms. */
  startedAt: number;
  finishedAt: number | null;
  running: boolean;
  cancelRequested: boolean;
  progress: AuthorProgress | null;
  packParams: PackParams | null;
  publishRequest: PublishRequest | null;
  /** A publication: the packing it uploads. */
  packed: PackResult | null;
  /** The result once it ended: packView (a packing), report (a publication) or error (CODE: detail). */
  packView: PackView | null;
  report: PublishReport | null;
  error: string | null;
}

/** The official catalog: the repo of an addon is `Global-War-Addons/<id>` (11 R7). */
export const OFFICIAL_ORG = "Global-War-Addons";

export function authorCheck(folder: string, catalogFolder: string, repo: string): Promise<FolderCheck> {
  return invoke("author_check", { folder, catalogFolder: catalogFolder || null, repo: repo || null });
}

export function authorPack(folder: string, catalogFolder: string, repo: string, compression: Compression, outDir: string): Promise<PackView> {
  return invoke("author_pack", { folder, catalogFolder: catalogFolder || null, repo: repo || null, compression, outputDir: outDir || null });
}

export function authorCancel(): Promise<void> {
  return invoke("author_cancel");
}

export function authorTokenState(): Promise<TokenState> {
  return invoke("author_token_state");
}

export function authorSetToken(token: string, remember: boolean): Promise<TokenState> {
  return invoke("author_set_token", { token, remember });
}

/** The token and the repo before packing: the repo is seen, releases may be created, its name is `id`. */
export function authorCheckAccess(request: PublishRequest, id: string): Promise<RepoInfo> {
  return invoke("author_check_access", { request, id: id || null });
}

export function authorPlan(request: PublishRequest): Promise<PlanView> {
  return invoke("author_plan", { request });
}

export function authorPublish(request: PublishRequest): Promise<PublishReport> {
  return invoke("author_publish", { request });
}

export function authorGetOperation(): Promise<AuthorOperation | null> {
  return invoke("author_get_operation");
}

/** Forgets the result of the ended operation (id null — of the ended one, whichever); a running one is kept. */
export function authorDismissOperation(id: number | null): Promise<void> {
  return invoke("author_dismiss_operation", { id });
}

/** The state of the operation when it starts and when it ends. */
export function onAuthorOperation(cb: (op: AuthorOperation | null) => void): Promise<UnlistenFn> {
  return listen<AuthorOperation | null>("addon-author-operation", (e) => cb(e.payload));
}

export function onAuthorProgress(cb: (p: AuthorProgress) => void): Promise<UnlistenFn> {
  return listen<AuthorProgress>("addon-author-progress", (e) => cb(e.payload));
}

const ERROR_CODES = [
  "AUTHOR_ERR_BUSY",
  "AUTHOR_ERR_INTERRUPTED",
  "AUTHOR_ERR_NOT_PACKED",
  "AUTHOR_ERR_PACK",
  "AUTHOR_ERR_PART_TOO_LARGE",
  "AUTHOR_ERR_CANCELLED",
  "AUTHOR_ERR_CHECK",
  "AUTHOR_ERR_AUTH",
  "AUTHOR_ERR_NO_TOKEN",
  "AUTHOR_ERR_REPO_NOT_FOUND",
  "AUTHOR_ERR_NO_PUSH",
  "AUTHOR_ERR_TOKEN_POLICY",
  "AUTHOR_ERR_BAD_REPO",
  "AUTHOR_ERR_REPO_NAME",
  "AUTHOR_ERR_NETWORK",
  "AUTHOR_ERR_GITHUB",
  "AUTHOR_ERR_PUBLISHED_CHANGE",
  "AUTHOR_ERR_UPLOAD_MISMATCH",
  "AUTHOR_ERR_LOCAL_CHANGED",
  "AUTHOR_ERR_MANIFEST_CHANGED",
  "INVALID_TOKEN",
];

/** `CODE: detail` of the backend -> the locale key and the detail. */
export function authorError(err: unknown): { key: string; detail: string } {
  const text = typeof err === "string" ? err : String((err as any)?.message ?? err);
  const code = ERROR_CODES.find((c) => text === c || text.startsWith(`${c}:`));
  if (!code) return { key: "app.addonAuthor.errors.unknown", detail: text };
  const rest = text.slice(code.length);
  return { key: `app.addonAuthor.errors.${code}`, detail: rest.startsWith(": ") ? rest.slice(2) : "" };
}

/** `owner/repo` of the official catalog for an addon id. */
export function officialRepo(id: string): string {
  return id ? `${OFFICIAL_ORG}/${id}` : "";
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KiB", "MiB", "GiB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 100 ? 0 : 1)} ${units[i]}`;
}
