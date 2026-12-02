<script lang="ts">
  // Version page (concepts VP-B1 + VP-B1n): hero, sticky anchor menu, sections.
  // Route params: { name, anchor?: "overview" | "patches" | "engine" | "maintenance" | "addons" | "install" }.
  import { _ } from "svelte-i18n";
  import { onMount, tick, untrack } from "svelte";
  import { ArrowLeft } from "lucide-svelte";
  import { Tabs, EmptyState, UiButton, type TabItem } from "../ui";
  import { routeParams, canGoBack, goBack, openSection } from "../store/menu";
  import { localVersions, expandedKey, localKey } from "../store/main";
  import { versions, mainVersion } from "../store/upload";
  import { engineStates } from "../store/engine";
  import { refreshEngineState } from "../lib/engine";
  import { patchChecks, missingPatches, checkVersionPatches } from "../lib/patchCheck";
  import { initVersionActionListeners, isManualVersion, canEditLocalMedia, fetchVersionManifest, versionAddons } from "../lib/versionActions";
  import VersionHero from "../Components/Versions/VersionHero.svelte";
  import VersionOverview from "../Components/Versions/VersionOverview.svelte";
  import VersionPatches from "../Components/Versions/VersionPatches.svelte";
  import VersionEngine from "../Components/Versions/VersionEngine.svelte";
  import VersionMaintenance from "../Components/Versions/VersionMaintenance.svelte";
  import VersionDownload from "../Components/Versions/VersionDownload.svelte";
  import VersionAddons from "../Components/Versions/VersionAddons.svelte";

  const NAV_OFFSET = 64;

  let name = $derived<string>($routeParams.name ?? "");
  let anchorParam = $derived<string | undefined>($routeParams.anchor);
  let local = $derived($localVersions.get(name) ?? [...$localVersions.values()].find((v) => v.path === name));
  let remote = $derived($versions.find((v) => v.name === name));
  let installed = $derived(!!local);
  let version = $derived(local ?? remote);
  let isMain = $derived(!!$mainVersion && $mainVersion.name === name);
  let manual = $derived(!!local && isManualVersion(local, $mainVersion));
  /** The player may give this version his own look (cover, banner, screenshots, description; only on this PC). */
  let editable = $derived(!!local && canEditLocalMedia(local, $mainVersion));
  // Stage 9 A1: the origin the backend recorded; the main version is detected here, old data falls back to the rule.
  let origin = $derived<VersionOrigin>(
    isMain ? "main" : version?.origin && version.origin !== "unknown" ? version.origin : manual ? "manual" : "catalog",
  );
  // Stage 9 A2: release date from the index (the installed copy keeps it, the catalog entry has the current one).
  let releaseDate = $derived(remote?.published_at ?? local?.published_at ?? null);
  let engineSupported = $derived(installed && !!$engineStates.get(name)?.supported);
  let missingCount = $derived(missingPatches($patchChecks.get(name)).length);
  let addonsState = $derived($versionAddons.get(name));
  let addonsCount = $derived(addonsState?.state === "ok" ? addonsState.items.length : null);

  let sections = $derived<TabItem[]>(
    installed
      ? [
          { id: "overview", label: $_("ui.versions.nav.overview") },
          { id: "patches", label: $_("ui.versions.nav.patches"), badge: missingCount || null, badgeTone: "red" },
          { id: "engine", label: $_("ui.versions.nav.engine"), hidden: !engineSupported },
          { id: "maintenance", label: $_("ui.versions.nav.maintenance") },
          { id: "addons", label: $_("ui.versions.nav.addons"), badge: addonsCount || null },
        ]
      : [
          { id: "install", label: $_("ui.versions.nav.install") },
          { id: "overview", label: $_("ui.versions.nav.overview") },
        ],
  );

  let active = $state("overview");
  let pageEl = $state<HTMLElement | null>(null);
  let scroller: HTMLElement | null = null;
  let lockUntil = 0;

  function scrollParent(el: HTMLElement | null): HTMLElement | null {
    let p = el?.parentElement ?? null;
    while (p) {
      const oy = getComputedStyle(p).overflowY;
      if (oy === "auto" || oy === "scroll") return p;
      p = p.parentElement;
    }
    return null;
  }

  function sectionEl(id: string): HTMLElement | null {
    return pageEl?.querySelector<HTMLElement>(`[data-sec="${id}"]`) ?? null;
  }

  function goTo(id: string, smooth = true) {
    const target = installed ? id : ["install", "overview"].includes(id) ? id : "install";
    const el = sectionEl(target);
    if (!el) return;
    active = target;
    // Keep the picked item highlighted until the user scrolls himself (the last sections cannot reach the top).
    lockUntil = Number.POSITIVE_INFINITY;
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    el.scrollIntoView({ behavior: smooth && !reduce ? "smooth" : "auto", block: "start" });
    el.classList.remove("flash");
    void el.offsetWidth;
    el.classList.add("flash");
  }

  function unlock() {
    lockUntil = 0;
  }

  function onScroll() {
    if (!scroller || !pageEl || Date.now() < lockUntil) return;
    const top = scroller.getBoundingClientRect().top + NAV_OFFSET + 8;
    let cur = sections.find((s) => !s.hidden)?.id ?? "overview";
    for (const s of sections) {
      if (s.hidden) continue;
      const el = sectionEl(s.id);
      if (el && el.getBoundingClientRect().top <= top) cur = s.id;
    }
    active = cur;
  }

  // Engine state and patches of an installed version (also after a download finishes here).
  $effect(() => {
    if (!installed || !name) return;
    const n = name;
    untrack(() => {
      void refreshEngineState(n);
      $expandedKey = localKey(n);
      if (!$patchChecks.get(n)) void checkVersionPatches(n);
    });
  });

  onMount(() => {
    void initVersionActionListeners();
    if (!installed && name) void fetchVersionManifest(name);
    active = installed ? "overview" : "install";

    scroller = scrollParent(pageEl);
    scroller?.addEventListener("scroll", onScroll, { passive: true });
    for (const ev of ["wheel", "touchmove", "keydown", "pointerdown"]) scroller?.addEventListener(ev, unlock, { passive: true });

    // Deep link from home / dock: scroll to the section once the view has laid out.
    const anchor = anchorParam;
    if (anchor) {
      void tick().then(() => setTimeout(() => goTo(anchor, false), 220));
    }
    return () => {
      scroller?.removeEventListener("scroll", onScroll);
      for (const ev of ["wheel", "touchmove", "keydown", "pointerdown"]) scroller?.removeEventListener(ev, unlock);
    };
  });
</script>

<div class="page" bind:this={pageEl}>
  <nav class="crumbs">
    <button class="back" onclick={() => goBack()} disabled={!$canGoBack}><ArrowLeft size={14} />{$_("ui.common.back")}</button>
    <span class="sep">/</span>
    <button class="crumb" onclick={() => openSection("versions")}>{$_("ui.versions.title")}</button>
    <span class="sep">/</span>
    <span class="crumb cur">{name}</span>
  </nav>

  {#if !version}
    <EmptyState title={$_("ui.versions.page.notFound")} text={name}>
      <UiButton onclick={() => openSection("versions")}>{$_("ui.versions.page.toList")}</UiButton>
    </EmptyState>
  {:else}
    <VersionHero {version} {installed} {isMain} {manual} {editable} {addonsCount} onanchor={(id) => goTo(id)} />

    <div class="anchors">
      <Tabs items={sections} value={active} onchange={(id) => goTo(id)} />
    </div>

    {#if !installed}
      <section data-sec="install">
        <h2 class="ui-caption">{$_("ui.versions.nav.install")}</h2>
        <VersionDownload {version} />
      </section>
      <section data-sec="overview">
        <h2 class="ui-caption">{$_("ui.versions.nav.overview")}</h2>
        <VersionOverview {version} {installed} {origin} {releaseDate} {editable} />
      </section>
    {:else if local}
      <section data-sec="overview">
        <h2 class="ui-caption">{$_("ui.versions.nav.overview")}</h2>
        <VersionOverview version={local} {installed} {origin} {releaseDate} {editable} />
      </section>
      <section data-sec="patches">
        <h2 class="ui-caption">{$_("ui.versions.nav.patches")}</h2>
        <VersionPatches version={local} />
      </section>
      {#if engineSupported}
        <section data-sec="engine">
          <h2 class="ui-caption">{$_("ui.versions.nav.engine")}</h2>
          <VersionEngine name={local.name} />
        </section>
      {/if}
      <section data-sec="maintenance">
        <h2 class="ui-caption">{$_("ui.versions.nav.maintenance")}</h2>
        <VersionMaintenance version={local} />
      </section>
      <section data-sec="addons">
        <h2 class="ui-caption">
          {$_("ui.versions.nav.addons")}{#if addonsCount != null}&nbsp;· {addonsCount}{/if}
        </h2>
        <VersionAddons versionName={local.name} autoload={anchorParam === "addons"} />
      </section>
    {/if}
  {/if}
</div>

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 14px 24px 40px;
    min-height: 100%;
  }
  .crumbs {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    min-width: 0;
  }
  .back,
  .crumb {
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    color: var(--c-text-2);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .back:hover:not(:disabled),
  .crumb:hover:not(.cur) {
    color: var(--c-amber-hi);
  }
  .back:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .crumb.cur {
    color: var(--c-text);
    cursor: default;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .anchors {
    position: sticky;
    top: 0;
    z-index: 10;
    margin: 0 -24px;
    padding: 0 24px;
    background: rgba(17, 19, 21, 0.97);
    border-bottom: 1px solid var(--c-line);
  }
  .anchors :global(.ui-tabs) {
    border-bottom: none;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-top: 10px;
    scroll-margin-top: 50px;
  }
  h2.ui-caption {
    font-size: var(--fs-lg);
    transition: color 0.3s;
  }
  section:global(.flash) > h2.ui-caption {
    animation: sec-flash 1s ease-out;
  }
  @keyframes sec-flash {
    0%,
    60% {
      color: var(--c-amber-hi);
    }
    100% {
      color: var(--c-text);
    }
  }
</style>
