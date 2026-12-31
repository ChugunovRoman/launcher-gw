<script lang="ts">
  // Development hub (concept DV-D1 "Workbench"): one sidebar entry, own submenu on the left.
  // Entry: navigate("dev", { tab }) or the legacy views pack|unpack|releases|tokens.
  // Switching inside the hub is local (no remount of the whole view, no history entry);
  // the last tab is remembered for the session.
  import { get } from "svelte/store";
  import { _ } from "svelte-i18n";
  import { Lock } from "lucide-svelte";
  import { currentView, routeParams, openSection } from "../store/menu";
  import { allowPackMod, configReady } from "../store/main";
  import { EmptyState, UiButton } from "../ui";
  import DevNav from "../Components/Dev/DevNav.svelte";
  import { DEV_TABS, lastDevTab, devTabRequest, tokenMasksLoaded, refreshTokenMasks, type DevTab } from "../Components/Dev/devState";
  import PackView from "./Pack.svelte";
  import UnpackView from "./Unpack.svelte";
  import ReleasesView from "./Releases.svelte";
  import TokensView from "./Tokens.svelte";
  import MediaEditor from "../Components/Dev/MediaEditor.svelte";
  import BackgroundEditor from "../Components/Dev/BackgroundEditor.svelte";
  import NewsEditor from "../Components/Dev/NewsEditor.svelte";
  import LauncherAssets from "../Components/Dev/LauncherAssets.svelte";

  const LEGACY_VIEWS: DevTab[] = ["releases", "pack", "unpack", "tokens"];

  function initialTab(): DevTab {
    const view = get(currentView) as DevTab;
    // Only the legacy views map to tabs ("news" is also the player's news feed view).
    if (LEGACY_VIEWS.includes(view)) return view;
    const p = get(routeParams)?.tab as DevTab | undefined;
    if (p && DEV_TABS.includes(p)) return p;
    return get(lastDevTab);
  }

  const firstTab = initialTab();
  let tab = $state<DevTab>(firstTab);
  lastDevTab.set(firstTab);

  function select(t: DevTab) {
    tab = t;
    lastDevTab.set(t);
  }

  // Tab switch requested by a hub page (e.g. Pack -> "create a release from this folder").
  $effect(() => {
    const req = $devTabRequest;
    if (req) {
      devTabRequest.set(null);
      select(req);
    }
  });

  // Token status for the submenu ("GH ✓ · GL —") and the "no token" banner of Releases.
  $effect(() => {
    if ($configReady && !$tokenMasksLoaded) void refreshTokenMasks();
  });
</script>

{#if !$allowPackMod}
  <div class="locked">
    <EmptyState icon={Lock} title={$_("ui.dev.locked.title")} text={$_("ui.dev.locked.text")}>
      <UiButton onclick={() => openSection("home")}>{$_("ui.dev.locked.home")}</UiButton>
    </EmptyState>
  </div>
{:else}
  <div class="dev">
    <DevNav {tab} onselect={select} />
    <div class="page" class:fill={tab === "releases" || tab === "media" || tab === "news" || tab === "launcherAssets"}>
      {#if tab === "releases"}
        <ReleasesView />
      {:else if tab === "pack"}
        <PackView />
      {:else if tab === "unpack"}
        <UnpackView />
      {:else if tab === "media"}
        <MediaEditor />
      {:else if tab === "news"}
        <NewsEditor />
      {:else if tab === "background"}
        <BackgroundEditor />
      {:else if tab === "launcherAssets"}
        <LauncherAssets />
      {:else}
        <TokensView />
      {/if}
    </div>
  </div>
{/if}

<style>
  .dev {
    display: flex;
    height: 100%;
    min-height: 0;
  }
  .page {
    flex: 1;
    min-width: 0;
    height: 100%;
    overflow-y: auto;
    overflow-x: hidden;
  }
  .page.fill {
    overflow: hidden;
  }
  .locked {
    height: 100%;
    display: grid;
    place-items: center;
  }
</style>
