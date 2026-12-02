<script lang="ts">
  import { setupGlobalErrorHandlers } from "./errors";
  setupGlobalErrorHandlers();

  import "normalize.css";
  import "@fontsource/inter/cyrillic-400.css";
  import "@fontsource/inter/cyrillic-500.css";
  import "@fontsource/inter/cyrillic-600.css";
  import "@fontsource/inter/latin-400.css";
  import "@fontsource/inter/latin-500.css";
  import "@fontsource/inter/latin-600.css";
  import "@fontsource/oswald/cyrillic-500.css";
  import "@fontsource/oswald/cyrillic-600.css";
  import "@fontsource/oswald/latin-500.css";
  import "@fontsource/oswald/latin-600.css";
  import "./ui/tokens.css";

  import { fade, fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { invoke } from "@tauri-apps/api/core";
  import { _ } from "svelte-i18n";

  import Titlebar from "./Components/Shell/Titlebar.svelte";
  import Sidebar from "./Components/Shell/Sidebar.svelte";
  import Dock from "./Components/Shell/Dock.svelte";
  import Dialogs from "./Dialogs/index.svelte";

  import MainView from "./Views/Main.svelte";
  import SettingsView from "./Views/Settings.svelte";
  import PackView from "./Views/Pack.svelte";
  import UnpackView from "./Views/Unpack.svelte";
  import ReleasesView from "./Views/Releases.svelte";
  import RunParamsView from "./Views/RunParams.svelte";
  import KeybindingsView from "./Views/Keybindings.svelte";
  import VersionsView from "./Views/Versions.svelte";
  import VersionPageView from "./Views/VersionPage.svelte";
  import TokensView from "./Views/Tokens.svelte";
  import FactionSettingsView from "./Views/FactionSettings.svelte";
  import SlotsView from "./Views/Slots.svelte";
  import MergeView from "./Views/Merge.svelte";
  import AddonsView from "./Views/Addons.svelte";
  import AddonPageView from "./Views/AddonPage.svelte";
  import AddonAuthorView from "./Views/AddonAuthor.svelte";
  import DevView from "./Views/Dev.svelte";
  import NewsView from "./Views/News.svelte";
  import { initStartup } from "./lib/startup";
  import { initMedia } from "./lib/media";
  import { initLauncherUpdate } from "./lib/launcherUpdate";

  import { configReady, startupState, configLoadError } from "./store/main";
  import { currentView, routeParams, navDirection, goBack, goForward } from "./store/menu";
  import { selectedVersion } from "./store/upload";
  import { setAddonUpdates } from "./store/addons";
  import { checkAddonUpdates } from "./lib/addons";
  import { launcherBgUrl, sidebarCollapsed } from "./store/ui";

  // view id -> component. Dev tools (pack/unpack/releases/tokens) also open inside the "dev" hub.
  const views: Record<string, any> = {
    home: MainView,
    runParams: RunParamsView,
    keybindings: KeybindingsView,
    versions: VersionsView,
    version: VersionPageView,
    factionSettings: FactionSettingsView,
    addons: AddonsView,
    addon: AddonPageView,
    addonAuthor: AddonAuthorView,
    slots: SlotsView,
    merge: MergeView,
    dev: DevView,
    pack: DevView,
    unpack: DevView,
    releases: DevView,
    tokens: DevView,
    settings: SettingsView,
    news: NewsView,
  };

  initStartup();
  initMedia();
  void initLauncherUpdate();

  let bgLoadFailed = false;

  // Background art: load once local config is ready (etag match serves from disk).
  $effect(() => {
    if ($configReady) loadBackground();
  });
  // Retry once providers are confirmed reachable — the first attempt may fail on a dead provider.
  $effect(() => {
    if ($startupState.providers.status === "ok" && bgLoadFailed) loadBackground();
  });

  // Addon updates (11 §8.8): once per version chosen for launching, in the background.
  const addonUpdatesChecked = new Set<string>();
  $effect(() => {
    const version = $selectedVersion;
    if (!$configReady || !version || addonUpdatesChecked.has(version)) return;
    addonUpdatesChecked.add(version);
    checkAddonUpdates(version)
      .then((info) => setAddonUpdates(version, info.count, info.ids))
      .catch((e) => console.info("addons: update check", e));
  });

  async function loadBackground() {
    try {
      const bytes = await invoke<number[]>("get_launcher_bg");
      const blob = new Blob([new Uint8Array(bytes)], { type: "image/jpeg" });
      launcherBgUrl.set(URL.createObjectURL(blob));
      bgLoadFailed = false;
    } catch (err) {
      console.error("Failed to load background:", err);
      bgLoadFailed = true;
    }
  }

  let viewKey = $derived(`${$currentView}:${JSON.stringify($routeParams)}`);
  let isHome = $derived($currentView === "home");
  let dy = $derived($navDirection === "back" ? -12 : 12);

  // History like in a browser: mouse X1/X2 and Alt+←/→ (not under an open modal dialog).
  function dialogOpen() {
    return !!document.querySelector("dialog[open]");
  }
  function onMouseUp(e: MouseEvent) {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    if (dialogOpen()) return;
    if (e.button === 3) goBack();
    else goForward();
  }
  // Native drag & drop is off (tauri.conf `dragDropEnabled: false`) so drop zones get the files; a file dropped
  // anywhere else must not make the WebView open it in place of the launcher.
  function blockStrayDrop(e: DragEvent) {
    if (e.defaultPrevented) return; // a drop zone took it
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "none";
  }

  function onKeyDown(e: KeyboardEvent) {
    if (!e.altKey || e.ctrlKey || e.shiftKey || e.metaKey) return;
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    if (dialogOpen()) return;
    if (e.key === "ArrowLeft") goBack();
    else goForward();
  }
</script>

<svelte:window onmouseup={onMouseUp} onkeydown={onKeyDown} ondragover={blockStrayDrop} ondrop={blockStrayDrop} />

<div class="app ui-metal">
  <Titlebar />
  {#if $configLoadError}
    <div class="config-error-banner">
      {$_("app.dlg.configLoadError")}{$configLoadError}
    </div>
  {/if}
  <div class="body">
    <Sidebar bind:collapsed={$sidebarCollapsed} />
    <div class="column">
      <main class="content">
        {#key viewKey}
          <div class="view" in:fly={{ y: dy, duration: 180, easing: cubicOut }} out:fade={{ duration: 60 }}>
            <svelte:component this={views[$currentView] ?? MainView} />
          </div>
        {/key}
      </main>
      <Dock compact={!isHome} />
    </div>
  </div>
  <Dialogs />
</div>

<style>
  :global(#app) {
    height: 100vh;
    overflow: hidden;
    user-select: none;
  }
  .app {
    height: 100%;
    display: flex;
    flex-direction: column;
    text-align: left;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .column {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .content {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
  .view {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    overflow-x: hidden;
  }
  .config-error-banner {
    background-color: rgba(200, 60, 60, 0.85);
    color: #fff;
    padding: 8px 16px;
    font-size: var(--fs-sm);
    text-align: center;
  }
</style>
