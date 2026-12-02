<script lang="ts">
  // "Addons" section: tiles of the addons installed into this version -> addon page.
  // addons_get_state is heavy: loaded lazily (section visible or "Show" click), cached for the session.
  import { _ } from "svelte-i18n";
  import { onMount } from "svelte";
  import { ArrowRight, RefreshCw, AlertTriangle, Puzzle } from "lucide-svelte";
  import { UiButton, Badge, Alert, EmptyState } from "../../ui";
  import AddonImage from "../Addons/AddonImage.svelte";
  import { navigate, openSection } from "../../store/menu";
  import { isBadCompat, addonsError, type InstalledView } from "../../lib/addons";
  import { versionAddons, loadVersionAddons, installedAddonSource } from "../../lib/versionActions";

  let { versionName, autoload = false }: { versionName: string; autoload?: boolean } = $props();

  let root = $state<HTMLElement | null>(null);
  let st = $derived($versionAddons.get(versionName));

  function load(force = false) {
    void loadVersionAddons(versionName, force);
  }

  /** A short problem text of an installed addon (null when fine). */
  function problem(a: InstalledView): string | null {
    if (a.error) {
      const info = addonsError(a.error);
      return info.code ? $_(info.key) : a.error;
    }
    if (a.catalogStatus) return $_("ui.versions.addons.catalogStatus", { values: { status: a.catalogStatus } });
    if (a.reportState === "failed") return a.reportReason ?? $_("ui.versions.addons.failed");
    if (isBadCompat(a.compat)) return $_("ui.versions.addons.incompatible");
    if (a.plugin && !a.plugin.consentOk) return $_("ui.versions.addons.consent");
    return null;
  }

  onMount(() => {
    if (autoload) load();
    if (!root || typeof IntersectionObserver === "undefined") return;
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          load();
          io.disconnect();
        }
      },
      { rootMargin: "120px" },
    );
    io.observe(root);
    return () => io.disconnect();
  });
</script>

<div bind:this={root} class="wrap">
  <div class="head">
    <span class="ui-muted small">{$_("ui.versions.addons.hint")}</span>
    <span class="sp"></span>
    {#if st?.state === "ok"}
      <button class="ui-link small lnk" onclick={() => load(true)}><RefreshCw size={12} />{$_("ui.versions.addons.reload")}</button>
    {/if}
    <button class="ui-link small lnk" onclick={() => openSection("addons")}>{$_("ui.versions.addons.all")}<ArrowRight size={13} /></button>
  </div>

  {#if !st}
    <div class="lazy">
      <UiButton icon={Puzzle} onclick={() => load()}>{$_("ui.common.show")}</UiButton>
    </div>
  {:else if st.state === "loading" && st.items.length === 0}
    <div class="grid">
      {#each Array(4) as _s}
        <div class="tile skel"></div>
      {/each}
    </div>
  {:else if st.state === "error"}
    <Alert tone="warn" title={$_("ui.versions.addons.loadFailed")} text={st.error}>
      {#snippet actions()}
        <UiButton size="sm" onclick={() => load(true)}>{$_("ui.common.retry")}</UiButton>
      {/snippet}
    </Alert>
  {:else if st.items.length === 0}
    <EmptyState icon={Puzzle} title={$_("ui.versions.addons.none")}>
      <UiButton onclick={() => openSection("addons")}>{$_("ui.versions.addons.openCatalog")}</UiButton>
    </EmptyState>
  {:else}
    <div class="grid">
      {#each st.items as a (a.id)}
        {@const p = problem(a)}
        <button
          class="tile"
          class:off={!a.enabled}
          class:bad={!!p}
          title={p ?? a.name}
          onclick={() => navigate("addon", { id: a.id, source: installedAddonSource(a) ?? "", versionName })}>
          <AddonImage
            id={a.id}
            rev={a.rev}
            path={a.icon}
            placeholder={a.name}
            {versionName}
            source={installedAddonSource(a) ?? ""}
            style="width: 44px; height: 44px; flex: none;" />
          <div class="body">
            <b>{a.name}</b>
            <span class="ui-dim">{a.version ?? "—"}</span>
            <div class="tags">
              {#if a.enabled}
                <Badge tone="green">{$_("ui.versions.addons.enabled")}</Badge>
              {:else}
                <Badge>{$_("ui.versions.addons.disabled")}</Badge>
              {/if}
              {#if a.update}<Badge tone="amber">{$_("ui.versions.addons.update")}</Badge>{/if}
            </div>
            {#if p}
              <span class="prob ui-danger"><AlertTriangle size={11} /> {p}</span>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .wrap {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .sp {
    flex: 1;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .lnk {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }
  .lazy {
    display: flex;
    justify-content: center;
    padding: 18px;
    border: 1px dashed var(--c-line);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 10px;
  }
  .tile {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px;
    min-height: 86px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
    min-width: 0;
    transition: border-color var(--t-fast);
  }
  .tile:hover {
    border-color: var(--c-line-2);
  }
  .tile.off {
    opacity: 0.7;
  }
  .tile.bad {
    border-color: var(--c-red-line);
  }
  .tile.skel {
    cursor: default;
    background: linear-gradient(90deg, #1b1e20, #23272a, #1b1e20);
  }
  .body {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
  }
  .body b {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .body > span {
    font-size: var(--fs-xs);
  }
  .tags {
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
  }
  .prob {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-xs);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
