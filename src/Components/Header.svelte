<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getVersion } from "@tauri-apps/api/app";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { saveWindowState, StateFlags } from "@tauri-apps/plugin-window-state";
  import { _ } from "svelte-i18n";
  import { locale } from "svelte-i18n";

  import { X, Minus, Minimize2, Maximize2, RefreshCw } from "lucide-svelte";
  import { Lang } from "../consts";
  import {
    connectStatus,
    fontColor,
    launcherDwnNeedUpdate,
    launcherDwnProgress,
    launcherDwnVersion,
    newLauncherVersionDownloaded,
    startupState,
  } from "../store/main";
  import Progress from "./Progress.svelte";
  import Spin from "./Spin.svelte";

  let isMaximized = $state(false);
  let version = $state("0.1.0");

  let langs = $state([Lang.Ru, Lang.En]);
  let currentLangIndex = $state(0);
  let langIconPath = $derived(`/static/lang/${langs[currentLangIndex]}.png`);

  const window = getCurrentWindow();

  const windowMoveHandler = async () => {
    isMaximized = await window.isMaximized();
  };

  onMount(() => {
    const listeners = [window.onMoved(windowMoveHandler), window.onResized(windowMoveHandler)];
    void windowMoveHandler();
    return () => {
      for (const listener of listeners) void listener.then((unsubscribe) => unsubscribe()).catch(console.error);
    };
  });

  const closeWindowHandler = async () => {
    await invoke("app_exit");
  };
  const minimizeWindowHandler = () => window.minimize();
  const toggleMaximizeHandler = async () => {
    await window.toggleMaximize();

    isMaximized = await window.isMaximized();

    await saveWindowState(StateFlags.ALL);
  };
  const toggleLang = async () => {
    currentLangIndex++;
    if (currentLangIndex >= langs.length) currentLangIndex = 0;

    const lang = langs[currentLangIndex];
    $locale = lang;

    await invoke<string>("set_lang", { lang });
  };

  async function loadLang() {
    const lang = await invoke<Lang>("get_lang");
    currentLangIndex = langs.indexOf(lang);
    $locale = lang;
    console.log("loadLang: ", lang, currentLangIndex);
  }

  function restartAppHandler() {
    invoke("restart_app");
  }

  onMount(async () => {
    version = await getVersion();
    console.log("version: ", version);
    loadLang();
  });

  $effect(() => {
    if ($newLauncherVersionDownloaded !== "" && version !== "0.1.0" && version === $newLauncherVersionDownloaded) {
      launcherDwnNeedUpdate.set(false);
      launcherDwnVersion.set(version);
    }
  });
</script>

<header>
  <h5 class="title" ondblclick={toggleMaximizeHandler}>
    <span>GWD Launcher {version}</span> <span style="color: {$fontColor}; font-size: 0.7rem">{$_(`app.h.${$connectStatus}`)}</span>
    {#if $launcherDwnNeedUpdate && $launcherDwnVersion}
      <div style="width: 20px;"></div>
      {#if $launcherDwnProgress !== 100}
        <span>{$_(`app.h.download`)} {$launcherDwnVersion}</span>
      {:else}
        <button type="button" class="restart" onclick={restartAppHandler}>{$_(`app.h.restartApp`)}</button>
      {/if}
      <div style="width: 10px;"></div>
      {#if $launcherDwnProgress !== 100}
        <span>
          <Progress width={160} height={4} progress={$launcherDwnProgress} showPercents={false} />
        </span>
      {:else}
        <button type="button" onclick={restartAppHandler} aria-label={$_("app.h.restartApp")} class="btn"><RefreshCw size={16} /></button>
      {/if}
    {:else if !$launcherDwnNeedUpdate && $launcherDwnVersion}
      <div style="width: 20px;"></div>
      <span>{$_(`app.h.latest`)}</span>
    {:else if $startupState.providers.status === "pending"}
      <div style="width: 20px;"></div>
      <span>{$_(`app.h.updateChecking`)}</span>
      <div style="width: 10px;"></div>
      <span>
        <Spin size={16} />
      </span>
    {:else if $startupState.providers.status === "error"}
      <div style="width: 20px;"></div>
      <span>{$_(`app.h.updatesUnavailable`)}</span>
    {/if}
  </h5>

  <button type="button" onclick={toggleLang} class="btn">
    <img class="langicon" src={langIconPath} alt={langs[currentLangIndex]} />
  </button>
  <div></div>
  <button type="button" onclick={toggleMaximizeHandler} aria-label={$_(isMaximized ? "app.h.restore" : "app.h.maximize")} class="btn">
    {#if isMaximized}
      <Minimize2 size={16} />
    {:else}
      <Maximize2 size={16} />
    {/if}
  </button>
  <button type="button" onclick={minimizeWindowHandler} aria-label={$_("app.h.minimize")} class="btn"><Minus size={16} /></button>
  <button type="button" onclick={closeWindowHandler} aria-label={$_("app.dlg.close")} class="btn close"><X size={16} /></button>
</header>

<style>
  header {
    display: grid;
    grid-template-columns: 1fr 48px 10px 48px 48px 48px;
    align-items: center;
    background-color: rgba(51, 219, 79, 0);
    width: 100vw;
  }
  h5 {
    -webkit-app-region: drag;
  }
  span {
    padding-top: 4px;
  }
  button {
    background: transparent;
    border: 0;
    padding: 0;
    font: inherit;
    color: inherit;
  }
  .restart {
    padding-top: 4px;
    -webkit-app-region: no-drag;
  }
  .restart:hover {
    cursor: pointer;
  }

  .title {
    display: flex;
    white-space: nowrap;
    text-align: left;
    text-indent: 3%;
    padding: 0;
    margin: 4px 0;
    padding-left: 20px;
  }
  .langicon {
    width: 18px;
  }

  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 4px;
    color: var(--text-color, white);
    transition:
      color 0.15s ease,
      background-color 0.15s ease;
    -webkit-app-region: no-drag;
  }

  .btn:hover {
    color: rgba(197, 228, 254, 0.9);
    cursor: pointer;
  }
  .close:hover {
    color: rgba(254, 197, 208, 0.9);
  }
</style>
