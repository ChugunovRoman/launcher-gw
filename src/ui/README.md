# GWD Launcher UI — design system and rules (redesign 2026)

Plan and decisions: `plans/launcher_redesigne/plan.md` (§3–§8, §13–§14).
Approved look: `plans/launcher_redesigne/gate2/home_B4/Лаунчер Global War Dev в Зоне.png` + `Эталон.jpg`.
Wireframes of every screen: `plans/launcher_redesigne/concepts/<screen>/<A|B|C|D>/<id>.html` + `concepts.md`.

## Visual language
Dark worn metal, near-opaque panels, 1px hairlines, 45° chamfers, **no thick borders**.
Amber = the main action and active state. Steel blue = values (versions, numbers). Red = problems. Green = ok.
Headings: Oswald, uppercase, letter-spacing. Body: Inter. Icons: `lucide-svelte`, `strokeWidth` 1.5–1.8.

## Tokens (`tokens.css`, global)
Colors `--c-*`, fonts `--f-*`, sizes `--fs-*`, spacing `--sp-*`, layout `--titlebar-h --sidebar-w --dock-h`.
Never hard-code colors in components — use tokens. Global helper classes:
- `.ui-chamfer` (panel with chamfer + hairline; vars `--_cut --_line --_fill`), `.ui-metal` (textured bg)
- `.ui-caption` (+`.danger`) — panel caption with the amber tick
- `.ui-muted .ui-dim .ui-value .ui-danger .ui-ok .ui-mono .ui-link .ui-hr`
- form controls: `.ui-input`, `.ui-select`, `.ui-check` (label wrapping a checkbox/radio), `.ui-table`

## Components (`import { ... } from "../ui"`)
- `UiButton` — `variant: primary|secondary|ghost|danger|outline-danger`, `size: sm|md|lg`, `icon` (lucide component), `loading`, `full`, snippet `sub` (second line). Only ONE primary (amber) button per area.
- `Panel` — `title`, `tone: default|danger|flat`, `actions` snippet, `chamfer`, `pad`.
- `Badge` — `tone: neutral|amber|red|green|blue`, `solid`, `round`.
- `ProgressBar` — `value` 0..100 or `null` (indeterminate), `tone`, `height` (thin, default 4).
- `Tabs` — `items: {id,label,badge?,badgeTone?,hidden?}[]`, `bind:value`.
- `Alert` — `tone: info|warn|error|ok`, `title`, `text`, `actions` snippet, `onclose`.
- `PageHeader` — `title`, `overline`, `subtitle`, `crumbs`, `back` (uses the history stack), `actions`.
- `Toggle`, `EmptyState`, `Cover` (`kind: cover|banner|news|shot`, `path` of an index/local image or `src`; without an image — the "No data" plate, `placeholder="blank"` for decorative backgrounds), `ZoomPan` (wheel zoom + drag for lightboxes).

## Shell (do not re-implement)
`App.svelte` = Titlebar + Sidebar (registry `lib/nav.ts`) + content area + Dock.
Each view renders inside an absolutely positioned scroll container: a view must NOT set `height: 100vh` and must not add its own window background. Use padding `20px 24px` for page content. Views are full pages; modals only for confirmations / processes.

## Navigation (`store/menu.ts`)
- `openSection(view)` — sidebar jump (clears history).
- `navigate(view, params)` — go deeper; detail views read `$routeParams`.
  - version page: `navigate("version", { name })`
  - addon page: `navigate("addon", { id, source, versionName })`
  - dev hub tab: `navigate("dev", { tab })` or legacy views `pack|unpack|releases|tokens`
- `goBack()`, `canGoBack`; `currentView.select(view)` still works (= navigate).

## Shared data
- `lib/patchCheck.ts` — `checkVersionPatches(name)`, `checkAllInstalled(selected)`, store `patchChecks` (full result per version), helpers `missingPatches`, `missingSize`. The count also goes to `patchCheckResults` (badges).
- `store/ui.ts` — `launcherBgUrl` (hero art from the server), `sidebarCollapsed`.
- `lib/links.ts` — community links.

## Localization
No user-visible literals in markup. New strings go to **your own fragment files**:
`src/locales/ui/ru/<feature>.json` and `src/locales/ui/en/<feature>.json`, keys under `ui.<feature>.*`
(they are merged automatically by `init.ts`). Do not edit `locales/ru.json`/`en.json` except to reuse existing keys.
Russian strings are longer — let text wrap or ellipsize, never overflow.

## Behaviour must be preserved
Restyling must not lose a single function, Tauri command, event listener or state. Move logic into `lib/` or child components when splitting big views, but do not change backend calls.

## Checks
- `npx.cmd svelte-check --tsconfig ./tsconfig.json` — 0 errors (warnings may stay).
- Visual: browser mock (`npx.cmd vite --mode mock`, see `src/dev-mock/README.md`) + `scripts/ui-shots.ps1`.
- Do not run `vite build` concurrently with other agents (it writes `build/`).
