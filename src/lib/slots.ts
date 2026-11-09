import { invoke } from "@tauri-apps/api/core";

// Slots with a choice of provider (plans/addons_api_support/13-extension-model.md §4, stage S6).
// Backend: src-tauri/src/handlers/slots.rs, src-tauri/src/service/addon_slots.rs.

export interface SlotProvider {
  id: string;
  nameId: string;
  /** Text of the string id from the game's string tables, or the id itself. */
  name: string;
  descriptionId: string | null;
  description: string | null;
  version: string | null;
  builtin: boolean;
  hasFiles: boolean;
}

export interface SlotView {
  id: string;
  nameId: string;
  name: string;
  /** `core` — a slot of the base; otherwise the id of the addon that declared it. */
  owner: string;
  saveBound: boolean;
  restart: boolean;
  /** `world`: the location pack, chosen in the game only. */
  chooseInGame: boolean;
  providers: SlotProvider[];
  selected: string;
  storedChoice: string | null;
  storedMissing: boolean;
}

export interface SlotsState {
  gameRoot: string;
  addonsLtxPath: string;
  addonsLtxExists: boolean;
  addonsLtxIsList: boolean;
  addonsLtxError: string | null;
  catalogFound: boolean;
  addonsActive: number;
  slots: SlotView[];
  unknownChoices: { slot: string; provider: string }[];
  warnings: string[];
  gameRunning: boolean;
}

export const SLOT_CORE_PROVIDER = "core";

export function getSlotsState(versionName?: string): Promise<SlotsState> {
  return invoke<SlotsState>("slots_get_state", { versionName: versionName || undefined });
}

/** `provider = "core"` removes the line of the slot from `[slots]`. Returns the state after the write. */
export function setSlotChoice(slot: string, provider: string, versionName?: string): Promise<SlotsState> {
  return invoke<SlotsState>("slots_set_choice", { slot, provider, versionName: versionName || undefined });
}

const KNOWN_ERROR_CODES = ["SLOTS_ERR_NO_VERSION", "SLOTS_ERR_UNKNOWN_SLOT", "SLOTS_ERR_UNKNOWN_PROVIDER", "SLOTS_ERR_WORLD_IN_GAME", "SLOTS_ERR_WRITE"];

/** Backend error `CODE: detail` -> locale key and the raw detail. */
export function slotsError(err: unknown): { key: string; detail: string } {
  const text = String(err);
  const code = KNOWN_ERROR_CODES.find((c) => text.startsWith(c));
  if (!code) return { key: "app.slots.errors.unknown", detail: text };
  const rest = text.slice(code.length);
  return { key: `app.slots.errors.${code}`, detail: rest.startsWith(": ") ? rest.slice(2) : "" };
}
