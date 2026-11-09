import { invoke } from "@tauri-apps/api/core";

import type { AddonWarning } from "./addons";
import { MERGE_CORE, type AtomConflict } from "./merge";

// Local compatibility patches of the player: addons\patch_<A>_<B> made by the editor of the screen "Addon conflicts"
// (plans/addons_api_support/15-merge-implementation.md §6.1, 13 §4.7; stage M11).
// Backend: src-tauri/src/handlers/merge_patch.rs, src-tauri/src/service/merge_patch.rs.

/**
 * ok | stale (patch_stale) | unchecked (no fingerprints) | notASide (a target does not replace the file: no file,
 * [private], no common content) | inactive (a target, or the patch itself, is off or does not load) | notMerged (the engine does not merge
 * the file at all: `reason`) | unknown (no `gw_merge plan`: what the engine does is not known).
 */
export type FragmentStatus = "ok" | "stale" | "unchecked" | "notASide" | "inactive" | "notMerged" | "unknown" | string;

export interface FragmentState {
  /** The index name of the file: scripts\ranks.script */
  file: string;
  status: FragmentStatus;
  staleTargets: string[];
  missingTargets: string[];
  /** notMerged: fileRule (a file: rule of [conflicts]) | patchFile (configs\...\mod_*: ContentPatches); "" otherwise. */
  reason: string;
  /** notMerged by a file: rule: its winner (an addon id or "core"). */
  ruleWinner: string;
}

/** The locale key and the values of the text of a fragment state (app.merge.patchList.status.*); `coreLabel` — the
 * name of the base for a file: rule that gives the file to it. */
export function fragmentStatusText(state: FragmentState, coreLabel: string): { key: string; values: Record<string, string> } {
  if (state.status === "notMerged") {
    const reason = state.reason === "patchFile" ? "patchFile" : "fileRule";
    const winner = state.ruleWinner === MERGE_CORE ? coreLabel : state.ruleWinner;
    return { key: `app.merge.patchList.status.notMerged.${reason}`, values: { winner } };
  }
  return {
    key: `app.merge.patchList.status.${state.status}`,
    values: { list: [...state.staleTargets, ...state.missingTargets].join(", ") },
  };
}

export interface PatchView {
  id: string;
  dir: string;
  /** The comment of the first line of addon.ltx; "" — none. */
  name: string;
  targets: string[];
  enabled: boolean;
  listed: boolean;
  /** Made by the launcher (marker source = local): the editor may change it. */
  own: boolean;
  inactiveTargets: string[];
  files: FragmentState[];
}

export interface PatchListView {
  patches: PatchView[];
  mergeTool: string | null;
  /** The launcher does not write the list of this install: no patch can be saved. */
  gameTooOld: string | null;
  /**
   * No `gw_merge plan`: the states of the fragments are "unknown", nothing can be saved. unavailableReason: noTool |
   * tooOld | noBase | failed; unavailableDetail: the error of gw_merge.
   */
  unavailable: boolean;
  unavailableReason: string;
  unavailableDetail: string;
}

export interface AtomVariant {
  /** An addon id, or "core" (the base). */
  owner: string;
  base: boolean;
  /** The side has the atom (an empty text: it deleted it, or the base has no such atom). */
  present: boolean;
  text: string;
}

export interface AtomVariants {
  atom: string;
  /** The base first, then the sides of the conflict bottom to top. */
  variants: AtomVariant[];
  /** ltx, a key: the header of its section (with its parents). */
  ltxHeader: string | null;
  /** The base file is packed: the variants of the addons only. */
  withoutBase: boolean;
}

export interface PatchEditorState {
  id: string;
  targets: string[];
  file: string;
  kind: "ltx" | "xml" | "script" | string;
  atom: string | null;
  name: string;
  exists: boolean;
  fragment: string;
  fragmentExists: boolean;
  fragmentState: FragmentState | null;
  variants: AtomVariants | null;
  /** noTool | noPlan | noBase | notReplaced | atomNotFound | markers | an error of gw_merge */
  variantsError: string | null;
  sides: string[];
  mergeTool: string | null;
  baseAvailable: boolean;
  /** The atom: rule of the player for the atom: stronger than the patch. */
  ruleWinner: string | null;
  gameTooOld: string | null;
  /** No `gw_merge plan`: no sides, no variants, the state "unknown", the save refused (as PatchListView.unavailable*). */
  unavailable: boolean;
  unavailableReason: string;
  unavailableDetail: string;
}

export interface PatchPreview {
  /**
   * merged | noTool | noPlan (no `gw_merge plan`: `reason` — noTool | tooOld | noBase | failed, `error` — the detail) |
   * noBase | noSides | notASide | notMerged (`reason`, the winner of the rule in `error`) | failed
   */
  state: string;
  /** notMerged: fileRule | patchFile; noPlan: the reason of no plan. */
  reason: string;
  status: string;
  unresolved: number;
  conflicts: AtomConflict[];
  error: string;
  atomFound: boolean;
  /** patch — the fragment decides the conflict of the atom. */
  atomResolvedBy: string;
  luaChecked: boolean;
  fragmentChecked: boolean;
  /** "" — the fragment passed the check. */
  fragmentError: string;
  merged: string;
  mergedTruncated: boolean;
}

export interface PatchSaveResult {
  dir: string;
  warnings: AddonWarning[];
  fragmentState: FragmentState;
  list: PatchListView;
}

/** The atom conflict an editor is opened for (from the report), or a fragment of a patch of the list. */
export interface PatchEditorRequest {
  file: string;
  atom?: string;
  addons?: string[];
  patchId?: string;
}

export const VARIANT_ERRORS = ["noTool", "noPlan", "noBase", "notReplaced", "atomNotFound", "markers"];

export function listPatches(versionName?: string): Promise<PatchListView> {
  return invoke<PatchListView>("merge_patch_list", { versionName: versionName || undefined });
}

export function openPatchEditor(request: PatchEditorRequest, versionName?: string): Promise<PatchEditorState> {
  return invoke<PatchEditorState>("merge_patch_open", {
    versionName: versionName || undefined,
    file: request.file,
    atom: request.atom ?? null,
    addons: request.addons ?? null,
    patchId: request.patchId ?? null,
  });
}

/** The fragment with the variant of the atom in its place (nothing is written). */
export function fragmentWithAtom(file: string, fragment: string, atom: string, variant: string, ltxHeader: string | null): Promise<string> {
  return invoke<string>("merge_patch_with_atom", { file, fragment, atom, variant, ltxHeader });
}

export function previewPatch(
  state: PatchEditorState,
  fragment: string,
  versionName?: string,
): Promise<PatchPreview> {
  return invoke<PatchPreview>("merge_patch_preview", {
    versionName: versionName || undefined,
    id: state.id,
    targets: state.targets,
    file: state.file,
    atom: state.atom,
    fragment,
  });
}

export function savePatch(state: PatchEditorState, name: string, fragment: string, versionName?: string): Promise<PatchSaveResult> {
  return invoke<PatchSaveResult>("merge_patch_save", {
    versionName: versionName || undefined,
    id: state.id,
    targets: state.targets,
    file: state.file,
    name,
    fragment,
  });
}

/** The patch of the launcher made for exactly these addons (the editor opens it instead of a new one). */
export function ownPatchOf(list: PatchListView | null, addons: string[]): PatchView | null {
  // The report names a patch side among the owners of a conflict too: it is not a target
  const patchIds = new Set(list?.patches.map((p) => p.id) ?? []);
  const wanted = [...new Set(addons.map((a) => a.toLowerCase()))].filter((a) => !patchIds.has(a));
  return (
    list?.patches.find(
      (p) => p.own && p.targets.length === wanted.length && wanted.every((a) => p.targets.includes(a)),
    ) ?? null
  );
}

const PATCH_ERROR_CODES = [
  "MERGE_PATCH_ERR_TARGETS",
  "MERGE_PATCH_ERR_FILE",
  "MERGE_PATCH_ERR_PATCH_FILE",
  "MERGE_PATCH_ERR_EXISTS",
  "MERGE_PATCH_ERR_EMPTY",
  "MERGE_PATCH_ERR_ATOM",
  "MERGE_PATCH_ERR_ATOM_EXISTS",
  "MERGE_PATCH_ERR_NO_PLAN",
];

/** Backend error `CODE: detail` -> locale key and the raw detail (`ADDONS_ERR_*` — the texts of the addons). */
export function patchError(err: unknown): { key: string; detail: string } {
  const text = typeof err === "string" ? err : String((err as any)?.message ?? err);
  const match = /^([A-Z_]+_ERR_[A-Z_0-9]+)(?:: ?([\s\S]*))?$/.exec(text);
  if (!match) return { key: "app.merge.patchEditor.errors.unknown", detail: text };
  const [, code, detail = ""] = match;
  if (PATCH_ERROR_CODES.includes(code)) return { key: `app.merge.patchEditor.errors.${code}`, detail };
  if (code.startsWith("ADDONS_ERR_")) return { key: `app.addons.errors.${code}`, detail };
  return { key: "app.merge.patchEditor.errors.unknown", detail: text };
}
