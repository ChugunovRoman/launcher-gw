<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getVersion } from "@tauri-apps/api/app";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { saveWindowState, StateFlags } from "@tauri-apps/plugin-window-state";
  import { _, locale } from "svelte-i18n";
  import { X, Minus, Square, Copy, RefreshCw, ArrowLeft, ArrowRight } from "lucide-svelte";
  import { canGoBack, canGoForward, goBack, goForward } from "../../store/menu";

  import { Lang } from "../../consts";
  import {
    launcherDwnNeedUpdate,
    launcherDwnProgress,
    launcherDwnVersion,
    newLauncherVersionDownloaded,
    startupState,
  } from "../../store/main";
  import { initLauncherUpdate, launcherUpdateError, retryLauncherUpdate } from "../../lib/launcherUpdate";

  let isMaximized = $state(false);
  let version = $state("0.1.0");

  const langs = [Lang.Ru, Lang.En];
  let currentLang = $state<Lang>(Lang.Ru);

  const win = getCurrentWindow();
  const onWinChange = async () => {
    isMaximized = await win.isMaximized();
  };
  win.onMoved(onWinChange);
  win.onResized(onWinChange);

  async function close() {
    await invoke("app_exit");
  }
  function minimize() {
    win.minimize();
  }
  async function toggleMaximize() {
    await win.toggleMaximize();
    isMaximized = await win.isMaximized();
    await saveWindowState(StateFlags.ALL);
  }
  async function toggleLang() {
    const next = langs[(langs.indexOf(currentLang) + 1) % langs.length];
    currentLang = next;
    $locale = next;
    await invoke<string>("set_lang", { lang: next });
  }
  async function loadLang() {
    const lang = await invoke<Lang>("get_lang").catch(() => Lang.Ru);
    currentLang = langs.includes(lang) ? lang : Lang.Ru;
    $locale = currentLang;
  }
  function restartApp() {
    invoke("restart_app");
  }

  onMount(async () => {
    void initLauncherUpdate();
    version = await getVersion();
    loadLang();
  });

  $effect(() => {
    if ($newLauncherVersionDownloaded !== "" && version !== "0.1.0" && version === $newLauncherVersionDownloaded) {
      launcherDwnNeedUpdate.set(false);
      launcherDwnVersion.set(version);
    }
  });

  let server = $derived($startupState.providers.status as "ok" | "pending" | "error");
  let launcherState = $derived.by(() => {
    if ($launcherUpdateError) return "failed";
    if ($launcherDwnNeedUpdate && $launcherDwnVersion) return $launcherDwnProgress >= 100 ? "ready" : "downloading";
    if (!$launcherDwnNeedUpdate && $launcherDwnVersion) return "latest";
    if (server === "pending") return "checking";
    if (server === "error") return "unavailable";
    return "none";
  });
</script>

<header class="titlebar">
  <div class="drag" data-tauri-drag-region role="presentation" ondblclick={toggleMaximize}>
    <img class="logo" src="/static/ui/logo.svg" alt="" data-tauri-drag-region />
    <span class="app" data-tauri-drag-region>GWD Launcher <span class="ver">{version}</span></span>
    <span class="hist">
      <button class="hbtn" onclick={goBack} disabled={!$canGoBack} title={$_("ui.titlebar.back")} aria-label={$_("ui.titlebar.back")}>
        <ArrowLeft size={15} />
      </button>
      <button class="hbtn" onclick={goForward} disabled={!$canGoForward} title={$_("ui.titlebar.forward")} aria-label={$_("ui.titlebar.forward")}>
        <ArrowRight size={15} />
      </button>
    </span>
    <span class="sep"></span>
    <span class="srv {server}" data-tauri-drag-region>
      <i class="dot"></i>{$_(`ui.titlebar.server.${server}`)}
    </span>
    {#if launcherState !== "none"}
      <span class="sep"></span>
      {#if launcherState === "failed"}
        <span class="lnch err" title={$launcherUpdateError?.error ?? ""}>
          {$_(`ui.titlebar.launcher.failed.${$launcherUpdateError?.stage ?? "check"}`)}
          <button class="restart" onclick={retryLauncherUpdate}><RefreshCw size={12} />{$_("ui.titlebar.launcher.retry")}</button>
        </span>
      {:else if launcherState === "ready"}
        <span class="lnch warn">
          {$_("ui.titlebar.launcher.ready", { values: { version: $launcherDwnVersion } })}
          <button class="restart" onclick={restartApp}><RefreshCw size={12} />{$_("ui.titlebar.launcher.restart")}</button>
        </span>
      {:else if launcherState === "downloading"}
        <span class="lnch amber" data-tauri-drag-region>
          {$_("ui.titlebar.launcher.downloading", {
            values: { version: $launcherDwnVersion, pct: Math.round($launcherDwnProgress) },
          })}
        </span>
      {:else}
        <span class="lnch {launcherState === 'unavailable' ? 'err' : ''}" data-tauri-drag-region>
          {$_(`ui.titlebar.launcher.${launcherState}`)}
        </span>
      {/if}
    {/if}
  </div>

  <button
    class="wbtn lang"
    onclick={toggleLang}
    title={$_("ui.titlebar.lang", { values: { lang: currentLang.toUpperCase() } })}
    aria-label={$_("ui.titlebar.lang", { values: { lang: currentLang.toUpperCase() } })}>
    <img src="/static/lang/{currentLang}.png" alt={currentLang} />
  </button>
  <button class="wbtn" onclick={minimize} title={$_("ui.titlebar.minimize")} aria-label={$_("ui.titlebar.minimize")}>
    <Minus size={15} />
  </button>
  <button
    class="wbtn"
    onclick={toggleMaximize}
    title={$_(isMaximized ? "ui.titlebar.restore" : "ui.titlebar.maximize")}
    aria-label={$_(isMaximized ? "ui.titlebar.restore" : "ui.titlebar.maximize")}>
    {#if isMaximized}<Copy size={13} />{:else}<Square size={13} />{/if}
  </button>
  <button class="wbtn close" onclick={close} title={$_("ui.titlebar.close")} aria-label={$_("ui.titlebar.close")}>
    <X size={16} />
  </button>
</header>

<style>
  .titlebar {
    display: flex;
    align-items: stretch;
    height: var(--titlebar-h);
    background: rgba(13, 15, 16, 0.96);
    border-bottom: 1px solid var(--c-line);
    user-select: none;
    position: relative;
    z-index: 20;
  }
  .drag {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 12px;
    padding-left: 14px;
    -webkit-app-region: drag;
    white-space: nowrap;
    overflow: hidden;
  }
  .logo {
    width: 20px;
    height: 20px;
    flex: none;
  }
  .app {
    font-weight: 600;
    color: var(--c-text);
    font-size: var(--fs-md);
  }
  .ver {
    color: var(--c-text-2);
    font-weight: 400;
  }
  .sep {
    width: 1px;
    height: 16px;
    background: var(--c-line-2);
    flex: none;
  }
  .srv {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c-text-3);
  }
  .srv.ok .dot {
    background: var(--c-green);
    box-shadow: 0 0 6px rgba(92, 184, 92, 0.6);
  }
  .srv.pending .dot {
    background: var(--c-yellow);
  }
  .srv.error {
    color: var(--c-red-hi);
  }
  .srv.error .dot {
    background: var(--c-red);
  }
  .lnch {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .lnch.amber {
    color: var(--c-amber-hi);
  }
  .lnch.warn,
  .lnch.err {
    color: var(--c-red-hi);
  }
  .restart {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    color: var(--c-red-hi);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
    -webkit-app-region: no-drag;
  }
  .restart:hover {
    color: #ff8a7c;
  }
  .wbtn {
    width: 46px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: none;
    border: none;
    border-left: 1px solid var(--c-line-soft);
    color: var(--c-text-2);
    cursor: pointer;
    -webkit-app-region: no-drag;
    transition:
      background var(--t-fast),
      color var(--t-fast);
  }
  .wbtn:hover {
    background: var(--c-hover);
    color: var(--c-text);
  }
  .wbtn.close:hover {
    background: #b3261e;
    color: #fff;
  }
  .hist {
    display: inline-flex;
    gap: 2px;
    flex: none;
    -webkit-app-region: no-drag;
  }
  .hbtn {
    width: 26px;
    height: 24px;
    display: inline-grid;
    place-items: center;
    background: none;
    border: 1px solid transparent;
    color: var(--c-text-2);
    cursor: pointer;
    transition:
      background var(--t-fast),
      color var(--t-fast);
  }
  .hbtn:hover:not(:disabled) {
    background: var(--c-hover);
    border-color: var(--c-line-soft);
    color: var(--c-amber-hi);
  }
  .hbtn:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .lang img {
    width: 22px;
    height: 15px;
    object-fit: cover;
    border: 1px solid var(--c-line-2);
  }
</style>
