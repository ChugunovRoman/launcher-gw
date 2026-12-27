// The addon commands of the dev mock (vite --mode mock only). Shaped like lib/addonsMock.ts (the VITE_ADDONS_MOCK mock),
// with the demo catalog of the redesign: Russian names, update / consent / revoked / incompatible cases, 2 sources.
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
  LocalPlan,
  PredictedConflict,
  SourceView,
  VerifyReport,
  VersionView,
} from "../lib/addons";
import { emitSync } from "./event";
import { isEmpty, isOffline, withProblems } from "./scenario";

const MB = 1024 * 1024;
const OFFICIAL = "global-war-addons";
const OFFICIAL_NAME = "Официальный каталог Global War";
const FAN = "zone-fans";
const GAME_ROOT = "D:\\Games\\GlobalWar\\Global War Dev";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function fail(code: string, detail = ""): never {
  throw `${code}: ${detail}`;
}

function ver(v: string, over: Partial<VersionView> = {}): VersionView {
  return {
    v,
    date: "2025-11-04",
    pre: false,
    api: "0.1.0",
    pluginApi: "",
    compat: "compatible",
    games: "Global-War-Dev",
    breaksSaves: false,
    size: 180 * MB,
    downloadSize: 96 * MB,
    caps: [],
    depends: "",
    conflicts: "",
    notes: "",
    yanked: false,
    revoked: false,
    ...over,
  };
}

function card(id: string, name: string, summary: string, over: Partial<AvailableView> = {}): AvailableView {
  return {
    id,
    source: OFFICIAL,
    sourceName: OFFICIAL_NAME,
    official: true,
    installedHere: false,
    name,
    summary,
    typeName: "content",
    status: "listed",
    tags: [],
    authors: ["GW Team"],
    maintainers: ["gw-team"],
    license: "CC-BY-NC-4.0",
    repo: `Global-War-Addons/${id}`,
    icon: "icon.webp",
    rev: "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
    downloads: 1200,
    stars: 40,
    versions: [ver("1.0.0")],
    recommended: "1.0.0",
    installedVersion: null,
    cover: "screenshots/1.webp",
    ...over,
  };
}

function inst(id: string, name: string, over: Partial<InstalledView> = {}): InstalledView {
  return {
    id,
    name,
    version: "1.0.0",
    typeName: "content",
    enabled: true,
    listed: true,
    trust: "index",
    source: "index",
    catalog: OFFICIAL,
    pinned: false,
    compat: "compatible",
    games: "Global-War-Dev",
    update: null,
    catalogStatus: null,
    dir: `${GAME_ROOT}\\addons\\${id}`,
    linked: false,
    error: null,
    plugin: null,
    before: [],
    required: false,
    icon: "icon.webp",
    rev: "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
    reportState: "loaded",
    reportReason: null,
    sourceState: null,
    cover: "screenshots/1.webp",
    ...over,
  };
}

function source(id: string, name: string, over: Partial<SourceView> = {}): SourceView {
  return {
    id,
    name,
    url: `https://raw.githubusercontent.com/${id}/index/HEAD/index.json`,
    homepage: "",
    official: false,
    enabled: true,
    addedAt: "2025-10-01T09:00:00Z",
    loaded: true,
    addons: 0,
    generatedAt: "2025-11-05T08:00:00Z",
    fetchedAt: "2025-11-06T09:00:00Z",
    stale: false,
    error: null,
    protectedAt: "2025-11-05T08:00:00Z",
    ...over,
  };
}

const problems = withProblems;

const available: AvailableView[] = [
  card("gwd_companion_extended", "Компаньоны+", "Расширенные команды, снаряжение и прокачка напарников", {
    typeName: "script",
    tags: ["gameplay", "companions"],
    stars: 214,
    downloads: 8420,
    versions: [ver("1.3.0", { date: "2025-11-12" }), ver("1.2.0", { date: "2025-10-20" })],
    recommended: "1.3.0",
    installedVersion: "1.2.0",
  }),
  card("gwd_base_building", "Базовое строительство", "Стройте свою базу: стены, верстаки, генераторы и охрана", {
    tags: ["gameplay", "base"],
    stars: 187,
    downloads: 6110,
    versions: [ver("0.9.1", { date: "2025-10-30", caps: ["fs_write"] })],
    recommended: "0.9.1",
    installedVersion: "0.9.1",
  }),
  card("gwd_quests", "Квесты Зоны", "Более 40 новых заданий с озвучкой и уникальными наградами", {
    tags: ["quests", "story"],
    stars: 302,
    downloads: 12750,
    versions: [ver("2.1.0", { date: "2025-11-14", breaksSaves: true }), ver("2.0.0", { date: "2025-09-15" })],
    recommended: "2.1.0",
    installedVersion: "2.0.0",
  }),
  card("sky_hd", "Атмосферное небо HD", "Текстуры неба в 4K и новые погодные циклы", {
    typeName: "graphics",
    tags: ["graphics", "weather"],
    stars: 156,
    downloads: 9800,
    versions: [ver("3.2.0", { size: 1.4 * 1024 * MB, downloadSize: 980 * MB, games: "0.5*-Beta, Global-War-Dev >= 0.5.5-patch3" })],
    recommended: "3.2.0",
    installedVersion: "3.2.0",
  }),
  card("radio_ru", "Русская озвучка радио", "Переозвученные переговоры по рации и эфир сталкерского радио", {
    typeName: "sound",
    tags: ["sound", "localization"],
    stars: 98,
    downloads: 4300,
    versions: [ver("1.4.2")],
    recommended: "1.4.2",
    installedVersion: "1.4.2",
  }),
  card("hud_minimal", "Минималистичный HUD", "Чистый интерфейс с плагином динамической прозрачности", {
    typeName: "ui",
    tags: ["ui", "hud"],
    stars: 77,
    downloads: 2900,
    versions: [ver("0.6.0", { pluginApi: "1.0", caps: ["ffi"] })],
    recommended: "0.6.0",
  }),
  card("anomalies_2", "Аномалии 2.0", "Новые аномалии и артефакты (снят с публикации автором)", {
    tags: ["gameplay", "anomalies"],
    status: "revoked",
    stars: 64,
    downloads: 3100,
    versions: [ver("2.0.3", { revoked: true })],
    recommended: null,
    installedVersion: withProblems ? "2.0.3" : null,
  }),
  card("arsenal_zone", "Арсенал Зоны", "120 новых стволов с реалистичной анимацией и звуком", {
    typeName: "content",
    tags: ["weapons"],
    stars: 341,
    downloads: 15200,
    versions: [ver("4.0.1", { size: 2.1 * 1024 * MB, downloadSize: 1.3 * 1024 * MB })],
    recommended: "4.0.1",
  }),
  card("dynamic_weather", "Динамическая погода", "Выбросы, туманы и грозы с влиянием на A-Life", {
    typeName: "script",
    tags: ["weather", "gameplay"],
    stars: 129,
    downloads: 5100,
    versions: [ver("1.0.0", { api: "0.2.0", compat: "needsNewerGame" })],
    recommended: null,
  }),
  card("mutants_plus", "Мутанты: новые виды", "Бюрер-альбинос, болотный контролёр и ещё 9 видов", {
    tags: ["mutants", "gameplay"],
    stars: 118,
    downloads: 4700,
    versions: [ver("1.1.0", { breaksSaves: true })],
    recommended: "1.1.0",
  }),
  card("zone_economy", "Экономика Зоны", "Ребаланс цен, торговцев и наград за задания", {
    typeName: "config",
    tags: ["economy", "balance"],
    stars: 45,
    downloads: 1900,
    versions: [ver("0.8.0", { api: "", compat: "unknown" })],
    recommended: "0.8.0",
  }),
  card("nv_gen3", "ПНВ нового поколения", "Шейдеры ночного видения трёх поколений (бета)", {
    typeName: "graphics",
    tags: ["graphics", "shaders"],
    stars: 52,
    downloads: 870,
    versions: [ver("0.3.0-beta.2", { pre: true })],
    recommended: null,
  }),
  // `[addon] game`: made for another release (hidden unless "Show incompatible") and none named (shown, install off)
  card("alpha_weapons", "Оружие альфы", "Пак оружия, сделанный под релиз 0.4 Alpha", {
    tags: ["weapons"],
    stars: 33,
    downloads: 1500,
    versions: [ver("1.2.0", { compat: "otherGame", games: "0.4-Alpha, 0.4.1-Alpha" })],
    recommended: null,
  }),
  card("old_textures", "Старые текстуры", "Пак текстур без указанного релиза игры", {
    typeName: "graphics",
    tags: ["graphics"],
    stars: 21,
    downloads: 760,
    versions: [ver("2.0.0", { compat: "noGame", games: "" })],
    recommended: null,
  }),
  card("night_sky", "Звёздное ночное небо", "Фанатская сборка ночного неба", {
    source: FAN,
    sourceName: "Каталог фанатов Зоны",
    official: false,
    repo: "zone-fans/night_sky",
    typeName: "graphics",
    tags: ["graphics"],
    stars: 12,
    downloads: 240,
    versions: [ver("2.2.0")],
    recommended: "2.2.0",
  }),
];

const installed: InstalledView[] = isEmpty
  ? []
  : [
      inst("gw_release", "Global War", { trust: "first_party", source: "game", catalog: null, typeName: "library", required: true, version: "0.5.5", icon: null }),
      inst("gw_npc", "GW NPC", { trust: "first_party", source: "game", catalog: null, typeName: "library", version: "0.5.5", icon: null }),
      inst("gwd_companion_extended", "Компаньоны+", { typeName: "script", version: "1.2.0", update: problems ? "1.3.0" : null }),
      inst("gwd_base_building", "Базовое строительство", { version: "0.9.1", before: ["gwd_companion_extended"] }),
      inst("gwd_quests", "Квесты Зоны", { version: "2.0.0", update: problems ? "2.1.0" : null, before: ["gwd_companion_extended"] }),
      inst("sky_hd", "Атмосферное небо HD", { typeName: "graphics", version: "3.2.0" }),
      inst("radio_ru", "Русская озвучка радио", {
        typeName: "sound",
        version: "1.4.2",
        compat: problems ? "otherGame" : "compatible",
        games: problems ? "0.4-Alpha" : "Global-War-Dev",
      }),
      inst("hud_minimal", "Минималистичный HUD", {
        typeName: "ui",
        version: "0.6.0",
        trust: "local",
        source: "zip",
        catalog: null,
        plugin: {
          library: `${GAME_ROOT}\\addons\\hud_minimal\\bin\\windows\\x64\\hud_minimal.dll`,
          sha256: "9f2c".repeat(16),
          needsConsent: problems,
          consentOk: !problems,
        },
      }),
      inst("my_textures", "Мои текстуры", { trust: "local", source: "local", catalog: null, typeName: "graphics", version: null, icon: null, reportState: null }),
      ...(problems
        ? [
            inst("anomalies_2", "Аномалии 2.0", {
              version: "2.0.3",
              catalogStatus: "revoked",
              enabled: false,
              error: "ADDONS_ERR_REVOKED: снят с публикации автором",
              reportState: "failed",
              reportReason: "revoked by the catalog",
            }),
          ]
        : []),
    ];

const state: AddonsOverview = {
  engineApi: "0.1.0",
  engineApiSource: "engineState",
  firstParty: ["gw_release", "gw_npc"],
  catalog: {
    sourceId: OFFICIAL,
    official: true,
    name: OFFICIAL_NAME,
    url: "https://raw.githubusercontent.com/Global-War-Addons/index/HEAD/index.json",
    generatedAt: "2025-11-15T10:00:00Z",
    stale: isOffline,
    fetchedAt: "2025-11-15T10:05:00Z",
  },
  catalogError: isOffline ? { code: "ADDONS_ERR_CATALOG_UNAVAILABLE", detail: "error sending request for url (raw.githubusercontent.com)" } : null,
  catalogs: [],
  sources: [],
  brokenSources: [],
  listExists: true,
  listIsList: true,
  listDamaged: false,
  listError: null,
  catalogOverride: null,
  gameTooOld: null,
  showBeta: false,
  installed,
  available: isOffline ? available.filter((a) => a.installedVersion) : available,
  revokedDisabled: problems ? ["anomalies_2"] : [],
  gameRunning: false,
};

state.sources = [
  source(OFFICIAL, OFFICIAL_NAME, { official: true, url: state.catalog!.url, addons: 12, addedAt: "", stale: isOffline }),
  source(FAN, "Каталог фанатов Зоны", {
    url: "https://raw.githubusercontent.com/zone-fans/index/HEAD/index.json",
    homepage: "https://github.com/zone-fans",
    addons: 1,
    stale: true,
    error: { code: "ADDONS_ERR_SOURCE_UNAVAILABLE", detail: "HTTP 503 Service Unavailable" },
    fetchedAt: "2025-11-02T18:00:00Z",
  }),
];

// Exercise full-catalog filtering, page boundaries and cold media requests without contacting a remote host.
const catalogSize = Number(new URLSearchParams(location.search).get("catalogSize"));
if (Number.isInteger(catalogSize) && catalogSize > 0 && catalogSize <= 10000) {
  state.available = Array.from({ length: catalogSize }, (_, i) => {
    const id = "addon_" + String(i + 1).padStart(5, "0");
    return card(id, id, "", { tags: [i % 2 ? "weapons" : "ui"] });
  });
}

function syncSources() {
  state.catalogs = state.sources
    .filter((x) => x.enabled && x.loaded)
    .map((x) => ({ sourceId: x.id, official: x.official, name: x.name, url: x.url, generatedAt: x.generatedAt ?? "", stale: x.stale, fetchedAt: x.fetchedAt }));
  for (const a of state.available) {
    a.installedHere = state.installed.some((i) => i.id === a.id && i.source === "index" && i.catalog === a.source);
  }
}
syncSources();

function find(id: string): InstalledView {
  return state.installed.find((a) => a.id === id) ?? fail("ADDONS_ERR_NOT_INSTALLED", id);
}

function sourceOf(id: string): SourceView {
  return state.sources.find((x) => x.id === id) ?? fail("ADDONS_ERR_SOURCE_NOT_FOUND", id);
}

function step(id: string, v: string, from: string | null, over: Partial<InstallPlan["steps"][number]> = {}): InstallPlan["steps"][number] {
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
    downloadSize: 96 * MB,
    unpackedSize: 180 * MB,
    source: OFFICIAL,
    fingerprint: `${id}@${v}`,
    ...over,
  };
}

function plan(id: string, wanted?: string): InstallPlan {
  const a = state.available.find((x) => x.id === id) ?? fail("ADDONS_ERR_NOT_IN_CATALOG", id);
  const v = wanted ?? a.recommended ?? fail("ADDONS_ERR_NO_COMPATIBLE_VERSION", `${id} (Addons API 0.1.0)`);
  const entry = a.versions.find((x) => x.v === v) ?? ver(v);
  const have = state.installed.find((x) => x.id === id)?.version ?? null;
  const steps: InstallPlan["steps"] = [];
  const warnings: AddonWarning[] = [];
  if (have !== v) {
    steps.push(step(id, v, have, { caps: entry.caps, breaksSaves: entry.breaksSaves, pre: entry.pre, downloadSize: entry.downloadSize, unpackedSize: entry.size, source: a.source }));
  }
  if (entry.caps.length) warnings.push({ id: "app.addons.warnings.capabilities", addon: id, detail: entry.caps.join(", ") });
  if (entry.breaksSaves) warnings.push({ id: "app.addons.warnings.breaksSaves", addon: id, detail: v });
  if (entry.compat === "unknown") warnings.push({ id: "app.addons.warnings.compatUnknown", addon: id, detail: v });
  return { steps, warnings, downloadSize: steps.reduce((s, x) => s + x.downloadSize, 0), unpackedSize: steps.reduce((s, x) => s + x.unpackedSize, 0) };
}

async function execute(id: string, wanted?: string, pin = false, src?: string): Promise<InstallReport> {
  const p = plan(id, wanted);
  for (const s of p.steps) {
    for (const stage of ["download", "verify", "extract", "install"]) {
      const n = stage === "download" ? 10 : 1;
      for (let i = 1; i <= n; i++) {
        emitSync("addons-progress", { id: s.id, version: s.version, stage, file: `${s.id}-${s.version}.zip`, done: (s.downloadSize * i) / n, total: s.downloadSize });
        await sleep(stage === "download" ? 150 : 200);
      }
    }
    const av = state.available.find((x) => x.id === s.id);
    const have = state.installed.find((x) => x.id === s.id);
    if (have) {
      have.version = s.version;
      have.update = null;
      have.pinned = pin;
      have.catalog = src || have.catalog || OFFICIAL;
    } else {
      state.installed.push(inst(s.id, av?.name ?? s.id, { typeName: av?.typeName ?? "content", version: s.version, catalog: src || OFFICIAL }));
    }
    for (const x of state.available.filter((x) => x.id === s.id)) x.installedVersion = s.version;
  }
  syncSources();
  return { done: p.steps.map((s) => ({ id: s.id, version: s.version, action: s.action })), warnings: p.warnings };
}

const DESCRIPTION = (name: string, summary: string) => `# ${name}

${summary}.

Аддон для **Global War** — устанавливается и обновляется из лаунчера, не трогает файлы базы и снимается без следов в сейве.

## Возможности

- Новые механики, полностью совместимые с A-Life
- Настройки в меню **Опции → Аддоны**
- Поддержка русского и английского языков

## Установка

1. Нажмите «Установить» — лаунчер скачает и проверит архив.
2. Запустите игру, аддон включится автоматически.

> Если аддон конфликтует с другими, откройте вкладку «Конфликты» — лаунчер подскажет, что выбрать.

![Скриншот](../screenshots/1.webp)

Обсуждение и баги: [страница проекта](https://github.com/Global-War-Addons).`;

function details(id: string, version?: string): AddonDetails {
  const a = state.available.find((x) => x.id === id) ?? fail("ADDONS_ERR_NOT_IN_CATALOG", id);
  const notes = [
    "- Новые реплики компаньонов\n- Исправлен вылет при смене локации",
    "- Совместимость с Global War 0.5.5\n- Ускорена загрузка",
    "- Первая публичная версия",
  ];
  const history = [...a.versions, ver("0.9.0", { date: "2025-08-01" }), ver("0.8.0", { date: "2025-06-12", yanked: true })].map((v, i) => ({
    ...v,
    notes: v.notes || notes[Math.min(i, notes.length - 1)],
  }));
  // The replaced files of the version asked for (stage 9 A11): a different count per version, so the switch is visible
  const shown = version || a.recommended;
  const n = shown ? 20 + ([...shown].reduce((s, c) => s + c.charCodeAt(0), 0) % 30) : 37;
  return {
    id,
    sourceId: a.source,
    name: a.name,
    summary: a.summary,
    typeName: a.typeName,
    status: a.status,
    tags: a.tags,
    authors: a.authors,
    maintainers: a.maintainers,
    license: a.license,
    permission: null,
    links: { homepage: `https://github.com/${a.repo}`, source: `https://github.com/${a.repo}`, donate: "https://boosty.to/globalwar" },
    repoUrl: `https://github.com/${a.repo}`,
    issuesUrl: `https://github.com/${a.repo}/issues`,
    icon: a.icon,
    screenshots: ["screenshots/1.webp", "screenshots/2.webp", "screenshots/3.webp", "screenshots/4.webp"],
    rev: a.rev,
    description: DESCRIPTION(a.name, a.summary),
    descriptionFile: "docs/description.md",
    descriptionError: null,
    versions: history,
    historyError: null,
    recommended: a.recommended,
    replaces: { game: "v0.5.5", count: n, texts: Math.min(9, n), files: Array.from({ length: n }, (_, i) => `gamedata/configs/misc/${id}_${String(i).padStart(2, "0")}.ltx`), truncated: false },
    replacesVersion: shown,
  };
}

function conflictFile(file: string, addons: string[], over: Partial<PredictedConflict> = {}): PredictedConflict {
  const kind = file.endsWith(".ltx") ? "ltx" : file.endsWith(".xml") ? "xml" : file.endsWith(".script") ? "script" : "other";
  return { file, winner: addons[addons.length - 1], winnerLayer: "", addons, layers: [], resolvedBy: "order", note: "", playerWinner: null, kind, mergeable: kind !== "other", merge: null, ...over };
}

function conflicts(predict: boolean): ConflictsView {
  const enabled = new Set(state.installed.filter((a) => a.enabled).map((a) => a.id));
  const files = problems
    ? [
        conflictFile("configs\\misc\\task_manager.ltx", ["gwd_quests", "gwd_companion_extended"]),
        conflictFile("textures\\sky\\sky_9_cube.dds", ["sky_hd", "my_textures"]),
      ].filter((f) => f.addons.every((a) => enabled.has(a)))
    : [];
  for (const f of files.filter((x) => x.mergeable)) {
    f.merge = predict
      ? {
          status: "predicted",
          mergeStatus: "merged",
          atomsMerged: 24,
          unresolved: 1,
          conflicts: [
            { atom: "[tm_companion_escort]reward_money", addons: f.addons, winner: f.addons[1], resolvedBy: "order", lost: [f.addons[0]], baseLine: 88, patchStale: false, playerWinner: null, unresolved: true },
          ],
          rebaseConflicts: [],
          error: "",
        }
      : { status: "engine", mergeStatus: "", atomsMerged: 0, unresolved: 0, conflicts: [], rebaseConflicts: [], error: "" };
  }
  return {
    files,
    total: files.length,
    byOrder: files.filter((f) => !f.mergeable && f.resolvedBy === "order").length,
    mergeable: files.filter((f) => f.mergeable).length,
    mergeTool: `${GAME_ROOT}\\bin\\x64\\gw_merge.exe`,
    predicted: predict,
    unresolvedAtoms: files.reduce((n, f) => n + (f.merge?.status === "predicted" ? f.merge.unresolved : 0), 0),
    unavailable: false,
    unavailableReason: "",
    unavailableDetail: "",
  };
}

function warning(): AddonsWarning {
  const c = conflicts(false);
  const out: AddonsWarning = { failed: [], needsConsent: [], revoked: [], fileConflicts: c.byOrder, mergeFiles: c.mergeable, fileConflictsUnavailable: "" };
  for (const a of state.installed) {
    if (a.catalogStatus) out.revoked.push(a.id);
    if (!a.enabled) continue;
    if (a.reportState === "failed" || a.error || a.compat === "needsNewerGame" || a.compat === "needsAddonUpdate") out.failed.push(a.id);
    if (a.plugin?.needsConsent && !a.plugin.consentOk && a.plugin.sha256) out.needsConsent.push(a.id);
  }
  return out;
}

function planLocal(kind: LocalKind, path: string): LocalPlan {
  const id = (path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "addon").replace(/\.zip$/i, "").toLowerCase().replace(/[^a-z0-9_]/g, "_") || "addon";
  return {
    kind,
    path,
    id,
    version: "0.1.0",
    typeName: "content",
    root: kind === "zip" ? `${id}-main/` : "",
    files: 64,
    unpackedSize: 24 * MB,
    compat: "compatible",
    hasPlugin: false,
    replaces: null,
    catalogVersion: null,
    warnings: [],
  };
}

function verify(ids?: string[]): VerifyReport[] {
  return state.installed
    .filter((a) => (ids ? ids.includes(a.id) : ["index", "zip", "local"].includes(a.source ?? "")))
    .map((a) => ({
      id: a.id,
      version: a.version,
      source: a.source,
      mode: a.source === "index" ? "full" : a.source === "zip" ? "quick" : "none",
      archiveMissing: false,
      archiveDamaged: false,
      checked: 214,
      missing: a.id === "gwd_quests" && problems ? ["gamedata/sounds/quests/q_dark_valley_01.ogg"] : [],
      modified: [],
      extra: [],
      delta: null,
      canReinstall: a.id === "gwd_quests" && problems,
    }));
}

/** A placeholder SVG (UTF-8 safe): an icon with the first letter, or a "screenshot" with a horizon. */
function media(id: string, path: string): string {
  const hue = [...id].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 0);
  const shot = path.includes("screenshot") || /\.\.\/screenshots|screenshots\//.test(path);
  const n = (path.match(/(\d+)\.\w+$/)?.[1] ?? "1").trim();
  const svg = shot
    ? `<svg xmlns="http://www.w3.org/2000/svg" width="960" height="540" viewBox="0 0 960 540">` +
      `<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="hsl(${hue},45%,${30 + Number(n) * 6}%)"/>` +
      `<stop offset="1" stop-color="hsl(${(hue + 40) % 360},30%,12%)"/></linearGradient></defs>` +
      `<rect width="960" height="540" fill="url(#g)"/>` +
      `<path d="M0 400 L160 330 L300 380 L470 290 L640 360 L800 300 L960 350 L960 540 L0 540 Z" fill="hsl(${hue},20%,10%)" opacity="0.85"/>` +
      `<text x="40" y="70" font-size="34" fill="white" font-family="sans-serif" opacity="0.9">${id} · ${n}</text></svg>`
    : `<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">` +
      `<rect width="128" height="128" rx="20" fill="hsl(${hue},55%,38%)"/>` +
      `<text x="64" y="84" font-size="60" text-anchor="middle" fill="white" font-family="sans-serif">${id.replace(/^gwd_/, "").slice(0, 1).toUpperCase()}</text></svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));

export async function addonsInvoke(cmd: string, args: Record<string, any>): Promise<unknown> {
  await sleep(120);
  if (isEmpty && cmd !== "addons_set_options" && cmd !== "addons_get_media") fail("ADDONS_ERR_NO_VERSION", "");
  const result = await (async (): Promise<unknown> => {
    switch (cmd) {
      case "addons_get_state":
        return state;
      case "addons_get_details":
        return details(args.id, args.version);
      case "addons_list_installed":
        return state.installed.map((a) => ({
          id: a.id,
          name: a.name,
          version: a.version,
          typeName: a.typeName,
          enabled: a.enabled,
          listed: a.listed,
          trust: a.trust,
          source: a.source,
          catalog: a.catalog,
          linked: a.linked,
          error: a.error,
          icon: null,
        }));
      case "addons_get_warning":
        return warning();
      case "addons_plan_install":
        return plan(args.id, args.version);
      case "addons_install":
        return execute(args.id, args.version, false, args.source);
      case "addons_update":
        return execute(args.id);
      case "addons_rollback":
        return execute(args.id, args.version, true);
      case "addons_reinstall": {
        const a = find(args.id);
        return { done: [{ id: a.id, version: a.version ?? "", action: "reinstall" }], warnings: [] };
      }
      case "addons_remove": {
        const a = find(args.id);
        if (a.trust === "first_party") fail("ADDONS_ERR_FIRST_PARTY", a.id);
        state.installed = state.installed.filter((x) => x.id !== a.id);
        for (const x of state.available.filter((x) => x.id === a.id)) x.installedVersion = null;
        syncSources();
        return [];
      }
      case "addons_set_enabled": {
        const a = find(args.id);
        if (!args.enabled && a.required) fail("ADDONS_ERR_REQUIRED", a.id);
        a.enabled = !!args.enabled;
        const out: AddonWarning[] = [];
        if (a.enabled && a.plugin?.needsConsent && !a.plugin.consentOk) out.push({ id: "app.addons.warnings.pluginNeedsConsent", addon: a.id, detail: a.plugin.sha256 ?? "" });
        return out;
      }
      case "addons_set_order": {
        const order: string[] | undefined = args.order;
        if (order) state.installed.sort((x, y) => order.indexOf(x.id) - order.indexOf(y.id));
        return state.installed.map((a) => a.id);
      }
      case "addons_plugin_consent": {
        const a = find(args.id);
        if (!a.plugin?.sha256) fail("ADDONS_ERR_NO_PLUGIN", a.id);
        a.plugin.consentOk = !!args.agree;
        a.plugin.needsConsent = !args.agree;
        return args.agree ? a.plugin.sha256 : null;
      }
      case "addons_set_options":
        if (args.showBeta !== undefined) state.showBeta = !!args.showBeta;
        return null;
      case "addons_plan_local":
        return planLocal(args.kind, args.path);
      case "addons_install_local": {
        const p = planLocal(args.kind, args.path);
        state.installed.push(inst(p.id, p.id, { trust: "local", source: p.kind === "zip" ? "zip" : "local", catalog: null, version: p.version, icon: null }));
        return { done: [{ id: p.id, version: p.version, action: "install" }], warnings: [] };
      }
      case "addons_verify":
        return verify(args.ids);
      case "addons_get_conflicts":
        return conflicts(!!args.predict);
      case "addons_get_media":
        if (catalogSize && args.cacheOnly) return args.items.map(() => null);
        return ((args.items ?? []) as { id: string; path: string }[]).map((i) => media(i.id, i.path));
      case "addons_check_source": {
        const input = String(args.input ?? "").trim();
        if (!input || input.startsWith("http://")) fail("ADDONS_ERR_SOURCE_INPUT", input);
        const id = input.replace(/^https:\/\/(github\.com\/)?/, "").split("/")[0].toLowerCase().replace(/[^a-z0-9-]/g, "-");
        if (state.sources.some((x) => x.id === id)) fail("ADDONS_ERR_SOURCE_EXISTS", id);
        return {
          id,
          name: `Каталог ${input}`,
          url: `https://raw.githubusercontent.com/${id}/index/HEAD/index.json`,
          homepage: "",
          addons: 3,
          generatedAt: "2025-11-06T08:00:00Z",
          checkedAt: new Date().toISOString(),
          warnings: [],
        };
      }
      case "addons_add_source": {
        const added = source(String(args.id ?? "new-source"), "", { url: String(args.url ?? ""), addons: 3 });
        state.sources.push(added);
        syncSources();
        return added;
      }
      case "addons_remove_broken_source":
        state.brokenSources = state.brokenSources.filter((x) => x.index !== args.index);
        return null;
      case "addons_remove_source":
        if (args.id === OFFICIAL) fail("ADDONS_ERR_SOURCE_OFFICIAL", args.id);
        state.sources = state.sources.filter((x) => x.id !== args.id);
        syncSources();
        return null;
      case "addons_set_source_enabled":
        if (args.id === OFFICIAL) fail("ADDONS_ERR_SOURCE_OFFICIAL", args.id);
        sourceOf(args.id).enabled = !!args.enabled;
        syncSources();
        return null;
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
        if (x.error) fail("ADDONS_ERR_SOURCE_UNAVAILABLE", x.error.detail);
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
        if (isOffline) fail("ADDONS_ERR_CATALOG_UNAVAILABLE", "offline");
        const ids = state.installed.filter((a) => a.update).map((a) => a.id);
        return { count: ids.length, ids };
      }
      default:
        console.warn(`[mock] unknown addon command '${cmd}'`, args);
        return null;
    }
  })();
  return result === null || result === undefined ? result : clone(result);
}
