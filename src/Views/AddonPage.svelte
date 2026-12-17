<script lang="ts">
  // The addon page (concept AP-B1 "Column of facts" + the "What will happen" panel of AP-B3, plan §7.2) — replaces
  // AddonDetailsDialog. Route: addon {id, source, versionName}. The card comes from addons_get_details (lib/addonPage.ts),
  // the installed state and every operation from the shared controller (Components/Addons/addonsCtl.svelte.ts) with the
  // same dialogs (Install / Remove / Verify / PluginConsent). A local addon that is not in any catalog is shown from its
  // installed state (path, plugin, verify, remove).
  import { _, locale } from "svelte-i18n";
  import { untrack } from "svelte";
  import { get } from "svelte/store";
  import { Download, Star, RefreshCw, Globe, Code2, Heart, MessageSquareWarning, PackageX } from "lucide-svelte";

  import { PageHeader, Panel, Badge, UiButton, Alert, EmptyState } from "../ui";
  import AddonImage from "../Components/Addons/AddonImage.svelte";
  import CompatTag from "../Components/Addons/CompatTag.svelte";
  import ActionMenu from "../Components/Addons/ActionMenu.svelte";
  import AddonsDialogs from "../Components/Addons/AddonsDialogs.svelte";
  import Gallery from "../Components/Addons/Page/Gallery.svelte";
  import Description from "../Components/Addons/Page/Description.svelte";
  import VersionHistory from "../Components/Addons/Page/VersionHistory.svelte";
  import ImpactPanel from "../Components/Addons/Page/ImpactPanel.svelte";
  import { AddonsCtl, addonsUi, installedActions, trustLabel } from "../Components/Addons/addonsCtl.svelte";

  import { routeParams, goBack } from "../store/menu";
  import { localVersions } from "../store/main";
  import { selectedVersion as launchVersion } from "../store/upload";
  import { cardCompat, cardGames, dependsIds, ownsFolder, sizeText, type AddonDetails } from "../lib/addons";
  import { createDetailsLoader, createReplacesLoader, openUrl } from "../lib/addonPage";

  const ctl = new AddonsCtl();
  const loader = createDetailsLoader();
  const replacesLoader = createReplacesLoader();

  let id = $derived(String($routeParams.id ?? ""));
  let source = $derived(($routeParams.source as string | null | undefined) ?? null);

  let details = $state<AddonDetails | null>(null);
  let loading = $state(false);
  let error = $state("");
  let errorCode = $state("");
  let selected = $state("");
  let showReplaced = $state(false);
  let filesEl = $state<HTMLElement | null>(null);

  let versionOptions = $derived([...$localVersions.values()].map((v) => v.name).sort((a, b) => a.localeCompare(b)));
  let available = $derived(id ? ((source ? ctl.availableByKey.get(`${source}/${id}`) : ctl.availableById.get(id)) ?? null) : null);
  let installed = $derived(id ? (ctl.installedById.get(id) ?? null) : null);
  // The addon is installed from this catalog: its versions can be put instead (rollback pins)
  let fromCatalog = $derived(!!installed && installed.source === "index" && (!details || installed.catalog === details.sourceId));
  // Installed from another source than the one of this card (11 §7.3): "Change the source" installs it from here again
  let otherSource = $derived(!!installed && installed.source === "index" && !!details && installed.catalog !== details.sourceId);
  let shown = $derived(details?.versions.find((v) => v.v === selected) ?? null);
  let name = $derived(details?.name ?? available?.name ?? installed?.name ?? id);
  let why = $derived(ctl.lockReason || undefined);
  let t = (key: string) => $_(key);

  // The version: the one the section was opened with, else the section's, else the one chosen for launching.
  $effect(() => {
    const names = versionOptions;
    if (names.length === 0 || untrack(() => ctl.versionName)) return;
    const wanted = untrack(() => String($routeParams.versionName ?? "")) || untrack(() => addonsUi.versionName);
    const launch = get(launchVersion);
    ctl.versionName = (wanted && names.includes(wanted) && wanted) || (launch && names.find((n) => n === launch)) || names[0];
  });

  // The installed state of the version (installed / locked / consent gate), again on a change of the language
  $effect(() => {
    const name = ctl.versionName;
    const lang = $locale;
    if (name && lang) untrack(() => ctl.load(name, false));
  });

  // The card: again for another addon, version or language (the description of that language)
  $effect(() => {
    const [addon, from, version, lang] = [id, source, ctl.versionName, $locale ?? ""];
    if (!addon || !version) return;
    untrack(() => loadDetails(addon, version, lang, from));
  });

  // The version shown in "What will happen": the update of an installed addon, else what an install takes
  $effect(() => {
    const d = details;
    if (!d) return;
    const inst = untrack(() => installed);
    if (untrack(() => selected) && d.versions.some((v) => v.v === untrack(() => selected))) return;
    selected = (inst?.update && d.versions.some((v) => v.v === inst.update) ? inst.update : null) ?? d.recommended ?? inst?.version ?? d.versions[0]?.v ?? "";
  });

  async function loadDetails(addon: string, version: string, lang: string, from: string | null) {
    loading = true;
    error = "";
    errorCode = "";
    if (details && (details.id !== addon || (from && details.sourceId !== from))) details = null;
    const r = await loader.load(addon, version, lang, from ?? undefined);
    if (!r) return;
    loading = false;
    details = r.details;
    error = r.error;
    errorCode = r.code;
  }

  // "What will happen" tells the replaced files of the version picked there (stage 9 A11): the card has them of the
  // recommended one only, another version asks the backend for its own (once per addon/version/game/language)
  let replacesLoading = $state(false);
  let replacesAsked = "";
  $effect(() => {
    const d = details;
    const v = selected;
    if (!d || !v || v === d.replacesVersion || !d.versions.some((x) => x.v === v)) return;
    const [game, lang] = [ctl.versionName, $locale ?? ""];
    const key = `${d.sourceId}/${d.id}@${v}|${game}|${lang}`;
    if (key === replacesAsked) return;
    replacesAsked = key;
    replacesLoading = true;
    void replacesLoader.load(d.id, game, lang, d.sourceId, v).then((r) => {
      if (!r) return;
      replacesLoading = false;
      // Patch only the card it was asked for (another addon may be open by now)
      if (details && details.id === d.id && details.sourceId === d.sourceId) {
        details = { ...details, replaces: r.replaces, replacesVersion: r.replaces ? r.replacesVersion : v };
      }
    });
  });

  function retry() {
    if (id && ctl.versionName) loadDetails(id, ctl.versionName, get(locale) ?? "", source);
    ctl.refresh();
  }

  function showFiles() {
    showReplaced = true;
    queueMicrotask(() => filesEl?.scrollIntoView({ behavior: "smooth", block: "center" }));
  }

  function num(n: number | null | undefined): string {
    return (n ?? 0).toLocaleString();
  }
</script>

<div class="page">
  <PageHeader back crumbs={[{ label: $_("app.addons.title"), onclick: () => goBack() }, { label: name }]} title={name} subtitle={id}>
    {#snippet actions()}
      <div class="ver">
        <span class="ver-label">{$_("ui.addons.page.forGame")}</span>
        <select
          class="ui-select"
          disabled={ctl.loading || ctl.opBusy || versionOptions.length === 0}
          value={ctl.versionName}
          onchange={(e) => {
            const v = (e.currentTarget as HTMLSelectElement).value;
            ctl.versionName = v;
            addonsUi.versionName = v;
          }}>
          {#each versionOptions as n}
            <option value={n}>{n}</option>
          {/each}
        </select>
        {#if $launchVersion && ctl.versionName && ctl.versionName !== $launchVersion}
          <span class="not-dock" title={$_("ui.addons.notDockHint")}>{$_("ui.addons.notDock")}</span>
        {/if}
      </div>
    {/snippet}
  </PageHeader>

  {#if ctl.opError}
    <Alert tone="error" compact text={ctl.opError} />
  {/if}
  {#if ctl.lockReason}
    <Alert tone="warn" compact text={ctl.lockReason} />
  {/if}
  {#if ctl.notices.length > 0}
    <Alert tone="info" compact onclose={() => (ctl.notices = [])}>
      {#each ctl.notices as w}
        <span class="notice">{$_(w.id, { default: w.id })} <span class="mono">{w.addon} {w.detail}</span></span>
      {/each}
    </Alert>
  {/if}

  {#if !details && loading}
    <div class="skeleton hero ui-chamfer"></div>
    <div class="body">
      <div class="skeleton big ui-chamfer"></div>
      <div class="skeleton side ui-chamfer"></div>
    </div>
  {:else if !details && !installed}
    {#if error}
      <EmptyState icon={PackageX} title={$_("ui.addons.page.loadFailed")} text={error}>
        <UiButton icon={RefreshCw} onclick={retry}>{$_("ui.common.retry")}</UiButton>
        <UiButton onclick={() => goBack()}>{$_("ui.common.back")}</UiButton>
      </EmptyState>
    {:else if ctl.loading || !ctl.overview}
      <div class="skeleton hero ui-chamfer"></div>
    {/if}
  {:else}
    <!-- Hero: icon, name, authors, license, state, popularity, the actions of the old footer -->
    <section class="hero ui-chamfer">
      <AddonImage
        {id}
        rev={details?.rev ?? available?.rev ?? installed?.rev}
        path={details?.icon ?? available?.icon ?? installed?.icon}
        placeholder={name}
        versionName={ctl.versionName}
        source={details?.sourceId ?? source ?? ""}
        style="width: 64px; height: 64px; flex: none;" />
      <div class="hero-main">
        <div class="meta">
          {#if details}
            {#if details.authors.length > 0}<span>{$_("app.addons.card.authors")}: <b>{details.authors.join(", ")}</b></span>{/if}
            {#if details.maintainers.length > 0}<span>{$_("app.addons.card.maintainers")}: {details.maintainers.join(", ")}</span>{/if}
            {#if details.license}<span>{$_("app.addons.card.license")}: {details.license}</span>{/if}
            <span>{$_(`app.addons.types.${details.typeName}`, { default: details.typeName })}</span>
          {:else if installed}
            <span>{trustLabel(installed)}</span>
            {#if installed.typeName}<span>{$_(`app.addons.types.${installed.typeName}`, { default: installed.typeName })}</span>{/if}
          {/if}
        </div>
        <div class="badges">
          {#if installed}
            <Badge tone="green">{$_("app.addons.installedVersion", { values: { version: installed.version ?? "?" } })}</Badge>
            {#if installed.pinned}<Badge>{$_("app.addons.pinned")}</Badge>{/if}
            {#if installed.update}<Badge tone="amber" solid>{$_("ui.addons.tile.update", { values: { version: installed.update } })}</Badge>{/if}
            {#if !installed.enabled}<Badge>{$_("ui.addons.status.off")}</Badge>{/if}
          {:else}
            <Badge>{$_("ui.addons.page.notInstalled")}</Badge>
          {/if}
          {#if available}<CompatTag compat={cardCompat(available)} games={cardGames(available)} />{:else if installed && installed.compat !== "compatible"}<CompatTag compat={installed.compat} games={installed.games} />{/if}
          {#if details && details.status !== "listed"}
            <Badge tone="red">{$_(`app.addons.status.${details.status}`, { default: details.status })}</Badge>
          {/if}
          {#if available && !available.official}<Badge tone="amber" title={$_("app.addons.sources.thirdPartyHint")}>{$_("app.addons.sources.thirdParty")}</Badge>{/if}
          {#if available && (available.stars !== null || available.downloads !== null)}
            <span class="stat"><Star size={12} />{num(available.stars)}</span>
            <span class="stat"><Download size={12} />{num(available.downloads)}</span>
          {/if}
        </div>
        {#if details?.tags.length}
          <div class="tags">{details.tags.join(" · ")}</div>
        {/if}
      </div>
      <div class="hero-act">
        <div class="btns">
          {#if details}
            {#if !installed && details.recommended}
              <UiButton variant="primary" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "install", ids: [details?.id ?? id], source: details?.sourceId })}>
                {$_("app.addons.install")}
              </UiButton>
            {/if}
            {#if installed && installed.update && fromCatalog}
              <UiButton variant="primary" title={why} disabled={ctl.locked} onclick={() => ctl.openInstall({ kind: "update", ids: [details?.id ?? id] })}>
                {$_("app.addons.updateTo", { values: { version: installed.update } })}
              </UiButton>
            {/if}
            {#if otherSource && details.recommended}
              <UiButton
                variant={installed?.update ? "secondary" : "primary"}
                title={why}
                disabled={ctl.locked}
                onclick={() => ctl.openInstall({ kind: "install", ids: [details?.id ?? id], source: details?.sourceId, switchSource: true })}>
                {$_("app.addons.sources.switch")}
              </UiButton>
            {/if}
          {/if}
          {#if installed && installed.trust !== "first_party"}
            <UiButton variant="outline-danger" title={why} disabled={ctl.locked} onclick={() => installed && ctl.openRemove(installed)}>
              {ownsFolder(installed) ? $_("app.addons.remove.button") : $_("app.addons.remove.unlist")}
            </UiButton>
          {/if}
          {#if installed}
            <ActionMenu size="md" items={installedActions(ctl, installed)} title={$_("ui.addons.actions")} />
          {/if}
        </div>
        <span class="src">
          {$_("app.addons.card.source")}: {available?.sourceName || details?.sourceId || (installed ? trustLabel(installed) : "")}
        </span>
      </div>
    </section>

    {#if installed?.catalogStatus === "revoked"}
      <Alert tone="error" compact text={$_("app.addons.revokedHint")} />
    {:else if installed?.catalogStatus === "blocked"}
      <Alert tone="warn" compact text={$_("app.addons.blockedHint")} />
    {/if}
    {#if !details && error && errorCode !== "ADDONS_ERR_NOT_IN_CATALOG"}
      <Alert tone="info" compact text={error} />
    {/if}

    <div class="body">
      <div class="left">
        {#if details}
          {#if details.screenshots.length > 0}
            <Gallery id={details.id} rev={details.rev} source={details.sourceId} versionName={ctl.versionName} shots={details.screenshots} />
          {/if}
          <Description {details} versionName={ctl.versionName} />
          <VersionHistory
            {details}
            {installed}
            locked={ctl.locked}
            lockReason={ctl.lockReason}
            {fromCatalog}
            bind:selected
            onInstall={(v) => ctl.openInstall({ kind: "install", ids: [details?.id ?? id], version: v, source: details?.sourceId })}
            onRollback={(v) => ctl.openInstall({ kind: "rollback", ids: [details?.id ?? id], version: v })} />
        {:else if installed}
          <!-- A local addon not in any catalog: its installed state only -->
          <Panel title={$_("ui.addons.page.localTitle")}>
            <dl class="facts">
              <dt>{$_("app.addons.local.version")}</dt><dd class="val">{installed.version ?? "—"}</dd>
              <dt>{$_("ui.addons.page.origin")}</dt><dd>{trustLabel(installed)}</dd>
              <dt>{$_("ui.addons.page.folder")}</dt><dd class="mono">{installed.dir}</dd>
              {#if installed.plugin}
                <dt>{$_("app.addons.local.plugin")}</dt>
                <dd>
                  {#if !installed.plugin.sha256}{$_("app.addons.plugin.noBuild")}
                  {:else if installed.plugin.consentOk}{$_("app.addons.plugin.allowed")}
                  {:else if installed.plugin.needsConsent}<span class="bad">{$_("app.addons.plugin.needsConsent")}</span>
                  {:else}{$_("app.addons.plugin.unchecked")}{/if}
                </dd>
              {/if}
            </dl>
            {#if installed.linked}
              <p class="dim">{$_("app.addons.linkedFolder", { values: { dir: installed.dir } })}</p>
            {:else if installed.trust === "local" && !ownsFolder(installed)}
              <p class="dim">{$_("app.addons.localFolder", { values: { dir: installed.dir } })}</p>
            {/if}
            {#if installed.reportState === "failed"}<p class="bad">{$_("app.addons.failed", { values: { reason: installed.reportReason ?? "" } })}</p>{/if}
            {#if installed.error}<p class="bad">{$_("app.addons.brokenFolder", { values: { error: installed.error } })}</p>{/if}
            {#if installed.before.length > 0}<p class="dim">{$_("app.addons.loadsAfter", { values: { list: installed.before.join(", ") } })}</p>{/if}
          </Panel>
        {/if}
      </div>

      <aside class="right">
        {#if details}
          <ImpactPanel {ctl} {details} {installed} {fromCatalog} {otherSource} {replacesLoading} bind:selected onShowFiles={showFiles} />

          {#if shown}
            <Panel title={$_("ui.addons.page.versionTitle", { values: { version: shown.v } })}>
              <dl class="facts">
                {#if shown.date}<dt>{$_("ui.addons.page.date")}</dt><dd>{shown.date}</dd>{/if}
                <dt>{$_("app.addons.card.size")}</dt>
                <dd>{$_("app.addons.plan.sizes", { values: { download: sizeText(shown.downloadSize, t), unpacked: sizeText(shown.size, t) } })}</dd>
                <dt>{$_("ui.addons.page.api")}</dt>
                <dd class="val">{shown.api || "—"}{#if shown.pluginApi}&nbsp;· {$_("ui.addons.page.pluginApi", { values: { api: shown.pluginApi } })}{/if}</dd>
                <dt>{$_("ui.addons.page.compat")}</dt><dd><CompatTag compat={shown.compat} games={shown.games} /></dd>
                {#if details.permission || details.license}
                  <dt>{$_("app.addons.card.license")}</dt>
                  <dd>
                    {details.license}
                    {#if details.permission}
                      · <button class="ui-link" onclick={() => openUrl(details?.permission)}>{$_("app.addons.card.permission")}</button>
                    {/if}
                  </dd>
                {/if}
              </dl>
            </Panel>

            <Panel title={$_("ui.addons.page.depsTitle")}>
              <dl class="facts">
                <dt>{$_("ui.addons.page.dependsOn")}</dt>
                <dd>
                  {#if shown.depends}
                    {#each dependsIds(shown.depends) as dep}
                      <span class="dep mono">{dep}{#if ctl.installedById.has(dep)}<span class="ok"> ✓</span>{/if}</span>
                    {/each}
                    <span class="raw mono">{shown.depends}</span>
                  {:else}—{/if}
                </dd>
                <dt>{$_("ui.addons.page.conflictsWith")}</dt>
                <dd class="mono">{shown.conflicts || "—"}</dd>
                <dt>{$_("ui.addons.page.access")}</dt>
                <dd class="caps">
                  {#if shown.caps.length > 0}
                    {#each shown.caps as c}
                      <Badge tone="red" title={$_(`ui.addons.page.capHint.${c}`, { default: $_(`app.addons.caps.${c}`, { default: c }) })}>
                        {$_(`app.addons.caps.${c}`, { default: c })}
                      </Badge>
                    {/each}
                  {:else}
                    <span class="dim">{$_("ui.addons.page.noCaps")}</span>
                  {/if}
                </dd>
              </dl>
            </Panel>
          {/if}

          {#if details.replaces}
            <Panel title={$_("app.addons.card.replacesTitle")}>
              {#snippet actions()}
                {#if details?.replaces && details.replaces.count > 0}
                  <button class="ui-link small" onclick={() => (showReplaced = !showReplaced)}>
                    {showReplaced ? $_("app.addons.hide") : $_("app.addons.card.replacesShow")}
                  </button>
                {/if}
              {/snippet}
              <p class="txt">
                {details.replaces.count === 0
                  ? $_("app.addons.card.replacesNone")
                  : $_("app.addons.card.replacesCount", { values: { count: details.replaces.count, texts: details.replaces.texts } })}
              </p>
              {#if details.replacesVersion || details.replaces.game}
                <p class="dim">{$_("app.addons.card.replacesOf", { values: { version: details.replacesVersion ?? "?", game: details.replaces.game || "?" } })}</p>
              {/if}
              {#if details.replaces.count > 0 && showReplaced}
                <ul class="files" bind:this={filesEl}>
                  {#each details.replaces.files as file}
                    <li class="mono">{file}</li>
                  {/each}
                </ul>
                {#if details.replaces.truncated}
                  <p class="dim">{$_("app.addons.card.replacesTruncated", { values: { shown: details.replaces.files.length, count: details.replaces.count } })}</p>
                {/if}
              {/if}
            </Panel>
          {/if}

          <Panel title={$_("ui.addons.page.links")}>
            <div class="links">
              {#if details.links.homepage}
                <UiButton size="sm" icon={Globe} onclick={() => openUrl(details?.links.homepage)}>{$_("app.addons.card.homepage")}</UiButton>
              {/if}
              {#if details.links.source}
                <UiButton size="sm" icon={Code2} onclick={() => openUrl(details?.links.source)}>{$_("app.addons.card.sourceCode")}</UiButton>
              {/if}
              {#if details.links.donate}
                <UiButton size="sm" icon={Heart} onclick={() => openUrl(details?.links.donate)}>{$_("app.addons.card.donate")}</UiButton>
              {/if}
              <UiButton size="sm" icon={Star} onclick={() => openUrl(details?.repoUrl)}>{$_("app.addons.card.rate")}</UiButton>
              <UiButton size="sm" icon={MessageSquareWarning} onclick={() => openUrl(details?.issuesUrl)}>{$_("app.addons.card.report")}</UiButton>
            </div>
          </Panel>
        {:else if installed && installedActions(ctl, installed).some((m) => !m.hidden)}
          <Panel title={$_("ui.addons.actions")}>
            <div class="links">
              {#each installedActions(ctl, installed).filter((m) => !m.hidden) as m}
                <UiButton size="sm" variant={m.danger ? "outline-danger" : "secondary"} disabled={m.disabled} title={m.title} onclick={m.onclick}>{m.label}</UiButton>
              {/each}
            </div>
          </Panel>
        {/if}
      </aside>
    </div>
  {/if}
</div>

<AddonsDialogs {ctl} />

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 24px 28px;
  }
  .ver {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .ver-label {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    white-space: nowrap;
  }
  .ver .ui-select {
    width: 230px;
  }
  .not-dock {
    font-size: var(--fs-xs);
    color: var(--c-amber-hi);
    white-space: nowrap;
  }
  .notice {
    display: block;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .hero {
    --_fill: var(--c-panel-solid);
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 14px 18px;
  }
  .hero-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .meta b {
    color: var(--c-text);
    font-weight: 600;
  }
  .badges {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .stat {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .tags {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .hero-act {
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 8px;
    max-width: 50%;
  }
  .btns {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
  .src {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    text-align: right;
  }
  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    gap: 16px;
    align-items: start;
  }
  @media (min-width: 1500px) {
    .body {
      grid-template-columns: minmax(0, 1fr) 380px;
    }
  }
  .left,
  .right {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }
  .facts {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 6px 14px;
    margin: 0;
    font-size: var(--fs-sm);
  }
  .facts dt {
    color: var(--c-text-3);
  }
  .facts dd {
    margin: 0;
    color: var(--c-text);
    min-width: 0;
    word-break: break-word;
  }
  .val {
    color: var(--c-blue) !important;
    font-family: var(--f-mono);
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    word-break: break-all;
  }
  .dep {
    display: block;
  }
  .raw {
    display: block;
    margin-top: 2px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .ok {
    color: var(--c-green);
  }
  .bad {
    color: var(--c-red-hi);
  }
  .caps {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .txt {
    margin: 0 0 4px;
    font-size: var(--fs-sm);
    color: var(--c-text);
  }
  .dim {
    margin: 4px 0 0;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  p.bad {
    margin: 4px 0 0;
    font-size: var(--fs-sm);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .files {
    margin: 8px 0 0;
    padding: 6px 8px 6px 22px;
    max-height: 260px;
    overflow-y: auto;
    background: #0f1112;
    border: 1px solid var(--c-line);
    color: var(--c-text-2);
    user-select: text;
  }
  .files li {
    font-size: var(--fs-xs);
  }
  .links {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }
  .links :global(.ui-btn) {
    min-width: 0;
  }
  .skeleton {
    --_fill: var(--c-panel-2);
    animation: pulse 1.4s ease-in-out infinite;
  }
  .skeleton.hero {
    height: 96px;
  }
  .skeleton.big {
    height: 360px;
  }
  .skeleton.side {
    height: 360px;
  }
  @keyframes pulse {
    50% {
      opacity: 0.5;
    }
  }
</style>
