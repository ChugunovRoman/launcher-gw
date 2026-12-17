<script lang="ts">
  // "What will happen" (concept AP-B3): the version to install, a summary of what installing it does — built on the
  // client from the fields of the version (dependencies, access, files of the game, sizes); the exact plan is still
  // shown and confirmed in InstallDialog — and the main button: install / update / roll back / change the source.
  import { _ } from "svelte-i18n";
  import { Check, AlertTriangle, CircleDot, XCircle } from "lucide-svelte";
  import { Panel, UiButton } from "../../../ui";
  import { cmpVersions, isBadCompat, isBlockedCompat, sizeText, type AddonDetails, type InstalledView } from "../../../lib/addons";
  import { installable, versionImpact, type ImpactTone } from "../../../lib/addonPage";
  import type { AddonsCtl } from "../addonsCtl.svelte";

  let {
    ctl,
    details,
    installed,
    fromCatalog,
    otherSource,
    selected = $bindable(""),
    replacesLoading = false,
    onShowFiles,
  }: {
    ctl: AddonsCtl;
    details: AddonDetails;
    installed: InstalledView | null;
    fromCatalog: boolean;
    otherSource: boolean;
    selected?: string;
    /** The replaced files of the picked version are being read (stage 9 A11). */
    replacesLoading?: boolean;
    onShowFiles: () => void;
  } = $props();

  let t = (key: string) => $_(key);
  let v = $derived(details.versions.find((x) => x.v === selected) ?? null);
  let lines = $derived(
    v
      ? versionImpact(v, details, installed, ctl.installedById, ctl.availableById, (n) => sizeText(n, t), (c) => $_(`app.addons.caps.${c}`, { default: c }))
      : [],
  );

  type Action = { label: string; run?: () => void; reason?: string; primary: boolean };
  /** The main button for the chosen version (the same requests the old card made). */
  let action = $derived.by((): Action | null => {
    if (!v) return null;
    const id = details.id;
    if (installed && installed.version === v.v) return { label: $_("ui.addons.page.isInstalled"), primary: false };
    if (!installable(v)) {
      const reason =
        isBadCompat(v.compat) || isBlockedCompat(v.compat) ? $_(`app.addons.compatHint.${v.compat}`) : $_("ui.addons.page.impact.withdrawn");
      return { label: $_("ui.addons.page.installVersion", { values: { version: v.v } }), reason, primary: false };
    }
    if (installed && fromCatalog) {
      if (installed.update && v.v === installed.update)
        return { label: $_("app.addons.updateTo", { values: { version: v.v } }), run: () => ctl.openInstall({ kind: "update", ids: [id] }), primary: true };
      const back = cmpVersions(v.v, installed.version ?? "") < 0;
      return {
        label: back ? $_("ui.addons.page.rollbackTo", { values: { version: v.v } }) : $_("ui.addons.page.installVersion", { values: { version: v.v } }),
        run: () => ctl.openInstall({ kind: "rollback", ids: [id], version: v.v }),
        primary: true,
      };
    }
    if (!installed) {
      const version = v.v === details.recommended ? undefined : v.v;
      return {
        label: $_("ui.addons.page.installVersion", { values: { version: v.v } }),
        run: () => ctl.openInstall({ kind: "install", ids: [id], version, source: details.sourceId }),
        primary: true,
      };
    }
    if (otherSource && v.v === details.recommended)
      return {
        label: $_("app.addons.sources.switch"),
        run: () => ctl.openInstall({ kind: "install", ids: [id], source: details.sourceId, switchSource: true }),
        primary: true,
      };
    return { label: $_("ui.addons.page.installVersion", { values: { version: v.v } }), reason: $_("ui.addons.page.notFromHere"), primary: false };
  });

  const icons: Record<ImpactTone, any> = { ok: Check, warn: AlertTriangle, bad: XCircle, neutral: CircleDot };

  function optionLabel(x: (typeof details.versions)[number]): string {
    const tags: string[] = [];
    if (x.v === details.recommended) tags.push($_("app.addons.card.recommended"));
    if (installed && x.v === installed.version) tags.push($_("app.addons.card.current"));
    if (x.pre) tags.push($_("app.addons.beta"));
    if (x.breaksSaves) tags.push($_("app.addons.breaksSaves"));
    if (x.yanked) tags.push($_("app.addons.yanked"));
    if (x.revoked) tags.push($_("app.addons.status.revoked"));
    if (isBadCompat(x.compat) || isBlockedCompat(x.compat)) tags.push($_(`app.addons.compat.${x.compat}`));
    return [x.v, x.date, ...tags].filter(Boolean).join(" · ");
  }
</script>

<Panel title={$_("ui.addons.page.whatHappens")}>
  {#if details.versions.length === 0}
    <p class="dim">{$_("app.addons.compat.unavailable")}</p>
  {:else}
    <label class="pick">
      <span class="lbl">{$_("ui.addons.page.versionToInstall")}</span>
      <select class="ui-select" bind:value={selected}>
        {#each details.versions as x (x.v)}
          <option value={x.v}>{optionLabel(x)}</option>
        {/each}
      </select>
    </label>
    <ul class="impact">
      {#each lines as l}
        {@const Icon = icons[l.tone]}
        <li class={l.tone}>
          <Icon size={14} strokeWidth={1.8} />
          <span>{$_(l.key, { values: l.values })}</span>
          {#if l.key === "ui.addons.page.impact.replaces"}
            <button class="ui-link" onclick={onShowFiles}>{$_("ui.addons.page.list")}</button>
          {/if}
        </li>
      {/each}
      {#if replacesLoading}
        <li class="neutral loading">
          <CircleDot size={14} strokeWidth={1.8} />
          <span>{$_("ui.addons.page.impact.replacesLoading")}</span>
        </li>
      {/if}
    </ul>
    {#if action}
      <UiButton
        variant={action.primary ? "primary" : "secondary"}
        full
        disabled={!action.run || ctl.locked}
        title={action.reason || ctl.lockReason || undefined}
        onclick={() => action?.run?.()}>
        {action.label}
      </UiButton>
      {#if action.reason}<p class="reason">{action.reason}</p>{/if}
    {/if}
    <p class="dim foot">{$_("ui.addons.page.exactPlan")}</p>
  {/if}
</Panel>

<style>
  .pick {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 10px;
  }
  .lbl {
    font-size: var(--fs-xs);
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  .pick .ui-select {
    width: 100%;
  }
  .impact {
    list-style: none;
    margin: 0 0 12px;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .impact li {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    line-height: 1.35;
  }
  .impact li :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .impact li.ok :global(svg) {
    color: var(--c-green);
  }
  .impact li.warn {
    color: var(--c-amber-hi);
  }
  .impact li.bad {
    color: var(--c-red-hi);
  }
  .impact li.neutral :global(svg) {
    color: var(--c-text-3);
  }
  .reason {
    margin: 6px 0 0;
    font-size: var(--fs-xs);
    color: var(--c-red-hi);
  }
  .dim {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .foot {
    margin-top: 8px;
    font-size: var(--fs-xs);
  }
</style>
