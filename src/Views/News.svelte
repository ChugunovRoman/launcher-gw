<script lang="ts">
  // SY-D6 "All news": feed of project news (placeholder, lib/news.ts) and patches of the versions (installed notes +
  // last patch check). A patch opens the existing PatchNotes dialog.
  import { _, locale } from "svelte-i18n";
  import { Newspaper } from "lucide-svelte";
  import { PageHeader, Tabs, Panel, EmptyState, UiButton, type TabItem } from "../ui";
  import NewsCard from "../Components/Home/NewsCard.svelte";
  import CommunityPanel from "../Components/Home/CommunityPanel.svelte";
  import { openSection } from "../store/menu";
  import { patchNotesData, showDlgPatchNotes } from "../store/main";
  import { NEWS, newsTitleKey, newsTextKey, patchFeed, formatDate, notesPreview, type FeedEntry } from "../lib/news";
  import { launchableVersions } from "../lib/launch";

  let filter = $state("all");
  let versionFilter = $state("");
  let limit = $state(8);

  let tabs = $derived<TabItem[]>([
    { id: "all", label: $_("ui.common.all") },
    { id: "news", label: $_("ui.home.feed.filterNews") },
    { id: "patches", label: $_("ui.home.feed.filterPatches") },
  ]);

  const newsEntries: FeedEntry[] = NEWS.map((n) => ({ kind: "news", id: n.id, date: n.date, pinned: !!n.pinned }));

  let entries = $derived.by(() => {
    let list: FeedEntry[] = [];
    if (filter !== "patches") list.push(...newsEntries);
    if (filter !== "news") list.push(...$patchFeed.filter((p) => p.kind === "patch" && (!versionFilter || p.version === versionFilter)));
    const time = (e: FeedEntry) => (e.date ? new Date(e.date).getTime() : Number.MAX_SAFE_INTEGER); // not installed yet = newest
    return list.sort((a, b) => time(b) - time(a));
  });
  let pinned = $derived(filter !== "patches" ? entries.find((e) => e.kind === "news" && e.pinned) : undefined);
  let rest = $derived(entries.filter((e) => e !== pinned));
  let shown = $derived(rest.slice(0, limit));

  // Archive: entries per month (dated ones).
  let archive = $derived.by(() => {
    const map = new Map<string, number>();
    for (const e of entries) {
      if (!e.date) continue;
      const d = new Date(e.date);
      if (isNaN(d.getTime())) continue;
      const key = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;
      map.set(key, (map.get(key) ?? 0) + 1);
    }
    return [...map.entries()].sort((a, b) => (a[0] < b[0] ? 1 : -1)).slice(0, 6);
  });
  function monthLabel(key: string): string {
    const [y, m] = key.split("-").map(Number);
    const s = new Intl.DateTimeFormat($locale ?? "ru", { month: "long", year: "numeric" }).format(new Date(y, m - 1, 1));
    return s.charAt(0).toUpperCase() + s.slice(1);
  }

  function openPatch(e: FeedEntry) {
    if (e.kind !== "patch") return;
    patchNotesData.set({ title: `${e.version} · ${e.patch}`, notes: e.notes });
    showDlgPatchNotes.set(true);
  }
  function labelOf(e: FeedEntry): string {
    if (e.kind === "news") {
      const parts = [$_("ui.home.feed.kindNews")];
      if (e.pinned) parts.unshift($_("ui.home.feed.pinned"));
      const d = formatDate(e.date, $locale);
      if (d) parts.push(d);
      return parts.join(" · ");
    }
    const d = e.date ? formatDate(e.date, $locale) : $_("ui.home.feed.notInstalled");
    return [$_("ui.home.feed.kindPatch"), e.version, d].join(" · ");
  }
</script>

<div class="page">
  <PageHeader
    title={$_("ui.home.feed.title")}
    back
    crumbs={[{ label: $_("ui.nav.home"), onclick: () => openSection("home") }, { label: $_("ui.home.feed.title") }]}>
    <div class="filters">
      <Tabs items={tabs} bind:value={filter} size="sm" onchange={() => (limit = 8)} />
      {#if filter !== "news" && $launchableVersions.length > 1}
        <select class="ui-select" bind:value={versionFilter} aria-label={$_("ui.home.feed.version")}>
          <option value="">{$_("ui.home.feed.allVersions")}</option>
          {#each $launchableVersions as v (v.name)}
            <option value={v.name}>{v.name}</option>
          {/each}
        </select>
      {/if}
    </div>
  </PageHeader>

  <div class="cols">
    <div class="feed">
      {#if pinned && pinned.kind === "news"}
        <div class="item pinned">
          <NewsCard size="lg" seed={pinned.id} label={labelOf(pinned)} title={$_(newsTitleKey(pinned.id))} text={$_(newsTextKey(pinned.id))} />
        </div>
      {/if}
      {#each shown as e (e.kind + e.id)}
        <div class="item">
          {#if e.kind === "news"}
            <NewsCard size="md" seed={e.id} label={labelOf(e)} title={$_(newsTitleKey(e.id))} text={$_(newsTextKey(e.id))} />
          {:else}
            <NewsCard
              size="md"
              seed={e.patch}
              label={labelOf(e)}
              title={e.patch}
              text={notesPreview(e.notes) || $_("ui.home.changes.noNotes")}
              onclick={() => openPatch(e)} />
          {/if}
        </div>
      {/each}
      {#if !pinned && shown.length === 0}
        <EmptyState icon={Newspaper} title={$_("ui.home.feed.empty")} text={$_("ui.home.feed.emptyText")} />
      {/if}
      {#if rest.length > limit}
        <UiButton full onclick={() => (limit += 8)}>{$_("ui.home.feed.more")}</UiButton>
      {/if}
      <p class="ui-dim note">{$_("ui.home.feed.stub")}</p>
    </div>

    <aside class="side">
      {#if archive.length}
        <Panel title={$_("ui.home.feed.archive")}>
          <ul class="arch">
            {#each archive as [key, count] (key)}
              <li><span>{monthLabel(key)}</span><b class="ui-value">{count}</b></li>
            {/each}
          </ul>
        </Panel>
      {/if}
      <CommunityPanel text={$_("ui.home.feed.communityText")} />
    </aside>
  </div>
</div>

<style>
  .page {
    padding: 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .filters {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-top: 6px;
  }
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 300px;
    gap: 20px;
    align-items: start;
  }
  .feed {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }
  .item {
    padding: 10px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
  }
  .item.pinned {
    padding: 12px;
    border-color: var(--c-line-2);
  }
  .note {
    margin: 4px 0 0;
    font-size: var(--fs-sm);
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .arch {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .arch li {
    display: flex;
    justify-content: space-between;
    padding: 5px 0;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .arch li:last-child {
    border-bottom: none;
  }
  @media (min-width: 1500px) {
    .cols {
      grid-template-columns: minmax(0, 1fr) 340px;
    }
  }
</style>
