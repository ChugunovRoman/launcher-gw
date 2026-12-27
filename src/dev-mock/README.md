# dev-mock — лаунчер в обычном браузере

Мок-слой Tauri: фронтенд запускается без Rust-бэкенда и рендерит все экраны с демо-данными.
Нужен для визуальной проверки UI (в т.ч. headless-скриншотов), не для логики.

## Запуск

```powershell
npx.cmd vite --mode mock            # http://localhost:1420
npx.cmd vite --mode mock --port 1430
```

В режиме `mock` `vite.config.js` подменяет (`resolve.alias`) модули Tauri на файлы этой папки:

| Модуль | Файл |
|---|---|
| `@tauri-apps/api/core` | `core.ts` — `invoke` с таблицей команд |
| `@tauri-apps/api/event` | `event.ts` — шина событий в памяти |
| `@tauri-apps/api/window` | `window.ts` — окно с no-op методами |
| `@tauri-apps/api/app` | `app.ts` — `getVersion()` → `0.3.7` |
| `@tauri-apps/api/path` | `path.ts` — `sep`/`join` в стиле Windows |
| `@tauri-apps/plugin-shell`, `plugin-dialog`, `plugin-clipboard-manager`, `plugin-window-state`, `tauri-plugin-window-state-api` | `plugins.ts` |

В любом другом режиме (`vite dev`, `vite build`, `tauri dev/build`) алиасов нет, и в бандл ничего из `dev-mock` не попадает.

## Параметры URL

Для проверки пагинации и загрузки иконок откройте `?view=addons&catalogSize=10000`. Принимается от 1 до 10 000 карточек. В этом режиме дисковый кэш считается пустым.

| Параметр | Значения |
|---|---|
| `?scenario=` | `default` (по умолчанию), `clean`, `empty`, `offline`, `downloading` |
| `?view=` | имя экрана для `openSection()` / `currentView` из `src/store/menu.ts`: `home`, `versions`, `addons`, `runParams`, `keybindings`, `factionSettings`, `slots`, `merge`, `settings`, `releases`, `pack`, `unpack`, `tokens`, `addonAuthor`… |
| `?params=` | JSON с параметрами маршрута для `?view` (страницы-детали), например `?view=addon&params={"id":"gwd_quests"}` |
| `?restartDialog=1` | `update` вернёт `true`: диалог «лаунчер обновлён, перезапустить?» |
| `?lang=en` | язык из `get_lang` / конфига |

Если роутер поменяют и `store/menu.ts` пропадёт или сменит вид, `?view` просто ничего не делает.

### Сценарии

- **default** — 4 установленные версии (выбрана «Global War Dev» 0.5.5-patch5, «Global War 0.5.4», «GW Hardcore», «GlobalWar» рядом с лаунчером), 3 версии для скачивания. Три проблемы: 2 патча для Global War Dev (patch6 — следующий, меняет настройки редактора фракций; patch7 — ломает сохранения), скачан лаунчер 0.3.8, плагин «Минималистичный HUD» ждёт согласия. В аддонах есть 2 обновления, 1 отозванный аддон, 2 конфликта файлов, недоступный сторонний источник.
- **clean** — всё в порядке: патчей нет, лаунчер актуален, плагины одобрены, конфликтов нет.
- **empty** — нет установленных версий; команды аддонов, слотов и merge отвечают ошибкой `*_ERR_NO_VERSION`.
- **offline** — провайдеры недоступны (`startup-state` с ошибкой), проверка обновлений лаунчера и аддонов падает, каталог аддонов из кэша (`catalogError`), фон — запасной `/static/bg.jpg`.
- **downloading** — как default, плюс каждые 400 мс события `patch-install-progress` / `patch-install-log` (установка 0.5.5-patch6 в Global War Dev) и `download-launcher-status` (загрузка лаунчера 0.3.8).

## Консоль браузера

```js
__mock.emit("patch-install-progress", { stage: "download", version: "Global War Dev", file: "p.zip", file_progress: 40, total_progress: 40 })
__mock.events()          // события, на которые сейчас подписан код
__mock.commands()        // команды, на которые отвечает мок (кроме addons_*)
await __mock.invoke("get_config")
__mock.openView("addons")
__mock.scenario
```

## Файлы

- `core.ts` — `invoke`: таблица обработчиков; неизвестная команда → `console.warn` + `null`.
- `addons.ts` — команды `addons_*`: каталог из 13 карточек, 10 установленных, детали с описанием, 4 скриншотами (SVG-заглушки через `addons_get_media`) и историей версий.
- `fixtures.ts` — версии, манифесты, патчи, конфиг, профили клавиш, движок, редактор фракций, слоты, отчёт merge.
- `timeline.ts` — события «бэкенда» после старта по сценарию и обработка `?view`.
- `scenario.ts` — разбор параметров URL.

Новая команда бэкенда: добавить обработчик в `handlers` в `core.ts` (данные — в `fixtures.ts`), иначе в консоли будет предупреждение `[mock] invoke: unknown command`.

## Скриншоты

`scripts/ui-shots.ps1` сам поднимает `vite --mode mock`, снимает headless Edge и гасит сервер:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\ui-shots.ps1 -Shots "default","scenario=empty","view=addons","scenario=offline&view=versions" -OutDir C:\temp\shots
```
