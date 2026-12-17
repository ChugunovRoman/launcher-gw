<script lang="ts">
  // Test in the game (plan §6.1, D6): connect a workshop addon to a game install as a folder of development
  // (addons_install_local kind "link") and disconnect it (addons_remove: only the entry goes, the files stay).
  // The same id installed from the catalog / a zip is replaced by the connection: the author confirms it first.
  // After a disconnect of an addon that is in the catalog the player is offered to install it from there again.
  import { _ } from "svelte-i18n";
  import { get } from "svelte/store";
  import ConfirmBox from "../Dev/ConfirmBox.svelte";
  import { planLocal, installLocal, unlinkAddon, type LocalPlan } from "../../lib/addons";
  import { gameStatus } from "../../store/main";
  import { navigate } from "../../store/menu";
  import { errorText, refreshWorkshop, type WorkshopAddon } from "../../lib/workshop";

  let {
    busy = $bindable(false),
    onerror,
    onchanged = undefined,
  }: {
    busy?: boolean;
    onerror: (text: string) => void;
    onchanged?: () => void;
  } = $props();

  let pending = $state<{ addon: WorkshopAddon; version: string; plan: LocalPlan } | null>(null);
  let offer = $state<{ id: string; version: string } | null>(null);

  const t = (key: string, opts?: any) => get(_)(key, opts);

  function idMatches(addon: WorkshopAddon, id = addon.id): boolean {
    if (!addon.id_mismatch && id === addon.id) return true;
    onerror(t("ui.workshop.addon.idMismatchText", { values: { id: addon.id } }));
    return false;
  }

  export async function connect(addon: WorkshopAddon, version: string) {
    if (busy || pending || !version || !idMatches(addon)) return;
    if (get(gameStatus).running) {
      onerror(t("app.addons.errors.ADDONS_ERR_GAME_RUNNING"));
      return;
    }
    busy = true;
    try {
      const plan = await planLocal("link", addon.path, version);
      if (!idMatches(addon, plan.id)) return;
      if (plan.replaces || plan.warnings.length) {
        pending = { addon, version, plan };
        return;
      }
      await install(addon, version, plan);
    } catch (e) {
      onerror(errorText(t, e));
    } finally {
      busy = false;
    }
  }

  async function install(addon: WorkshopAddon, version: string, plan: LocalPlan) {
    await installLocal("link", addon.path, !!plan.replaces, addon.id, version);
    await refreshWorkshop().catch(() => null);
    onchanged?.();
  }

  async function confirmConnect() {
    const p = pending;
    pending = null;
    if (!p || !idMatches(p.addon, p.plan.id)) return;
    busy = true;
    try {
      await install(p.addon, p.version, p.plan);
    } catch (e) {
      onerror(errorText(t, e));
    } finally {
      busy = false;
    }
  }

  /** `inCatalog` — the addon is published: offer to put the catalog version back. */
  export async function disconnect(addon: WorkshopAddon, version: string, inCatalog = false) {
    if (busy || pending || !version || !idMatches(addon)) return;
    if (get(gameStatus).running) {
      onerror(t("app.addons.errors.ADDONS_ERR_GAME_RUNNING"));
      return;
    }
    busy = true;
    try {
      await unlinkAddon(addon.id, addon.path, version);
      await refreshWorkshop().catch(() => null);
      onchanged?.();
      if (inCatalog) offer = { id: addon.id, version };
    } catch (e) {
      onerror(errorText(t, e));
    } finally {
      busy = false;
    }
  }
</script>

{#if pending}
  {@const replaces = pending.plan.replaces}
  {@const warnings = pending.plan.warnings.filter((w) => w.id !== "app.addons.warnings.replacesInstall")}
  <ConfirmBox
    title={replaces ? $_("ui.workshop.connect.replaceTitle") : $_("ui.workshop.connect.connect")}
    text={replaces
      ? $_("ui.workshop.connect.replaceText", { values: { version: replaces.version ?? "?", game: pending.version } })
      : `${pending.plan.id} → ${pending.version}`}
    items={warnings.map((w) => `${$_(w.id, { default: w.id })} ${w.detail}`.trim())}
    confirmLabel={replaces ? $_("ui.workshop.connect.replaceConfirm") : $_("ui.workshop.connect.connect")}
    onconfirm={confirmConnect}
    oncancel={() => (pending = null)} />
{/if}

{#if offer}
  <ConfirmBox
    title={$_("ui.workshop.connect.disconnectedTitle", { values: { version: offer.version } })}
    text={$_("ui.workshop.connect.reinstallText")}
    confirmLabel={$_("ui.workshop.connect.reinstall")}
    onconfirm={() => {
      const o = offer;
      offer = null;
      if (o) navigate("addon", { id: o.id, versionName: o.version });
    }}
    oncancel={() => (offer = null)} />
{/if}
