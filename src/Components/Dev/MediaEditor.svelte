<script lang="ts">
  // Dev hub -> "Version media" (stage9.md §1.1, §1.4): releases on the left (available + installed + those that have
  // media), the form of the selected one on the right: cover, banner, screenshots, tagline and description ru/en.
  // One draft for the whole media.json; "Publish" sends it to every provider.
  import { _ } from "svelte-i18n";
  import { Search, Upload, Undo2, RotateCcw, Trash2, ChevronLeft, ChevronRight, X, Image as ImageIcon } from "lucide-svelte";
  import { configReady, localVersions } from "../../store/main";
  import { versions } from "../../store/upload";
  import { loadVersions } from "../../lib/versions";
  import { errorText } from "../../lib/errorCodes";
  import type { ImageKind } from "../../lib/imageCompress";
  import { UiButton, Alert, Badge, EmptyState } from "../../ui";
  import DevHead from "./DevHead.svelte";
  import ImageSlot from "./ImageSlot.svelte";
  import LocField from "./LocField.svelte";
  import PublishStatus from "./PublishStatus.svelte";
  import ConfirmBox from "./ConfirmBox.svelte";
  import { mediaEditor as ed, type MediaEntryDraft } from "./mediaEditorState.svelte";

  let query = $state("");
  let busySlot = $state<string | null>(null);
  let imgError = $state("");
  let confirm = $state<null | "publish" | "discard" | "reload" | "remove">(null);

  // First load of media.json (kept for the session: the draft survives tab switches).
  $effect(() => {
    if ($configReady && !ed.base && !ed.loading && !ed.loadError) void ed.load();
  });
  // The available releases are loaded by the Versions / Releases pages; load them here if nobody did yet.
  let versionsRequested = false;
  $effect(() => {
    if ($configReady && $versions.length === 0 && !versionsRequested) {
      versionsRequested = true;
      loadVersions().catch((e) => console.error("MediaEditor: loadVersions failed:", e));
    }
  });

  let installed = $derived(new Set([...$localVersions.values()].map((v) => v.name)));

  let names = $derived.by(() => {
    const set = new Set<string>();
    for (const v of $versions) set.add(v.name);
    for (const n of installed) set.add(n);
    for (const n of Object.keys(ed.base?.versions ?? {})) set.add(n);
    for (const n of Object.keys(ed.draft)) set.add(n);
    return [...set].sort((a, b) => a.localeCompare(b));
  });

  let list = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return names.filter((n) => !q || n.toLowerCase().includes(q));
  });

  let changed = $derived(new Set(ed.changedNames));

  // Select a release once the list is there (the first one with media, else the first one).
  $effect(() => {
    if (!ed.selected && ed.base && names.length) ed.selected = names.find((n) => ed.hasMedia(n)) ?? names[0];
  });

  // The form binds to a full entry: create an empty one for a release without media (not a change by itself).
  $effect(() => {
    if (ed.selected && !ed.draft[ed.selected]) ed.ensure(ed.selected);
  });
  let entry = $derived(ed.selected ? (ed.draft[ed.selected] ?? null) : null);

  async function pick(kind: ImageKind, slot: string, files: File[], apply: (e: MediaEntryDraft, paths: string[]) => void) {
    const release = ed.selected;
    if (!release) return;
    busySlot = slot;
    imgError = "";
    const paths: string[] = [];
    try {
      for (const f of files) paths.push(await ed.addImage(release, f, kind));
    } catch (e) {
      imgError = $_("ui.dev.ed.imageFailed", { values: { error: errorText(e) } });
    } finally {
      busySlot = null;
    }
    // Applied to the release the images were picked for (the selection may have changed meanwhile).
    const target = ed.draft[release];
    if (paths.length && target) apply(target, paths);
  }

  function move(i: number, d: number) {
    if (!entry) return;
    const s = entry.screenshots;
    const j = i + d;
    if (j < 0 || j >= s.length) return;
    [s[i], s[j]] = [s[j], s[i]];
  }

  function reload() {
    confirm = null;
    ed.publisher.reset();
    void ed.load();
  }

  function askReload() {
    if (ed.dirty) confirm = "reload";
    else reload();
  }

  async function doPublish() {
    confirm = null;
    await ed.publish();
  }

  let newImages = $derived(ed.usedPending.length);
</script>

<div class="medpage">
  <DevHead title={$_("ui.dev.tab.media")}>
    {#snippet actions()}
      {#if ed.dirty}<Badge tone="amber">{$_("ui.dev.ed.unsaved")}</Badge>{/if}
      <UiButton size="sm" variant="ghost" icon={RotateCcw} onclick={askReload} title={$_("ui.dev.ed.reloadHint")} loading={ed.loading} disabled={ed.publisher.busy}>
        {$_("ui.dev.ed.reload")}
      </UiButton>
      <UiButton size="sm" variant="ghost" icon={Undo2} onclick={() => (confirm = "discard")} disabled={!ed.dirty || ed.publisher.busy}>
        {$_("ui.dev.ed.discard")}
      </UiButton>
      <UiButton size="sm" variant="primary" icon={Upload} onclick={() => (confirm = "publish")} disabled={!ed.dirty || !ed.base} loading={ed.publisher.busy}>
        {$_("ui.dev.ed.publish")}
      </UiButton>
    {/snippet}
  </DevHead>

  {#if ed.loadError || imgError || ed.publisher.busy || ed.publisher.error || ed.publisher.results}
    <div class="alerts">
      {#if ed.loadError}
        <Alert tone="warn" compact text={$_("ui.dev.ed.loadFailed", { values: { error: ed.loadError } })}>
          {#snippet actions()}
            <UiButton size="sm" onclick={() => ed.load()} loading={ed.loading}>{$_("ui.common.retry")}</UiButton>
          {/snippet}
        </Alert>
      {/if}
      {#if imgError}<Alert tone="error" compact text={imgError} onclose={() => (imgError = "")} />{/if}
      <PublishStatus publisher={ed.publisher} onretry={(p) => ed.retry(p)} onreload={askReload} />
    </div>
  {/if}

  <div class="body">
    <aside class="list">
      <div class="search">
        <Search size={14} />
        <input class="ui-input" type="search" bind:value={query} placeholder={$_("ui.dev.rel.search")} />
      </div>
      <div class="cap">{$_("ui.dev.media.listTitle")} · {names.length}</div>
      <div class="scroll">
        {#if names.length === 0}
          <div class="none">{ed.loading ? $_("ui.common.loading") : $_("ui.dev.media.noReleases")}</div>
        {:else if list.length === 0}
          <div class="none">{$_("ui.dev.rel.nothingFound")}</div>
        {/if}
        {#each list as name (name)}
          <button class="row" class:on={ed.selected === name} onclick={() => (ed.selected = name)} title={name}>
            <span class="name">{name}</span>
            <span class="st">
              {#if changed.has(name)}<span class="chg">{$_("ui.dev.ed.changed")}</span>{/if}
              {#if ed.hasMedia(name)}
                <span class="has"><ImageIcon size={11} /> {$_("ui.dev.media.hasMedia")}</span>
              {:else}
                <span>{$_("ui.dev.media.noMedia")}</span>
              {/if}
              {#if installed.has(name)}<span>· {$_("ui.dev.media.installed")}</span>{/if}
            </span>
          </button>
        {/each}
      </div>
    </aside>

    <section class="detail">
      {#if !ed.base && ed.loading}
        <div class="none">{$_("ui.common.loading")}</div>
      {:else if !entry || !ed.selected}
        <EmptyState icon={ImageIcon} title={$_("ui.dev.media.pickTitle")} text={$_("ui.dev.media.pickText")} />
      {:else}
        {@const name = ed.selected}
        <div class="rhead">
          <div class="rt">
            <h2 title={name}>{name}</h2>
            {#if changed.has(name)}<Badge tone="amber">{$_("ui.dev.ed.changed")}</Badge>{/if}
          </div>
          {#if ed.hasMedia(name)}
            <UiButton size="sm" variant="outline-danger" icon={Trash2} onclick={() => (confirm = "remove")} disabled={ed.publisher.busy}>
              {$_("ui.dev.media.removeAll")}
            </UiButton>
          {/if}
        </div>

        <div class="top">
          <div class="cov">
            <span class="lbl">{$_("ui.dev.media.cover")}</span>
            <ImageSlot
              kind="cover"
              path={entry.cover}
              pending={!!entry.cover && ed.pending.has(entry.cover)}
              busy={busySlot === "cover"}
              onpick={(f) => pick("cover", "cover", f, (e, p) => (e.cover = p[0]))}
              onclear={() => entry && (entry.cover = null)} />
            <span class="hint">{$_("ui.dev.media.coverHint")}</span>
          </div>
          <div class="side">
            <div class="ban">
              <span class="lbl">{$_("ui.dev.media.banner")}</span>
              <ImageSlot
                kind="banner"
                path={entry.banner}
                pending={!!entry.banner && ed.pending.has(entry.banner)}
                busy={busySlot === "banner"}
                onpick={(f) => pick("banner", "banner", f, (e, p) => (e.banner = p[0]))}
                onclear={() => entry && (entry.banner = null)} />
              <span class="hint">{$_("ui.dev.media.bannerHint")}</span>
            </div>
            <LocField label={$_("ui.dev.media.tagline")} bind:value={entry.tagline} maxlength={120} placeholder={$_("ui.dev.media.taglinePh")} />
          </div>
        </div>

        <div class="shots">
          <div class="shead">
            <span class="lbl">{$_("ui.dev.media.screenshots")} · {entry.screenshots.length}</span>
            <span class="hint">{$_("ui.dev.media.shotsHint")}</span>
          </div>
          <div class="grid">
            {#each entry.screenshots as s, i (s + i)}
              <div class="shot">
                <ImageSlot kind="shot" path={s} pending={ed.pending.has(s)} onpick={(f) => pick("screenshot", `shot${i}`, f, (e, p) => (e.screenshots[i] = p[0]))} />
                <div class="sbar">
                  <span class="num">{i + 1}</span>
                  <button class="sb" title={$_("ui.dev.media.moveLeft")} disabled={i === 0} onclick={() => move(i, -1)}><ChevronLeft size={14} /></button>
                  <button class="sb" title={$_("ui.dev.media.moveRight")} disabled={i === entry.screenshots.length - 1} onclick={() => move(i, 1)}>
                    <ChevronRight size={14} />
                  </button>
                  <span class="sp"></span>
                  <button class="sb del" title={$_("ui.dev.ed.removeImage")} onclick={() => entry && entry.screenshots.splice(i, 1)}><X size={14} /></button>
                </div>
              </div>
            {/each}
            <div class="shot">
              <ImageSlot
                kind="shot"
                multiple
                label={$_("ui.dev.media.addShots")}
                busy={busySlot === "shots"}
                onpick={(f) => pick("screenshot", "shots", f, (e, p) => e.screenshots.push(...p))} />
            </div>
          </div>
        </div>

        <LocField label={$_("ui.dev.media.description")} bind:value={entry.description} multiline markdown rows={8} placeholder={$_("ui.dev.media.descriptionPh")} />
      {/if}
    </section>
  </div>
</div>

{#if confirm === "publish"}
  <ConfirmBox
    title={$_("ui.dev.ed.publishTitle")}
    text={$_("ui.dev.media.publishText", { values: { count: newImages } })}
    items={ed.changedNames}
    confirmLabel={$_("ui.dev.ed.publish")}
    onconfirm={doPublish}
    oncancel={() => (confirm = null)} />
{:else if confirm === "discard"}
  <ConfirmBox
    title={$_("ui.dev.ed.discardTitle")}
    text={$_("ui.dev.ed.discardText")}
    items={ed.changedNames}
    confirmLabel={$_("ui.dev.ed.discard")}
    danger
    onconfirm={() => {
      confirm = null;
      ed.discard();
    }}
    oncancel={() => (confirm = null)} />
{:else if confirm === "reload"}
  <ConfirmBox
    title={$_("ui.dev.ed.reloadTitle")}
    text={$_("ui.dev.ed.reloadText")}
    confirmLabel={$_("ui.dev.ed.reload")}
    danger
    onconfirm={reload}
    oncancel={() => (confirm = null)} />
{:else if confirm === "remove" && ed.selected}
  <ConfirmBox
    title={$_("ui.dev.media.removeTitle")}
    text={$_("ui.dev.media.removeText", { values: { name: ed.selected } })}
    confirmLabel={$_("ui.dev.media.removeAll")}
    danger
    onconfirm={() => {
      confirm = null;
      if (ed.selected) ed.remove(ed.selected);
    }}
    oncancel={() => (confirm = null)} />
{/if}

<style>
  .medpage {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .alerts {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 20px 0;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    margin-top: 10px;
    border-top: 1px solid var(--c-line);
  }
  .list {
    width: 236px;
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.45);
  }
  .search {
    position: relative;
    padding: 10px 10px 6px;
    color: var(--c-text-3);
  }
  .search :global(svg) {
    position: absolute;
    left: 20px;
    top: 19px;
  }
  .search .ui-input {
    width: 100%;
    padding-left: 30px;
  }
  .cap {
    margin: 4px 12px 4px;
    font-size: 10px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--c-text-3);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 10px 10px;
  }
  .none {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    padding: 8px 2px;
  }
  .row {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    padding: 7px 10px 7px 12px;
    background: none;
    border: none;
    border-bottom: 1px solid var(--c-line-soft);
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .row:hover {
    background: var(--c-hover);
  }
  .row.on {
    background: var(--c-active-row);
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
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .st {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    overflow: hidden;
    white-space: nowrap;
  }
  .has {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--c-green);
  }
  .chg {
    color: var(--c-amber-hi);
  }
  .detail {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    padding: 14px 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .rhead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .rt {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }
  h2 {
    margin: 0;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-xl);
    letter-spacing: 0.03em;
    color: var(--c-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .lbl {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .hint {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .top {
    display: grid;
    grid-template-columns: 170px minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .cov,
  .ban {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }
  .shots {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .shead {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 10px;
  }
  .shot {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .sbar {
    display: flex;
    align-items: center;
    gap: 3px;
  }
  .num {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    min-width: 14px;
  }
  .sp {
    flex: 1;
  }
  .sb {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    background: none;
    border: 1px solid var(--c-line);
    color: var(--c-text-2);
    cursor: pointer;
  }
  .sb:hover:not(:disabled) {
    border-color: var(--c-amber);
    color: var(--c-amber-hi);
  }
  .sb.del:hover:not(:disabled) {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .sb:disabled {
    opacity: 0.35;
    cursor: default;
  }
</style>
