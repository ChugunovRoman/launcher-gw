// Demo data of the dev mock (vite --mode mock only). Factories: every call gives fresh objects, the views may mutate them.
import { isEmpty, isOffline, mockLang, withProblems } from "./scenario";

export const DEV = "Global War Dev";
export const V054 = "Global War 0.5.4";
export const HARDCORE = "GW Hardcore";
export const LOCAL = "GlobalWar";

const GB = 1024 * 1024 * 1024;
const MB = 1024 * 1024;

const sha = (seed: string) =>
  Array.from({ length: 64 }, (_, i) => "0123456789abcdef"[(seed.charCodeAt(i % seed.length) * (i + 7)) % 16]).join("");

export function manifest(tag: string, parts: number, partSize: number, engine = "gw-2025.11.1"): ReleaseManifest {
  const files: ReleaseManifestFile[] = Array.from({ length: parts }, (_, i) => ({
    name: `${tag}.part${String(i + 1).padStart(2, "0")}.zip`,
    size: i === parts - 1 ? Math.round(partSize * 0.42) : partSize,
    sha256: sha(`${tag}${i}`),
    kind: "zip",
    target: null,
  }));
  files.push({ name: "fsgame.ltx", size: 2048, sha256: sha(`${tag}fs`), kind: "raw", target: "fsgame.ltx" });
  const compressed = files.reduce((s, f) => s + f.size, 0);
  return {
    schema: 2,
    total_files_count: 48213,
    total_size: Math.round(compressed * 1.85),
    compressed_size: compressed,
    files,
    exe_path: "bin\\x64\\xrEngine.exe",
    deleted_files: [],
    engine: { version: engine },
  };
}

function version(id: number, name: string, path: string, over: Partial<Version> = {}): Version {
  return {
    id,
    name,
    path,
    installed_path: "",
    download_path: "",
    engine_path: null,
    fsgame_path: null,
    userltx_path: null,
    installed_updates: [],
    is_local: false,
    engine_edition: null,
    engine_pin: null,
    inProgress: false,
    isStoped: false,
    wasCanceled: false,
    downloadCurrentFile: "",
    downloadProgress: 0,
    downloadedFilesCnt: 0,
    totalFileCount: 0,
    downloadedFileBytes: 0,
    downloadSpeed: 0,
    speedValue: 0,
    sfxValue: "",
    status: "Init",
    filesProgress: new Map(),
    ...over,
  };
}

function installedPaths(dir: string): Partial<Version> {
  return {
    installed_path: dir,
    download_path: `${dir}_data`,
    engine_path: `${dir}\\bin\\x64\\xrEngine.exe`,
    fsgame_path: `${dir}\\fsgame.ltx`,
    userltx_path: `${dir}\\appdata\\user.ltx`,
    exe_path: "bin\\x64\\xrEngine.exe",
  };
}

const PATCH_NOTES: string[] = [
  "### Исправления\n- Вылет при входе на **Янтарь** после выброса\n- Торговцы снова покупают артефакты\n\n### Баланс\n- Цена патронов 5.45 снижена на 10%",
  "### Добавлено\n- Новые отряды «Чистого неба» на Болотах\n- Опция отключения тряски камеры\n\n### Исправления\n- Зависание диалога с Сидоровичем",
  "### Редактор фракций\n- Размеры отрядов «Свободы» и «Долга» пересчитаны\n- Новые отношения между бандитами и наёмниками\n\n> Применить настройки можно из карточки версии.",
  "### Оптимизация\n- Быстрее загрузка локаций (до 30%)\n- Меньше фризов при смене погоды\n\n### Исправления\n- Пропадающие метки тайников в ПДА",
  "### Исправления\n- Спавн мутантов в зданиях Припяти\n- Мелкие опечатки в диалогах\n\n### Движок\n- Сборка движка `gw-2025.11.1`",
];

export function installedUpdates(count: number): InstalledPatch[] {
  return Array.from({ length: count }, (_, i) => ({
    name: `0.5.5-patch${i + 1}`,
    provider_id: "github",
    installed_at: new Date(Date.UTC(2025, 9, 2 + i * 9, 18, 30)).toISOString(),
    notes: PATCH_NOTES[i % PATCH_NOTES.length],
    fe_fields: i === 2 ? ["squad_size", "relations", "spawn_chance"] : [],
    fe_fragment: i === 2 ? "0.5.5-patch3.fe.ltx" : null,
    fe_applied_at: i === 2 ? new Date(Date.UTC(2025, 9, 22, 19, 0)).toISOString() : null,
  }));
}

export function installedVersions(): Version[] {
  if (isEmpty) return [];
  return [
    version(101, DEV, "global_war_dev", {
      ...installedPaths("D:\\Games\\GlobalWar\\Global War Dev"),
      installed_updates: installedUpdates(5),
      engine_pin: "gw-2025.11.1",
      engine_edition: "release",
      manifest: manifest("gw-0.5.5", 6, 1900 * MB),
      origin: "catalog",
      published_at: "2025-09-20T12:00:00Z",
    }),
    version(102, V054, "global_war_0.5.4", {
      ...installedPaths("D:\\Games\\GlobalWar\\Global War 0.5.4"),
      installed_updates: installedUpdates(3).map((p) => ({ ...p, name: p.name.replace("0.5.5", "0.5.4") })),
      engine_pin: "gw-2025.08.4",
      engine_edition: "release",
      manifest: manifest("gw-0.5.4", 5, 1900 * MB, "gw-2025.08.4"),
      origin: "catalog",
    }),
    version(103, HARDCORE, "gw_hardcore", {
      ...installedPaths("E:\\Stalker\\GW Hardcore"),
      engine_pin: "gw-2025.11.1",
      engine_edition: "debug",
      manifest: manifest("gw-hardcore-1.0", 4, 1900 * MB),
      // Added from a local folder (stage 9 A1).
      origin: "manual",
    }),
  ];
}

export function mainVersion(): Version | undefined {
  if (isEmpty) return undefined;
  return version(100, LOCAL, "GlobalWar", {
    ...installedPaths("C:\\Games\\GW\\GlobalWar"),
    is_local: true,
    origin: "main",
    installed_updates: installedUpdates(2),
    engine_pin: "gw-2025.11.1",
  });
}

export function availableVersions(): Version[] {
  return [
    version(201, "Global War 0.5.6 Beta", "global_war_0.5.6_beta", {
      manifest: manifest("gw-0.5.6-beta", 7, 1900 * MB, "gw-2025.12.0"),
      origin: "catalog",
      published_at: "2026-10-21T10:00:00Z",
    }),
    version(202, "Global War 0.5.5", "global_war_0.5.5", {
      manifest: manifest("gw-0.5.5", 6, 1900 * MB),
      origin: "catalog",
      published_at: "2025-09-20T12:00:00Z",
    }),
    // Old index entry: no publish date.
    version(203, "Global War 0.5.3", "global_war_0.5.3", { manifest: manifest("gw-0.5.3", 5, 1800 * MB, "gw-2025.05.2"), origin: "catalog" }),
  ];
}

export function findManifest(releaseName: string): ReleaseManifest | null {
  const all = [...availableVersions(), ...installedVersions()];
  return all.find((v) => v.name === releaseName)?.manifest ?? null;
}

// --- Patches -----------------------------------------------------------------------------------------------------

export function versionPatches(versionName: string): PatchCheckResult {
  if (!withProblems || versionName !== DEV) return { patches: [], missing: [] };
  return {
    patches: [
      {
        name: "0.5.5-patch6",
        notes:
          "### Добавлено\n- Квестовая линейка «Тёмная долина»\n- Новые настройки отрядов в редакторе фракций\n\n### Исправления\n- Вылет при сохранении у костра\n- Неверный курс валют у Бармена",
        size: 412 * MB,
        is_next: true,
        updated_fields: ["squad_size", "relations"],
        breaks_saves: false,
        published_at: "2026-10-09T15:30:00Z",
      },
      {
        name: "0.5.5-patch7",
        notes: "### Внимание\nПатч меняет **all.spawn** — старые сохранения не загрузятся.\n\n### Добавлено\n- Переработанная Зона отчуждения: новые аномальные поля\n- Ночные выбросы",
        size: 1.3 * GB,
        is_next: false,
        updated_fields: [],
        breaks_saves: true,
        published_at: "2026-10-17T12:00:00Z",
      },
    ],
    missing: ["0.5.5-patch6", "0.5.5-patch7"],
  };
}

/** Per-version stats (stage 9 A3-A5) as `get_version_stats` returns them. HARDCORE: never launched, never checked. */
export function versionStats(): Record<string, VersionStats> {
  if (isEmpty) return {};
  return {
    [DEV]: {
      installed_at: "2025-09-28T17:12:00Z",
      last_launched_at: "2026-10-20T19:45:00Z",
      last_verify: { at: "2026-10-19T08:03:00Z", ok: true, total: 48213, broken: 0, missing: 0 },
    },
    [V054]: {
      installed_at: "2025-06-14T10:00:00Z",
      last_launched_at: "2026-08-02T21:10:00Z",
      last_verify: { at: "2026-08-01T12:30:00Z", ok: false, total: 45120, broken: 3, missing: 1 },
    },
    [HARDCORE]: { installed_at: "2026-10-11T15:20:00Z" },
    [LOCAL]: { installed_at: "2025-05-01T09:00:00Z", last_launched_at: "2026-10-15T18:00:00Z" },
  };
}

// --- Config ------------------------------------------------------------------------------------------------------

export function runParams(): RunParams {
  return {
    cmd_params: "-nointro -noprefetch",
    check_spawner: false,
    check_wait_press_any_key: true,
    check_without_cache: true,
    check_vsync: false,
    rs_fps_limit: 144,
    check_no_staging: false,
    windowed_mode: false,
    ui_debug: false,
    checks: false,
    debug_spawn: false,
    vid_mode: "2560x1440",
    render: "RendererR4",
    lang: "Rus",
    fov: 75,
    hud_fov: 0.45,
    god_mode: false,
    unlimited_ammo: false,
    show_fps: true,
    show_ids: false,
    font_legacy: false,
    scope_type: "Scopes2dStatic",
    selected_preset_id: "balanced",
    apply_preset_on_launch: true,
    alife_objects_per_update: 20,
    alife_position_update_interval_ms: 1000,
    alife_process_time: 300,
    alife_switch_distance: 200,
    alife_overrides_initialized: true,
  };
}

export function config(): AppConfig {
  const installed: Dict<Version> = {};
  for (const v of installedVersions()) installed[v.name] = v;
  return {
    first_run: isEmpty,
    install_path: "D:\\Games\\GlobalWar",
    default_installed_path: "D:\\Games\\GlobalWar",
    default_download_path: "D:\\Games\\GlobalWar\\downloads",
    client_uuid: "6f1d2c9e-4b7a-4e5f-9a31-2d8c7b0e5f11",
    vid_modes: ["3840x2160", "2560x1440", "1920x1080", "1600x900", "1280x720"],
    vid_mode_latest: "2560x1440",
    log_level: "info" as LogLevel,
    lang: mockLang,
    run_params: runParams(),
    pack_source_dir: "D:\\dev\\GlobalWar",
    pack_target_dir: "D:\\dev\\release",
    unpack_source_dir: "D:\\dev\\release",
    unpack_target_dir: "D:\\Games\\GlobalWar\\unpacked",
    patch_source_dir: "D:\\dev\\GlobalWar",
    patch_upload_dir: "D:\\dev\\patches\\0.5.5-patch6",
    patch_exclude_patterns: ["*.log", "appdata/**", "gamedata/shaders_cache/**"],
    versions: isOffline ? [] : availableVersions(),
    versions_provider_id: "github",
    choosed_version_path: isEmpty ? null : "D:\\Games\\GlobalWar\\Global War Dev",
    selected_version: isEmpty ? undefined : DEV,
    selected_profile: "default.ltx",
    apply_key_profile: true,
    selected_provider_id: "github",
    installed_versions: installed,
    tokens: { github: "ghp_************************3f9a", gitlab: "" },
    hide_max_perf_preset_warning: false,
    ui_scale: 1,
    progress_download: {},
    tracked_game: null,
    bg_etag: null,
    faction_bundle_author: "Strelok",
    faction_settings_version: isEmpty ? null : DEV,
  };
}

export function providersStats(): [string, ProviderStatus][] {
  if (isOffline) {
    return [
      ["github", { available: false, latency_ms: null }],
      ["gitlab", { available: false, latency_ms: null }],
    ];
  }
  return [
    ["github", { available: true, latency_ms: 84 }],
    ["gitlab", { available: true, latency_ms: 131 }],
  ];
}

export function startupState(): StartupState {
  if (isOffline) {
    return {
      providers: { status: "error", detail: "Нет соединения: github.com, gitlab.com недоступны" },
      releases: { status: "error", detail: "PROVIDER_UNAVAILABLE" },
      user_data: { status: "ok" },
      profiles: { status: "ok" },
    };
  }
  return { providers: { status: "ok" }, releases: { status: "ok" }, user_data: { status: "ok" }, profiles: { status: "ok" } };
}

export function presets(): IndexPreset[] {
  return [
    { id: "balanced", options: { r__detail_density: "0.4" }, alife: { objects_per_update: "20", position_update_interval_ms: "1000", process_time: "300", switch_distance: "200" } },
    { id: "max_quality", options: { r__detail_density: "0.2" }, alife: { objects_per_update: "30", position_update_interval_ms: "700", process_time: "400", switch_distance: "250" } },
    { id: "max_performance", options: { r__detail_density: "0.8" }, alife: { objects_per_update: "10", position_update_interval_ms: "2000", process_time: "150", switch_distance: "150" } },
  ];
}

// --- Keybindings -------------------------------------------------------------------------------------------------

const BASE_BINDS: Dict<KeybindingMapData> = {
  forward: { key: "kW", altkey: "kUP" },
  back: { key: "kS", altkey: "kDOWN" },
  lstrafe: { key: "kA" },
  rstrafe: { key: "kD" },
  jump: { key: "kSPACE" },
  crouch: { key: "kLCONTROL" },
  accel: { key: "kLSHIFT" },
  sprint_toggle: { key: "kX" },
  llookout: { key: "kQ" },
  rlookout: { key: "kE" },
  wpn_1: { key: "k1" },
  wpn_2: { key: "k2" },
  wpn_3: { key: "k3" },
  wpn_4: { key: "k4" },
  wpn_5: { key: "k5" },
  wpn_6: { key: "k6" },
  wpn_fire: { key: "mouse1" },
  wpn_zoom: { key: "mouse2" },
  wpn_reload: { key: "kR" },
  inventory: { key: "kI", altkey: "kTAB" },
  active_jobs: { key: "kP" },
  use: { key: "kF" },
  quick_save: { key: "kF5" },
  quick_load: { key: "kF9" },
};

export function keyProfiles(): ProfileItem[] {
  return [
    { name: "default.ltx", keybinds: { ...BASE_BINDS } },
    { name: "Левша.ltx", keybinds: { ...BASE_BINDS, forward: { key: "kUP" }, back: { key: "kDOWN" }, lstrafe: { key: "kLEFT" }, rstrafe: { key: "kRIGHT" } } },
    // Shared keys (several actions on one key, allowed by the engine): P → Q (lean left), use → R (reload).
    { name: "Strelok.ltx", keybinds: { ...BASE_BINDS, sprint_toggle: { key: "kC" }, use: { key: "kR" }, rlookout: { key: "kG" }, active_jobs: { key: "kQ" } } },
  ] as unknown as ProfileItem[];
}

// --- Engine ------------------------------------------------------------------------------------------------------

export function engineState(versionName: string): EngineState {
  const hardcore = versionName === HARDCORE;
  const old = versionName === V054;
  return {
    supported: true,
    edition: hardcore ? "debug" : "release",
    target_version: old ? "gw-2025.08.4" : "gw-2025.11.1",
    installed_version: old ? "gw-2025.08.4" : "gw-2025.11.1",
    needs_update: false,
    symbols: hardcore,
    editions_on_disk: [
      { edition: "release", version: old ? "gw-2025.08.4" : "gw-2025.11.1", symbols: false, size_bytes: 86 * MB, current: !hardcore, deletable: false },
      ...(hardcore || versionName === DEV
        ? [{ edition: "debug", version: "gw-2025.11.1", symbols: hardcore, size_bytes: 212 * MB, current: hardcore, deletable: !hardcore }]
        : []),
    ],
    busy: null,
  };
}

// --- Faction editor ----------------------------------------------------------------------------------------------

function factionManifest(name: string, description: string, author: string, created: string, created_n: number): FactionBundleManifest {
  return {
    schema: 1,
    kind: "gw-faction-settings",
    name,
    description,
    author,
    created_at: created,
    files: [
      { path: "configs/faction_editor_config.ltx", mode: "replace", size: 48211, sha256: sha(name) },
      { path: "configs/gameplay/relations.ltx", mode: "merge_keys", size: 6120, sha256: sha(name + "r"), target: "gamedata/configs/gameplay/relations.ltx" },
    ],
    summary: {
      factions_total: 14,
      factions_created: created_n,
      custom_armament: created_n > 0 ? ["dolg", "freedom"] : [],
      custom_squad_sizes: ["stalker", "bandit", "army"],
      has_relations: true,
      has_population: created_n > 0,
      has_point_types: false,
    },
  };
}

export function factionProfiles(): FactionProfileItem[] {
  return [
    { id: "war-of-groups", manifest: factionManifest("Война группировок", "Все фракции враждуют, отряды крупнее", "Strelok", "2025-10-14T17:20:00Z", 0) },
    { id: "monolith-rising", manifest: factionManifest("Монолит наступает", "Монолит контролирует центр Зоны, +2 новые фракции", "Clear Sky", "2025-11-02T11:05:00Z", 2) },
    { id: "calm-zone", manifest: factionManifest("Спокойная Зона", "Меньше стычек, торговцы дружелюбнее", "Сидорович", "2025-09-28T08:40:00Z", 0) },
  ];
}

export function factionInspect(name = "Война группировок"): FactionBundleInspectResult {
  return { manifest: factionManifest(name, "Импортированный набор настроек", "Strelok", "2025-10-14T17:20:00Z", 1), warnings: [] };
}

export function fePatchInspect(versionName: string, patchName: string): FePatchInspect | null {
  if (!patchName.endsWith("patch3") && !patchName.endsWith("patch6")) return null;
  return {
    patchName,
    fields: ["squad_size", "relations", "spawn_chance"],
    entries: 27,
    fragmentPath: `D:\\Games\\GlobalWar\\${versionName}\\appdata\\patches\\${patchName}.fe.ltx`,
    appliedAt: patchName.endsWith("patch3") ? "2025-10-22T19:00:00Z" : null,
    hasPlayerConfig: true,
  };
}

// --- Slots -------------------------------------------------------------------------------------------------------

export function slotsState(versionName: string) {
  const root = `D:\\Games\\GlobalWar\\${versionName}`;
  const provider = (id: string, name: string, over: Record<string, unknown> = {}) => ({
    id,
    nameId: `st_slot_provider_${id}`,
    name,
    descriptionId: null,
    description: null,
    version: "1.0.0",
    builtin: false,
    hasFiles: true,
    ...over,
  });
  return {
    gameRoot: root,
    addonsLtxPath: `${root}\\appdata\\addons.ltx`,
    addonsLtxExists: true,
    addonsLtxIsList: true,
    addonsLtxError: null,
    catalogFound: true,
    addonsActive: 8,
    slots: [
      {
        id: "sky",
        nameId: "st_slot_sky",
        name: "Небо и погода",
        owner: "core",
        saveBound: false,
        restart: true,
        chooseInGame: false,
        providers: [
          provider("core", "Стандартное небо", { builtin: true, hasFiles: false, version: null, description: "Небо базовой игры" }),
          provider("sky_hd", "Атмосферное небо HD", { version: "3.2.0", description: "Текстуры неба 4K и новые циклы погоды" }),
        ],
        selected: "sky_hd",
        storedChoice: "sky_hd",
        storedMissing: false,
      },
      {
        id: "radio_voice",
        nameId: "st_slot_radio",
        name: "Озвучка радио",
        owner: "core",
        saveBound: false,
        restart: false,
        chooseInGame: false,
        providers: [
          provider("core", "Оригинальная", { builtin: true, hasFiles: false, version: null }),
          provider("radio_ru", "Русская озвучка радио", { version: "1.4.2" }),
        ],
        selected: "radio_ru",
        storedChoice: "radio_ru",
        storedMissing: false,
      },
      {
        id: "companions_ai",
        nameId: "st_slot_companions_ai",
        name: "Поведение компаньонов",
        owner: "gwd_companion_extended",
        saveBound: true,
        restart: true,
        chooseInGame: false,
        providers: [
          provider("core", "Стандартное", { builtin: true, hasFiles: false, version: null }),
          provider("gwd_companion_extended", "Компаньоны+", { version: "1.2.0" }),
        ],
        selected: "core",
        storedChoice: null,
        storedMissing: false,
      },
      {
        id: "world",
        nameId: "st_slot_world",
        name: "Пак локаций",
        owner: "core",
        saveBound: true,
        restart: true,
        chooseInGame: true,
        providers: [provider("core", "Зона Global War", { builtin: true, hasFiles: false, version: null })],
        selected: "core",
        storedChoice: null,
        storedMissing: false,
      },
    ],
    unknownChoices: withProblems ? [{ slot: "hud_style", provider: "hud_retro" }] : [],
    warnings: [],
    gameRunning: false,
  };
}

// --- Merge report ------------------------------------------------------------------------------------------------

export function mergeReportState(versionName: string) {
  const root = `D:\\Games\\GlobalWar\\${versionName}`;
  const now = Math.floor(Date.now() / 1000) - 3600;
  const conflict = (atom: string, addons: string[], winner: string, resolvedBy: string, unresolved: boolean) => ({
    atom,
    addons,
    winner,
    resolvedBy,
    lost: addons.filter((a) => a !== winner),
    baseLine: 112,
    patchStale: false,
    playerWinner: resolvedBy === "player" ? winner : null,
    unresolved,
  });
  const mergeFile = (file: string, addons: string[], status: string, conflicts: ReturnType<typeof conflict>[]) => ({
    file,
    kind: file.endsWith(".ltx") ? "ltx" : file.endsWith(".xml") ? "xml" : "script",
    status,
    note: "",
    addons,
    layers: addons.map((a) => `addons\\${a}`),
    changed: addons,
    cached: false,
    served: true,
    ancestors: Object.fromEntries(addons.map((a) => [a, "base"])),
    atomsMerged: 18 + conflicts.length * 3,
    adjacent: 0,
    adjacentAtoms: [],
    reordered: [],
    conflicts,
    patches: [],
    rulesApplied: [],
    rebaseConflicts: [],
    unresolved: conflicts.filter((c) => c.unresolved).length,
    error: status === "fallback" ? "xml: not well-formed at line 12" : "",
  });
  const merges = [
    mergeFile("configs\\gameplay\\character_desc_general.xml", ["gwd_companion_extended", "gwd_quests"], "merged", [
      conflict("character[sim_companion_1]/supplies", ["gwd_companion_extended", "gwd_quests"], "gwd_quests", "order", withProblems),
    ]),
    mergeFile("configs\\misc\\task_manager.ltx", ["gwd_quests", "gwd_base_building"], "merged", [
      conflict("[tm_base_build]prior", ["gwd_quests", "gwd_base_building"], "gwd_base_building", "pair", false),
      conflict("[tm_base_build]reward_money", ["gwd_quests", "gwd_base_building"], "gwd_quests", "player", false),
    ]),
    mergeFile("scripts\\gw_trade.script", ["gwd_base_building", "gwd_companion_extended"], "merged_lines", []),
  ];
  const unresolved = merges.reduce((n, m) => n + m.unresolved, 0);
  return {
    gameRoot: root,
    reportPath: `${root}\\appdata\\logs\\addons_report.json`,
    reportExists: true,
    reportError: null,
    report: {
      format: 3,
      written: now,
      when: "content",
      contentBuilt: now - 5,
      addons: [
        { id: "gw_release", version: "0.5.5", addonType: "library", state: "loaded", reason: "" },
        { id: "gwd_companion_extended", version: "1.2.0", addonType: "script", state: "loaded", reason: "" },
        { id: "gwd_base_building", version: "0.9.1", addonType: "content", state: "loaded", reason: "" },
        { id: "gwd_quests", version: "2.0.0", addonType: "content", state: "loaded", reason: "" },
        { id: "anomalies_2", version: "2.0.3", addonType: "content", state: "failed", reason: "revoked by the catalog" },
      ],
      rules: [{ kind: "pair", winner: "gwd_base_building", file: "", atom: "", loser: "gwd_quests", applied: true, note: "" }],
      fileConflicts: [
        {
          file: "textures\\sky\\sky_9_cube.dds",
          winner: "my_textures",
          winnerLayer: "addons\\my_textures",
          addons: ["sky_hd", "my_textures"],
          layers: ["addons\\sky_hd", "addons\\my_textures"],
          resolvedBy: "order",
          note: "",
          playerWinner: null,
        },
      ],
      patchConflicts: [],
      merges,
      mergeSummary: {
        files: merges.length,
        merged: 3,
        fallback: 0,
        unresolved,
        patchStale: 0,
        rebased: 0,
        staleDelta: 0,
        guessed: 0,
        guessedAddons: 0,
        algo: "2",
        game: "v0.5.5",
        strict: false,
      },
      unread: 0,
    },
    reportNewer: false,
    addonsLtxPath: `${root}\\appdata\\addons.ltx`,
    addonsLtxError: null,
    rules: [
      { kind: "pair", target: "gwd_base_building", atom: "", value: "gwd_quests" },
      { kind: "atom", target: "configs\\misc\\task_manager.ltx", atom: "[tm_base_build]reward_money", value: "gwd_quests" },
    ],
    rulesChangedAfterReport: false,
    contentNotBuilt: false,
    strictLaunch: false,
    unresolved,
    gameRunning: false,
    engineAlgo: "2",
  };
}

export function mergeWarning() {
  const u = withProblems ? 1 : 0;
  return {
    reportExists: true,
    unresolved: u,
    fallback: 0,
    rebaseConflicts: 0,
    strictLaunch: false,
    written: Math.floor(Date.now() / 1000) - 3600,
    rulesChangedAfterReport: false,
    contentNotBuilt: false,
  };
}

export function mergePatchList() {
  return {
    patches: [
      {
        id: "patch_gwd_companion_extended_gwd_quests",
        dir: "D:\\Games\\GlobalWar\\Global War Dev\\addons\\patch_gwd_companion_extended_gwd_quests",
        name: "Совместимость компаньонов и квестов",
        targets: ["gwd_companion_extended", "gwd_quests"],
        enabled: true,
        listed: true,
        own: true,
        inactiveTargets: [],
        files: [{ file: "configs\\gameplay\\character_desc_general.xml", status: "ok", staleTargets: [], missingTargets: [], reason: "", ruleWinner: "" }],
      },
    ],
    mergeTool: "D:\\Games\\GlobalWar\\Global War Dev\\bin\\x64\\gw_merge.exe",
    gameTooOld: null,
    unavailable: false,
    unavailableReason: "",
    unavailableDetail: "",
  };
}

// --- Releases (developer) ----------------------------------------------------------------------------------------

export function engineSourceVersions(): EngineSourceVersion[] {
  return ["gw-2025.12.0", "gw-2025.11.1", "gw-2025.08.4"].map((version, i) => ({
    version,
    assets: [
      { name: `xray-${version}-release-windows-x64.zip`, size: (86 + i) * MB },
      { name: `xray-${version}-debug-windows-x64.zip`, size: (212 + i) * MB },
      { name: `xray-${version}-symbols-windows-x64.zip`, size: (640 + i) * MB },
    ],
  }));
}

export function patchCollectResult(): PatchCollectResult {
  return {
    patch_dir: "D:\\dev\\patches\\0.5.5-patch8",
    collect_mode: "git",
    deleted_files: ["gamedata/configs/misc/old_tasks.ltx"],
    base_tag: "v0.5.5-patch7",
    repos: [
      { repo_rel_path: ".", base_tag: "v0.5.5-patch7", status: "collected", changed: 214, deleted: 1 },
      { repo_rel_path: "gamedata/levels", base_tag: "v0.5.5-patch7", status: "no_changes", changed: 0, deleted: 0 },
    ],
    changed: 214,
    deleted: 1,
    fe_updated_fields: ["squad_size"],
    fe_fragment_entries: 12,
    breaks_saves: false,
    save_breaking_files: [],
  };
}

// --- Addon author ------------------------------------------------------------------------------------------------

export function authorTokenState() {
  return { hasToken: true, saved: true, masked: "ghp_****3f9a", launcherToken: true, encrypted: true };
}
