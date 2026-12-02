<script lang="ts">
  // Submenu of the development hub (concept DV-D1): sections + background jobs.
  import { _ } from "svelte-i18n";
  import { Rocket, Package, PackageOpen, KeyRound, Image, Newspaper, Puzzle } from "lucide-svelte";
  import { navigate } from "../../store/menu";
  import { releasesBadge, tokenMasks, tokenMasksLoaded, type DevTab } from "./devState";
  import BackgroundJobs from "./BackgroundJobs.svelte";

  let { tab, onselect }: { tab: DevTab; onselect: (t: DevTab) => void } = $props();

  const SHORT: Record<string, string> = { github: "GH", gitlab: "GL" };

  let tokenStatus = $derived(
    $tokenMasksLoaded
      ? Object.entries($tokenMasks)
          .map(([id, mask]) => `${SHORT[id] ?? id.slice(0, 2).toUpperCase()} ${mask ? "✓" : "—"}`)
          .join(" · ")
      : "",
  );
  let tokenMissing = $derived($tokenMasksLoaded && Object.values($tokenMasks).some((m) => !m));
</script>

<aside class="devnav">
  <div class="head">
    <span class="ui-caption">{$_("ui.dev.title")}</span>
    <span class="flag" title={$_("ui.dev.flagHint")}>allowPackMod</span>
  </div>

  <div class="scroll">
    <div class="grp">{$_("ui.dev.group.publish")}</div>
    <button class="row" class:on={tab === "releases"} onclick={() => onselect("releases")}>
      <Rocket size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.tab.releases")}</span>
      {#if $releasesBadge > 0}<span class="bd">{$releasesBadge}</span>{/if}
    </button>
    <button class="row" class:on={tab === "pack"} onclick={() => onselect("pack")}>
      <Package size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.tab.pack")}</span>
    </button>
    <button class="row" class:on={tab === "unpack"} onclick={() => onselect("unpack")}>
      <PackageOpen size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.tab.unpack")}</span>
    </button>

    <div class="grp">{$_("ui.dev.group.access")}</div>
    <button class="row" class:on={tab === "tokens"} onclick={() => onselect("tokens")}>
      <KeyRound size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.tab.tokens")}</span>
      {#if tokenStatus}<span class="mini" class:bad={tokenMissing}>{tokenStatus}</span>{/if}
    </button>

    <div class="grp">{$_("ui.dev.group.content")} ⊕</div>
    <div class="row off" title={$_("ui.dev.soonHint")}>
      <Image size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.tab.media")}</span>
      <span class="soon">{$_("ui.dev.soon")}</span>
    </div>
    <div class="row off" title={$_("ui.dev.soonHint")}>
      <Newspaper size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.tab.news")}</span>
      <span class="soon">{$_("ui.dev.soon")}</span>
    </div>

    <div class="grp">{$_("ui.dev.group.addons")}</div>
    <button class="row" onclick={() => navigate("addonAuthor")}>
      <Puzzle size={15} strokeWidth={1.6} />
      <span class="lbl">{$_("ui.dev.authorMode")}</span>
    </button>
  </div>

  <BackgroundJobs {onselect} />
</aside>

<style>
  .devnav {
    width: 188px;
    flex: none;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: rgba(16, 18, 19, 0.9);
    border-right: 1px solid var(--c-line);
    min-height: 0;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 16px 12px 10px 14px;
  }
  .head .ui-caption {
    font-size: var(--fs-sm);
  }
  .flag {
    font-size: 10px;
    color: var(--c-text-3);
    border: 1px solid var(--c-line-2);
    padding: 1px 4px;
    white-space: nowrap;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding-bottom: 8px;
  }
  .grp {
    padding: 12px 14px 4px;
    font-size: 10px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  .row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    height: 32px;
    padding: 0 10px 0 16px;
    background: none;
    border: none;
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    cursor: pointer;
  }
  .row:hover:not(.off) {
    background: var(--c-hover);
    color: var(--c-text);
  }
  .row.on {
    background: var(--c-active-row);
    color: var(--c-text);
  }
  .row.on::before {
    content: "";
    position: absolute;
    left: 0;
    top: 6px;
    bottom: 6px;
    width: 3px;
    background: var(--c-amber);
  }
  .row.off {
    cursor: default;
    color: var(--c-text-3);
  }
  .lbl {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bd {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--c-red);
    color: #fff;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .mini {
    font-size: 10px;
    color: var(--c-text-3);
    border: 1px solid var(--c-line-2);
    padding: 0 4px;
    white-space: nowrap;
  }
  .mini.bad {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .soon {
    font-size: 10px;
    color: var(--c-text-3);
    font-style: italic;
  }
</style>
