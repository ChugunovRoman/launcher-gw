<script lang="ts">
  // "Addons" section: tiles of the addons installed into this version -> addon page.
  // The list comes from addons_list_installed (the install alone: no catalog, no network, stage 9 A9) at once; what
  // only the catalog knows (icons, updates, revoked, the state of the last start) comes from the heavy addons_get_state
  // lazily: when it is already cached for the session, with `autoload`, or on "Updates and icons".
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { ArrowRight, RefreshCw, AlertTriangle, Puzzle } from "lucide-svelte";
  import { UiButton, Badge, Alert, EmptyState } from "../../ui";
  import AddonImage from "../Addons/AddonImage.svelte";
  import { navigate, openSection } from "../../store/menu";
  import { isBadCompat, isBlockedCompat, addonsError, listInstalledAddons, type InstalledLight, type InstalledView } from "../../lib/addons";
  import { versionAddons, loadVersionAddons, installedAddonSource } from "../../lib/versionActions";

  let { versionName, autoload = false }: { versionName: string; autoload?: boolean } = $props();

  type LightState = { state: "loading" | "ok" | "error"; items: InstalledLight[]; error?: string };
  let light = $state<LightState | null>(null);
  let lightSeq = 0;

  // The catalog state of this version, when loaded (session cache of lib/versionActions)
  let st = $derived($versionAddons.get(versionName));
  let fullById = $derived(new Map((st?.items ?? []).map((a) => [a.id, a] as const)));

  async function loadLight() {
    const mine = ++lightSeq;
    const name = versionName;
    light = { state: "loading", items: light?.items ?? [] };
    try {
      const items = await listInstalledAddons(name);
      if (mine === lightSeq) light = { state: "ok", items };
    } catch (e) {
      if (mine !== lightSeq) return;
      const info = addonsError(e);
      light = { state: "error", items: [], error: info.code ? $_(info.key) : `${e}` };
    }
  }

  function loadCatalog(force = false) {
    void loadVersionAddons(versionName, force);
  }

  function reload() {
    void loadLight();
    if (st) loadCatalog(true);
  }

  // Again for another version (untracked: loadLight reads and writes `light`)
  $effect(() => {
    void versionName;
    untrack(() => {
      void loadLight();
      if (autoload) loadCatalog();
    });
  });

  /** A short problem text of an installed addon (null when fine). */
  function problem(l: InstalledLight, a: InstalledView | undefined): string | null {
    const error = a?.error ?? l.error;
    if (error) {
      const info = addonsError(error);
      return info.code ? $_(info.key) : error;
    }
    if (!a) return null;
    if (a.catalogStatus) return $_("ui.versions.addons.catalogStatus", { values: { status: a.catalogStatus } });
    if (a.reportState === "failed") return a.reportReason ?? $_("ui.versions.addons.failed");
    if (isBadCompat(a.compat)) return $_("ui.versions.addons.incompatible");
    if (a.plugin && !a.plugin.consentOk) return $_("ui.versions.addons.consent");
    return null;
  }

  /** The catalog of a light entry (no `sourceState` without the catalog state: the marker alone). */
  function lightSource(l: InstalledLight, a: InstalledView | undefined): string | null {
    if (a) return installedAddonSource(a);
    return l.source === "index" && l.catalog ? l.catalog : null;
  }
</script>

<div class="wrap">
  <div class="head">
    <span class="ui-muted small">{$_("ui.versions.addons.hint")}</span>
    <span class="sp"></span>
    {#if light?.state === "ok" && light.items.length > 0 && !st}
      <button class="ui-link small lnk" onclick={() => loadCatalog()}><RefreshCw size={12} />{$_("ui.addons.light.catalogInfo")}</button>
    {:else if light?.state === "ok"}
      <button class="ui-link small lnk" onclick={reload} disabled={st?.state === "loading"}><RefreshCw size={12} />{$_("ui.versions.addons.reload")}</button>
    {/if}
    <button class="ui-link small lnk" onclick={() => openSection("addons")}>{$_("ui.versions.addons.all")}<ArrowRight size={13} /></button>
  </div>

  {#if !light || (light.state === "loading" && light.items.length === 0)}
    <div class="grid">
      {#each Array(4) as _s}
        <div class="tile skel"></div>
      {/each}
    </div>
  {:else if light.state === "error"}
    <Alert tone="warn" title={$_("ui.versions.addons.loadFailed")} text={light.error}>
      {#snippet actions()}
        <UiButton size="sm" onclick={() => loadLight()}>{$_("ui.common.retry")}</UiButton>
      {/snippet}
    </Alert>
  {:else if light.items.length === 0}
    <EmptyState icon={Puzzle} title={$_("ui.versions.addons.none")}>
      <UiButton onclick={() => openSection("addons")}>{$_("ui.versions.addons.openCatalog")}</UiButton>
    </EmptyState>
  {:else}
    {#if st?.state === "error"}
      <Alert tone="warn" compact title={$_("ui.addons.light.catalogFailed")} text={st.error} />
    {/if}
    <div class="grid">
      {#each light.items as l (l.id)}
        {@const a = fullById.get(l.id)}
        {@const p = problem(l, a)}
        {@const src = lightSource(l, a)}
        {@const name = a?.name ?? l.name}
        <button
          class="tile"
          class:off={!l.enabled}
          class:bad={!!p}
          title={p ?? name}
          onclick={() => navigate("addon", { id: l.id, source: src ?? "", versionName })}>
          <AddonImage
            id={l.id}
            rev={a?.rev ?? null}
            path={a?.icon ?? l.icon}
            placeholder={name}
            {versionName}
            source={src ?? ""}
            style="width: 44px; height: 44px; flex: none;" />
          <div class="body">
            <b>{name}</b>
            <span class="ui-dim">{l.version ?? "—"}</span>
            <div class="tags">
              {#if l.enabled}
                <Badge tone="green">{$_("ui.versions.addons.enabled")}</Badge>
              {:else}
                <Badge>{$_("ui.versions.addons.disabled")}</Badge>
              {/if}
              {#if a?.update}<Badge tone="amber">{$_("ui.versions.addons.update")}</Badge>{/if}
              <!-- `[addon] game`: not for this release — a mark, not a problem (the game still loads it) -->
              {#if a && isBlockedCompat(a.compat)}
                <Badge tone="amber" title={$_(`app.addons.compatHint.${a.compat}`)}>{$_(`app.addons.compat.${a.compat}`)}</Badge>
              {/if}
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
