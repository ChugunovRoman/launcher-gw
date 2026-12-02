<script lang="ts">
  // Removing an addon (11 §8.4): its folder (only one the launcher installed — a folder of the player stays on the
  // disk, out of the list, `folderKept`), its section of appdata\addons.ltx, optionally its settings. Enabled addons
  // that need it refuse the removal (ADDONS_ERR_HAS_DEPENDENTS): the player may switch them off and remove.
  import { _ } from "svelte-i18n";
  import Modal from "../../Dialogs/Base.svelte";
  import { UiButton } from "../../ui";
  import { addonsError, dependentsOf, ownsFolder, removeAddon, type AddonWarning, type InstalledView } from "../../lib/addons";

  let {
    addon,
    versionName,
    beforeRun,
    onFinished,
  }: {
    addon: InstalledView | null;
    versionName: string;
    /** The plugin consent of the first list; false — cancelled. */
    beforeRun: () => Promise<boolean>;
    onFinished: (changed: boolean, warnings: AddonWarning[]) => void;
  } = $props();

  let show = $state(false);
  let removeSettings = $state(false);
  let busy = $state(false);
  let error = $state("");
  let dependents = $state<string[]>([]);
  let done = false;

  // The launcher deletes only a folder it installed (the marker of a catalog, of a zip or of a copied folder)
  let ownFolder = $derived(!!addon && ownsFolder(addon));
  let savesRisk = $derived(!!addon && ["content", "location", "script"].includes(addon.typeName));

  $effect(() => {
    if (addon) {
      removeSettings = false;
      error = "";
      dependents = [];
      busy = false;
      done = false;
      show = true;
    } else {
      show = false;
    }
  });

  async function run(disableDependents: boolean) {
    if (!addon || busy) return;
    busy = true;
    if (!(await beforeRun())) {
      busy = false;
      return;
    }
    error = "";
    try {
      const warnings = await removeAddon(addon.id, disableDependents, removeSettings, versionName);
      done = true;
      show = false;
      onFinished(true, warnings);
    } catch (e) {
      const info = addonsError(e);
      dependents = dependentsOf(info);
      error = `${$_(info.key)} ${info.detail}`.trim();
      // Closed (Escape) while removing: the error is not seen here, a part may be done — the view reads the state again
      if (done) onFinished(true, []);
    } finally {
      busy = false;
    }
  }

  function onClose() {
    if (done) return;
    done = true;
    onFinished(false, []);
  }

  function cancel() {
    if (busy) return;
    show = false;
    onClose();
  }
</script>

<Modal bind:showModal={show} {onClose} maxWidth="640px">
  {#snippet header()}
    <span class="title">{$_("app.addons.remove.title", { values: { name: addon?.name ?? "" } })}</span>
  {/snippet}

  {#if addon}
    <p>
      {ownFolder ? $_("app.addons.remove.ownFolder", { values: { dir: addon.dir } }) : $_("app.addons.remove.keptFolder", { values: { dir: addon.dir } })}
    </p>
    {#if savesRisk}
      <p class="notice">{$_("app.addons.warnings.savesMayBreak")}</p>
    {/if}
    <label class="row ui-check">
      <input type="checkbox" bind:checked={removeSettings} disabled={busy} />
      <span>{$_("app.addons.remove.settings", { values: { id: addon.id } })}</span>
    </label>
    {#if error}
      <p class="error">{error}</p>
    {/if}
    {#if dependents.length > 0}
      <p class="notice">{$_("app.addons.remove.dependents", { values: { list: dependents.join(", ") } })}</p>
    {/if}
  {/if}

  {#snippet footer()}
    {#if dependents.length > 0}
      <UiButton size="sm" variant="danger" disabled={busy} onclick={() => run(true)}>{$_("app.addons.remove.disableAndRemove")}</UiButton>
    {:else}
      <UiButton size="sm" variant="danger" disabled={busy} onclick={() => run(false)}>
        {ownFolder ? $_("app.addons.remove.confirm") : $_("app.addons.remove.confirmUnlist")}
      </UiButton>
    {/if}
    <UiButton size="sm" disabled={busy} onclick={cancel}>{$_("app.addons.cancel")}</UiButton>
  {/snippet}
</Modal>

<style>
  .title {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--c-text);
  }
  p,
  span,
  label {
    color: var(--c-text);
  }
  p {
    margin: 0 0 8px 0;
    text-align: left;
    word-break: break-word;
  }
  .notice {
    color: var(--c-amber-hi);
  }
  .error {
    color: var(--c-red-hi);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
    text-align: left;
    margin-bottom: 8px;
  }
</style>
