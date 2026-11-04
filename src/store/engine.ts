import { derived } from "svelte/store";
import { createMapStore } from "./helpers";
import { removeVersion, removeVersionInProcess } from "./main";

// Engine block of the installed-version card and the "version is busy" state
// (plans/launcher/engine-distribution-fixes-plan.md §2). Global stores, not
// Versions.svelte state: Versions.svelte is remounted on every tab switch and
// a running operation must stay visible (and keep blocking) after it.
// Filled by lib/engine.ts.

/// `get_engine_state` per installed version name. Missing = no engine block
/// (command failed, e.g. a version outside `installed_versions`).
export const engineStates = createMapStore<string, EngineState>();
/// Engine operation started from this UI, per version name.
export const engineOps = createMapStore<string, EngineOpKind>();
/// Last `engine-download-progress` per version name (cleared when the operation ends).
export const engineProgress = createMapStore<string, EngineDownloadProgress>();
/// Raw error of the last engine operation per version name (translated on render).
export const engineErrors = createMapStore<string, string>();

/// Long-running non-engine tasks of an installed version.
export type VersionTask = "patch" | "verify" | "repair" | "move";
export const versionTasks = createMapStore<string, VersionTask>();

/// One check for every action that must not overlap another operation of the
/// same version: Play / Move / Delete / patch install / repair / verify /
/// engine operations. Usage: `$isVersionBusy(name)` or `get(isVersionBusy)(name)`.
export const isVersionBusy = derived(
  [versionTasks, engineOps, engineStates, removeVersion, removeVersionInProcess],
  ([$tasks, $ops, $states, $removeVersion, $removing]) =>
    (name: string): boolean =>
      $tasks.has(name) || $ops.has(name) || !!$states.get(name)?.busy || ($removing && $removeVersion?.name === name),
);
