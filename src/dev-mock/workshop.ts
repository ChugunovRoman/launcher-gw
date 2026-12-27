// Dev mock of the addon workshop (plans/addon_workshop/impl.md §3; vite --mode mock only): every workshop_* command
// with DEMO data like the frames (plans/addon_workshop/frames: vector_weapons, companion_plus, …, several statuses),
// `workshop-create-progress` events, and for the workshop folders: the test connection (addons_plan_local /
// addons_install_local kind link / addons_remove) and the author commands (author_check / author_pack / author_plan /
// author_publish with progress). Hooked into core.ts: `workshopIntercept` runs before the other handlers.
import { emitSync } from "./event";
import { isEmpty, isOffline, scenario } from "./scenario";
import * as fx from "./fixtures";

type Args = Record<string, any>;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const MB = 1024 * 1024;
const ROOT = "D:\\GW Addons";
const OFFICIAL = "Global-War-Addons";
const LOGIN = "ivan-petrov";
const TEMPLATE_VERSION = 3;

/** A demo square icon as an SVG data URL. The backend returns catalog/icon.webp as a WebP data URL. */
function icon(hue: number, glyph: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue},35%,30%)"/><stop offset="1" stop-color="hsl(${hue + 30},30%,12%)"/></linearGradient></defs><rect width="256" height="256" fill="url(#g)"/><rect x="18" y="18" width="220" height="220" fill="none" stroke="hsla(${hue},60%,70%,.35)" stroke-width="2"/><text x="128" y="160" font-family="Segoe UI,Arial" font-size="96" font-weight="700" text-anchor="middle" fill="hsla(${hue},70%,80%,.9)">${glyph}</text></svg>`;
  return `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(svg)))}`;
}

function shot(hue: number, n: number): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360"><rect width="640" height="360" fill="hsl(${hue},20%,16%)"/><path d="M0 280 L160 200 L300 260 L460 150 L640 240 L640 360 L0 360Z" fill="hsl(${hue},25%,24%)"/><circle cx="520" cy="80" r="34" fill="hsla(${hue},60%,70%,.4)"/><text x="24" y="44" font-family="Segoe UI,Arial" font-size="22" fill="hsla(0,0%,100%,.5)">DEMO ${n}</text></svg>`;
  return `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(svg)))}`;
}

type Addon = {
  path: string;
  exists: boolean;
  id: string;
  id_mismatch: boolean;
  name: string | null;
  version: string | null;
  type: string | null;
  icon: string | null;
  mode: "none" | "official" | "own" | "existing";
  repo: string | null;
  issue: number | null;
  git: { dirty: number; ahead: number; behind: number; has_git: boolean } | null;
  linked_versions: string[];
  template_update: boolean;
};

type Extra = {
  card: any;
  manifest: any;
  dirty: string[];
  log: { hash: string; message: string; author: string; date: string; pushed: boolean }[];
  app: any;
  releases: any[];
  findings: any[];
};

const iso = (minutesAgo: number) => new Date(Date.now() - minutesAgo * 60000).toISOString();
const hash = () => Array.from({ length: 40 }, () => "0123456789abcdef"[Math.floor(Math.random() * 16)]).join("");

function addon(id: string, name: string, version: string, type: string, extra: Partial<Addon> = {}): Addon {
  return {
    path: `${ROOT}\\${id}`,
    exists: true,
    id,
    id_mismatch: false,
    name,
    version,
    type,
    icon: null,
    mode: "none",
    repo: null,
    issue: null,
    git: { dirty: 0, ahead: 0, behind: 0, has_git: true },
    linked_versions: [],
    template_update: false,
    ...extra,
  };
}

function card(name: string, nameEn: string, summary: string, summaryEn: string, more: any = {}) {
  return {
    name: { ru: name, en: nameEn },
    summary: { ru: summary, en: summaryEn },
    tags: [],
    authors: LOGIN,
    maintainers: LOGIN,
    license: "CC-BY-NC-4.0",
    permission: "",
    homepage: "",
    source: "",
    donate: "",
    description: {},
    icon: null,
    screenshots: [],
    ...more,
  };
}

function manifest(id: string, version: string, type: string, more: any = {}) {
  return { id, version, type, api_min: "1.6.0", game: "Global-War-Dev", depends: [], load_after: [], conflicts: [], capabilities: [], lua_entry: type === "script" ? `${id}_main` : null, ...more };
}

const state = {
  root: isEmpty ? (null as string | null) : ROOT,
  hasToken: !isEmpty,
  gitName: isEmpty ? (null as string | null) : "Иван Петров",
  gitEmail: isEmpty ? (null as string | null) : "ivan.petrov@mail.ru",
  addons: [] as Addon[],
  extra: {} as Record<string, Extra>,
};

function put(a: Addon, x: Partial<Extra>) {
  state.addons.push(a);
  state.extra[a.id] = {
    card: card(a.name ?? a.id, "", "", ""),
    manifest: manifest(a.id, a.version ?? "0.1.0", a.type ?? "content"),
    dirty: [],
    log: [{ hash: hash(), message: `Create ${a.id} from the template`, author: LOGIN, date: iso(60 * 24 * 3), pushed: !!a.repo }],
    app: null,
    releases: [],
    findings: [],
    ...x,
  };
}

if (!isEmpty) {
  const vector = icon(28, "V");
  put(
    addon("vector_weapons", "Оружейный пак Вектор", "0.1.0", "script", {
      icon: vector,
      git: { dirty: 2, ahead: 0, behind: 0, has_git: true },
      linked_versions: [fx.DEV, fx.HARDCORE],
      template_update: true,
    }),
    {
      card: card("Оружейный пак Вектор", "Vector Weapons Pack", "Семь стволов «Вектор» с уникальной анимацией и модулями", "Seven Vector guns with unique animations and attachments", {
        tags: ["оружие", "геймплей", "анимации"],
        authors: "ivan-petrov, Сергей «Гром» Ковалёв",
        homepage: "https://ap-pro.ru/forums/topic/vector",
        source: "https://github.com/Global-War-Addons/vector_weapons",
        donate: "http://boosty.to/ivan-petrov",
        description: {
          ru: "## Оружейный пак «Вектор»\n\nСемь новых стволов на базе платформы «Вектор»:\n\n- **Вектор-9** — компактный ПП под 9×19\n- **Вектор-СР** — снайперская модификация\n- модули: прицелы, глушители, магазины\n\nТребует Global War 0.9.4+.",
        },
        icon: vector,
        screenshots: [shot(28, 1), shot(200, 2), shot(90, 3)],
      }),
      manifest: manifest("vector_weapons", "0.1.0", "script", {
        depends: ["gwd_weapons_core >= 1.0"],
        load_after: ["companion_plus", "armor_hd"],
        conflicts: ["old_vector_pack"],
        game: null,
      }),
      dirty: [" M catalog/catalog.ltx", "?? catalog/screenshots/03.jpg"],
      log: [{ hash: "a1f3c09e5d2b47a8c1f0e9d8b7a6c5d4e3f2a1b0", message: "Create vector_weapons from the template", author: LOGIN, date: iso(60 * 26), pushed: false }],
      findings: [
        { level: "warning", code: "package_long_path", message: "The path is 182 characters: inside the game folder it may exceed MAX_PATH.", path: "gamedata/textures/wpn/vector/wpn_vector_sr_scope_reticle_illuminated_bump#.dds" },
        { level: "warning", code: "catalog_http_link", message: "donate = http://boosty.to/ivan-petrov", path: "catalog/catalog.ltx" },
        { level: "note", code: "catalog_default_license", message: "CC-BY-NC-4.0 comes from the template.", path: "catalog/catalog.ltx" },
        { level: "warning", code: "manifest_no_game", message: "[addon] game is not set: the launcher does not install an addon without [addon] game.", path: "addon.ltx" },
      ],
    },
  );
  put(
    addon("companion_plus", "Компаньон+", "1.2.0", "script", {
      icon: icon(150, "К+"),
      mode: "official",
      repo: `${OFFICIAL}/companion_plus`,
      issue: 97,
      linked_versions: [fx.DEV, fx.HARDCORE],
    }),
    {
      releases: [
        { version: "1.2.0", status: "listed", reason: null, url: `https://github.com/${OFFICIAL}/companion_plus/releases/tag/v1.2.0`, date: iso(60 * 24 * 5) },
        { version: "1.1.0", status: "listed", reason: null, url: `https://github.com/${OFFICIAL}/companion_plus/releases/tag/v1.1.0`, date: iso(60 * 24 * 40) },
      ],
    },
  );
  put(addon("quiet_nights", "Тихие ночи", "0.3.0", "audio", { icon: icon(230, "☾"), mode: "official", repo: `${OFFICIAL}/quiet_nights`, issue: 120 }), {
    releases: [{ version: "0.3.0", status: "pending", reason: null, url: `https://github.com/${OFFICIAL}/quiet_nights/releases/tag/v0.3.0`, date: iso(40) }],
  });
  put(addon("trader_voices_ru", "Озвучка торговцев", "0.1.0", "localization", { mode: "official", issue: 142, git: { dirty: 0, ahead: 0, behind: 0, has_git: true } }), {
    app: { issue: 142, issue_state: "open", approved: false, rejected: false, repo_exists: false, invited: false, member: false },
  });
  put(addon("pda_extended", "Расширенный КПК", "0.2.0", "ui", { icon: icon(190, "PDA"), mode: "official", issue: 131 }), {
    app: { issue: 131, issue_state: "closed", approved: true, rejected: false, repo_exists: true, invited: true, member: false },
  });
  put(
    addon("armor_hd", "Броня HD", "2.0.1", "graphics", {
      icon: icon(60, "HD"),
      mode: "own",
      repo: `${LOGIN}/armor_hd`,
      git: { dirty: 3, ahead: 1, behind: 0, has_git: true },
      linked_versions: [fx.DEV],
    }),
    {
      dirty: [" M catalog/catalog.ltx", " M catalog/description.md", "?? catalog/screenshots/03.jpg"],
      log: [
        { hash: "7c2e1d4a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e", message: "Fix summary typo", author: LOGIN, date: iso(50), pushed: false },
        { hash: "e91b0aa1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7", message: "Add icon and two screenshots", author: LOGIN, date: iso(60 * 16), pushed: true },
        { hash: "3d5f2c8b7a6d5c4b3a2f1e0d9c8b7a6f5e4d3c2b", message: "Move card from the local folder", author: `${LOGIN}`, date: iso(60 * 20), pushed: true },
        { hash: "9a0e6b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a", message: "Fill catalog.ltx from the request #142", author: "github-actions[bot]", date: iso(60 * 20 + 5), pushed: true },
        { hash: "b04c711d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b", message: "Initial commit", author: "github-actions[bot]", date: iso(60 * 20 + 6), pushed: true },
      ],
    },
  );
  put(addon("night_vision_ng", "Ночное зрение", "0.4.0", "graphics", { mode: "official", issue: 138 }), {
    app: { issue: 138, issue_state: "closed", approved: false, rejected: true, repo_exists: false, invited: false, member: false },
  });
  put(addon("old_textures", "Старые текстуры", "1.0.0", "graphics", { exists: false, git: null }), {});
}

function find(path: string): Addon {
  const key = String(path ?? "").toLowerCase().replace(/[\\/]+$/, "");
  const a = state.addons.find((x) => x.path.toLowerCase() === key);
  if (!a) throw `WORKSHOP_ERR_NOT_FOUND: ${path}`;
  return a;
}

function syncGit(a: Addon) {
  const x = state.extra[a.id];
  if (a.git) {
    a.git.dirty = x.dirty.length;
    a.git.ahead = x.log.filter((c) => !c.pushed).length;
  }
}

function gitState(a: Addon) {
  const x = state.extra[a.id];
  syncGit(a);
  return {
    has_git: !!a.git?.has_git,
    branch: a.git?.has_git ? "main" : null,
    remote: a.repo ? `https://github.com/${a.repo}.git` : null,
    dirty: [...x.dirty],
    ahead: a.git?.ahead ?? 0,
    behind: 0,
  };
}

function envCheck() {
  const off = isOffline;
  const rows = [
    { id: "git", status: "ok", detail: "git version 2.47.1.windows.1", needed_for: "publish" },
    { id: "git_identity", status: state.gitName ? "ok" : "missing", detail: state.gitName ? `${state.gitName} <${state.gitEmail}>` : null, needed_for: "publish" },
    { id: "token", status: state.hasToken ? "ok" : "missing", detail: state.hasToken ? `${LOGIN} · classic` : null, needed_for: "publish" },
    { id: "token_rights", status: state.hasToken ? "ok" : "unknown", detail: state.hasToken ? "public_repo, workflow" : null, needed_for: "publish" },
    { id: "two_factor", status: "unknown", detail: null, needed_for: "info" },
    { id: "github", status: off ? "missing" : "ok", detail: off ? "error sending request (api.github.com)" : "57 / 60", needed_for: "publish" },
    { id: "root", status: state.root ? "ok" : "missing", detail: state.root ? `${state.root} · 212 GB` : null, needed_for: "create" },
    { id: "game", status: isEmpty ? "missing" : "ok", detail: isEmpty ? null : `${fx.DEV} +2`, needed_for: "test" },
    { id: "api", status: "unknown", detail: "1.6.0", needed_for: "info" },
  ];
  return {
    rows,
    can_create: !!state.root,
    can_publish: state.hasToken && !off && !!state.gitName,
    git_version: "2.47",
    git_name: state.gitName,
    git_email: state.gitEmail,
    login: state.hasToken ? LOGIN : null,
    token_kind: state.hasToken ? "classic" : null,
    scopes: state.hasToken ? ["public_repo"] : null,
    root: state.root,
    api_version: "1.6.0",
  };
}

const RESERVED = ["index", "template", "sdk", "core", "addons", "global_war", "globalwar"];

function bump(v: string, part: string): string {
  const m = /^(\d+)\.(\d+)\.(\d+)/.exec(v) ?? ["", "0", "1", "0"];
  let [a, b, c] = [Number(m[1]), Number(m[2]), Number(m[3])];
  if (part === "major") [a, b, c] = [a + 1, 0, 0];
  else if (part === "minor") [b, c] = [b + 1, 0];
  else c += 1;
  return `${a}.${b}.${c}`;
}

async function create(req: any) {
  const id = String(req.id);
  const path = `${String(req.root).replace(/[\\/]+$/, "")}\\${id}`;
  const step = async (s: string, detail: string, ms = 320, final: "ok" | "skip" = "ok") => {
    emitSync("workshop-create-progress", { step: s, state: "running", detail: null });
    await sleep(ms);
    emitSync("workshop-create-progress", { step: s, state: final === "ok" ? "done" : "skipped", detail });
  };
  if (state.addons.some((a) => a.id === id)) throw `WORKSHOP_ERR_ID_TAKEN: ${id}`;
  await step("folder", path, 200);
  await step("template", `template v${TEMPLATE_VERSION} · addon.ltx, catalog/catalog.ltx, catalog/description.md, README.md, .github/workflows/*, .gitignore`, 400);
  await step("fill", req.type === "script" ? `id, type, name, authors, license · gamedata\\scripts\\${id}_main.script, [lua] entry` : "id, type, name, authors, license", 260);
  await step("git", `git init --initial-branch=main · git add addon.ltx catalog README.md .github .gitignore · git commit -m "Create ${id} from the template"`, 700);
  const a = addon(id, req.name, "0.1.0", req.type, { path, mode: "none" });
  put(a, {
    card: card(req.name, req.name_en ?? "", req.summary ?? "", "", { authors: req.authors ?? "", maintainers: req.maintainer ?? "", license: req.license, description: { "": req.description ?? "" } }),
    manifest: manifest(id, "0.1.0", req.type, { game: req.game ?? "Global-War-Dev" }),
  });
  await step("list", "workshop.addons", 150);
  return a;
}

async function authorProgress(stage: string, asset: string, steps: number, ms: number) {
  for (let i = 1; i <= steps; i++) {
    await sleep(ms);
    emitSync("addon-author-progress", { stage, asset, done: i, total: steps });
  }
}

let opSeq = 100;

const handlers: Record<string, (a: Args) => unknown> = {
  workshop_env_check: () => envCheck(),
  workshop_game_releases: () => ["Global-War-Dev", "0.4-Alpha"],
  workshop_set_git_identity: ({ name, email }) => {
    state.gitName = name;
    state.gitEmail = email;
    return envCheck();
  },
  workshop_set_root: ({ path }) => {
    if (/\\GlobalWar\\/i.test(path)) throw `WORKSHOP_ERR_ROOT_IN_GAME: ${path}`;
    state.root = path;
    return envCheck();
  },
  workshop_list: () => state.addons.map((a) => (syncGit(a), { ...a, linked_versions: [...a.linked_versions] })),
  workshop_check_id: ({ id }) => {
    const v = String(id ?? "");
    return {
      format_ok: /^[a-z0-9_]{1,64}$/.test(v),
      reserved: v.startsWith("gw_") || RESERVED.includes(v),
      folder_taken: v === "test_addon",
      workshop_taken: state.addons.some((a) => a.id === v),
      catalog_taken: isOffline ? null : ["companion_plus", "gwd_quests", "gwd_companion_extended"].includes(v),
    };
  },
  workshop_create: ({ request }) => create(request),
  workshop_import: ({ path }) => {
    const id = String(path).split(/[\\/]/).pop()!.toLowerCase().replace(/[^a-z0-9_]/g, "_");
    if (state.addons.some((a) => a.id === id)) throw `WORKSHOP_ERR_DUPLICATE: ${id}`;
    const a = addon(id, id, "0.1.0", "content", { path });
    put(a, {});
    return a;
  },
  workshop_forget: ({ path }) => {
    const a = find(path);
    state.addons = state.addons.filter((x) => x !== a);
    return null;
  },
  workshop_relocate: ({ oldPath, newPath }) => {
    const a = find(oldPath);
    a.path = newPath;
    a.exists = true;
    a.git = { dirty: 0, ahead: 0, behind: 0, has_git: true };
    return { ...a };
  },
  workshop_delete: ({ path, force }) => {
    const a = find(path);
    if (!force && state.extra[a.id].log.some((c) => !c.pushed) && a.repo) throw "WORKSHOP_ERR_UNPUSHED: 1";
    state.addons = state.addons.filter((x) => x !== a);
    return null;
  },
  workshop_read_card: ({ path }) => structuredClone(state.extra[find(path).id].card),
  workshop_save_card: ({ path, card: c, images }) => {
    const a = find(path);
    const x = state.extra[a.id];
    const icon = images?.icon === null || images?.icon === undefined ? x.card.icon : images.icon || null;
    const screenshots = images?.screenshots ?? x.card.screenshots;
    x.card = { ...structuredClone(c), icon, screenshots: [...screenshots] };
    a.name = x.card.name.ru || x.card.name.en || a.id;
    a.icon = x.card.icon;
    if (a.git?.has_git && !x.dirty.includes(" M catalog/catalog.ltx")) x.dirty.push(" M catalog/catalog.ltx");
    syncGit(a);
    return structuredClone(x.card);
  },
  workshop_read_manifest: ({ path }) => structuredClone(state.extra[find(path).id].manifest),
  workshop_save_manifest: ({ path, manifest: m }) => {
    const a = find(path);
    const x = state.extra[a.id];
    x.manifest = structuredClone(m);
    a.version = m.version;
    a.type = m.type;
    if (a.git?.has_git && !x.dirty.includes(" M addon.ltx")) x.dirty.push(" M addon.ltx");
    syncGit(a);
    return structuredClone(x.manifest);
  },
  workshop_open_path: () => null,
  workshop_bump_version: ({ path, part }) => {
    const a = find(path);
    const x = state.extra[a.id];
    x.manifest.version = bump(x.manifest.version, part);
    a.version = x.manifest.version;
    if (!x.dirty.includes(" M addon.ltx")) x.dirty.push(" M addon.ltx");
    return structuredClone(x.manifest);
  },
  workshop_template_diff: ({ path }) => {
    find(path);
    return {
      from: 2,
      to: TEMPLATE_VERSION,
      files: [
        {
          path: ".github/workflows/validate.yml",
          state: "changed",
          old: "name: validate\non: [push, pull_request]\njobs:\n  validate:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v3\n      - run: python -m gwcat validate .",
          new: "name: validate\non: [push, pull_request]\njobs:\n  validate:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - uses: actions/setup-python@v5\n      - run: python -m gwcat validate . --strict",
        },
        { path: ".github/dependabot.yml", state: "new", old: null, new: "version: 2\nupdates:\n  - package-ecosystem: github-actions\n    directory: /\n    schedule:\n      interval: monthly" },
        { path: ".github/workflows/publish.yml", state: "same", old: "name: publish", new: "name: publish" },
        { path: ".gitattributes", state: "user_changed", old: "* text=auto eol=lf\n*.dds binary", new: "* text=auto eol=lf\n*.dds binary\n*.ogg binary" },
        { path: ".gitignore", state: "blocked", old: "*\n!addon.ltx\n!catalog/**", new: "gamedata/\n" },
      ],
    };
  },
  workshop_template_apply: ({ path, files }) => {
    const a = find(path);
    a.template_update = false;
    const x = state.extra[a.id];
    x.log.unshift({ hash: hash(), message: `Update template files to v${TEMPLATE_VERSION}`, author: LOGIN, date: new Date().toISOString(), pushed: false });
    console.info("[mock] template apply:", files);
    syncGit(a);
    return { ...a };
  },
  workshop_git_status: ({ path }) => gitState(find(path)),
  workshop_git_commit_push: async ({ path, message }) => {
    const a = find(path);
    if (!state.hasToken) throw "AUTHOR_ERR_NO_TOKEN";
    await sleep(500);
    const x = state.extra[a.id];
    if (x.dirty.length) x.log.unshift({ hash: hash(), message, author: LOGIN, date: new Date().toISOString(), pushed: true });
    x.dirty = [];
    for (const c of x.log) c.pushed = true;
    return gitState(a);
  },
  workshop_git_pull: async ({ path }) => {
    const a = find(path);
    await sleep(400);
    if (state.extra[a.id].dirty.length) throw "WORKSHOP_ERR_DIRTY";
    return gitState(a);
  },
  workshop_git_log: ({ path, limit }) => state.extra[find(path).id].log.slice(0, Number(limit) || 10).map((c) => ({ ...c })),
  workshop_application_url: ({ path, maintainer }) => {
    const a = find(path);
    const c = state.extra[a.id].card;
    const q = new URLSearchParams({
      template: "new-addon.yml",
      title: `New addon: ${a.id}`,
      addon_id: a.id,
      type: a.type ?? "",
      name: c.name.ru ?? "",
      summary: c.summary.ru ?? "",
      license: c.license,
      authors: c.authors,
      maintainer: maintainer ?? "",
    });
    return `https://github.com/${OFFICIAL}/index/issues/new?${q.toString()}`;
  },
  workshop_application_status: ({ path }) => {
    const a = find(path);
    if (isOffline) throw "WORKSHOP_ERR_NETWORK: api.github.com";
    const x = state.extra[a.id];
    return x.app ?? { issue: a.issue, issue_state: a.issue ? "open" : null, approved: false, rejected: false, repo_exists: false, invited: false, member: false };
  },
  workshop_accept_invitation: async ({ path }) => {
    const a = find(path);
    await sleep(400);
    const x = state.extra[a.id];
    x.app = { ...(x.app ?? {}), invited: false, member: true, repo_exists: true, approved: true };
    return x.app;
  },
  workshop_create_own_repo: async ({ path }) => {
    const a = find(path);
    if (!state.hasToken) throw "AUTHOR_ERR_NO_TOKEN";
    await sleep(600);
    a.mode = "own";
    a.repo = `${LOGIN}/${a.id}`;
    for (const c of state.extra[a.id].log) c.pushed = true;
    syncGit(a);
    return { ...a };
  },
  workshop_link_repo: async ({ path, repo }) => {
    const a = find(path);
    await sleep(700);
    a.repo = repo;
    if (a.mode === "none") a.mode = "existing";
    const x = state.extra[a.id];
    x.log.unshift({ hash: hash(), message: "Move card from the local folder", author: LOGIN, date: new Date().toISOString(), pushed: true });
    x.dirty = [];
    syncGit(a);
    return { ...a };
  },
  workshop_release_status: ({ path }) => {
    if (isOffline) throw "WORKSHOP_ERR_NETWORK: raw.githubusercontent.com";
    const a = find(path);
    const x = state.extra[a.id];
    if (a.mode === "own") return x.releases.map((r) => ({ ...r, status: "github" }));
    return x.releases.map((r) => ({ ...r }));
  },
  workshop_set_mode: ({ path, mode }) => {
    const a = find(path);
    if (a.repo) throw "WORKSHOP_ERR_REPO_LINKED";
    a.mode = mode;
    if (mode === "none") state.extra[a.id].app = null;
    return { ...a };
  },
};

/** The author commands for a workshop folder (the core handlers answer for any other folder). */
function authorFor(cmd: string, args: Args): { handled: boolean; value?: unknown } {
  const folder = String(args.folder ?? args.request?.folder ?? "");
  const repo = String(args.request?.repo ?? args.repo ?? "");
  const byFolder = state.addons.find((a) => a.path.toLowerCase() === folder.toLowerCase());
  const byRepo = state.addons.find((a) => a.repo && a.repo === repo);
  const a = byFolder ?? byRepo;
  if (!a) return { handled: false };
  const x = state.extra[a.id];
  const m = x.manifest;
  const check = () => ({
    folder: a.path,
    manifestSha256: JSON.stringify(m), // Stand-in for the backend digest. Only equality matters here.
    manifest: { id: a.id, version: m.version, typeName: m.type, apiMin: m.api_min ?? "", depends: m.depends.join(", "), hasPlugin: false, luaEntry: m.lua_entry ?? "", caps: m.capabilities },
    card: {
      name: x.card.name,
      summary: x.card.summary,
      tags: x.card.tags,
      license: x.card.license,
      maintainers: x.card.maintainers.split(",").map((s: string) => s.trim()).filter(Boolean),
      descriptions: Object.keys(x.card.description).filter((k) => x.card.description[k]),
      icon: !!x.card.icon,
      screenshots: x.card.screenshots.length,
    },
    catalogFolder: `${a.path}\\catalog`,
    fileCount: 48,
    totalSize: 3.2 * MB,
    excluded: [".git", ".vscode"],
    findings: x.findings,
    errors: x.findings.filter((f) => f.level === "error").length,
    tag: `v${m.version}`,
  });
  const pack = (compression: string) => ({
    id: a.id,
    version: m.version,
    tag: `v${m.version}`,
    compression,
    partMax: 2047 * MB,
    folder: a.path,
    outDir: `C:\\Users\\demo\\AppData\\Roaming\\gw-launcher\\author\\${a.id}-${m.version}`,
    unpackedSize: 96 * MB,
    assets: [{ name: `${a.id}-${m.version}.zip`, path: "", size: 84 * MB, sha256: "9f2c4be1a0d3c5e7f9a1b3c5d7e9f1a3b5c7d9e1f3a5b7c9d1e3f5a7b9c1d3e5", files: 312 }],
    reused: false,
  });
  const operation = (kind: "pack" | "publish", running: boolean, extra: any = {}) => ({
    id: opSeq,
    kind,
    addon: a.id,
    version: m.version,
    folder: a.path,
    startedAt: Date.now(),
    finishedAt: running ? null : Date.now(),
    running,
    cancelRequested: false,
    progress: null,
    packParams: null,
    publishRequest: null,
    packed: null,
    packView: null,
    report: null,
    error: null,
    ...extra,
  });
  switch (cmd) {
    case "author_check":
      return { handled: true, value: check() };
    case "author_pack":
      return {
        handled: true,
        value: (async () => {
          opSeq++;
          emitSync("addon-author-operation", operation("pack", true));
          await authorProgress("pack", `${a.id}-${m.version}.zip`, 6, 220);
          await authorProgress("hash", `${a.id}-${m.version}.zip`, 2, 150);
          const view = { check: check(), pack: pack(args.compression ?? "deflate") };
          emitSync("addon-author-operation", operation("pack", false, { packView: view }));
          return view;
        })(),
      };
    case "author_plan": {
      const tag = `v${m.version}`;
      const listed = x.releases.some((r) => r.version === m.version);
      return {
        handled: true,
        value: {
          repo: { fullName: a.repo, defaultBranch: "main", private: false, canPush: true },
          plan: {
            tag,
            release: listed ? "published" : "create",
            releaseUrl: listed ? `https://github.com/${a.repo}/releases/tag/${tag}` : "",
            steps: [{ name: `${a.id}-${m.version}.zip`, action: listed ? "skip" : "upload", localSize: 84 * MB, remoteSize: listed ? 84 * MB : null, reason: listed ? "same" : "missing" }],
            otherAssets: [],
            willPublish: !args.request?.options?.keepDraft,
            uploadBytes: listed ? 0 : 84 * MB,
            blocked: "",
            upToDate: listed,
            releasePrerelease: null,
          },
          pack: pack("deflate"),
        },
      };
    }
    case "author_publish":
      return {
        handled: true,
        value: (async () => {
          opSeq++;
          console.info("[mock] author_publish target_commitish:", args.request?.options?.targetCommitish);
          emitSync("addon-author-operation", operation("publish", true));
          await authorProgress("release", "", 1, 300);
          await authorProgress("upload", `${a.id}-${m.version}.zip`, 12, 260);
          await authorProgress("verify", `${a.id}-${m.version}.zip`, 1, 300);
          await authorProgress("publish", "", 1, 200);
          const tag = `v${m.version}`;
          const report = { tag, releaseUrl: `https://github.com/${a.repo}/releases/tag/${tag}`, created: true, uploaded: [`${a.id}-${m.version}.zip`], skipped: [], replaced: [], deleted: [], published: true, draft: false };
          x.releases.unshift({ version: m.version, status: "pending", reason: null, url: report.releaseUrl, date: new Date().toISOString() });
          emitSync("addon-author-operation", operation("publish", false, { report }));
          return report;
        })(),
      };
    case "author_get_operation":
      return { handled: false };
  }
  return { handled: false };
}

/** The test connection of a workshop folder (addons_* commands): the addons mock has no state per version. */
function connectionFor(cmd: string, args: Args): { handled: boolean; value?: unknown } {
  if (cmd === "addons_plan_local" || cmd === "addons_install_local") {
    if (args.kind !== "link") return { handled: false };
    const a = state.addons.find((x) => x.path.toLowerCase() === String(args.path ?? "").toLowerCase());
    if (!a) return { handled: false };
    const version = String(args.versionName ?? fx.DEV);
    // companion_plus is installed from the catalog: the connection replaces it (plan §6.1)
    const replaces = a.id === "companion_plus" ? { version: "1.2.0", source: "index", catalog: "official" } : null;
    const m = state.extra[a.id].manifest;
    if (cmd === "addons_install_local") {
      if (a.id_mismatch || m.id !== args.expectedId) throw `WORKSHOP_ERR_ID_MISMATCH: ${m.id}`;
      if (!a.linked_versions.includes(version)) a.linked_versions.push(version);
      return { handled: true, value: { done: [{ id: a.id, version: a.version ?? "", action: "install" }], warnings: [] } };
    }
    const warnings = [];
    if (!m.game) warnings.push({ id: "app.addons.warnings.noGame", addon: a.id, detail: m.version });
    if (m.depends?.length) warnings.push({ id: "app.addons.warnings.missingDependencies", addon: a.id, detail: m.depends.join(", ") });
    if (replaces) warnings.push({ id: "app.addons.warnings.replacesInstall", addon: a.id, detail: replaces.version });
    return {
      handled: true,
      value: {
        kind: "link",
        path: a.path,
        id: m.id,
        version: a.version ?? "",
        typeName: a.type ?? "",
        root: "",
        files: 48,
        unpackedSize: 3.2 * MB,
        compat: { ok: true },
        hasPlugin: false,
        replaces,
        catalogVersion: replaces ? "1.2.0" : null,
        warnings,
      },
    };
  }
  if (cmd === "addons_remove") {
    const version = String(args.versionName ?? fx.DEV);
    const a = state.addons.find((x) => x.id === args.id && x.linked_versions.includes(version));
    if (args.expectedLinkPath != null && (!a || a.id_mismatch || state.extra[a.id].manifest.id !== a.id || a.path !== args.expectedLinkPath)) {
      throw `ADDONS_ERR_LINK_CHANGED: ${args.id}`;
    }
    if (!a) return { handled: false };
    a.linked_versions = a.linked_versions.filter((v) => v !== version);
    return { handled: true, value: [] };
  }
  return { handled: false };
}

/** Called by core.ts `invoke` before every other handler. */
export async function workshopIntercept(cmd: string, args: Args): Promise<{ handled: boolean; value?: unknown }> {
  if (cmd.startsWith("workshop_")) {
    const h = handlers[cmd];
    if (!h) {
      console.warn(`[mock] workshop: unknown command '${cmd}'`, args);
      return { handled: true, value: null };
    }
    await sleep(cmd === "workshop_check_id" ? 120 : 30);
    return { handled: true, value: await h(args) };
  }
  if (cmd === "author_token_state") return { handled: true, value: tokenState() };
  if (cmd === "author_set_token") {
    state.hasToken = !!String(args.token ?? "").trim();
    return { handled: true, value: tokenState() };
  }
  if (cmd.startsWith("author_")) {
    const r = authorFor(cmd, args);
    if (r.handled) r.value = await r.value;
    return r;
  }
  if (cmd.startsWith("addons_")) return connectionFor(cmd, args);
  return { handled: false };
}

function tokenState() {
  return state.hasToken ? fx.authorTokenState() : { hasToken: false, saved: false, masked: "", launcherToken: true, encrypted: true };
}

export const workshopCommands = (): string[] => Object.keys(handlers).sort();

const w = window as any;
w.__mock = w.__mock ?? {};
w.__mock.workshop = state;
void scenario;
