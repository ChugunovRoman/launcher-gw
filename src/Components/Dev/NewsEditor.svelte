<script lang="ts">
  // Dev hub -> "News" (stage9.md §1.2, §1.4): news list (pinned first, newest first) + "New", the form of the selected
  // item (id, date, pinned, ru/en texts, image, link, versions) and a preview card. One draft for the whole news.json.
  import { _ } from "svelte-i18n";
  import { Plus, Upload, Undo2, RotateCcw, Trash2, Pin, Newspaper, TriangleAlert } from "lucide-svelte";
  import { configReady, localVersions } from "../../store/main";
  import { versions } from "../../store/upload";
  import { errorText } from "../../lib/errorCodes";
  import { UiButton, Alert, Badge, EmptyState, Toggle } from "../../ui";
  import NewsCard from "../Home/NewsCard.svelte";
  import Markdown from "../Home/Markdown.svelte";
  import DevHead from "./DevHead.svelte";
  import Field from "./Field.svelte";
  import ImageSlot from "./ImageSlot.svelte";
  import LocField from "./LocField.svelte";
  import PublishStatus from "./PublishStatus.svelte";
  import ConfirmBox from "./ConfirmBox.svelte";
  import { LANGS, type Lang } from "./mediaPublish.svelte";
  import { newsEditor as ed, autoId, type NewsErrors } from "./newsEditorState.svelte";

  let imgBusy = $state(false);
  let imgError = $state("");
  let previewLang = $state<Lang>("ru");
  let confirm = $state<null | "publish" | "discard" | "reload" | "delete">(null);

  $effect(() => {
    if ($configReady && !ed.base && !ed.loading && !ed.loadError) void ed.load();
  });

  // Open the first item (pinned / newest) when nothing is selected.
  $effect(() => {
    if (!ed.selected && ed.sorted.length) ed.selected = ed.sorted[0].key;
  });

  let item = $derived(ed.items.find((n) => n.key === ed.selected) ?? null);
  let errs = $derived<NewsErrors>((item && ed.errors.get(item.key)) || {});

  // New items: the id follows the date and the ru title until it is typed by hand.
  $effect(() => {
    const n = item;
    if (!n || !n.isNew || n.idTouched) return;
    const id = autoId(n);
    if (n.id !== id) n.id = id;
  });

  let releaseNames = $derived.by(() => {
    const set = new Set<string>();
    for (const v of $versions) set.add(v.name);
    for (const v of $localVersions.values()) set.add(v.name);
    for (const n of ed.items) for (const v of n.versions) set.add(v);
    return [...set].sort((a, b) => a.localeCompare(b));
  });

  function toggleVersion(name: string, on: boolean) {
    if (!item) return;
    const i = item.versions.indexOf(name);
    if (on && i < 0) item.versions.push(name);
    if (!on && i >= 0) item.versions.splice(i, 1);
  }

  async function pickImage(files: File[]) {
    const n = item;
    if (!n || !files[0]) return;
    imgBusy = true;
    imgError = "";
    try {
      await ed.setImage(n, files[0]);
    } catch (e) {
      imgError = $_("ui.dev.ed.imageFailed", { values: { error: errorText(e) } });
    } finally {
      imgBusy = false;
    }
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

  let invalidCount = $derived(ed.errors.size);
  let firstInvalid = $derived(ed.sorted.find((n) => ed.errors.has(n.key)) ?? null);
  let changedTitles = $derived(ed.items.filter((n) => ed.isChanged(n)).map((n) => n.title.ru || n.id));

  const pick = (t: Record<string, string>, l: Lang) => (t[l]?.trim() ? t[l] : t.ru) ?? "";
</script>

<div class="newspage">
  <DevHead title={$_("ui.dev.tab.news")}>
    {#snippet actions()}
      {#if ed.dirty}<Badge tone="amber">{$_("ui.dev.ed.unsaved")}</Badge>{/if}
      <UiButton size="sm" variant="ghost" icon={RotateCcw} onclick={askReload} title={$_("ui.dev.ed.reloadHint")} loading={ed.loading} disabled={ed.publisher.busy}>
        {$_("ui.dev.ed.reload")}
      </UiButton>
      <UiButton size="sm" variant="ghost" icon={Undo2} onclick={() => (confirm = "discard")} disabled={!ed.dirty || ed.publisher.busy}>
        {$_("ui.dev.ed.discard")}
      </UiButton>
      <UiButton
        size="sm"
        variant="primary"
        icon={Upload}
        onclick={() => (confirm = "publish")}
        disabled={!ed.dirty || !ed.base || invalidCount > 0}
        title={invalidCount > 0 ? $_("ui.dev.news.blocked", { values: { count: invalidCount } }) : undefined}
        loading={ed.publisher.busy}>
        {$_("ui.dev.ed.publish")}
      </UiButton>
    {/snippet}
  </DevHead>

  {#if ed.loadError || imgError || invalidCount > 0 || ed.publisher.busy || ed.publisher.error || ed.publisher.results}
    <div class="alerts">
      {#if ed.loadError}
        <Alert tone="warn" compact text={$_("ui.dev.ed.loadFailed", { values: { error: ed.loadError } })}>
          {#snippet actions()}
            <UiButton size="sm" onclick={() => ed.load()} loading={ed.loading}>{$_("ui.common.retry")}</UiButton>
          {/snippet}
        </Alert>
      {/if}
      {#if invalidCount > 0}
        <Alert tone="warn" compact text={$_("ui.dev.news.blocked", { values: { count: invalidCount } })}>
          {#snippet actions()}
            {#if firstInvalid && firstInvalid.key !== ed.selected}
              <UiButton size="sm" onclick={() => firstInvalid && (ed.selected = firstInvalid.key)}>{$_("ui.dev.news.showInvalid")}</UiButton>
            {/if}
          {/snippet}
        </Alert>
      {/if}
      {#if imgError}<Alert tone="error" compact text={imgError} onclose={() => (imgError = "")} />{/if}
      <PublishStatus publisher={ed.publisher} onretry={(p) => ed.retry(p)} onreload={askReload} />
    </div>
  {/if}

  <div class="body">
    <aside class="list">
      <div class="new">
        <UiButton size="sm" icon={Plus} full onclick={() => ed.create()} disabled={!ed.base || ed.publisher.busy}>{$_("ui.dev.news.create")}</UiButton>
      </div>
      <div class="cap">{$_("ui.dev.news.listTitle")} · {ed.items.length}</div>
      <div class="scroll">
        {#if ed.items.length === 0}
          <div class="none">{ed.loading ? $_("ui.common.loading") : $_("ui.dev.news.empty")}</div>
        {/if}
        {#each ed.sorted as n (n.key)}
          {@const bad = ed.errors.has(n.key)}
          <button class="row" class:on={ed.selected === n.key} onclick={() => (ed.selected = n.key)} title={n.id}>
            <span class="name">
              {#if n.pinned}<Pin size={11} />{/if}
              {#if bad}<span class="warn"><TriangleAlert size={12} /></span>{/if}
              <span class="tt">{n.title.ru || n.title.en || $_("ui.dev.news.untitled")}</span>
            </span>
            <span class="st">
              <span>{n.date}</span>
              {#if n.isNew}<span class="chg">· {$_("ui.dev.news.isNew")}</span>{:else if ed.isChanged(n)}<span class="chg">· {$_("ui.dev.ed.changed")}</span>{/if}
              {#if n.versions.length}<span>· {$_("ui.dev.news.versionsCount", { values: { count: n.versions.length } })}</span>{/if}
            </span>
          </button>
        {/each}
      </div>
    </aside>

    <section class="detail">
      {#if !ed.base && ed.loading}
        <div class="none">{$_("ui.common.loading")}</div>
      {:else if !item}
        <EmptyState icon={Newspaper} title={$_("ui.dev.news.pickTitle")} text={$_("ui.dev.news.pickText")}>
          <UiButton size="sm" icon={Plus} onclick={() => ed.create()} disabled={!ed.base}>{$_("ui.dev.news.create")}</UiButton>
        </EmptyState>
      {:else}
        <div class="rhead">
          <div class="rt">
            <h2 title={item.title.ru}>{item.title.ru || $_("ui.dev.news.untitled")}</h2>
            {#if item.isNew}<Badge tone="amber">{$_("ui.dev.news.isNew")}</Badge>{:else if ed.isChanged(item)}<Badge tone="amber">{$_("ui.dev.ed.changed")}</Badge>{/if}
          </div>
          <UiButton size="sm" variant="outline-danger" icon={Trash2} onclick={() => (confirm = "delete")} disabled={ed.publisher.busy}>
            {$_("ui.dev.news.delete")}
          </UiButton>
        </div>

        <div class="meta">
          <Field label={$_("ui.dev.news.id")} error={errs.id ? $_("ui.dev.news.err.id") : errs.idDup ? $_("ui.dev.news.err.idDup") : undefined}
            hint={item.isNew ? $_("ui.dev.news.idHint") : $_("ui.dev.news.idLocked")} grow>
            <input
              class="ui-input mono"
              class:invalid={errs.id || errs.idDup}
              value={item.id}
              disabled={!item.isNew}
              oninput={(e) => {
                if (!item) return;
                item.id = (e.currentTarget as HTMLInputElement).value;
                item.idTouched = true;
              }} />
            {#if item.isNew && item.idTouched}
              <UiButton size="sm" variant="ghost" onclick={() => item && (item.idTouched = false)}>{$_("ui.dev.news.idAuto")}</UiButton>
            {/if}
          </Field>
          <Field label={$_("ui.dev.news.date")} error={errs.date ? $_("ui.dev.news.err.date") : undefined}>
            <input class="ui-input date" type="date" class:invalid={errs.date} bind:value={item.date} />
          </Field>
          <div class="pin">
            <Toggle bind:checked={item.pinned} label={$_("ui.dev.news.pinned")} />
          </div>
        </div>
        <LocField label={$_("ui.dev.news.title")} bind:value={item.title} required maxlength={140} error={errs.title ? $_("ui.dev.news.err.title") : undefined} />
        <LocField label={$_("ui.dev.news.summary")} bind:value={item.summary} multiline rows={2} maxlength={300} />
        <LocField label={$_("ui.dev.news.body")} bind:value={item.body} multiline markdown rows={6} />

        <div class="two">
          <div class="img">
            <span class="lbl">{$_("ui.dev.news.image")}</span>
            <ImageSlot
              kind="news"
              path={item.image}
              pending={!!item.image && ed.pending.has(item.image)}
              busy={imgBusy}
              onpick={pickImage}
              onclear={() => item && (item.image = null)} />
            <span class="hint">{$_("ui.dev.news.imageHint")}</span>
          </div>
          <div class="side">
            <Field label={$_("ui.dev.news.link")} error={errs.link ? $_("ui.dev.news.err.link") : undefined} hint={$_("ui.dev.news.linkHint")}>
              <input class="ui-input" class:invalid={errs.link} type="url" placeholder="https://" bind:value={item.link} />
            </Field>
            <div class="vers">
              <span class="lbl">{$_("ui.dev.news.versions")}</span>
              <span class="hint">{item.versions.length ? $_("ui.dev.news.versionsSome", { values: { count: item.versions.length } }) : $_("ui.dev.news.versionsAll")}</span>
              <div class="vlist">
                {#each releaseNames as v (v)}
                  <label class="ui-check" title={v}>
                    <input type="checkbox" checked={item.versions.includes(v)} onchange={(e) => toggleVersion(v, (e.currentTarget as HTMLInputElement).checked)} />
                    <span class="vn">{v}</span>
                  </label>
                {/each}
                {#if releaseNames.length === 0}<span class="hint">{$_("ui.dev.media.noReleases")}</span>{/if}
              </div>
            </div>
          </div>
        </div>

        <div class="preview">
          <div class="phead">
            <span class="ui-caption">{$_("ui.dev.news.preview")}</span>
            <div class="langs">
              {#each LANGS as l (l)}
                <button class="lg" class:on={previewLang === l} onclick={() => (previewLang = l)}>{l.toUpperCase()}</button>
              {/each}
            </div>
          </div>
          <NewsCard
            seed={item.id}
            path={item.image}
            title={pick(item.title, previewLang) || $_("ui.dev.news.untitled")}
            date={item.date}
            text={pick(item.summary, previewLang)}
            size="lg" />
          {#if pick(item.body, previewLang).trim()}
            <div class="pbody"><Markdown text={pick(item.body, previewLang)} /></div>
          {/if}
        </div>
      {/if}
    </section>
  </div>
</div>

{#if confirm === "publish"}
  <ConfirmBox
    title={$_("ui.dev.ed.publishTitle")}
    text={$_("ui.dev.news.publishText", { values: { count: ed.changedCount, images: ed.usedPending.length } })}
    items={changedTitles}
    confirmLabel={$_("ui.dev.ed.publish")}
    onconfirm={doPublish}
    oncancel={() => (confirm = null)} />
{:else if confirm === "discard"}
  <ConfirmBox
    title={$_("ui.dev.ed.discardTitle")}
    text={$_("ui.dev.ed.discardText")}
    items={changedTitles}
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
{:else if confirm === "delete" && item}
  <ConfirmBox
    title={$_("ui.dev.news.deleteTitle")}
    text={$_("ui.dev.news.deleteText", { values: { title: item.title.ru || item.id } })}
    confirmLabel={$_("ui.dev.news.delete")}
    danger
    onconfirm={() => {
      confirm = null;
      if (item) ed.remove(item.key);
    }}
    oncancel={() => (confirm = null)} />
{/if}

<style>
  .newspage {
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
  .new {
    padding: 10px 10px 4px;
  }
  .cap {
    margin: 6px 12px 4px;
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
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    font-weight: 600;
  }
  .name :global(svg) {
    flex: none;
    color: var(--c-amber-hi);
  }
  .warn {
    display: inline-flex;
  }
  .warn :global(svg) {
    color: var(--c-red-hi);
  }
  .tt {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .st {
    display: flex;
    gap: 4px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    overflow: hidden;
    white-space: nowrap;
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
    gap: 14px;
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
  .meta {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    flex-wrap: wrap;
  }
  .meta .date {
    width: 150px;
    color-scheme: dark;
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
  }
  .pin {
    padding-top: 26px;
  }
  .lbl {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .hint {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .two {
    display: grid;
    grid-template-columns: minmax(200px, 300px) minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .img,
  .side,
  .vers {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .side {
    gap: 12px;
  }
  .vlist {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 140px;
    overflow-y: auto;
    padding: 6px 8px;
    border: 1px solid var(--c-line);
    background: #0f1112;
  }
  .vlist .ui-check {
    min-width: 0;
    font-size: var(--fs-sm);
  }
  .vn {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .preview {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    border: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.55);
  }
  .phead {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .langs {
    display: flex;
    gap: 2px;
  }
  .lg {
    height: 20px;
    padding: 0 7px;
    background: none;
    border: 1px solid var(--c-line);
    color: var(--c-text-3);
    font: inherit;
    font-size: 10px;
    font-weight: 600;
    cursor: pointer;
  }
  .lg.on {
    border-color: var(--c-amber-line);
    color: var(--c-amber-hi);
    background: var(--c-amber-bg);
  }
  .pbody {
    padding-top: 8px;
    border-top: 1px solid var(--c-line-soft);
  }
</style>
