import { invoke } from "@tauri-apps/api/core";

// The report of the merge of the addons (<$logs$>\addons_report.json of the last start) and the choices of the player
// in appdata\addons.ltx [conflicts] (plans/addons_api_support/15-merge-implementation.md §4.4, §5.3–5.4, stage M11).
// Backend: src-tauri/src/handlers/merge.rs, src-tauri/src/service/merge_report.rs, service/addons_ltx.rs.

export interface ReportAddon {
  id: string;
  version: string;
  addonType: string;
  state: string;
  reason: string;
}

export interface RuleStatus {
  kind: "pair" | "file" | "atom" | string;
  winner: string;
  file: string;
  atom: string;
  loser: string;
  applied: boolean;
  note: string;
}

export interface FileConflict {
  file: string;
  /** Addon id; "base", "none", "merged" (the layer of the merged files) or "". */
  winner: string;
  winnerLayer: string;
  addons: string[];
  layers: string[];
  resolvedBy: string;
  note: string;
  /** The winner of `file:<file>` in addons.ltx now. */
  playerWinner: string | null;
}

export interface PatchConflict {
  kind: string;
  file: string;
  atom: string;
  addons: string[];
  winner: string;
}

export interface AtomConflict {
  atom: string;
  addons: string[];
  winner: string;
  /** order | load_after | pair | slot | player | patch */
  resolvedBy: string;
  lost: string[];
  baseLine: number;
  patchStale: boolean;
  /** The winner of `atom:<file>|<atom>` in addons.ltx now. */
  playerWinner: string | null;
  /** Counted as unresolved by the engine (decided by the order only, or by a stale patch). */
  unresolved: boolean;
}

export interface MergePatch {
  id: string;
  targets: string[];
  status: "applied" | "stale" | "skipped" | string;
  note: string;
  staleTargets: string[];
  resolved: number;
}

export interface RebaseConflict {
  atom: string;
  addon: string;
  /** both_changed | base_deleted | both_added | rebase_failed */
  reason: string;
  /** rebase_failed: why the delta is not carried over; other reasons: an explanation (an atom placed without its anchor). */
  note: string;
  /** The variant served: "core" (the base), the addon, the winner of an atom: rule. */
  winner: string;
  /** "rebase" - the addon won by the rule of the rebase (unresolved); "player" - an atom: rule decided it. */
  resolvedBy: string;
  /** The winner of atom:<file>|<atom> in addons.ltx now ("@gap X" and "X" alike). */
  playerWinner: string | null;
  /** Counted as unresolved by the engine (resolvedBy = "rebase"). */
  unresolved: boolean;
  /** An atom: rule can decide it (not the whole file of rebase_failed). */
  choosable: boolean;
  /**
   * A rule = the addon can decide it. False when the rebase itself served the base (winner "core", resolvedBy
   * "rebase"): the addon edit has no place in the current base, only "core" resolves it.
   */
  addonChoosable: boolean;
}

export interface MergeFile {
  file: string;
  kind: string;
  /** merged | merged_lines | single | unchanged | fallback | skipped */
  status: string;
  note: string;
  addons: string[];
  layers: string[];
  changed: string[];
  cached: boolean;
  served: boolean;
  /** addon -> base | delta:<tag> | current_base_guessed | stale_delta */
  ancestors: Record<string, string>;
  atomsMerged: number;
  adjacent: number;
  adjacentAtoms: string[];
  reordered: string[];
  conflicts: AtomConflict[];
  patches: MergePatch[];
  rulesApplied: string[];
  rebaseConflicts: RebaseConflict[];
  unresolved: number;
  error: string;
}

export interface MergeSummary {
  files: number;
  merged: number;
  fallback: number;
  unresolved: number;
  patchStale: number;
  rebased: number;
  staleDelta: number;
  guessed: number;
  /** The addons without a delta whose game_version is older than the game. */
  guessedAddons: number;
  /** The version of the parse into atoms of the engine (the deltas of this version apply). */
  algo: string;
  /** The release tag of the game; "" - unknown. */
  game: string;
  strict: boolean;
}

export interface MergeReport {
  format: number;
  /** Seconds since 1970 (UTC). */
  written: number;
  /** "init" (before any content was mounted: no conflicts in it), "startup", "content", "level", "exit", "console". */
  when: string;
  /** Seconds since 1970 (UTC): the build of the content stack the report shows (the read of [conflicts]); 0 — not known. */
  contentBuilt: number;
  addons: ReportAddon[];
  rules: RuleStatus[];
  fileConflicts: FileConflict[];
  patchConflicts: PatchConflict[];
  merges: MergeFile[];
  mergeSummary: MergeSummary | null;
  /** The values of the report that did not read (another type, null, a broken element): not 0 — shown incomplete. */
  unread: number;
}

export interface StoredRule {
  kind: "pair" | "file" | "atom" | string;
  /** pair: the winner; file, atom: the file. */
  target: string;
  atom: string;
  /** pair: the losers; file, atom: the winner. */
  value: string;
}

export interface MergeReportState {
  gameRoot: string;
  reportPath: string;
  reportExists: boolean;
  reportError: string | null;
  report: MergeReport | null;
  reportNewer: boolean;
  addonsLtxPath: string;
  addonsLtxError: string | null;
  rules: StoredRule[];
  rulesChangedAfterReport: boolean;
  /** The report is of `init`: written before the content was built, it has no conflicts or merges. */
  contentNotBuilt: boolean;
  strictLaunch: boolean;
  unresolved: number;
  gameRunning: boolean;
  /** The algo of the deltas the engine applies: merge_summary.algo, else the launcher's constant. */
  engineAlgo: string;
}

export interface MergeWarning {
  reportExists: boolean;
  unresolved: number;
  fallback: number;
  /** The unresolved conflicts of the rebase (resolvedBy = "rebase"). */
  rebaseConflicts: number;
  strictLaunch: boolean;
  written: number;
  /** addons.ltx changed after the rules of the report were read: the counts are of the rules before the change. */
  rulesChangedAfterReport: boolean;
  /** The report is of `init`: no conflicts are known. */
  contentNotBuilt: boolean;
}

/**
 * Why the catalog delta of an addon was not installed (src-tauri/src/service/merge_delta.rs `DeltaWarning`): the
 * install goes on without it. Show `$_(id)` and `detail` as is. Returned by the install of K5 (not connected yet).
 */
export interface DeltaWarning {
  code: "badVersionJson" | "badReference" | "missingFile" | "mismatch" | "badFile" | "badRecomputed";
  /** app.merge.deltaWarnings.<code> */
  id: string;
  detail: string;
}

/** The winner `core`: the base serves the file or the atom. */
export const MERGE_CORE = "core";

export function getMergeReport(versionName?: string): Promise<MergeReportState> {
  return invoke<MergeReportState>("merge_get_report", { versionName: versionName || undefined });
}

export function getMergeWarning(versionName?: string): Promise<MergeWarning> {
  return invoke<MergeWarning>("merge_get_warning", { versionName: versionName || undefined });
}

/** `winner = ""` removes the rule (the order of the stack decides again). */
export function setAtomWinner(file: string, atom: string, winner: string, versionName?: string): Promise<MergeReportState> {
  return invoke<MergeReportState>("merge_set_atom_winner", { file, atom, winner, versionName: versionName || undefined });
}

/** `winner = ""` removes the rule. A `file:` rule switches the merge of the file off: it is served whole. */
export function setFileWinner(file: string, winner: string, versionName?: string): Promise<MergeReportState> {
  return invoke<MergeReportState>("merge_set_file_winner", { file, winner, versionName: versionName || undefined });
}

/** `pair:<winner> = <loser>`: the reverse rule goes. */
export function setPair(winner: string, loser: string, versionName?: string): Promise<MergeReportState> {
  return invoke<MergeReportState>("merge_set_pair", { winner, loser, versionName: versionName || undefined });
}

export function removePair(winner: string, loser: string, versionName?: string): Promise<MergeReportState> {
  return invoke<MergeReportState>("merge_remove_pair", { winner, loser, versionName: versionName || undefined });
}

const KNOWN_ERROR_CODES = ["MERGE_ERR_NO_VERSION", "MERGE_ERR_ADDONS_LTX", "MERGE_ERR_RULE", "MERGE_ERR_WRITE"];

/** Backend error `CODE: detail` -> locale key and the raw detail. */
export function mergeError(err: unknown): { key: string; detail: string } {
  const text = String(err);
  const code = KNOWN_ERROR_CODES.find((c) => text.startsWith(c));
  if (!code) return { key: "app.merge.errors.unknown", detail: text };
  const rest = text.slice(code.length);
  return { key: `app.merge.errors.${code}`, detail: rest.startsWith(": ") ? rest.slice(2) : "" };
}

/** `delta:v1.3.0` -> the locale key of the ancestor and its tag. */
export function ancestorKind(value: string): { key: string; tag: string } {
  if (value.startsWith("delta:")) return { key: "delta", tag: value.slice("delta:".length) };
  if (value === "base" || value === "current_base_guessed" || value === "stale_delta") return { key: value, tag: "" };
  return { key: "other", tag: value };
}
