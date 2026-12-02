import { getContext, setContext } from "svelte";

// Shared state of one SettingsPage: search query and "only changed" filter read by FieldRow.
export class SettingsPageState {
  query = $state("");
  onlyChanged = $state(false);

  /** true when a row with these texts passes the current search. */
  matches(...texts: (string | undefined | null)[]): boolean {
    const q = this.query.trim().toLowerCase();
    if (!q) return true;
    return texts.some((t) => !!t && t.toLowerCase().includes(q));
  }
}

const KEY = Symbol("gw-settings-page");

export function provideSettingsPage(state: SettingsPageState) {
  setContext(KEY, state);
}

export function useSettingsPage(): SettingsPageState | undefined {
  return getContext<SettingsPageState | undefined>(KEY);
}

export type NavItem = {
  id: string;
  label: string;
  count?: number | string;
  changed?: boolean;
  problem?: boolean;
  /** colour of the problem marker: red (default) or yellow for information-only warnings */
  problemTone?: "danger" | "warn";
  hidden?: boolean;
};

export type DirtyItem = { id: string; label: string };

export type SaveStatus = { tone: "ok" | "warn" | "error" | "info"; text: string } | null;

export type BarAction = {
  id: string;
  label: string;
  icon?: any;
  onclick: () => void;
  disabled?: boolean;
  loading?: boolean;
  title?: string;
  /** danger actions are placed on the right with a red outline */
  danger?: boolean;
  primary?: boolean;
};

export type SelectOption = { value: string; label: string; disabled?: boolean };
