<script lang="ts">
  // The card of an addon of the catalog (11 §9): the description in the language of the launcher (§3.3, markdown
  // through marked + DOMPurify; its images of the addon's catalog/ through the backend), screenshots, every version with its changelog and compatibility, dependencies,
  // conflicts, sizes, authors, license, links; install / update / roll back to a version / remove. K10: the card of
  // one source (`source`): its files come from there; an addon installed from another source offers "Change the source".
  import { _, locale } from "svelte-i18n";
  import { untrack } from "svelte";
  import { open } from "@tauri-apps/plugin-shell";
  import Modal from "../../Dialogs/Base.svelte";
  import Button from "../Button.svelte";
  import CompatTag from "./CompatTag.svelte";
  import AddonImage from "./AddonImage.svelte";
  import {
    addonDescriptionMarkdown,
    addonMarkdown,
    addonsError,
    cardCompat,
    cmpVersions,
    getAddonDetails,
    isBadCompat,
    showMarkdownImages,
    sizeText,
    type AddonDetails,
    type AvailableView,
    type InstalledView,
    type VersionView,
  } from "../../lib/addons";

  let {
    id,
    source = null,
    versionName,
    available,
    installed,
    locked,
    onInstall,
    onUpdate,
    onRollback,
    onRemove,
    onClose,
  }: {
    /** null — closed. */
    id: string | null;
    /** The source of the card (K10); null — the source of the installed addon, else the first that lists it. */
    source?: string | null;
    versionName: string;
    available: AvailableView | null;
    installed: InstalledView | null;
    /** No operation now (the game runs, an operation runs, the game is too old). */
    locked: boolean;
    /** `source` — the source of the card; `switchSource` — "Change the source" of an addon installed from another one. */
    onInstall: (id: string, version?: string, source?: string, switchSource?: boolean) => void;
    onUpdate: (id: string) => void;
    onRollback: (id: string, version: string) => void;
    onRemove: (addon: InstalledView) => void;
    onClose: () => void;
  } = $props();

  let show = $state(false);
  let details = $state<AddonDetails | null>(null);
  let loading = $state(false);
  let error = $state("");
  let zoom = $state<string | null>(null);
  let showReplaced = $state(false);

  let t = (key: string) => $_(key);
  // The addon is installed from this catalog: its versions can be put instead (rollback pins)
  let fromCatalog = $derived(!!installed && installed.source === "index" && (!details || installed.catalog === details.sourceId));
  // Installed from another source than the one of this card (11 §7.3): "Change the source" installs it from here again
  let otherSource = $derived(!!installed && installed.source === "index" && !!details && installed.catalog !== details.sourceId);
  let shown = $derived(details?.versions.find((v) => v.v === (details?.recommended ?? available?.recommended)) ?? details?.versions[0] ?? null);
  let description = $derived(details?.description ? addonDescriptionMarkdown(details.description, details.descriptionFile) : null);
  let descriptionEl = $state<HTMLElement | null>(null);

  // The images of the description (files of the addon's catalog/) go into their placeholders once {@html} put them
  $effect(() => {
    const [md, el, card] = [description, descriptionEl, details];
    if (!md || !el || !card || md.images.length === 0) return;
    return showMarkdownImages(el, md, card.id, card.rev, versionName || undefined, card.sourceId);
  });
  // The last request of the card: an older answer (another addon, the previous language) is dropped
  let loadSeq = 0;

  $effect(() => {
    const current = id;
    const from = source;
    const lang = $locale; // a change of the language of the launcher reads the description of that language
    if (current) {
      show = true;
      untrack(() => {
        if (details && (details.id !== current || (from && details.sourceId !== from))) details = null;
        load(current, lang ?? "", from ?? undefined);
      });
    } else {
      loadSeq++;
      show = false;
      details = null;
      zoom = null;
      showReplaced = false;
      error = "";
      loading = false;
    }
  });

  async function load(addonId: string, lang: string, from?: string) {
    const seq = ++loadSeq;
    loading = true;
    error = "";
    try {
      const d = await getAddonDetails(addonId, versionName, lang, from);
      if (seq === loadSeq) details = d;
    } catch (e) {
      if (seq !== loadSeq) return;
      const info = addonsError(e);
      error = `${$_(info.key)} ${info.detail}`.trim();
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  /** Links of the markdown open in the browser, never inside the launcher (the middle button too). */
  function onMarkdownClick(e: MouseEvent) {
    const link = (e.target as HTMLElement | null)?.closest("a");
    if (!link) return;
    e.preventDefault();
    if (e.type === "auxclick" && e.button !== 1) return;
    openUrl(link.getAttribute("href") ?? "");
  }

  function openUrl(url: string) {
    if (/^https:\/\//i.test(url)) open(url).catch((err) => console.error("addons: open", url, err));
  }

  function installable(v: VersionView): boolean {
    return !v.yanked && !v.revoked && !isBadCompat(v.compat);
  }

  function errorLine(err: { code: string; detail: string } | null): string {
    if (!err) return "";
    const info = addonsError(err);
    return `${$_(info.key)} ${info.detail}`.trim();
  }
</script>

<Modal bind:showModal={show} {onClose} maxWidth="900px">
  {#snippet header()}
    <span class="title">
      {#if id && (details?.icon || available?.icon)}
        <AddonImage {id} rev={details?.rev ?? available?.rev} path={details?.icon ?? available?.icon} {versionName} source={details?.sourceId ?? source ?? ""} style="width: 32px; height: 32px; border-radius: 6px;" />
      {/if}
      {details?.name ?? available?.name ?? id ?? ""}
      <span class="mono muted">{id}</span>
    </span>
  {/snippet}

  <div class="body">
    {#if loading && !details}
      <p class="muted">{$_("app.addons.loading")}</p>
    {/if}
    {#if error}
      <p class="error">{error}</p>
    {/if}

    {#if details}
      <p>{details.summary}</p>
      <div class="tags">
        <span class="tag">{$_(`app.addons.types.${details.typeName}`, { default: details.typeName })}</span>
        {#if available}
          <CompatTag compat={cardCompat(available)} />
        {/if}
        {#each details.tags as tag}
          <span class="tag tag-muted">{tag}</span>
        {/each}
        {#if details.status !== "listed"}
          <span class="tag tag-bad">{$_(`app.addons.status.${details.status}`, { default: details.status })}</span>
        {/if}
        {#if installed}
          <span class="tag tag-ok">{$_("app.addons.installedVersion", { values: { version: installed.version ?? "?" } })}</span>
        {/if}
      </div>

      <div class="meta">
        {#if details.authors.length > 0}
          <span class="key">{$_("app.addons.card.authors")}</span><span>{details.authors.join(", ")}</span>
        {/if}
        {#if details.maintainers.length > 0}
          <span class="key">{$_("app.addons.card.maintainers")}</span><span>{details.maintainers.join(", ")}</span>
        {/if}
        <span class="key">{$_("app.addons.card.license")}</span>
        <span>
          {details.license}
          {#if details.permission}
            — <button class="link" onclick={() => openUrl(details?.permission ?? "")}>{$_("app.addons.card.permission")}</button>
          {/if}
        </span>
        {#if available && (available.stars !== null || available.downloads !== null)}
          <span class="key">{$_("app.addons.card.popularity")}</span>
          <span>★ {available.stars ?? 0} · ⬇ {available.downloads ?? 0}</span>
        {/if}
        {#if shown}
          <span class="key">{$_("app.addons.card.size")}</span>
          <span>{$_("app.addons.plan.sizes", { values: { download: sizeText(shown.downloadSize, t), unpacked: sizeText(shown.size, t) } })}</span>
          {#if shown.depends}
            <span class="key">{$_("app.addons.card.depends")}</span><span class="mono">{shown.depends}</span>
          {/if}
          {#if shown.conflicts}
            <span class="key">{$_("app.addons.card.conflicts")}</span><span class="mono">{shown.conflicts}</span>
          {/if}
          {#if shown.caps.length > 0}
            <span class="key">{$_("app.addons.capsTitle")}</span>
            <span class="notice">{shown.caps.map((c) => $_(`app.addons.caps.${c}`, { default: c })).join(", ")}</span>
          {/if}
        {/if}
        <span class="key">{$_("app.addons.card.source")}</span>
        <span>
          {available?.sourceName || details.sourceId}
          {#if available && !available.official}<span class="tag tag-warn">{$_("app.addons.sources.thirdParty")}</span>{/if}
        </span>
        {#if details.replaces}
          <span class="key">{$_("app.addons.card.replacesTitle")}</span>
          <span>
            {#if details.replaces.count === 0}
              {$_("app.addons.card.replacesNone")}
            {:else}
              {$_("app.addons.card.replacesCount", { values: { count: details.replaces.count, texts: details.replaces.texts } })}
              <button class="link" onclick={() => (showReplaced = !showReplaced)}>
                {showReplaced ? $_("app.addons.hide") : $_("app.addons.card.replacesShow")}
              </button>
            {/if}
            {#if details.replacesVersion || details.replaces.game}
              <span class="muted small">
                {$_("app.addons.card.replacesOf", { values: { version: details.replacesVersion ?? "?", game: details.replaces.game || "?" } })}
              </span>
            {/if}
          </span>
        {/if}
      </div>
      {#if details.replaces && details.replaces.count > 0 && showReplaced}
        <ul class="files">
          {#each details.replaces.files as file}
            <li class="mono">{file}</li>
          {/each}
        </ul>
        {#if details.replaces.truncated}
          <p class="muted small">{$_("app.addons.card.replacesTruncated", { values: { shown: details.replaces.files.length, count: details.replaces.count } })}</p>
        {/if}
      {/if}

      <div class="links">
        {#if details.links.homepage}
          <button class="link" onclick={() => openUrl(details?.links.homepage ?? "")}>{$_("app.addons.card.homepage")}</button>
        {/if}
        {#if details.links.source}
          <button class="link" onclick={() => openUrl(details?.links.source ?? "")}>{$_("app.addons.card.sourceCode")}</button>
        {/if}
        {#if details.links.donate}
          <button class="link" onclick={() => openUrl(details?.links.donate ?? "")}>{$_("app.addons.card.donate")}</button>
        {/if}
        <button class="link" onclick={() => openUrl(details?.repoUrl ?? "")}>{$_("app.addons.card.rate")}</button>
        <button class="link" onclick={() => openUrl(details?.issuesUrl ?? "")}>{$_("app.addons.card.report")}</button>
      </div>

      {#if details.screenshots.length > 0}
        <div class="shots">
          {#each details.screenshots as shot}
            <button class="shot" onclick={() => (zoom = shot)}>
              <AddonImage id={details.id} rev={details.rev} path={shot} {versionName} source={details.sourceId} style="height: 120px; min-width: 160px; border-radius: 4px;" />
            </button>
          {/each}
        </div>
      {/if}
      {#if zoom}
        <button class="zoom" onclick={() => (zoom = null)}>
          <AddonImage id={details.id} rev={details.rev} path={zoom} {versionName} source={details.sourceId} style="max-width: 100%; max-height: 60vh; min-height: 120px; margin: 0 auto;" />
        </button>
      {/if}

      <h3>{$_("app.addons.card.description")}</h3>
      {#if description}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="markdown-body" bind:this={descriptionEl} onclick={onMarkdownClick} onauxclick={onMarkdownClick}>{@html description.html}</div>
      {:else if details.descriptionError}
        <p class="muted small">{errorLine(details.descriptionError)}</p>
      {:else}
        <p class="muted small">{$_("app.addons.card.noDescription")}</p>
      {/if}

      <h3>{$_("app.addons.card.versions")}</h3>
      {#if details.historyError}
        <p class="muted small">{$_("app.addons.card.historyError")} {errorLine(details.historyError)}</p>
      {/if}
      {#each details.versions as v (v.v)}
        <div class="version">
          <div class="head">
            <b>{v.v}</b>
            {#if v.date}<span class="muted small">{v.date}</span>{/if}
            <CompatTag compat={v.compat} />
            {#if v.pre}<span class="tag tag-warn">{$_("app.addons.beta")}</span>{/if}
            {#if v.breaksSaves}<span class="tag tag-bad">{$_("app.addons.breaksSaves")}</span>{/if}
            {#if v.yanked}<span class="tag tag-bad">{$_("app.addons.yanked")}</span>{/if}
            {#if v.revoked}<span class="tag tag-bad">{$_("app.addons.status.revoked")}</span>{/if}
            {#if v.v === details.recommended}<span class="tag tag-ok">{$_("app.addons.card.recommended")}</span>{/if}
            {#if installed && v.v === installed.version}<span class="tag">{$_("app.addons.card.current")}</span>{/if}
            <span class="spacer"></span>
            {#if installable(v) && !locked}
              {#if fromCatalog && installed && v.v !== installed.version}
                <Button size="slim" onclick={() => onRollback(details?.id ?? "", v.v)}>
                  {cmpVersions(v.v, installed.version ?? "") < 0 ? $_("app.addons.rollback") : $_("app.addons.card.installThis")}
                </Button>
              {:else if !installed}
                <Button size="slim" onclick={() => onInstall(details?.id ?? "", v.v, details?.sourceId)}>{$_("app.addons.card.installThis")}</Button>
              {/if}
            {/if}
          </div>
          {#if v.depends}<div class="small muted">{$_("app.addons.card.depends")} <span class="mono">{v.depends}</span></div>{/if}
          {#if v.notes}
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
            <div class="markdown-body notes" onclick={onMarkdownClick} onauxclick={onMarkdownClick}>{@html addonMarkdown(v.notes)}</div>
          {/if}
        </div>
      {/each}
      {#if fromCatalog}
        <p class="muted small">{$_("app.addons.card.rollbackHint")}</p>
      {/if}
    {/if}
  </div>

  {#snippet footer()}
    {#if details && !locked}
      {#if !installed && details.recommended}
        <Button size="slim" onclick={() => onInstall(details?.id ?? "", undefined, details?.sourceId)}>{$_("app.addons.install")}</Button>
      {/if}
      {#if otherSource && details.recommended}
        <Button size="slim" isYellow={true} onclick={() => onInstall(details?.id ?? "", undefined, details?.sourceId, true)}>
          {$_("app.addons.sources.switch")}
        </Button>
      {/if}
      {#if installed && installed.update && fromCatalog}
        <Button size="slim" onclick={() => onUpdate(details?.id ?? "")}>{$_("app.addons.updateTo", { values: { version: installed.update } })}</Button>
      {/if}
      {#if installed && installed.trust !== "first_party"}
        <Button size="slim" isRed={true} onclick={() => installed && onRemove(installed)}>{$_("app.addons.remove.button")}</Button>
      {/if}
    {/if}
    <Button
      size="slim"
      onclick={() => {
        show = false;
        onClose();
      }}>{$_("app.addons.close")}</Button>
  {/snippet}
</Modal>

<style>
  .title,
  p,
  span,
  div,
  b,
  h3 {
    color: white;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .body {
    text-align: left;
    max-height: 68vh;
    overflow-y: auto;
    padding-right: 8px;
  }
  p {
    margin: 0 0 8px 0;
  }
  h3 {
    margin: 16px 0 8px 0;
    font-size: 1.05em;
  }
  .tags,
  .head,
  .links {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .tags {
    margin-bottom: 10px;
  }
  .links {
    margin: 10px 0;
  }
  .meta {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 14px;
    font-size: 0.92em;
  }
  .key {
    opacity: 0.7;
  }
  .tag {
    font-size: 0.8em;
    padding: 1px 8px;
    border-radius: 10px;
    background-color: rgba(61, 93, 236, 0.6);
  }
  .tag-muted {
    background-color: rgba(120, 120, 120, 0.5);
  }
  .tag-ok {
    background-color: rgba(60, 150, 90, 0.7);
  }
  .tag-warn {
    background-color: rgba(200, 150, 40, 0.7);
  }
  .tag-bad {
    background-color: rgba(200, 70, 70, 0.75);
  }
  .mono {
    font-family: monospace;
    font-size: 0.9em;
  }
  .muted {
    opacity: 0.7;
  }
  .small {
    font-size: 0.88em;
  }
  .notice {
    color: #f5c858;
  }
  .error {
    color: #f55858;
  }
  .spacer {
    flex: 1;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: rgba(150, 170, 255, 1);
    cursor: pointer;
    font-size: 0.92em;
  }
  .shots {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    padding-bottom: 6px;
  }
  .shot {
    padding: 0;
    border: none;
    background: none;
    cursor: zoom-in;
    flex: 0 0 auto;
  }
  .zoom {
    display: block;
    width: 100%;
    padding: 0;
    margin: 8px 0;
    border: none;
    background: rgba(0, 0, 0, 0.5);
    cursor: zoom-out;
  }
  .files {
    margin: 6px 0 8px 0;
    padding-left: 1.2rem;
    max-height: 30vh;
    overflow-y: auto;
    font-size: 0.85em;
    text-align: left;
    word-break: break-all;
  }
  .files li {
    color: white;
  }
  .version {
    padding: 6px 10px;
    margin-bottom: 8px;
    background-color: rgba(0, 0, 0, 0.2);
    border-radius: 4px;
  }
  .markdown-body {
    font-size: 0.92em;
    line-height: 1.45;
    word-break: break-word;
  }
  .markdown-body :global(a) {
    color: rgba(150, 170, 255, 1);
  }
  .markdown-body :global(img.markdown-image) {
    display: block;
    max-width: 100%;
    height: auto;
    margin: 6px 0;
    border-radius: 4px;
  }
  .markdown-body :global(h1),
  .markdown-body :global(h2),
  .markdown-body :global(h3) {
    font-size: 1.05em;
    margin: 10px 0 6px 0;
  }
  .notes {
    margin-top: 4px;
    opacity: 0.9;
  }
</style>
