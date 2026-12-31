<script lang="ts">
  // Home (concept B4 "Launch console"): art scene with the version title, the "Before launch" problem stack,
  // changes / news / community on the right. The launch itself lives in the dock (Components/Shell/Dock.svelte).
  import { _ } from "svelte-i18n";
  import { launcherBgUrl, launcherBgReady } from "../store/ui";
  import { selectedVersion } from "../store/upload";
  import { UiButton } from "../ui";
  import ProblemStack from "../Components/Home/ProblemStack.svelte";
  import UpdateProgress from "../Components/Home/UpdateProgress.svelte";
  import Onboarding from "../Components/Home/Onboarding.svelte";
  import ChangesPanel from "../Components/Home/ChangesPanel.svelte";
  import NewsPanel from "../Components/Home/NewsPanel.svelte";
  import { visibleNews, mediaOf, indexImage } from "../lib/media";
  import CommunityPanel from "../Components/Home/CommunityPanel.svelte";
  import { launchableVersions, selectedVersionInfo } from "../lib/launch";
  import { patchInstallFor, patchInstallErrors } from "../lib/patchInstall";
  import { patchChecks, missingPatches } from "../lib/patchCheck";
  import { problems, stackCollapsed, lastInstalledPatch } from "../lib/startup";

  const FALLBACK_ART = "/static/ui/art/hero-1.jpg";

  let v = $derived($selectedVersionInfo);
  let empty = $derived($launchableVersions.length === 0);
  let inst = $derived($patchInstallFor($selectedVersion));
  let last = $derived(lastInstalledPatch(v));
  let missing = $derived(v ? missingPatches($patchChecks.get(v.name)) : []);
  let installError = $derived(v ? $patchInstallErrors.get(v.name) : undefined);

  // Title: last word in amber (approved mockup: "GLOBAL WAR DEV").
  let titleWords = $derived.by(() => {
    const name = empty ? $_("ui.home.hero.emptyTitle") : (v?.name ?? "");
    const parts = name.trim().split(/\s+/);
    if (parts.length < 2) return { head: name, tail: "" };
    return { head: parts.slice(0, -1).join(" "), tail: parts[parts.length - 1] };
  });

  // Art: the server background (get_launcher_bg) wins, then the banner of the selected version (stage9.md §1.5).
  let bannerPath = $derived(empty ? null : ($mediaOf(v?.name)?.banner ?? null));
  let bannerUrl = $state<string | null>(null);
  $effect(() => {
    const p = bannerPath;
    bannerUrl = null;
    if (!p) return;
    let alive = true;
    void indexImage(p).then((url) => {
      if (alive) bannerUrl = url;
    });
    return () => {
      alive = false;
    };
  });
</script>

<div class="home">
  <div class="art" style:background-image={$launcherBgUrl || $launcherBgReady ? `url('${$launcherBgUrl || bannerUrl || FALLBACK_ART}')` : undefined}></div>
  <div class="shade"></div>

  <div class="grid">
    <div class="left">
      <header class="hero">
        <div class="over">{$_("ui.home.hero.overline")}</div>
        <h1>
          {titleWords.head}{#if titleWords.tail}&nbsp;<span class="amber">{titleWords.tail}</span>{/if}
        </h1>
        <div class="status">
          {#if empty}
            <span>{$_("ui.home.hero.emptyStatus")}</span>
          {:else if v}
            {#if inst}
              <span class="ui-value">{last?.name ?? v?.manifest?.snapshot_tag ?? $_("ui.home.dock.noPatches")} → {missing[missing.length - 1]?.name ?? inst.patch}</span>
              <span class="dot">·</span><span class="amber-t">{$_("ui.home.hero.updating")}</span>
            {:else}
              <span class="ui-value">{last?.name ?? v?.manifest?.snapshot_tag ?? $_("ui.home.dock.noPatches")}</span>
              <span class="dot">·</span><span>{$_("ui.home.hero.installed")}</span>
              {#if missing.length > 0}
                <span class="dot">·</span><span class="red-t">{$_("ui.home.dock.missing", { values: { count: missing.length } })}</span>
              {/if}
            {/if}
          {/if}
        </div>
      </header>

      <div class="below">
        {#if empty}
          <Onboarding />
        {:else if inst && v}
          {#each $problems.filter((p) => p.level === "critical") as p (p.id)}
            <div class="slim">
              <i></i>
              <span class="slim-t" title={p.text}><b>{p.title}</b>{#if p.text}<span>&nbsp;— {p.text}</span>{/if}</span>
              {#if p.action}<UiButton size="sm" variant="outline-danger" disabled={p.action.disabled} onclick={() => p.action?.run()}>{p.action.label}</UiButton>{/if}
            </div>
          {/each}
          <UpdateProgress version={v.name} patch={inst.patch} />
        {:else}
          {#if installError}
            <div class="slim">
              <i></i>
              <span class="slim-t"><b>{$_("ui.home.update.failed")}</b><span>&nbsp;— {installError}</span></span>
              <UiButton size="sm" onclick={() => v && patchInstallErrors.delItem(v.name)}>{$_("ui.common.close")}</UiButton>
            </div>
          {/if}
          {#if $problems.length > 0}
            <ProblemStack problems={$problems} bind:collapsed={$stackCollapsed} />
          {/if}
        {/if}
      </div>
    </div>

    <aside class="right">
      {#if !empty}<ChangesPanel version={v} installing={inst?.patch ?? null} />{/if}
      {#if $visibleNews.length}<NewsPanel />{/if}
      <CommunityPanel />
    </aside>
  </div>
</div>

<style>
  .home {
    position: relative;
    min-height: 100%;
    display: flex;
    isolation: isolate;
  }
  .art {
    position: absolute;
    inset: 0;
    z-index: -2;
    background-size: cover;
    background-position: 60% 30%;
    background-color: var(--c-bg);
  }
  .shade {
    position: absolute;
    inset: 0;
    z-index: -1;
    background:
      linear-gradient(90deg, rgba(10, 11, 12, 0.88) 0%, rgba(10, 11, 12, 0.55) 38%, rgba(10, 11, 12, 0.1) 70%, rgba(10, 11, 12, 0.35) 100%),
      linear-gradient(180deg, rgba(10, 11, 12, 0.15) 0%, rgba(10, 11, 12, 0) 40%, rgba(10, 11, 12, 0.85) 100%);
  }
  .grid {
    flex: 1;
    min-width: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 330px;
    gap: 24px;
    padding: 28px 24px 18px 36px;
  }
  .left {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }
  .hero {
    position: relative;
    padding-left: 4px;
  }
  .hero::before {
    content: "";
    position: absolute;
    left: -14px;
    top: 34px;
    width: 10px;
    height: 64px;
    border-left: 2px solid var(--c-amber);
    border-top: 2px solid var(--c-amber);
    opacity: 0.85;
  }
  .over {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.32em;
    text-transform: uppercase;
    color: var(--c-text-2);
  }
  h1 {
    margin: 4px 0 6px;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: clamp(44px, 5.2vw, 84px);
    line-height: 1.02;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: #e9e4da;
    text-shadow: 0 2px 18px rgba(0, 0, 0, 0.6);
    overflow-wrap: anywhere;
  }
  .amber {
    color: var(--c-amber);
  }
  .status {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-lg);
    color: var(--c-text);
    text-shadow: 0 1px 6px rgba(0, 0, 0, 0.8);
  }
  .status .ui-value {
    font-weight: 600;
  }
  .dot {
    color: var(--c-text-2);
  }
  .amber-t {
    color: var(--c-amber-hi);
  }
  .red-t {
    color: var(--c-red-hi);
  }
  .below {
    margin-top: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-width: 760px;
  }
  .slim {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px 8px 0;
    background: rgba(40, 18, 16, 0.9);
    border: 1px solid var(--c-red-line);
  }
  .slim i {
    align-self: stretch;
    width: 3px;
    background: var(--c-red);
    margin: -8px 0;
  }
  .slim-t {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .slim-t span {
    color: var(--c-text-2);
  }
  .right {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    justify-content: flex-end;
  }
  @media (min-width: 1500px) {
    .grid {
      grid-template-columns: minmax(0, 1fr) 390px;
      padding: 36px 32px 22px 48px;
    }
    .below {
      max-width: 820px;
    }
  }
</style>
