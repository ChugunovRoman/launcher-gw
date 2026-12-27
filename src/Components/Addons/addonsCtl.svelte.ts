// The state and the operations of the addons of one install of the game, shared by the section "Addons"
// (Views/Addons.svelte) and the addon page (Views/AddonPage.svelte). Moved here from the old Addons.svelte without
// changes of logic: the same commands, the same order of calls, the same consent gate (decision 58/6) and dialogs
// (Components/Addons/AddonsDialogs.svelte renders them for a controller).
import { get } from "svelte/store";
import { _, locale } from "svelte-i18n";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { addonsRevision, setAddonUpdates } from "../../store/addons";
import {
  addonsError,
  applyAddonStats,
  consentCandidates,
  forgetMissingMedia,
  getAddonConflicts,
  getAddonStats,
  getAddonsState,
  isBadCompat,
  orderProblem,
  ownsFolder,
  setAddonEnabled,
  setAddonOptions,
  setAddonOrder,
  setPluginConsent,
  sourceLabel,
  type AddonWarning,
  type AddonsOverview,
  type AvailableView,
  type ConflictsView,
  type ConsentMode,
  type InstallRequest,
  type InstalledView,
  type LocalKind,
} from "../../lib/addons";

export type Tab = "catalog" | "installed" | "updates" | "conflicts" | "sources";
export type Sort = "stars" | "downloads" | "updated" | "name";
export type InstalledFilter = "all" | "enabled" | "disabled" | "problems" | "updates";
export const TABS: Tab[] = ["catalog", "installed", "updates", "conflicts", "sources"];

/**
 * The UI state of the section, kept for the session: "Back" from an addon page restores the tab, filters, version
 * and catalog position (the views are recreated on every navigation).
 */
export const addonsUi = $state({
  tab: "catalog" as Tab,
  search: "",
  typeFilter: "",
  tagFilter: "",
  sourceFilter: "",
  sort: "stars" as Sort,
  showIncompatible: false,
  installedFilter: "all" as InstalledFilter,
  versionName: "",
  catalogVersionName: "",
  catalogPage: 1,
  catalogScrollTop: 0,
  buildCollapsed: false,
  /** The addon under the pointer: its row and its tile are lit together (AD-B2). */
  hovered: "",
});

function t(key: string, values?: Record<string, any>): string {
  return get(_)(key, values ? { values } : undefined);
}

function errorText(e: unknown): string {
  const info = addonsError(e);
  return `${t(info.key)} ${info.detail}`.trim();
}

/** An installed addon that needs the player now (the filter "With problems", AD-B3). */
export function hasProblem(a: InstalledView): boolean {
  return (
    a.reportState === "failed" ||
    !!a.error ||
    !!a.catalogStatus ||
    !!a.sourceState ||
    (a.enabled && isBadCompat(a.compat)) ||
    (a.trust === "local" && !!a.plugin?.sha256 && !a.plugin.consentOk && a.plugin.needsConsent)
  );
}

/** The source of an installed addon of a catalog when it is loaded now (its card, its images). */
export function installedSource(a: InstalledView): string | null {
  return a.source === "index" && a.catalog && !a.sourceState ? a.catalog : null;
}

export type MenuItem = {
  label: string;
  onclick: () => void;
  disabled?: boolean;
  danger?: boolean;
  hidden?: boolean;
  icon?: any;
  title?: string;
};

/** The label of where an installed addon came from (trust + marker). */
export function trustLabel(a: InstalledView): string {
  if (a.trust === "first_party") return t("app.addons.trust.first_party");
  if (a.trust === "index") return t("app.addons.trust.index");
  if (a.source === "zip") return t("app.addons.trust.zip");
  if (a.source === "local") return t("app.addons.trust.copied");
  if (a.linked) return t("app.addons.trust.link");
  return t("app.addons.trust.local");
}

export type ShortStatus = { text: string; tone: "ok" | "warn" | "bad" | "muted" | "value"; title: string };

/** One word for the row of the load order (AD-B2): the worst state first, the full text in `title`. */
export function shortStatus(a: InstalledView): ShortStatus {
  if (a.catalogStatus === "revoked") return { text: t("ui.addons.status.revoked"), tone: "bad", title: t("app.addons.revokedHint") };
  if (a.reportState === "failed") return { text: t("ui.addons.status.failed"), tone: "bad", title: t("app.addons.failed", { reason: a.reportReason ?? "" }) };
  if (a.error) return { text: t("ui.addons.status.broken"), tone: "bad", title: t("app.addons.brokenFolder", { error: a.error }) };
  if (a.trust === "local" && a.plugin?.sha256 && !a.plugin.consentOk && a.plugin.needsConsent)
    return { text: t("ui.addons.status.plugin"), tone: "bad", title: t("app.addons.plugin.needsConsent") };
  if (a.enabled && isBadCompat(a.compat)) return { text: t("ui.addons.status.incompatible"), tone: "bad", title: t(`app.addons.compatHint.${a.compat}`) };
  if (a.catalogStatus === "blocked") return { text: t("ui.addons.status.blocked"), tone: "warn", title: t("app.addons.blockedHint") };
  if (a.sourceState) return { text: t("ui.addons.status.source"), tone: "warn", title: t(`app.addons.sources.state.${a.sourceState}`) };
  if (a.update) return { text: `↑ ${a.update}`, tone: "warn", title: t("app.addons.updateAvailable", { version: a.update }) };
  if (!a.enabled) return { text: t("ui.addons.status.off"), tone: "muted", title: a.listed ? t("app.addons.enableHint") : t("app.addons.notListed") };
  if (a.linked) return { text: t("ui.addons.status.folder"), tone: "muted", title: t("app.addons.linkedFolder", { dir: a.dir }) };
  return { text: a.version ?? "—", tone: "value", title: `${a.id} ${a.version ?? ""}`.trim() };
}

/** Every action of an installed addon (the "⋯" of a row, a tile, the page): the same buttons the old row had. */
export function installedActions(ctl: AddonsCtl, a: InstalledView, openPage?: () => void): MenuItem[] {
  const lock = ctl.locked;
  const why = ctl.lockReason || undefined;
  return [
    { label: t("app.addons.more"), onclick: () => openPage?.(), hidden: !openPage },
    { label: t("app.addons.update"), onclick: () => ctl.openInstall({ kind: "update", ids: [a.id] }), hidden: !(a.update && a.source === "index"), disabled: lock, title: why },
    {
      // Decision 61/1: the source of its id is at another address now — only the player switches to it
      label: t("app.addons.sources.switch"),
      onclick: () => ctl.openInstall({ kind: "install", ids: [a.id], source: a.catalog ?? undefined, switchSource: true }),
      hidden: !(a.sourceState === "moved" && a.catalog),
      disabled: lock,
      title: why,
    },
    { label: t("app.addons.plugin.revoke"), onclick: () => ctl.revokePlugin(a), hidden: !(a.trust === "local" && a.plugin?.sha256 && a.plugin.consentOk), disabled: lock, title: why },
    { label: t("app.addons.plugin.allow"), onclick: () => ctl.allowPlugin(a), hidden: !(a.trust === "local" && a.plugin?.sha256 && !a.plugin.consentOk), disabled: lock, title: why },
    { label: t("app.addons.verify.one"), onclick: () => ctl.openVerify([a.id]), hidden: !ownsFolder(a), disabled: lock, title: why },
    {
      label: ownsFolder(a) ? t("app.addons.remove.button") : t("app.addons.remove.unlist"),
      onclick: () => ctl.openRemove(a),
      hidden: a.trust === "first_party",
      disabled: lock,
      danger: true,
      title: why,
    },
  ];
}

export class AddonsCtl {
  versionName = $state("");
  // The backend replaces this snapshot atomically. Avoid thousands of deep reactive proxies.
  overview = $state.raw<AddonsOverview | null>(null);
  loading = $state(false);
  opBusy = $state(false);
  opError = $state("");
  orderError = $state("");
  notices = $state<AddonWarning[]>([]);
  /** Bumped after every read of the state: controls re-sync their shown value (a cancelled toggle). */
  loadRev = $state(0);

  installRequest = $state<InstallRequest | null>(null);
  removeTarget = $state<InstalledView | null>(null);
  consentRequest = $state<{ addons: InstalledView[]; mode: ConsentMode } | null>(null);
  localRequest = $state<{ kind: LocalKind; path: string } | null>(null);
  verifyRequest = $state<{ ids?: string[] } | null>(null);
  private consentResolve: ((d: Record<string, boolean> | null) => void) | null = null;

  conflicts = $state<ConflictsView | null>(null);
  // The version the conflicts are of; "" — stale (read again when the tab is shown)
  conflictsFor = $state("");
  conflictsLoading = $state(false);
  conflictsError = $state("");

  installed = $derived(this.overview?.installed ?? []);
  installedById = $derived(new Map(this.installed.map((a) => [a.id, a])));
  // One card per id for the installed ones: of the source it came from, else of the first source (the official one wins)
  availableById = $derived.by(() => {
    const map = new Map<string, AvailableView>();
    for (const a of this.overview?.available ?? []) {
      const have = map.get(a.id);
      if (!have || (a.installedHere && !have.installedHere)) map.set(a.id, a);
    }
    return map;
  });
  availableByKey = $derived(new Map((this.overview?.available ?? []).map((a) => [`${a.source}/${a.id}`, a])));
  listedIds = $derived(this.installed.filter((a) => a.listed).map((a) => a.id));
  // No write now: the game runs, the game does not tell its official addons, addons.ltx is broken, an operation runs
  locked = $derived(!this.overview || this.overview.gameRunning || !!this.overview.gameTooOld || !!this.overview.listError || this.opBusy);
  updatable = $derived(this.installed.filter((a) => a.update && a.source === "index"));
  stuck = $derived(this.installed.filter((a) => a.enabled && isBadCompat(a.compat) && !a.update));
  verifiableCount = $derived(this.installed.filter(ownsFolder).length);
  sourceNames = $derived(new Map((this.overview?.sources ?? []).map((s) => [s.id, sourceLabel(s, t("app.addons.sources.officialName"))])));
  // The third-party sources on, but not read now: their banners (error / a saved copy)
  troubledSources = $derived((this.overview?.sources ?? []).filter((s) => !s.official && s.enabled && (s.error || s.stale)));
  /** Why writes are off now (a tooltip of the disabled buttons). */
  lockReason = $derived.by(() => {
    const o = this.overview;
    if (!o) return "";
    if (o.gameRunning) return t("app.addons.gameRunning");
    if (o.gameTooOld) return t("app.addons.gameTooOld.title");
    if (o.listError) return t("app.addons.listError", { error: o.listError });
    return "";
  });

  // The last read of the state: an older answer (another version, the previous language) is dropped
  private loadSeq = 0;
  private conflictsSeq = 0;
  // The version `conflicts` are of: the list of another version is not shown while the new one is read
  private conflictsOf = "";

  /** `keepError` — after an operation: its error stays shown. */
  async load(name: string, force: boolean, keepError = false) {
    const seq = ++this.loadSeq;
    this.loading = true;
    if (!keepError) this.opError = "";
    try {
      const state = await getAddonsState(name, force, get(locale) ?? undefined);
      if (seq === this.loadSeq && name === this.versionName) {
        this.overview = state;
        if (force) forgetMissingMedia();
        this.loadRev++;
        // The badge of the menu: the updates of this version (the menu shows the one chosen for launching)
        const ids = state.installed.filter((a) => a.update).map((a) => a.id);
        setAddonUpdates(name, ids.length, ids);
        for (const source of state.pendingStats ?? []) void this.refreshStats(name, source, force, seq);
      }
    } catch (e) {
      console.error("addons:", e);
      if (seq !== this.loadSeq) return;
      this.overview = null;
      this.opError = errorText(e);
    } finally {
      if (seq === this.loadSeq) this.loading = false;
    }
  }

  private async refreshStats(name: string, source: string, force: boolean, seq: number) {
    try {
      const stats = await getAddonStats(name, source, force);
      if (stats && seq === this.loadSeq && name === this.versionName && this.overview) {
        this.overview = applyAddonStats(this.overview, source, stats);
      }
    } catch (e) {
      // The catalog and its last known counters are still usable.
      console.warn("addons: statistics", source, e);
    }
  }

  /** After a change: read the state again, the launch button reads its warning again. */
  async changed(warnings: AddonWarning[]) {
    this.notices = warnings;
    this.conflictsFor = "";
    addonsRevision.update((n) => n + 1);
    await this.load(this.versionName, false, true);
  }

  refresh() {
    if (this.loading || this.opBusy || !this.versionName) return;
    this.conflictsFor = "";
    this.load(this.versionName, true);
  }

  // --- conflicts (§8.5, K7) ------------------------------------------------------------------------------------------

  /** `predict` — gw_merge predicts the merge of the text files. */
  async loadConflicts(predict: boolean) {
    const name = this.versionName;
    if (!name) return;
    const seq = ++this.conflictsSeq;
    if (this.conflictsOf !== name) this.conflicts = null;
    this.conflictsFor = name;
    this.conflictsLoading = true;
    this.conflictsError = "";
    try {
      const view = await getAddonConflicts(name, predict);
      if (seq === this.conflictsSeq && name === this.versionName) {
        this.conflicts = view;
        this.conflictsOf = name;
      }
    } catch (e) {
      console.error("addons: conflicts", e);
      if (seq !== this.conflictsSeq) return;
      this.conflicts = null;
      this.conflictsError = errorText(e);
    } finally {
      if (seq === this.conflictsSeq) this.conflictsLoading = false;
    }
  }

  /** The gw_merge of the prediction: a file, or "" — beside the engine again. */
  async setMergeTool(choose: boolean) {
    let path = "";
    if (choose) {
      const picked = await openDialog({ directory: false, multiple: false });
      if (typeof picked !== "string" || !picked) return;
      path = picked;
    }
    try {
      await setAddonOptions({ gwMergePath: path });
      await this.loadConflicts(false);
    } catch (e) {
      this.conflictsError = errorText(e);
    }
  }

  // --- local install, verify ------------------------------------------------------------------------------------------

  async pickLocal(kind: LocalKind) {
    if (this.locked) return;
    const picked =
      kind === "zip"
        ? await openDialog({ directory: false, multiple: false, filters: [{ name: "ZIP", extensions: ["zip"] }] })
        : await openDialog({ directory: true, multiple: false });
    if (typeof picked !== "string" || !picked || this.locked) return;
    this.localRequest = { kind, path: picked };
  }

  onLocalFinished = async (didChange: boolean, warnings: AddonWarning[]) => {
    this.localRequest = null;
    if (didChange) await this.changed(warnings);
    await this.askPluginConsents(warnings);
  };

  /** "Install from the catalog instead" of the dialog of a local install (§8.7). */
  onCatalogInstall = (id: string) => {
    this.localRequest = null;
    const mine = this.installedById.get(id);
    this.openInstall(mine?.source === "index" ? { kind: "update", ids: [id] } : { kind: "install", ids: [id] });
  };

  /** A local plugin installed waits for the consent: the same dialog as switching it on (E5). */
  private async askPluginConsents(warnings: AddonWarning[]) {
    const ids = [...new Set(warnings.filter((w) => w.id === "app.addons.warnings.pluginNeedsConsent").map((w) => w.addon))];
    for (const id of ids) {
      const a = this.installedById.get(id);
      if (this.locked || !a || a.trust !== "local" || !a.plugin?.sha256 || a.plugin.consentOk) continue;
      const decisions = await this.askConsent([a], "enable");
      if (!decisions || !decisions[a.id]) continue;
      await this.runOp(async () => {
        await setPluginConsent(a.id, true, this.versionName);
        return [];
      });
    }
  }

  openVerify(ids?: string[]) {
    if (this.locked) return;
    this.verifyRequest = { ids };
  }

  onVerifyFinished = async (didChange: boolean, warnings: AddonWarning[]) => {
    this.verifyRequest = null;
    if (didChange) await this.changed(warnings);
  };

  // --- operations ----------------------------------------------------------------------------------------------------

  /** One write: the warnings it returns are shown, an error is localized; the state is read again. */
  async runOp(action: () => Promise<AddonWarning[]>) {
    if (this.opBusy) return;
    this.opBusy = true;
    this.opError = "";
    this.orderError = "";
    let warnings: AddonWarning[] = [];
    try {
      warnings = await action();
    } catch (e) {
      console.error("addons:", e);
      this.opError = errorText(e);
    } finally {
      this.opBusy = false;
    }
    await this.changed(warnings);
  }

  askConsent(addons: InstalledView[], mode: ConsentMode): Promise<Record<string, boolean> | null> {
    return new Promise((resolve) => {
      this.consentResolve = resolve;
      this.consentRequest = { addons, mode };
    });
  }

  onConsent = (decisions: Record<string, boolean> | null) => {
    this.consentRequest = null;
    const resolve = this.consentResolve;
    this.consentResolve = null;
    resolve?.(decisions);
  };

  /**
   * Before the first appdata\addons.ltx (decision 58/6): until now the engine loaded every folder and its plugin
   * unchecked; the list names them all, and a local plugin then loads only with the consent of the player. One dialog
   * for all of them. false — the player cancelled the operation.
   */
  consentGate = async (): Promise<boolean> => {
    const state = this.overview;
    if (!state || state.listIsList) return true;
    const candidates = consentCandidates(state);
    if (candidates.length === 0) return true;
    const decisions = await this.askConsent(candidates, "firstList");
    if (!decisions) return false;
    for (const a of candidates.filter((c) => decisions[c.id])) {
      try {
        await setPluginConsent(a.id, true, this.versionName);
      } catch (e) {
        this.opError = errorText(e);
        return false;
      }
    }
    return true;
  };

  /** `revert` puts the control back to `a.enabled` when the change is cancelled. */
  async toggleEnabled(a: InstalledView, enabled: boolean, revert: () => void) {
    if (this.locked || !(await this.consentGate())) {
      revert();
      return;
    }
    let agree = false;
    if (enabled && a.trust === "local" && a.plugin?.sha256 && !a.plugin.consentOk && this.overview?.listIsList) {
      const decisions = await this.askConsent([a], "enable");
      if (!decisions) {
        revert();
        return;
      }
      agree = !!decisions[a.id];
    }
    await this.runOp(async () => {
      if (agree) await setPluginConsent(a.id, true, this.versionName);
      return setAddonEnabled(a.id, enabled, this.versionName);
    });
  }

  async allowPlugin(a: InstalledView) {
    if (this.locked || !(await this.consentGate())) return;
    const decisions = await this.askConsent([a], "enable");
    if (!decisions || !decisions[a.id]) return;
    await this.runOp(async () => {
      await setPluginConsent(a.id, true, this.versionName);
      return [];
    });
  }

  async disable(a: InstalledView) {
    if (this.locked || !(await this.consentGate())) return;
    await this.runOp(() => setAddonEnabled(a.id, false, this.versionName));
  }

  async revokePlugin(a: InstalledView) {
    if (this.locked) return;
    await this.runOp(async () => {
      await setPluginConsent(a.id, false, this.versionName);
      return [];
    });
  }

  /** §8.5: an addon placed above what it needs "jumps back" with a hint; the backend checks it again. */
  async applyOrder(order: string[] | null) {
    if (this.locked) return;
    this.orderError = "";
    if (order) {
      const problem = orderProblem(order, this.installed);
      if (problem) {
        this.orderError =
          "dep" in problem
            ? t("app.addons.order.afterDependency", { id: problem.id, dep: problem.dep })
            : t("app.addons.order.belowOfficial", { id: problem.id });
        return;
      }
    }
    if (!(await this.consentGate())) return;
    await this.runOp(async () => {
      await setAddonOrder(order, this.versionName);
      return [];
    });
  }

  move(id: string, delta: number) {
    const order = [...this.listedIds];
    const from = order.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= order.length) return;
    [order[from], order[to]] = [order[to], order[from]];
    this.applyOrder(order);
  }

  /** Drag and drop of the load order: `from` dropped on the row of `to`. */
  dropOrder(from: string, to: string) {
    if (!from || !to || from === to) return;
    const listed = this.listedIds;
    const order = listed.filter((id) => id !== from);
    const at = order.indexOf(to);
    order.splice(listed.indexOf(from) < listed.indexOf(to) ? at + 1 : at, 0, from);
    this.applyOrder(order);
  }

  openInstall(request: InstallRequest) {
    if (this.locked) return;
    this.installRequest = request;
  }

  openRemove(a: InstalledView) {
    if (!this.locked) this.removeTarget = a;
  }

  onInstallFinished = async (didChange: boolean, warnings: AddonWarning[]) => {
    this.installRequest = null;
    if (didChange) await this.changed(warnings);
  };

  onRemoveFinished = async (didChange: boolean, warnings: AddonWarning[]) => {
    this.removeTarget = null;
    if (didChange) await this.changed(warnings);
  };

  async toggleBeta(value: boolean) {
    try {
      await setAddonOptions({ showBeta: value });
      await this.load(this.versionName, false);
    } catch (e) {
      this.opError = errorText(e);
    }
  }

  errorText(e: unknown): string {
    return errorText(e);
  }
}
