// A dev mock of the addon commands (src-tauri/src/handlers/addons.rs) to look at the view "Addons" without a catalog
// and without a game: `VITE_ADDONS_MOCK=1 npm run tauri dev` (PowerShell: `$env:VITE_ADDONS_MOCK=1; npm run tauri dev`).
// Loaded only by lib/addons.ts under `import.meta.env.DEV`, so a release build drops it. The state lives in memory:
// install / update / remove / order / enable / consent change it as the backend would (roughly), errors included.
// K7: an install from a file / folder (a path with "plugin" has a plugin, "night_sky" is in the catalog), "Verify
// files" (vector_weapons is damaged until reinstalled), the conflicts of files (gw_merge "found" — `predict` works),
// images (an SVG drawn per id; screenshot 3 is "not available").
// K10: a third-party source "fan-catalog" lists night_sky too; a source added by any name gets an id of it.
import type {
  AddonDetails,
  AddonWarning,
  AddonsOverview,
  AddonsWarning,
  AvailableView,
  ConflictsView,
  InstallPlan,
  InstallReport,
  InstalledView,
  LocalKind,
  SourceView,
  LocalPlan,
  PredictedConflict,
  ProgressEvent,
  VerifyReport,
  VersionView,
} from "./addons";

const handlers = new Set<(e: ProgressEvent) => void>();

export function mockListen(handler: (e: ProgressEvent) => void): () => void {
  handlers.add(handler);
  return () => handlers.delete(handler);
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function version(v: string, over: Partial<VersionView> = {}): VersionView {
  return {
    v,
    date: "2026-10-30",
    pre: false,
    api: "0.1.0",
    pluginApi: "",
    compat: "compatible",
    games: "Global-War-Dev",
    breaksSaves: false,
    size: 120 * 1024 * 1024,
    downloadSize: 64 * 1024 * 1024,
    caps: [],
    depends: "",
    conflicts: "",
    notes: "",
    yanked: false,
    revoked: false,
    ...over,
  };
}

function available(id: string, name: string, over: Partial<AvailableView> = {}): AvailableView {
  return {
    id,
    source: "global-war-addons",
    sourceName: "Официальный каталог GlobalWar",
    official: true,
    installedHere: false,
    name,
    summary: `${name}: a short line of the catalog`,
    typeName: "content",
    status: "listed",
    tags: ["weapons"],
    authors: ["Tester"],
    maintainers: ["tester"],
    license: "CC-BY-NC-4.0",
    repo: `Global-War-Addons/${id}`,
    icon: null,
    rev: "0123456789abcdef0123456789abcdef01234567",
    downloads: 120,
    stars: 7,
    versions: [version("1.0.0")],
    recommended: "1.0.0",
    installedVersion: null,
    ...over,
  };
}

function installed(id: string, name: string, over: Partial<InstalledView> = {}): InstalledView {
  return {
    id,
    name,
    version: "1.0.0",
    typeName: "content",
    enabled: true,
    listed: true,
    trust: "index",
    source: "index",
    catalog: "global-war-addons",
    pinned: false,
    compat: "compatible",
    games: "Global-War-Dev",
    update: null,
    catalogStatus: null,
    dir: `C:\\Games\\GW\\addons\\${id}`,
    linked: false,
    error: null,
    plugin: null,
    before: [],
    required: false,
    icon: null,
    rev: "0123456789abcdef0123456789abcdef01234567",
    reportState: null,
    reportReason: null,
    sourceState: null,
    ...over,
  };
}

const state: AddonsOverview = {
  engineApi: "0.1.0",
  engineApiSource: "engineState",
  firstParty: ["gw_release", "gw_npc", "gw_eoc"],
  catalog: {
    sourceId: "global-war-addons",
    official: true,
    name: "Официальный каталог GlobalWar",
    url: "https://raw.githubusercontent.com/Global-War-Addons/index/HEAD/index.json",
    generatedAt: "2026-11-05T10:00:00Z",
    stale: false,
    fetchedAt: "2026-11-05T10:05:00Z",
  },
  catalogError: null,
  catalogs: [],
  sources: [],
  brokenSources: [{ index: 0, raw: '{"id":5,"url":"https://example.org/index.json"}', error: "invalid type: integer `5`, expected a string" }],
  listExists: false,
  listIsList: false,
  listDamaged: false,
  listError: null,
  catalogOverride: null,
  gameTooOld: null,
  showBeta: false,
  installed: [
    installed("gw_release", "gw_release", { trust: "first_party", source: "game", catalog: null, typeName: "library", required: true }),
    installed("gw_npc", "gw_npc", { trust: "first_party", source: "game", catalog: null, typeName: "library" }),
    installed("weapon_lib", "Weapon library", { typeName: "library", update: "1.2.0", icon: "icon.webp" }),
    installed("vector_weapons", "Оружейный пак Вектор", { before: ["weapon_lib"], icon: "icon.webp" }),
    installed("my_textures", "My textures", { trust: "local", source: "zip", catalog: null, typeName: "graphics" }),
    installed("old_hud", "Old HUD", { typeName: "ui", compat: "needsAddonUpdate", reportState: "failed", reportReason: "built for Addons API 0.0.x, engine has 0.1.0" }),
    installed("bad_pack", "Bad pack", { catalogStatus: "revoked", enabled: false }),
    installed("dev_tool", "dev_tool", {
      trust: "local",
      source: null,
      catalog: null,
      typeName: "script",
      listed: false,
      dir: "D:\\dev\\dev_tool",
      linked: true,
      plugin: { library: "D:\\dev\\dev_tool\\bin\\windows\\x64\\dev_tool.dll", sha256: "ab".repeat(32), needsConsent: false, consentOk: false },
    }),
  ],
  available: [
    available("weapon_lib", "Weapon library", { typeName: "library", icon: "icon.webp", versions: [version("1.2.0"), version("1.0.0")], recommended: "1.2.0", installedVersion: "1.0.0" }),
    available("vector_weapons", "Оружейный пак Вектор", { icon: "icon.webp", stars: 42, downloads: 3100, installedVersion: "1.0.0", versions: [version("1.0.0", { depends: "weapon_lib >=1.0" })] }),
    available("night_sky", "Night sky", {
      icon: "icon.webp",
      typeName: "graphics",
      tags: ["weather"],
      stars: 15,
      versions: [version("2.1.0", { caps: ["fs_write"], breaksSaves: true })],
      recommended: "2.1.0",
    }),
    available("future_mod", "Future mod", { versions: [version("1.0.0", { api: "0.2.0", compat: "needsNewerGame" })], recommended: null }),
    available("ancient_mod", "Ancient mod", { versions: [version("0.9.0", { api: "0.0.5", compat: "needsAddonUpdate" })], recommended: null }),
    available("plain_texts", "Plain texts", { typeName: "localization", tags: ["texts"], versions: [version("1.0.0", { api: "", compat: "unknown" })] }),
    available("old_hud", "Old HUD", { typeName: "ui", versions: [version("1.0.0", { api: "0.0.5", compat: "needsAddonUpdate" })], recommended: null, installedVersion: "1.0.0" }),
    available("bad_pack", "Bad pack", { status: "revoked", recommended: null, installedVersion: "1.0.0" }),
    available("night_sky", "Night sky (fan build)", {
      source: "fan-catalog",
      sourceName: "Fan catalog",
      official: false,
      repo: "Fan-Org/night_sky",
      typeName: "graphics",
      versions: [version("2.2.0")],
      recommended: "2.2.0",
    }),
  ],
  revokedDisabled: [],
  gameRunning: false,
};

function source(id: string, name: string, over: Partial<SourceView> = {}): SourceView {
  return {
    id,
    name,
    url: `https://raw.githubusercontent.com/${id}/index/HEAD/index.json`,
    homepage: "",
    official: false,
    enabled: true,
    addedAt: "2026-11-06T09:00:00Z",
    loaded: true,
    addons: 1,
    generatedAt: "2026-11-06T08:00:00Z",
    fetchedAt: "2026-11-06T09:00:00Z",
    stale: false,
    error: null,
    protectedAt: "2026-11-06T08:00:00Z",
    ...over,
  };
}

state.sources = [
  source("global-war-addons", "Официальный каталог GlobalWar", { official: true, url: state.catalog!.url, addons: 8, addedAt: "" }),
  source("fan-catalog", "Fan catalog", { stale: true }),
  source("old-catalog", "Old catalog", { enabled: false, loaded: false, addons: 0, generatedAt: null, fetchedAt: null }),
];

/** The catalogs and the cards of the enabled sources (as the backend loads them). */
function syncSources() {
  const on = new Set(state.sources.filter((x) => x.enabled).map((x) => x.id));
  for (const x of state.sources) x.loaded = x.enabled;
  state.catalogs = state.sources
    .filter((x) => x.loaded)
    .map((x) => ({ sourceId: x.id, official: x.official, name: x.name, url: x.url, generatedAt: x.generatedAt ?? "", stale: x.stale, fetchedAt: x.fetchedAt }));
  hiddenCards = [...hiddenCards, ...state.available.filter((a) => !on.has(a.source))];
  state.available = [...state.available.filter((a) => on.has(a.source)), ...hiddenCards.filter((a) => on.has(a.source))];
  hiddenCards = hiddenCards.filter((a) => !on.has(a.source));
  for (const a of state.available) {
    a.installedHere = state.installed.some((i) => i.id === a.id && i.source === "index" && i.catalog === a.source);
  }
}
let hiddenCards: AvailableView[] = [];
syncSources();

function sourceOf(id: string): SourceView {
  return state.sources.find((x) => x.id === id) ?? fail("ADDONS_ERR_SOURCE_NOT_FOUND", id);
}

function fail(code: string, detail = ""): never {
  throw `${code}: ${detail}`;
}

function find(id: string): InstalledView {
  return state.installed.find((a) => a.id === id) ?? fail("ADDONS_ERR_NOT_INSTALLED", id);
}

/** The first write makes the list of every folder, enabled (as the backend's `materialize`). */
function materialize() {
  if (state.listIsList) return;
  state.listExists = true;
  state.listIsList = true;
  for (const a of state.installed) {
    a.listed = true;
    if (a.trust === "local" && a.plugin) a.plugin.needsConsent = true;
  }
}

function plan(id: string, wanted?: string): InstallPlan {
  const a = state.available.find((x) => x.id === id) ?? fail("ADDONS_ERR_NOT_IN_CATALOG", id);
  const v = wanted ?? a.recommended ?? fail("ADDONS_ERR_NO_COMPATIBLE_VERSION", `${id} (Addons API 0.1.0)`);
  const entry = a.versions.find((x) => x.v === v) ?? version(v);
  const have = state.installed.find((x) => x.id === id)?.version ?? null;
  const steps: InstallPlan["steps"] = [];
  const warnings: AddonWarning[] = [];
  if (entry.depends.includes("weapon_lib") && !state.installed.some((x) => x.id === "weapon_lib")) {
    steps.push({ ...step("weapon_lib", "1.2.0", null), dependency: true });
  }
  if (have !== v) steps.push({ ...step(id, v, have), caps: entry.caps, breaksSaves: entry.breaksSaves, pinned: !!wanted && !!have });
  if (entry.caps.length) warnings.push({ id: "app.addons.warnings.capabilities", addon: id, detail: entry.caps.join(", ") });
  if (entry.breaksSaves) warnings.push({ id: "app.addons.warnings.breaksSaves", addon: id, detail: v });
  if (entry.compat === "unknown") warnings.push({ id: "app.addons.warnings.compatUnknown", addon: id, detail: v });
  return {
    steps,
    warnings,
    downloadSize: steps.reduce((s, x) => s + x.downloadSize, 0),
    unpackedSize: steps.reduce((s, x) => s + x.unpackedSize, 0),
  };
}

function step(id: string, v: string, from: string | null): InstallPlan["steps"][number] {
  return {
    id,
    version: v,
    fromVersion: from,
    action: from === null ? "install" : from < v ? "update" : "downgrade",
    dependency: false,
    pinned: false,
    compat: "compatible",
    caps: [],
    breaksSaves: false,
    pre: false,
    downloadSize: 64 * 1024 * 1024,
    unpackedSize: 120 * 1024 * 1024,
    source: "global-war-addons",
    fingerprint: `${id}@${v}`,
  };
}

async function execute(id: string, wanted?: string, pin = false, source?: string): Promise<InstallReport> {
  if (state.gameTooOld) fail("ADDONS_ERR_GAME_TOO_OLD", state.gameTooOld);
  const p = plan(id, wanted);
  materialize();
  for (const s of p.steps) {
    for (const stage of ["download", "verify", "extract", "install"]) {
      const total = stage === "download" ? s.downloadSize : 1;
      for (let i = 1; i <= (stage === "download" ? 10 : 1); i++) {
        handlers.forEach((h) => h({ id: s.id, version: s.version, stage, file: `${s.id}-${s.version}.zip`, done: (total * i) / (stage === "download" ? 10 : 1), total }));
        await sleep(stage === "download" ? 150 : 200);
      }
    }
    const av = state.available.find((x) => x.id === s.id);
    const have = state.installed.find((x) => x.id === s.id);
    const catalog = (s.id === id && source) || have?.catalog || "global-war-addons";
    if (have) {
      have.version = s.version;
      have.update = null;
      have.pinned = pin;
      have.catalog = catalog;
    } else {
      state.installed.push(installed(s.id, av?.name ?? s.id, { typeName: av?.typeName ?? "content", version: s.version, catalog }));
    }
    for (const x of state.available.filter((x) => x.id === s.id)) x.installedVersion = s.version;
  }
  syncSources();
  return { done: p.steps.map((s) => ({ id: s.id, version: s.version, action: s.action })), warnings: p.warnings };
}

function details(id: string): AddonDetails {
  const a = state.available.find((x) => x.id === id) ?? fail("ADDONS_ERR_NOT_IN_CATALOG", id);
  const history = [...a.versions, version("0.9.0", { date: "2026-09-01" })].map((v) => ({ ...v, notes: v.notes || `- Changes of **${v.v}**\n- Fixes` }));
  return {
    id,
    sourceId: "global-war-addons",
    name: a.name,
    summary: a.summary,
    typeName: a.typeName,
    status: a.status,
    tags: a.tags,
    authors: a.authors,
    maintainers: a.maintainers,
    license: a.license,
    permission: null,
    links: { homepage: "https://example.org", source: "", donate: "" },
    repoUrl: `https://github.com/${a.repo}`,
    issuesUrl: `https://github.com/${a.repo}/issues`,
    icon: a.icon,
    screenshots: a.icon ? ["screenshots/1.png", "screenshots/2.png", "screenshots/3.png"] : [],
    rev: a.rev,
    description: `# ${a.name}\n\nОписание аддона на языке лаунчера, **markdown**. [Ссылка](https://example.org).\n\n![Скриншот](../screenshots/1.png)`,
    descriptionFile: "docs/description.md",
    descriptionError: null,
    versions: history,
    historyError: null,
    recommended: a.recommended,
    replaces:
      id === "plain_texts"
        ? null
        : id === "night_sky"
          ? { game: "v1.6.0", count: 0, texts: 0, files: [], truncated: false }
          : {
              game: "v1.6.0",
              count: 240,
              texts: 12,
              files: Array.from({ length: 200 }, (_, i) => `gamedata/configs/items/weapons/w_${String(i).padStart(3, "0")}.ltx`),
              truncated: true,
            },
    replacesVersion: id === "plain_texts" ? null : a.recommended,
  };
}

function warning(): AddonsWarning {
  const c = conflicts(false);
  const out: AddonsWarning = {
    failed: [],
    needsConsent: [],
    revoked: [],
    fileConflicts: c.byOrder,
    mergeFiles: c.mergeable,
    fileConflictsUnavailable: c.unavailableReason,
  };
  for (const a of state.installed) {
    if (a.catalogStatus) out.revoked.push(a.id);
    if (!a.enabled) continue;
    if (a.reportState === "failed" || a.error || a.compat === "needsNewerGame" || a.compat === "needsAddonUpdate") out.failed.push(a.id);
    if (a.plugin?.needsConsent && !a.plugin.consentOk && a.plugin.sha256) out.needsConsent.push(a.id);
  }
  return out;
}

// --- K7 -------------------------------------------------------------------------------------------------------------

/** Damaged until "Reinstall". */
const damaged = new Set(["vector_weapons"]);
let mergeTool: string | null = "C:\\Games\\GW\\bin\\x64\\gw_merge.exe";

function localId(path: string): string {
  const name = path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "addon";
  return name.replace(/\.zip$/i, "").toLowerCase().replace(/[^a-z0-9_]/g, "_") || "addon";
}

function planLocal(kind: LocalKind, path: string): LocalPlan {
  if (state.gameTooOld) fail("ADDONS_ERR_GAME_TOO_OLD", state.gameTooOld);
  if (kind === "zip" && !/\.zip$/i.test(path)) fail("ADDONS_ERR_PACKAGE", `${path}: not a zip archive`);
  const id = localId(path);
  if (state.firstParty.includes(id)) fail("ADDONS_ERR_FIRST_PARTY", id);
  const have = state.installed.find((a) => a.id === id);
  if (have && !["index", "zip", "local"].includes(have.source ?? "") && kind !== "link") fail("ADDONS_ERR_LOCAL_EXISTS", `${id}: ${have.dir}`);
  const inCatalog = state.available.find((a) => a.id === id);
  const hasPlugin = /plugin/i.test(path);
  const warnings: AddonWarning[] = [];
  const replaces = have && kind !== "link" ? { version: have.version, source: have.source ?? "", catalog: have.catalog } : null;
  if (hasPlugin) warnings.push({ id: "app.addons.warnings.localPlugin", addon: id, detail: id });
  if (inCatalog?.recommended) warnings.push({ id: "app.addons.warnings.inCatalog", addon: id, detail: inCatalog.recommended });
  if (replaces) warnings.push({ id: "app.addons.warnings.replacesInstall", addon: id, detail: `${replaces.source} ${replaces.version ?? ""}` });
  if (/weapons/i.test(path)) warnings.push({ id: "app.addons.warnings.missingDependencies", addon: id, detail: "weapon_lib_xl" });
  return {
    kind: kind === "folder" && /[\\/]addons[\\/][^\\/]+[\\/]?$/i.test(path) ? "link" : kind,
    path,
    id,
    version: "0.3.1",
    typeName: inCatalog?.typeName ?? "content",
    root: kind === "zip" ? `${id}-main/` : "",
    files: 128,
    unpackedSize: 48 * 1024 * 1024,
    compat: /old/i.test(path) ? "unknown" : "compatible",
    hasPlugin,
    replaces,
    catalogVersion: inCatalog?.recommended ?? null,
    warnings,
  };
}

async function installLocal(kind: LocalKind, path: string, replace: boolean): Promise<InstallReport> {
  const plan = planLocal(kind, path);
  if (plan.replaces && !replace) fail("ADDONS_ERR_LOCAL_EXISTS", `${plan.id}: installed (${plan.replaces.source} ${plan.replaces.version ?? ""})`);
  materialize();
  for (const stage of plan.kind === "link" ? ["install"] : ["extract", "install"]) {
    for (let i = 0; i <= 4; i++) {
      handlers.forEach((h) => h({ id: plan.id, version: plan.version, stage, file: "", done: i, total: 4 }));
      await sleep(150);
    }
  }
  const dir = plan.kind === "link" ? path : `C:\\Games\\GW\\addons\\${plan.id}`;
  const source = plan.kind === "link" ? null : plan.kind === "zip" ? "zip" : "local";
  const plugin = plan.hasPlugin ? { library: `${dir}\\bin\\windows\\x64\\${plan.id}.dll`, sha256: "cd".repeat(32), needsConsent: true, consentOk: false } : null;
  state.installed = state.installed.filter((a) => a.id !== plan.id);
  state.installed.push(installed(plan.id, plan.id, { trust: "local", source, catalog: null, dir, linked: plan.kind === "link" && !path.toLowerCase().includes("addons"), version: plan.version, typeName: plan.typeName, plugin }));
  const warnings = plan.warnings.filter((w) => w.id === "app.addons.warnings.missingDependencies");
  if (plugin) warnings.push({ id: "app.addons.warnings.pluginNeedsConsent", addon: plan.id, detail: plugin.sha256 });
  const action = plan.replaces ? "reinstall" : "install";
  return { done: [{ id: plan.id, version: plan.version, action }], warnings };
}

function verify(ids?: string[]): VerifyReport[] {
  const targets = state.installed.filter((a) => (ids ? ids.includes(a.id) : ["index", "zip", "local"].includes(a.source ?? "")));
  return targets.map((a) => {
    const bad = damaged.has(a.id);
    const quick = a.source === "zip" || a.id === "weapon_lib";
    return {
      id: a.id,
      version: a.version,
      source: a.source,
      mode: ["index", "zip", "local"].includes(a.source ?? "") ? (quick ? "quick" : "full") : "none",
      archiveMissing: a.id === "weapon_lib",
      archiveDamaged: a.source === "zip",
      checked: 214,
      missing: bad ? ["gamedata/configs/items/weapons/w_vector.ltx", "gamedata/textures/wpn/wpn_vector.dds"] : [],
      modified: bad ? Array.from({ length: 14 }, (_, i) => `gamedata/meshes/wpn/vector_${i}.ogf`) : [],
      extra: a.source === "zip" ? ["gamedata/configs/my_notes.txt"] : [],
      delta: a.source === "index" ? { written: a.id === "vector_weapons", removed: false, skipped: false, warnings: [] } : null,
      canReinstall: bad && a.source === "index",
    } satisfies VerifyReport;
  });
}

function conflictFile(file: string, addons: string[], over: Partial<PredictedConflict> = {}): PredictedConflict {
  const kind = file.endsWith(".ltx") ? "ltx" : file.endsWith(".xml") ? "xml" : file.endsWith(".script") ? "script" : "other";
  return {
    file,
    winner: addons[addons.length - 1],
    winnerLayer: "",
    addons,
    layers: [],
    resolvedBy: "order",
    note: "",
    playerWinner: null,
    kind,
    mergeable: kind !== "other",
    merge: null,
    ...over,
  };
}

function conflicts(predict: boolean): ConflictsView {
  const enabled = new Set(state.installed.filter((a) => a.enabled).map((a) => a.id));
  const files = [
    conflictFile("configs\\items\\weapons\\w_ak74.ltx", ["weapon_lib", "vector_weapons"]),
    conflictFile("configs\\ui\\ui_mm_main.xml", ["old_hud", "vector_weapons"]),
    conflictFile("scripts\\gw_trade.script", ["weapon_lib", "vector_weapons"], { resolvedBy: "load_after" }),
    conflictFile("textures\\wpn\\wpn_ak74.dds", ["weapon_lib", "vector_weapons"]),
    conflictFile("meshes\\wpn\\wpn_ak74.ogf", ["vector_weapons", "weapon_lib"], { resolvedBy: "player", playerWinner: "weapon_lib" }),
    conflictFile("sounds\\weapons\\ak74_shot.ogg", ["weapon_lib", "old_hud", "vector_weapons"]),
  ].filter((f) => f.addons.every((a) => enabled.has(a)));
  const tool = !!mergeTool;
  // No gw_merge: no plan, nothing decided (the launcher has no ports of the rules)
  if (!tool) {
    return {
      files: [],
      total: 0,
      byOrder: 0,
      mergeable: 0,
      mergeTool,
      predicted: false,
      unresolvedAtoms: 0,
      unavailable: true,
      unavailableReason: "noTool",
      unavailableDetail: "",
    };
  }
  for (const f of files.filter((f) => f.mergeable)) {
    if (!predict) {
      f.merge = { status: f.kind === "script" ? "noBase" : "engine", mergeStatus: "", atomsMerged: 0, unresolved: 0, conflicts: [], rebaseConflicts: [], error: "" };
    } else if (f.kind === "ltx") {
      f.merge = {
        status: "predicted",
        mergeStatus: "merged",
        atomsMerged: 41,
        unresolved: 1,
        conflicts: [
          { atom: "[wpn_ak74]hit_power", addons: f.addons, winner: f.addons[f.addons.length - 1], resolvedBy: "order", lost: [f.addons[0]], baseLine: 112, patchStale: false, playerWinner: null, unresolved: true },
          { atom: "[wpn_ak74]rpm", addons: f.addons, winner: f.addons[0], resolvedBy: "pair", lost: [f.addons[1]], baseLine: 0, patchStale: false, playerWinner: null, unresolved: false },
        ],
        rebaseConflicts: [
          { atom: "[wpn_ak74]cost", addon: f.addons[0], reason: "both_changed", note: "", winner: f.addons[0], resolvedBy: "rebase", playerWinner: null, unresolved: true, choosable: true, addonChoosable: true },
        ],
        error: "",
      };
    } else if (f.kind === "xml") {
      f.merge = { status: "predicted", mergeStatus: "fallback", atomsMerged: 0, unresolved: 0, conflicts: [], rebaseConflicts: [], error: "xml: not well-formed at line 12" };
    } else {
      f.merge = { status: "noBase", mergeStatus: "", atomsMerged: 0, unresolved: 0, conflicts: [], rebaseConflicts: [], error: "" };
    }
  }
  return {
    files,
    total: files.length,
    byOrder: files.filter((f) => !f.mergeable && f.resolvedBy === "order").length,
    mergeable: files.filter((f) => f.mergeable).length,
    mergeTool,
    predicted: predict,
    unresolvedAtoms: files.reduce((n, f) => n + (f.merge?.status === "predicted" ? f.merge.unresolved : 0), 0),
    unavailable: false,
    unavailableReason: "",
    unavailableDetail: "",
  };
}

/** A small SVG with the first letter of the id (the backend gives PNG / JPEG / WebP / GIF; a mock only). */
function media(id: string, path: string): string | null {
  if (path.includes("3.png")) return null;
  const hue = [...id].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 0);
  const shot = path.startsWith("screenshots/");
  const [w, h] = shot ? [320, 180] : [64, 64];
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="100%" height="100%" fill="hsl(${hue},60%,40%)"/>` +
    `<text x="50%" y="58%" font-size="${shot ? 28 : 36}" text-anchor="middle" fill="white" font-family="sans-serif">${shot ? path : id.slice(0, 1).toUpperCase()}</text></svg>`;
  return `data:image/svg+xml;base64,${btoa(svg)}`;
}

const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));

export async function mockInvoke<T>(cmd: string, args: Record<string, any> = {}): Promise<T> {
  await sleep(150);
  const result = (() => {
    switch (cmd) {
      case "addons_get_state":
        return state;
      case "addons_get_details":
        return details(args.id);
      case "addons_get_warning":
        return warning();
      case "addons_plan_install":
        if (state.gameTooOld) fail("ADDONS_ERR_GAME_TOO_OLD", state.gameTooOld);
        return plan(args.id, args.version);
      case "addons_install":
        return execute(args.id, args.version, false, args.source);
      case "addons_update":
        return execute(args.id);
      case "addons_rollback":
        return execute(args.id, args.version, true);
      case "addons_remove": {
        const a = find(args.id);
        if (a.trust === "first_party") fail("ADDONS_ERR_FIRST_PARTY", a.id);
        const dependents = state.installed.filter((x) => x.enabled && x.before.includes(a.id)).map((x) => x.id);
        if (dependents.length && !args.disableDependents) fail("ADDONS_ERR_HAS_DEPENDENTS", dependents.join(", "));
        materialize();
        const warnings: AddonWarning[] = dependents.map((d) => ({ id: "app.addons.warnings.dependentDisabled", addon: d, detail: a.id }));
        state.installed.filter((x) => dependents.includes(x.id)).forEach((x) => (x.enabled = false));
        if (a.source === "index" || a.source === "zip") {
          state.installed = state.installed.filter((x) => x.id !== a.id);
        } else {
          a.listed = false;
          a.enabled = false;
          warnings.push({ id: "app.addons.warnings.folderKept", addon: a.id, detail: a.dir });
        }
        const av = state.available.find((x) => x.id === a.id);
        if (av && !state.installed.some((x) => x.id === a.id)) av.installedVersion = null;
        return warnings;
      }
      case "addons_set_enabled": {
        const a = find(args.id);
        if (!args.enabled && a.required) fail("ADDONS_ERR_REQUIRED", a.id);
        materialize();
        a.enabled = args.enabled;
        a.listed = true;
        const warnings: AddonWarning[] = [];
        if (a.plugin && a.trust === "local") a.plugin.needsConsent = true;
        if (args.enabled && a.plugin?.needsConsent && !a.plugin.consentOk) warnings.push({ id: "app.addons.warnings.pluginNeedsConsent", addon: a.id, detail: a.plugin.sha256 ?? "" });
        return warnings;
      }
      case "addons_set_order": {
        materialize();
        const order: string[] | undefined = args.order;
        if (order) {
          state.installed.sort((x, y) => order.indexOf(x.id) - order.indexOf(y.id));
        }
        return state.installed.map((a) => a.id);
      }
      case "addons_plugin_consent": {
        const a = find(args.id);
        if (!a.plugin?.sha256) fail("ADDONS_ERR_NO_PLUGIN", a.id);
        materialize();
        a.plugin.needsConsent = a.trust === "local";
        a.plugin.consentOk = !!args.agree;
        return args.agree ? a.plugin.sha256 : null;
      }
      case "addons_set_options":
        if (args.showBeta !== undefined) state.showBeta = !!args.showBeta;
        if (args.gwMergePath !== undefined) mergeTool = args.gwMergePath || "C:\\Games\\GW\\bin\\x64\\gw_merge.exe";
        return null;
      case "addons_plan_local":
        return planLocal(args.kind, args.path);
      case "addons_install_local":
        return installLocal(args.kind, args.path, !!args.replace);
      case "addons_verify":
        return verify(args.ids);
      case "addons_reinstall": {
        const a = find(args.id);
        return execute(a.id, a.version ?? undefined, a.pinned).then((r) => {
          damaged.delete(a.id);
          return { ...r, done: r.done.length ? r.done : [{ id: a.id, version: a.version ?? "", action: "reinstall" as const }] };
        });
      }
      case "addons_get_conflicts":
        return conflicts(!!args.predict);
      case "addons_get_media":
        return (args.items as { id: string; path: string }[]).map((i) => media(i.id, i.path));
      case "addons_check_source": {
        const input = String(args.input ?? "").trim();
        if (!input || input.startsWith("http://")) fail("ADDONS_ERR_SOURCE_INPUT", input);
        const id = input.replace(/^https:\/\/(github\.com\/)?/, "").split("/")[0].toLowerCase().replace(/[^a-z0-9-]/g, "-");
        if (id === "global-war-addons") fail("ADDONS_ERR_SOURCE_RESERVED", id);
        if (state.sources.some((x) => x.id === id)) fail("ADDONS_ERR_SOURCE_EXISTS", id);
        return {
          id,
          name: id === "empty-org" ? "" : `Catalog of ${input}`,
          url: input.startsWith("https://") ? input : `https://raw.githubusercontent.com/${input}/index/HEAD/index.json`,
          homepage: "",
          addons: id === "empty-org" ? 0 : 3,
          generatedAt: "2026-11-06T08:00:00Z",
          checkedAt: new Date().toISOString().replace(/\.\d+Z$/, "Z"),
          warnings: id === "empty-org" ? [{ code: "empty", detail: "" }, { code: "noName", detail: "" }] : [{ code: "hidden", detail: "gw_fake" }],
        };
      }
      case "addons_add_source": {
        const id = String(args.id ?? "");
        if (state.sources.some((x) => x.id === id)) fail("ADDONS_ERR_SOURCE_EXISTS", id);
        const added = source(id, "", { addons: 0, url: String(args.url ?? "") });
        state.sources.push(added);
        syncSources();
        return added;
      }
      case "addons_remove_broken_source": {
        state.brokenSources = state.brokenSources.filter((x) => x.index !== args.index).map((x, index) => ({ ...x, index }));
        return null;
      }
      case "addons_remove_source": {
        if (args.id === "global-war-addons") fail("ADDONS_ERR_SOURCE_OFFICIAL", args.id);
        sourceOf(args.id);
        state.sources = state.sources.filter((x) => x.id !== args.id);
        syncSources();
        return null;
      }
      case "addons_set_source_enabled": {
        if (args.id === "global-war-addons") fail("ADDONS_ERR_SOURCE_OFFICIAL", args.id);
        sourceOf(args.id).enabled = !!args.enabled;
        syncSources();
        return null;
      }
      case "addons_set_source_order": {
        const ids: string[] = args.ids ?? [];
        const [official, ...rest] = state.sources;
        rest.sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id));
        state.sources = [official, ...rest];
        syncSources();
        return null;
      }
      case "addons_refresh_source": {
        const x = sourceOf(args.id);
        x.stale = false;
        x.fetchedAt = new Date().toISOString();
        return x;
      }
      case "addons_reset_source_protection": {
        const x = sourceOf(args.id);
        const had = !!x.protectedAt;
        x.protectedAt = null;
        return had;
      }
      case "addons_check_updates": {
        const ids = state.installed.filter((a) => a.update).map((a) => a.id);
        return { count: ids.length, ids };
      }
      default:
        return fail("ADDONS_ERR_IO", `mock: ${cmd}`);
    }
  })();
  return clone(await result) as T;
}
