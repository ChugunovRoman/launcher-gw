<script lang="ts">
  // Test in the game (plan §6.1, D6): connect a workshop addon to a game install as a folder of development
  // (addons_install_local kind "link") and disconnect it (addons_remove: only the entry goes, the files stay).
  // The same id installed from the catalog / a zip is replaced by the connection: the author confirms it first.
  // After a disconnect of an addon that is in the catalog the player is offered to install it from there again.
  import { _ } from "svelte-i18n";
  import { get } from "svelte/store";
  import ConfirmBox from "../Dev/ConfirmBox.svelte";
  import { planLocal, installLocal, removeAddon, type LocalPlan } from "../../lib/addons";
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

  export async function connect(addon: WorkshopAddon, version: string) {
    if (busy || !version) return;
    if (get(gameStatus).running) {
      onerror(t("app.addons.errors.ADDONS_ERR_GAME_RUNNING"));
      return;
    }
    busy = true;
    try {
      const plan = await planLocal("link", addon.path, version);
      if (plan.replaces) {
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
    await installLocal("link", addon.path, !!plan.replaces, plan.id, version);
    await refreshWorkshop().catch(() => null);
    onchanged?.();
  }

  async function confirmReplace() {
    const p = pending;
    pending = null;
    if (!p) return;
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
    if (busy) return;
    if (get(gameStatus).running) {
      onerror(t("app.addons.errors.ADDONS_ERR_GAME_RUNNING"));
      return;
    }
    busy = true;
    try {
      await removeAddon(addon.id, false, false, version);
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
  <ConfirmBox
    title={$_("ui.workshop.connect.replaceTitle")}
    text={$_("ui.workshop.connect.replaceText", {
      values: { version: pending.plan.replaces?.version ?? "?", game: pending.version },
    })}
    confirmLabel={$_("ui.workshop.connect.replaceConfirm")}
    onconfirm={confirmReplace}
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