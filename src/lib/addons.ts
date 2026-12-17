/// <reference types="vite/client" />
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Marked } from "marked";
import type { AtomConflict, FileConflict, RebaseConflict } from "./merge";
import DOMPurify from "dompurify";

// The view "Addons": the official catalog and the addons of an install (plans/addons_api_support/
// 11-catalog-distribution.md §9, stages K6, K7). Backend: src-tauri/src/handlers/addons.rs,
// src-tauri/src/service/addon_install.rs, service/addon_catalog.rs.
//
// A dev mock of the commands (no catalog, no game needed): `VITE_ADDONS_MOCK=1 npm run tauri dev` — see
// ./addonsMock.ts. Vite drops it from a release build (`import.meta.env.DEV` is false there).

/**
 * 11 §6: the compatibility of a version with the Addons API of the install; `otherGame` / `noGame` / `gameUnknown` —
 * with the release of the game of the install (`[addon] game`, plans/addon_game_compat/plan.md §4.2).
 */
export type Compat =
  | "compatible"
  | "unknown"
  | "engineUnknown"
  | "needsNewerGame"
  | "needsAddonUpdate"
  | "otherGame"
  | "noGame"
  | "gameUnknown";
/** The label of a card of the catalog: a `Compat`, or no version to install at all (beta only, revoked, blocked). */
export type CardCompat = Compat | "unavailable";
export type EngineApiSource = "engineState" | "index" | "unknown";
export type Trust = "first_party" | "index" | "local";
/** The plugin consent dialog: the first list (every local plugin at once) or switching one addon on. */
export type ConsentMode = "firstList" | "enable";

/** An error of the backend as a value (`catalogError`, `descriptionError`, `historyError`). */
export interface AddonErrorValue {
  code: string;
  detail: string;
}

export interface VersionView {
  v: string;
  date: string;
  pre: boolean;
  api: string;
  pluginApi: string;
  compat: Compat;
  /** `[addon] game` of the version: the releases of the game it is made for (`a, b >= patch`); "" — not set. */
  games: string;
  breaksSaves: boolean;
  /** Unpacked. */
  size: number;
  downloadSize: number;
  /** `fs_write`, `ffi`, `os_exec`. */
  caps: string[];
  depends: string;
  conflicts: string;
  /** The changelog: only the history has it (the card). */
  notes: string;
  yanked: boolean;
  revoked: boolean;
}

export interface AvailableView {
  id: string;
  /** `source.id` of its catalog (11 §7.3: one id may be in several sources, each shown with its source; K10). */
  source: string;
  /** The name of that source in the language of the launcher. */
  sourceName: string;
  /** The official catalog. */
  official: boolean;
  name: string;
  summary: string;
  typeName: string;
  /** listed | blocked | revoked */
  status: string;
  tags: string[];
  authors: string[];
  maintainers: string[];
  license: string;
  repo: string;
  /** A path inside `catalog/` of the addon (`icon.png`), not a URL: shown through `addonMedia` / `AddonImage`. */
  icon: string | null;
  /** `rev` of its `catalog/` (the commit the images are of): part of the key of the images kept by the view. */
  rev: string | null;
  downloads: number | null;
  stars: number | null;
  /** `latest` of the index: the newest version of every API major. */
  versions: VersionView[];
  /** What an install takes now; null — nothing compatible. */
  recommended: string | null;
  installedVersion: string | null;
  /** The installed addon of this id came from this source (its updates come from here). */
  installedHere: boolean;
  /** The first screenshot of the card (a path in `catalog/`): the art of the tile (stage 9 A10). */
  cover?: string | null;
}

export interface PluginState {
  library: string | null;
  sha256: string | null;
  /** `trust = local`, listed: the engine loads the plugin only with the consent of the player. */
  needsConsent: boolean;
  consentOk: boolean;
}

export interface InstalledView {
  id: string;
  name: string;
  version: string | null;
  typeName: string;
  enabled: boolean;
  listed: boolean;
  trust: Trust | string;
  /** The marker: index | zip | local (a copied folder) | game | null (a folder of the player or a linked one). */
  source: string | null;
  catalog: string | null;
  pinned: boolean;
  compat: Compat;
  /** `[addon] game` of its addon.ltx: the releases of the game it is made for; "" — not set. */
  games: string;
  update: string | null;
  /** blocked | revoked by its catalog. */
  catalogStatus: string | null;
  dir: string;
  /** A folder of development outside the game's addons\ (linked by `path`, 11 §8.7): never deleted by the launcher. */
  linked: boolean;
  error: string | null;
  plugin: PluginState | null;
  /** depends + load_after: must load above it. */
  before: string[];
  /** Official, its plugin required: cannot be switched off. */
  required: boolean;
  /** A path inside `catalog/` of the addon (`icon.png`), not a URL: shown through `addonMedia` / `AddonImage`. */
  icon: string | null;
  /** `rev` of its `catalog/` (the commit the images are of): part of the key of the images kept by the view. */
  rev: string | null;
  /** The state of the last start (addons_report.json), the same version only. */
  reportState: string | null;
  reportReason: string | null;
  /**
   * Its source is not loaded now (no updates, 11 §7.3): disabled | removed | unavailable; moved — the source of its id
   * is at another address than the addon came from (decision 61/1: updates only by "Change the source").
   */
  sourceState: string | null;
  /** The first screenshot of its catalog card (a path in `catalog/`), when the card is known (stage 9 A10). */
  cover?: string | null;
}

/** An installed addon of the light list (`addons_list_installed`, stage 9 A9): the install alone, no catalog. */
export interface InstalledLight {
  id: string;
  /** `[addon] name` of its addon.ltx, else the id. */
  name: string;
  version: string | null;
  typeName: string;
  enabled: boolean;
  listed: boolean;
  trust: Trust | string;
  source: string | null;
  catalog: string | null;
  linked: boolean;
  error: string | null;
  /** Not known without the catalog (always null now). */
  icon: string | null;
}

export interface CatalogInfo {
  sourceId: string;
  official: boolean;
  name: string;
  url: string;
  generatedAt: string;
  stale: boolean;
  fetchedAt: string | null;
}

export interface AddonsOverview {
  engineApi: string | null;
  engineApiSource: EngineApiSource;
  firstParty: string[];
  /** The official catalog (the first loaded one when it did not load). */
  catalog: CatalogInfo | null;
  /** The official catalog did not load (the errors of the third-party ones: `sources`). */
  catalogError: AddonErrorValue | null;
  /** Every loaded source in its order (11 §7.3). */
  catalogs: CatalogInfo[];
  /** The sources of the player with their state, the official one first (the tab "Sources", K10). */
  sources: SourceView[];
  /** The entries of the config's addon_sources that do not read (decision 61/2): kept raw, removable. */
  brokenSources: BrokenSourceView[];
  listExists: boolean;
  /** `[addons]` is there: false — the first write makes the list of every folder. */
  listIsList: boolean;
  /** The file is there without any section (a write cut short): the old choice is lost, the next change writes a new list. */
  listDamaged: boolean;
  listError: string | null;
  /** GW_CATALOG_INDEX_URL replaces the official catalog: its address. */
  catalogOverride: string | null;
  /** The release does not tell its official addons: the launcher does not write addons.ltx (ADDONS_ERR_GAME_TOO_OLD). */
  gameTooOld: string | null;
  /** Pre-release versions are offered (setAddonOptions). */
  showBeta: boolean;
  installed: InstalledView[];
  available: AvailableView[];
  revokedDisabled: string[];
  gameRunning: boolean;
}

/** A source of addons (11 §7, K10): the official one or a third-party catalog of the player. */
export interface SourceView {
  id: string;
  /** source.name of its index; "" — none (the official one gets the name of the locale). */
  name: string;
  url: string;
  homepage: string;
  official: boolean;
  enabled: boolean;
  addedAt: string;
  /** Loaded now: its addons are in the catalog. */
  loaded: boolean;
  addons: number;
  generatedAt: string | null;
  fetchedAt: string | null;
  /** Unreachable: a saved copy up to 7 days old is shown. */
  stale: boolean;
  error: AddonErrorValue | null;
  /** The newest generated_at accepted from it (the protection against a rollback of the index). */
  protectedAt: string | null;
}

/** An entry of the config's addon_sources this launcher cannot read (decision 61/2). */
export interface BrokenSourceView {
  /** Its place (removeBrokenSource). */
  index: number;
  /** The entry as JSON, cut to 300 characters. */
  raw: string;
  error: string;
}

/** A remark of the check of a new source: app.addons.sources.checkWarnings.<code>. */
export interface SourceCheckWarning {
  code: string;
  detail: string;
}

/** The first step of adding a source (decision 61/3): what the index says, nothing saved yet. */
export interface SourceCheck {
  id: string;
  /** source.name in the language of the launcher; "" — none (show the id). */
  name: string;
  /** The address of index.json that answered. */
  url: string;
  homepage: string;
  addons: number;
  generatedAt: string;
  /** When the check was made: "Add" takes it for 30 minutes. */
  checkedAt: string;
  warnings: SourceCheckWarning[];
}

export interface AddonWarning {
  /** A locale key: app.addons.warnings.<code> or app.merge.deltaWarnings.<code>. */
  id: string;
  addon: string;
  detail: string;
}

export type StepAction = "install" | "update" | "downgrade" | "reinstall" | "enable";

export interface PlanStep {
  id: string;
  version: string;
  fromVersion: string | null;
  action: StepAction;
  /** Added because another addon of the plan needs it. */
  dependency: boolean;
  pinned: boolean;
  compat: Compat | null;
  caps: string[];
  breaksSaves: boolean;
  pre: boolean;
  downloadSize: number;
  unpackedSize: number;
  source: string;
  /** What the player confirms of the step: passed back to the install (`confirmedSteps`, ADDONS_ERR_PLAN_CHANGED). */
  fingerprint: string;
}

export interface InstallPlan {
  steps: PlanStep[];
  warnings: AddonWarning[];
  downloadSize: number;
  unpackedSize: number;
}

export interface ProgressEvent {
  id: string;
  version: string;
  stage: "download" | "verify" | "extract" | "install" | string;
  file: string;
  done: number;
  total: number;
}

/** What the install dialog does: several ids — "update all compatible". */
export interface InstallRequest {
  kind: "install" | "update" | "rollback";
  ids: string[];
  /** install: a chosen version; rollback: the version to go back to (pinned). */
  version?: string;
  /** install: the source to install from (K10); none — the first source that lists it (the official one wins). */
  source?: string;
  /** install: "Change the source" of an addon installed from another one (a reinstall from `source`, 11 §7.3). */
  switchSource?: boolean;
}

export interface InstallReport {
  done: { id: string; version: string; action: StepAction }[];
  warnings: AddonWarning[];
}

export interface AddonDetails {
  id: string;
  sourceId: string;
  name: string;
  summary: string;
  typeName: string;
  status: string;
  tags: string[];
  authors: string[];
  maintainers: string[];
  license: string;
  permission: string | null;
  links: { homepage: string; source: string; donate: string };
  repoUrl: string;
  issuesUrl: string;
  /** Paths inside `catalog/` of the addon, not URLs: shown through `addonMedia` / `AddonImage`. */
  icon: string | null;
  screenshots: string[];
  /** `rev` of its `catalog/`: part of the key of the images kept by the view. */
  rev: string | null;
  /** Markdown in the language of the launcher (11 §3.3). */
  description: string | null;
  /** The path in `catalog/` of the description: its relative images are resolved against its folder. */
  descriptionFile: string | null;
  descriptionError: AddonErrorValue | null;
  /** History + latest, the newest first. */
  versions: VersionView[];
  historyError: AddonErrorValue | null;
  recommended: string | null;
  /** The files of the base the version `replacesVersion` replaces (A6); null — not known. */
  replaces: BaseReplaces | null;
  replacesVersion: string | null;
}

export interface BaseReplaces {
  /** The release tag of the game the snapshot of the base is of. */
  game: string;
  /** Every file of the base replaced (0 — none). */
  count: number;
  /** Of them .ltx / .xml / .script: merged with the base by the engine, not replaced whole. */
  texts: number;
  /** The paths of the package, sorted, the first 200. */
  files: string[];
  truncated: boolean;
}

export interface AddonsWarning {
  failed: string[];
  needsConsent: string[];
  revoked: string[];
  /** Files of several enabled addons decided only by the order (not merged, no rule of the player). */
  fileConflicts: number;
  /** Text files of several addons the engine merges at the start. */
  mergeFiles: number;
  /**
   * No `gw_merge plan` (noTool | tooOld | noBase | failed): fileConflicts and mergeFiles are not known (0); "" — known
   * (always with fewer than two enabled addons). The launch button tells noTool / tooOld / failed.
   */
  fileConflictsUnavailable: string;
}

// ---------------------------------------------------------------------------------------------------------------------
// K7 (11 §8.7, §8.2, §8.5, §8.8): from a file or a folder, "Verify files", conflicts of files, images, update check

/** zip — unpacked into addons\<id> (marker zip); folder — copied (marker local); link — a folder of development. */
export type LocalKind = "zip" | "folder" | "link";

export interface LocalReplaced {
  version: string | null;
  /** The marker source of the install replaced: index | zip | local. */
  source: string;
  catalog: string | null;
}

export interface LocalPlan {
  /** "link" also for a folder picked inside the game's addons\ (it is only put into the list). */
  kind: LocalKind;
  path: string;
  id: string;
  version: string;
  typeName: string;
  /** zip: the folder of the archive the addon is in, "" — its root. */
  root: string;
  files: number;
  unpackedSize: number;
  compat: Compat;
  hasPlugin: boolean;
  /** The launcher's install of this id the install replaces: the player confirms it (`replace`). */
  replaces: LocalReplaced | null;
  /** The catalog has this id: the version an install from there takes. */
  catalogVersion: string | null;
  warnings: AddonWarning[];
}

export type VerifyMode = "full" | "quick" | "none";

export interface DeltaCheck {
  /** delta.json was written again (missing or different). */
  written: boolean;
  /** The version has no delta: an old one was removed. */
  removed: boolean;
  /** The catalog could not be reached: the delta is left as it is. */
  skipped: boolean;
  warnings: AddonWarning[];
}

export interface VerifyReport {
  id: string;
  version: string | null;
  /** The marker source: index | zip | local | game; null — a folder of the player. */
  source: string | null;
  /** full — byte by byte with the archive of the cache; quick — present, the same size; none — nothing to compare. */
  mode: VerifyMode;
  archiveMissing: boolean;
  archiveDamaged: boolean;
  checked: number;
  missing: string[];
  modified: string[];
  /** Files of the folder the package does not have. */
  extra: string[];
  delta: DeltaCheck | null;
  /** The same version can be installed again from its catalog (`reinstallAddon`). */
  canReinstall: boolean;
}

export interface MergeForecast {
  /**
   * engine — not predicted: the engine merges it at the start; noBase — the file of the base is not loose (left to
   * the engine); predicted — `gw_merge plan --merge` merged it (`error` — what the merge of the file reported). No
   * other status is sent (an error of gw_merge itself makes the whole view unavailable).
   */
  status: string;
  /** predicted: merged | merged_lines | fallback | ... (app.merge.status.*). */
  mergeStatus: string;
  atomsMerged: number;
  unresolved: number;
  conflicts: AtomConflict[];
  rebaseConflicts: RebaseConflict[];
  error: string;
}

/** One file of several enabled addons: the fields of `FileConflict` (addons bottom to top) and the merge. */
export interface PredictedConflict extends FileConflict {
  /** ltx | xml | script | other */
  kind: string;
  /** A text file without a file: rule: the engine merges it when the base has it. */
  mergeable: boolean;
  merge: MergeForecast | null;
}

export interface ConflictsView {
  files: PredictedConflict[];
  /** All conflicting files (`files` may be cut). */
  total: number;
  /** Not merged and decided only by the order of the addons: what the launch button warns of. */
  byOrder: number;
  /** Text files the engine merges. */
  mergeable: number;
  /** The gw_merge of the prediction; null — not found. */
  mergeTool: string | null;
  predicted: boolean;
  /** The atoms the predicted merges leave to the order. */
  unresolvedAtoms: number;
  /**
   * No `gw_merge plan` (gw_merge ships with the game; the launcher has no ports of the rules): the conflicts are not
   * known — `files` empty, the counts 0. unavailableReason: noTool | tooOld | noBase | failed; unavailableDetail: the
   * error of gw_merge ("" for noTool).
   */
  unavailable: boolean;
  unavailableReason: string;
  unavailableDetail: string;
}

/** The reasons of no `gw_merge plan` the texts app.addons.conflicts.unavailable.* know. */
export const UNAVAILABLE_REASONS = ["noTool", "tooOld", "noBase", "failed"];

/**
 * The locale key and the values of the notice "no gw_merge plan" of the views of the conflicts and of the patches
 * (`reason` — noTool | tooOld | noBase | failed; another one is told as failed with the reason as its detail).
 */
export function unavailableText(reason: string, detail: string): { key: string; values: Record<string, string> } {
  const known = UNAVAILABLE_REASONS.includes(reason) ? reason : "failed";
  return { key: `app.addons.conflicts.unavailable.${known}`, values: { detail: detail || reason } };
}

export interface UpdatesInfo {
  count: number;
  ids: string[];
}

const opt = (versionName?: string) => versionName || undefined;

type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

/** The real backend, or the dev mock (`VITE_ADDONS_MOCK=1`). */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (import.meta.env.DEV && import.meta.env.VITE_ADDONS_MOCK === "1") {
    const mock = await import("./addonsMock");
    return (mock.mockInvoke as Call)<T>(cmd, args);
  }
  return invoke<T>(cmd, args);
}

/** `lang` — the locale of the launcher now (names, summaries: 11 §3.3). */
export function getAddonsState(versionName?: string, force = false, lang?: string): Promise<AddonsOverview> {
  return call<AddonsOverview>("addons_get_state", { versionName: opt(versionName), force, lang: lang || undefined });
}

/**
 * `lang` — the locale of the launcher now (the description file: 11 §3.3); `source` — the catalog of the card (K10);
 * `version` — the version whose replaced files (`replaces`) the card tells (stage 9 A11); none — the recommended one.
 */
export function getAddonDetails(id: string, versionName?: string, lang?: string, source?: string, version?: string): Promise<AddonDetails> {
  return call<AddonDetails>("addons_get_details", {
    versionName: opt(versionName),
    id,
    lang: lang || undefined,
    source: source || undefined,
    version: version || undefined,
  });
}

/** The installed addons of a version from the install alone: no catalog, no network (stage 9 A9). */
export function listInstalledAddons(versionName: string): Promise<InstalledLight[]> {
  return call<InstalledLight[]>("addons_list_installed", { versionName });
}

/**
 * `version` — a version to roll back to, `pin` — keep it on "update all"; `source` — the source to install from,
 * `switchSource` — "Change the source" (K10).
 */
export function planInstall(id: string, versionName?: string, version?: string, pin?: boolean, source?: string, switchSource?: boolean): Promise<InstallPlan> {
  return call<InstallPlan>("addons_plan_install", { versionName: opt(versionName), id, version, pin, source: source || undefined, switchSource });
}

/**
 * `version` — a chosen version (from the history too), else the newest compatible one; `source`, `switchSource` — K10.
 * `confirmedSteps` — the fingerprints of the steps the dialog showed: a step not among them is refused with
 * ADDONS_ERR_PLAN_CHANGED (the index changed since the plan).
 */
export function installAddon(id: string, versionName?: string, version?: string, source?: string, switchSource?: boolean, confirmedSteps?: string[]): Promise<InstallReport> {
  return call<InstallReport>("addons_install", { versionName: opt(versionName), id, version, source: source || undefined, switchSource, confirmedSteps });
}

export function updateAddon(id: string, versionName?: string, confirmedSteps?: string[]): Promise<InstallReport> {
  return call<InstallReport>("addons_update", { versionName: opt(versionName), id, confirmedSteps });
}

export function rollbackAddon(id: string, version: string, versionName?: string, confirmedSteps?: string[]): Promise<InstallReport> {
  return call<InstallReport>("addons_rollback", { versionName: opt(versionName), id, version, confirmedSteps });
}

/** Refused with ADDONS_ERR_HAS_DEPENDENTS: <ids> while enabled addons need it, unless `disableDependents`. */
export function removeAddon(id: string, disableDependents: boolean, removeSettings: boolean, versionName?: string): Promise<AddonWarning[]> {
  return call<AddonWarning[]>("addons_remove", { versionName: opt(versionName), id, disableDependents, removeSettings });
}

/** Workshop disconnect: only the explicit link to this folder may be removed. */
export function unlinkAddon(id: string, expectedLinkPath: string, versionName: string): Promise<AddonWarning[]> {
  return call<AddonWarning[]>("addons_remove", { versionName, id, expectedLinkPath });
}

export function setAddonEnabled(id: string, enabled: boolean, versionName?: string): Promise<AddonWarning[]> {
  return call<AddonWarning[]>("addons_set_enabled", { versionName: opt(versionName), id, enabled });
}

/** `order = null` — "Arrange automatically". Returns the order written. */
export function setAddonOrder(order: string[] | null, versionName?: string): Promise<string[]> {
  return call<string[]>("addons_set_order", { versionName: opt(versionName), order: order ?? undefined });
}

/** E5: `agree` writes plugin_consent = plugin_sha256 = the hash of the library now; not `agree` removes both. */
export function setPluginConsent(id: string, agree: boolean, versionName?: string): Promise<string | null> {
  return call<string | null>("addons_plugin_consent", { versionName: opt(versionName), id, agree });
}

/** `gwMergePath`: the gw_merge of the prediction of the merge, "" — beside the engine. */
export function setAddonOptions(options: { showBeta?: boolean; gwMergePath?: string }): Promise<void> {
  return call<void>("addons_set_options", { showBeta: options.showBeta, gwMergePath: options.gwMergePath });
}

export function getAddonsWarning(versionName?: string): Promise<AddonsWarning> {
  return call<AddonsWarning>("addons_get_warning", { versionName: opt(versionName) });
}

/** What an install from a .zip, a copy of a folder or a link to a folder of development would do (§8.7). */
export function planLocal(kind: LocalKind, path: string, versionName?: string): Promise<LocalPlan> {
  return call<LocalPlan>("addons_plan_local", { versionName: opt(versionName), kind, path });
}

/** `replace` — the player confirmed `plan.replaces`; `expectedId` — the id of the plan shown. Emits `addons-progress`. */
export function installLocal(kind: LocalKind, path: string, replace: boolean, expectedId: string, versionName?: string): Promise<InstallReport> {
  return call<InstallReport>("addons_install_local", { versionName: opt(versionName), kind, path, replace, expectedId });
}

/** "Verify files": `ids` — these addons, none — every addon the launcher installed (marker index / zip / local). */
export function verifyAddons(ids?: string[], versionName?: string): Promise<VerifyReport[]> {
  return call<VerifyReport[]>("addons_verify", { versionName: opt(versionName), ids: ids && ids.length > 0 ? ids : undefined });
}

/** The installed version once more from its catalog (the repair after "Verify files"). Emits `addons-progress`. */
export function reinstallAddon(id: string, versionName?: string): Promise<InstallReport> {
  return call<InstallReport>("addons_reinstall", { versionName: opt(versionName), id });
}

/** The conflicts of the files of the enabled addons; `predict` — run gw_merge on the text files. */
export function getAddonConflicts(versionName?: string, predict = false): Promise<ConflictsView> {
  return call<ConflictsView>("addons_get_conflicts", { versionName: opt(versionName), predict });
}

// K10 (11 §7): the sources of addons. The official one cannot be removed, switched off or moved.

/** The first step: reads and checks the index (an organization name or an https:// address of index.json), saves nothing. */
export function checkSource(input: string, versionName?: string): Promise<SourceCheck> {
  return call<SourceCheck>("addons_check_source", { versionName: opt(versionName), input });
}

/** The second step: adds the source checked by checkSource (ADDONS_ERR_SOURCE_CHANGED — it changed: check again). */
export function addSource(check: SourceCheck, versionName?: string): Promise<SourceView> {
  return call<SourceView>("addons_add_source", {
    versionName: opt(versionName),
    url: check.url,
    id: check.id,
    generatedAt: check.generatedAt,
    checkedAt: check.checkedAt,
  });
}

/** Removes an entry of the config's addon_sources that does not read. */
export function removeBrokenSource(index: number): Promise<void> {
  return call<void>("addons_remove_broken_source", { index });
}

/** Its installed addons stay ("source removed", no updates). */
export function removeSource(id: string): Promise<void> {
  return call<void>("addons_remove_source", { id });
}

export function setSourceEnabled(id: string, enabled: boolean): Promise<void> {
  return call<void>("addons_set_source_enabled", { id, enabled });
}

/** The third-party sources in the new order. */
export function setSourceOrder(ids: string[]): Promise<void> {
  return call<void>("addons_set_source_order", { ids });
}

/** Reads the index of the source again now. */
export function refreshSource(id: string, versionName?: string): Promise<SourceView> {
  return call<SourceView>("addons_refresh_source", { versionName: opt(versionName), id });
}

/** Forgets the generated_at remembered for its index: an older index (ADDONS_ERR_CATALOG_ROLLBACK) is taken again. */
export function resetSourceProtection(id: string, versionName?: string): Promise<boolean> {
  return call<boolean>("addons_reset_source_protection", { versionName: opt(versionName), id });
}

/** The name of a source to show: its own, the one of the locale for the official one, else its id. */
export function sourceLabel(s: { id: string; name: string; official: boolean }, officialName: string): string {
  return s.name || (s.official ? officialName : s.id);
}

/** The updates of the installed addons (the cached index; changes nothing). */
export function checkAddonUpdates(versionName?: string): Promise<UpdatesInfo> {
  return call<UpdatesInfo>("addons_check_updates", { versionName: opt(versionName) });
}

// Images of the catalog (icons, screenshots, the images of a description): only through the backend
// (`addons_get_media`, data: URLs), never a direct load of a third-party address. One promise per
// `${id}|${rev}|${path}` (a new `rev` of the addon's `catalog/` is new images); the requests of ~30 ms go in one call.
// The promises kept are an LRU of MEDIA_CACHE_MAX: a data: URL of a screenshot is up to ~2.7 MB.
type MediaWaiter = { id: string; path: string; source: string; key: string; resolve: (url: string | null) => void };
const mediaCache = new Map<string, Promise<string | null>>();
const mediaMissing = new Set<string>();
const MEDIA_BATCH_MS = 30;
/** The backend answers 256 items per call at most. */
const MEDIA_BATCH_MAX = 200;
/** The images kept by the view (the least recently used go first). */
const MEDIA_CACHE_MAX = 300;
let mediaQueue = new Map<string, MediaWaiter[]>();
let mediaTimer: ReturnType<typeof setTimeout> | null = null;

const mediaKey = (id: string, rev: string | null | undefined, path: string, source: string) => `${source}|${id}|${rev ?? ""}|${path}`;

/** Puts `key` last in the LRU; the oldest go beyond MEDIA_CACHE_MAX. */
function rememberMedia(key: string, promise: Promise<string | null>) {
  mediaCache.delete(key);
  mediaCache.set(key, promise);
  while (mediaCache.size > MEDIA_CACHE_MAX) {
    const oldest = mediaCache.keys().next().value;
    if (oldest === undefined) break;
    mediaCache.delete(oldest);
    mediaMissing.delete(oldest);
  }
}

async function flushMedia() {
  mediaTimer = null;
  const queue = mediaQueue;
  mediaQueue = new Map();
  for (const [versionName, waiters] of queue) {
    for (let i = 0; i < waiters.length; i += MEDIA_BATCH_MAX) {
      const part = waiters.slice(i, i + MEDIA_BATCH_MAX);
      try {
        const urls = await call<(string | null)[]>("addons_get_media", {
          versionName: opt(versionName),
          items: part.map((w) => ({ id: w.id, path: w.path, source: w.source || undefined })),
        });
        part.forEach((w, n) => {
          const url = urls[n] ?? null;
          // Not available, or over the bytes of one call: asked again after "Refresh"
          if (!url && mediaCache.has(w.key)) mediaMissing.add(w.key);
          w.resolve(url);
        });
      } catch (e) {
        // No catalog (offline): asked again on the next request
        console.info("addons: media", e);
        part.forEach((w) => {
          mediaCache.delete(w.key);
          w.resolve(null);
        });
      }
    }
  }
}

/**
 * The image `path` of `catalog/` of the addon `id` at `rev` as a data: URL; null — not available. `source` — its catalog
 * (K10; none — the source of the installed addon, else the first that lists it).
 */
export function addonMedia(id: string, rev: string | null | undefined, path: string, versionName?: string, source?: string): Promise<string | null> {
  const key = mediaKey(id, rev, path, source ?? "");
  const cached = mediaCache.get(key);
  if (cached) {
    rememberMedia(key, cached);
    return cached;
  }
  const promise = new Promise<string | null>((resolve) => {
    const group = versionName ?? "";
    const list = mediaQueue.get(group) ?? [];
    list.push({ id, path, source: source ?? "", key, resolve });
    mediaQueue.set(group, list);
    if (!mediaTimer) mediaTimer = setTimeout(flushMedia, MEDIA_BATCH_MS);
  });
  rememberMedia(key, promise);
  return promise;
}

/** "Refresh" of the view: the images that were not available are asked again. */
export function forgetMissingMedia() {
  for (const key of mediaMissing) mediaCache.delete(key);
  mediaMissing.clear();
}

/** The folder of the addon is the launcher's own install (removed with the addon): marker index, zip or local. */
export function ownsFolder(a: { source: string | null }): boolean {
  return a.source === "index" || a.source === "zip" || a.source === "local";
}

/** A folder of development linked by `path` (§8.7): the backend tells it (`linked`). */
export function isLinkedFolder(a: InstalledView, _installed?: InstalledView[]): boolean {
  return a.linked;
}

export function onAddonsProgress(handler: (e: ProgressEvent) => void): Promise<UnlistenFn> {
  if (import.meta.env.DEV && import.meta.env.VITE_ADDONS_MOCK === "1") {
    return import("./addonsMock").then((m) => m.mockListen(handler));
  }
  return listen<ProgressEvent>("addons-progress", (e) => handler(e.payload));
}

const KNOWN_ERROR_CODES = [
  "ADDONS_ERR_NO_VERSION",
  "ADDONS_ERR_GAME_RUNNING",
  "ADDONS_ERR_BUSY",
  "ADDONS_ERR_GAME_TOO_OLD",
  "ADDONS_ERR_CATALOG_UNAVAILABLE",
  "ADDONS_ERR_CATALOG_SCHEMA",
  "ADDONS_ERR_CATALOG_BAD",
  "ADDONS_ERR_CATALOG_ROLLBACK",
  "ADDONS_ERR_NOT_IN_CATALOG",
  "ADDONS_ERR_VERSION_NOT_FOUND",
  "ADDONS_ERR_YANKED",
  "ADDONS_ERR_BLOCKED",
  "ADDONS_ERR_REVOKED",
  "ADDONS_ERR_INCOMPATIBLE",
  "ADDONS_ERR_NO_COMPATIBLE_VERSION",
  "ADDONS_ERR_MISSING_DEPENDENCY",
  "ADDONS_ERR_DEPENDENCY_CYCLE",
  "ADDONS_ERR_CONFLICT",
  "ADDONS_ERR_LOCAL_EXISTS",
  "ADDONS_ERR_FIRST_PARTY",
  "ADDONS_ERR_REQUIRED",
  "ADDONS_ERR_HAS_DEPENDENTS",
  "ADDONS_ERR_NOT_INSTALLED",
  "ADDONS_ERR_NO_PLUGIN",
  "ADDONS_ERR_DOWNLOAD",
  "ADDONS_ERR_CHECKSUM",
  "ADDONS_ERR_PACKAGE",
  "ADDONS_ERR_DISK_SPACE",
  "ADDONS_ERR_LIST_BROKEN",
  "ADDONS_ERR_ORDER",
  "ADDONS_ERR_IO",
  "ADDONS_ERR_OTHER_SOURCE",
  "ADDONS_ERR_SOURCE_UNAVAILABLE",
  "ADDONS_ERR_SOURCE_INPUT",
  "ADDONS_ERR_SOURCE_EXISTS",
  "ADDONS_ERR_SOURCE_RESERVED",
  "ADDONS_ERR_SOURCE_MISMATCH",
  "ADDONS_ERR_SOURCE_OFFICIAL",
  "ADDONS_ERR_SOURCE_NOT_FOUND",
  "ADDONS_ERR_SOURCE_MOVED",
  "ADDONS_ERR_SOURCE_CHANGED",
  "ADDONS_ERR_PLAN_CHANGED",
  "ADDONS_ERR_ID_TAKEN",
  "ADDONS_ERR_LINK_CHANGED",
  "ADDONS_ERR_RESERVED_ID",
];

export interface AddonsErrorInfo {
  /** The ADDONS_ERR_* code, "" — not one. */
  code: string;
  /** app.addons.errors.<code> or app.addons.errors.unknown */
  key: string;
  /** The technical detail, shown as is. */
  detail: string;
}

/** An error of a command (`CODE: detail`) or a value `{ code, detail }`. */
export function addonsError(err: unknown): AddonsErrorInfo {
  if (err && typeof err === "object" && "code" in err && typeof (err as any).code === "string") {
    const code = (err as any).code as string;
    const known = KNOWN_ERROR_CODES.includes(code);
    return { code: known ? code : "", key: known ? `app.addons.errors.${code}` : "app.addons.errors.unknown", detail: String((err as any).detail ?? "") };
  }
  const text = typeof err === "string" ? err : String((err as any)?.message ?? err);
  const code = KNOWN_ERROR_CODES.find((c) => text === c || text.startsWith(`${c}:`));
  if (!code) return { code: "", key: "app.addons.errors.unknown", detail: text };
  const rest = text.slice(code.length);
  return { code, key: `app.addons.errors.${code}`, detail: rest.startsWith(": ") ? rest.slice(2) : "" };
}

/** The ids of `ADDONS_ERR_HAS_DEPENDENTS: a, b`. */
export function dependentsOf(err: AddonsErrorInfo): string[] {
  return err.code === "ADDONS_ERR_HAS_DEPENDENTS"
    ? err.detail
        .split(",")
        .map((s) => s.trim())
        .filter((s) => s)
    : [];
}

/** The label of a card: the compatibility of the version an install takes, else why there is none (11 §6). */
export function cardCompat(a: AvailableView): CardCompat {
  if (a.recommended) {
    return a.versions.find((v) => v.v === a.recommended)?.compat ?? "compatible";
  }
  const usable = a.versions.filter((v) => !v.revoked && !v.yanked);
  if (usable.some((v) => v.compat === "needsNewerGame")) return "needsNewerGame";
  if (usable.some((v) => v.compat === "needsAddonUpdate")) return "needsAddonUpdate";
  if (usable.some((v) => v.compat === "otherGame")) return "otherGame";
  if (usable.some((v) => v.compat === "noGame")) return "noGame";
  return "unavailable";
}

/** Red labels: the addon does not load on this game. */
export function isBadCompat(c: CardCompat | Compat | null | undefined): boolean {
  return c === "needsNewerGame" || c === "needsAddonUpdate" || c === "unavailable";
}

/**
 * Yellow labels: not installed here from the catalog — made for another release of the game, or the release is not
 * named (`[addon] game`). Not broken: an installed one still loads (the engine does not read the key).
 */
export function isBlockedCompat(c: CardCompat | Compat | null | undefined): boolean {
  return c === "otherGame" || c === "noGame";
}

/** Grey labels: the engine decides at the start, or the release of the install is not known. */
export function isUnknownCompat(c: CardCompat | Compat | null | undefined): boolean {
  return c === "unknown" || c === "engineUnknown" || c === "gameUnknown";
}

/** `games` of the version the label of a card ([`cardCompat`]) is about: the recommended one, else the first of that label. */
export function cardGames(a: AvailableView): string {
  const compat = cardCompat(a);
  const v = a.recommended ? a.versions.find((x) => x.v === a.recommended) : a.versions.find((x) => !x.revoked && !x.yanked && x.compat === compat);
  return v?.games ?? "";
}

/** MAJOR.MINOR.PATCH of addons (a broken one is the lowest), as the backend's `cmp_versions`. */
export function cmpVersions(a: string, b: string): number {
  const parse = (v: string) => (/^\d+(\.\d+){0,2}$/.test(v) ? v.split(".").map(Number) : null);
  const [x, y] = [parse(a), parse(b)];
  if (!x || !y) return x ? 1 : y ? -1 : 0;
  for (let i = 0; i < 3; i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/** The ids of `depends` (`a >=1.0, b`). */
export function dependsIds(depends: string): string[] {
  return depends
    .split(",")
    .map((d) => d.trim().split(/\s+/)[0])
    .filter((d) => !!d);
}

/**
 * The local plugins the engine refuses once the list names them (E5): a local addon with a library for this platform
 * whose hash the player has not agreed to. Before the first list (`listIsList` false) every such folder counts: the
 * first write lists them all (decision 00 §5а №58/6).
 */
export function consentCandidates(state: AddonsOverview): InstalledView[] {
  return state.installed.filter(
    (a) => a.trust === "local" && !!a.plugin?.sha256 && !a.plugin.consentOk && (a.listed || !state.listIsList) && (a.enabled || !state.listIsList),
  );
}

/** §8.5 on the client: the first addon placed above what it needs (the backend checks it again). */
export function orderProblem(order: string[], installed: InstalledView[]): { id: string; dep: string } | { id: string; official: true } | null {
  const pos = new Map(order.map((id, i) => [id, i]));
  for (const a of installed) {
    const p = pos.get(a.id);
    if (p === undefined) continue;
    for (const dep of a.before) {
      const d = pos.get(dep);
      if (d !== undefined && d > p) return { id: a.id, dep };
    }
    if (a.trust !== "first_party" && installed.some((o) => o.trust === "first_party" && (pos.get(o.id) ?? -1) > p)) {
      return { id: a.id, official: true };
    }
  }
  return null;
}

// The markdown of a catalog (descriptions, changelogs) is the text of third parties: only the tags markdown makes, no
// style / class / id (they would restyle or cover the launcher), no forms (a submit navigates the webview), no media
// and no images — never an <img> from the markdown itself (see `addonMarked`); the addresses of links only https://.
// The images of a description are put in by the view after the sanitizing (`showMarkdownImages`): a data: URL the
// backend made of a file of the addon's `catalog/`. A separate DOMPurify instance: its hook does not touch the other
// users of DOMPurify (the patch notes).
const MARKDOWN_TAGS = [
  "a", "abbr", "b", "blockquote", "br", "code", "del", "details", "div", "em", "h1", "h2", "h3", "h4", "h5", "h6", "hr",
  "i", "kbd", "li", "ol", "p", "pre", "s", "span", "strong", "sub", "summary", "sup", "table", "tbody", "td",
  "tfoot", "th", "thead", "tr", "u", "ul",
];
const MARKDOWN_ATTRS = ["href", "alt", "title", "align", "colspan", "rowspan", "start", "open"];
let markdownPurify: ReturnType<typeof DOMPurify> | null = null;

const escapeHtml = (text: string) => text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

/** An image the view does not load: a link opened in the browser (an https:// one; any other loses its href). */
const imageLink = (href: string | null | undefined, text: string | null | undefined) =>
  `<a href="${escapeHtml(href ?? "")}">[${escapeHtml(text || href || "image")}]</a>`;

// An image of a changelog (or a description image that is no file of `catalog/`) is a third-party address: the view
// never loads it (decision 59/4: the images of the catalog come only through addons_get_media) — it becomes a link
// opened in the browser. Its own instance: the patch notes keep the default renderer.
const addonMarked = new Marked({
  gfm: true,
  breaks: true,
  renderer: {
    image({ href, text }) {
      return imageLink(href, text);
    },
  },
});

function markdownPurifier(): ReturnType<typeof DOMPurify> {
  if (!markdownPurify) {
    markdownPurify = DOMPurify(window);
    markdownPurify.addHook("afterSanitizeAttributes", (node) => {
      const el = node as Element;
      if (typeof el.getAttribute !== "function") return;
      const value = el.getAttribute("href");
      if (value !== null && !/^https:\/\//i.test(value.trim())) el.removeAttribute("href");
    });
  }
  return markdownPurify;
}

const sanitizeMarkdown = (html: string) =>
  markdownPurifier().sanitize(html, { ALLOWED_TAGS: MARKDOWN_TAGS, ALLOWED_ATTR: MARKDOWN_ATTRS, ALLOW_DATA_ATTR: false });

/** Markdown of a catalog -> safe HTML for {@html}: see MARKDOWN_TAGS. Images stay links. */
export function addonMarkdown(text: string): string {
  return sanitizeMarkdown(addonMarked.parse(text, { async: false }) as string);
}

/**
 * The path in `catalog/` of the image `src` of a description (`descriptionFile` — its path in `catalog/`; `src` is
 * relative to its folder, `./` and `..` inside `catalog/` only), checked by the rules of the backend
 * (`addon_catalog::is_catalog_path`, `addon_media::is_image_path`): `[A-Za-z0-9/._-]`, no empty part or one ending in
 * `.`, at most 200 characters, a `.png`/`.jpg`/`.jpeg`/`.webp`/`.gif` file. null — anything else (an address with a
 * scheme, `//host`, an absolute path, a query or a fragment, a backslash): it stays a link.
 */
export function catalogImagePath(src: string, descriptionFile: string | null | undefined): string | null {
  if (!src || !descriptionFile) return null;
  if (/^[a-z][a-z0-9+.-]*:/i.test(src) || src.startsWith("/") || /[\\?#]/.test(src)) return null;
  const parts = descriptionFile.split("/").slice(0, -1);
  for (const part of src.split("/")) {
    if (part === "") return null;
    if (part === ".") continue;
    if (part === "..") {
      if (!parts.length) return null; // above catalog/
      parts.pop();
      continue;
    }
    parts.push(part);
  }
  const path = parts.join("/");
  const name = parts[parts.length - 1] ?? "";
  const ok =
    path.length > 0 &&
    path.length <= 200 &&
    /^[A-Za-z0-9/._-]+$/.test(path) &&
    parts.every((p) => p !== "" && !p.endsWith(".")) &&
    name.lastIndexOf(".") > 0 &&
    /\.(png|jpe?g|webp|gif)$/i.test(name);
  return ok ? path : null;
}

/** A description rendered by `addonDescriptionMarkdown`: its images wait in placeholders for `showMarkdownImages`. */
export type DescriptionMarkdown = {
  html: string;
  /** Random per render: the placeholders are `<a title="gw-media:<nonce>:<n>">` — the markdown cannot forge one. */
  nonce: string;
  /** The images of `catalog/` by the number of their placeholder. */
  images: { path: string; alt: string }[];
};

function randomNonce(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * The description of a card: as `addonMarkdown`, but an image whose `src` is a file of the addon's `catalog/`
 * (`catalogImagePath`) becomes a placeholder (its alt text, no address) that `showMarkdownImages` replaces with the
 * image from the backend. The sanitizer still allows no <img>.
 */
export function addonDescriptionMarkdown(text: string, descriptionFile: string | null | undefined): DescriptionMarkdown {
  const nonce = randomNonce();
  const images: DescriptionMarkdown["images"] = [];
  const marked = new Marked({
    gfm: true,
    breaks: true,
    renderer: {
      image({ href, text }) {
        const path = catalogImagePath(href ?? "", descriptionFile);
        if (path === null) return imageLink(href, text);
        images.push({ path, alt: text || "" });
        return `<a title="gw-media:${nonce}:${images.length - 1}">[${escapeHtml(text || path)}]</a>`;
      },
    },
  });
  const html = sanitizeMarkdown(marked.parse(text, { async: false }) as string);
  return { html, nonce, images };
}

/** The data: URLs of the types the backend hands out (never SVG). */
const DATA_IMAGE = /^data:image\/(png|jpeg|webp|gif);base64,/;

/**
 * Replaces the placeholders of `md` under `root` (the element its html was put into) with the images, loaded through
 * the backend (`addonMedia`); an image not available keeps its placeholder. Returns the cleanup: an answer after it
 * changes nothing.
 */
export function showMarkdownImages(
  root: HTMLElement,
  md: DescriptionMarkdown,
  id: string,
  rev: string | null | undefined,
  versionName?: string,
  source?: string,
): () => void {
  let alive = true;
  const prefix = `gw-media:${md.nonce}:`;
  for (const link of Array.from(root.querySelectorAll("a[title]"))) {
    const title = link.getAttribute("title") ?? "";
    if (!title.startsWith(prefix)) continue;
    const image = md.images[Number(title.slice(prefix.length))];
    if (!image) continue;
    link.removeAttribute("title");
    addonMedia(id, rev, image.path, versionName, source).then((url) => {
      if (!alive || !url || !DATA_IMAGE.test(url) || !link.isConnected) return;
      const img = document.createElement("img");
      img.className = "markdown-image";
      img.alt = image.alt;
      img.src = url;
      link.replaceWith(img);
    });
  }
  return () => {
    alive = false;
  };
}

/** `[value, "gbSfx"]` -> "1.2 ГБ" through app.common. */
export function sizeText(value: number, t: (key: string) => string): string {
  if (!value) return `0 ${t("app.common.bSfx")}`;
  const units: [number, string][] = [
    [1024 * 1024 * 1024, "gbSfx"],
    [1024 * 1024, "mbSfx"],
    [1024, "kbSfx"],
  ];
  for (const [unit, sfx] of units) {
    if (value >= unit) return `${Number((value / unit).toFixed(value >= unit * 100 ? 0 : 1))} ${t(`app.common.${sfx}`)}`;
  }
  return `${value} ${t("app.common.bSfx")}`;
}
