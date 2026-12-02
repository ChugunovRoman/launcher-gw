<script lang="ts">
  // SY-D6 "All news": feed of project news (news.json, lib/media.ts) and patches of the versions (installed notes +
  // last patch check). A news entry expands in place (markdown body + link); `routeParams.id` opens one expanded and
  // scrolls to it. Opening the view marks the visible news seen; a patch opens the existing PatchNotes dialog.
  import { _, locale } from "svelte-i18n";
  import { tick } from "svelte";
  import { get } from "svelte/store";
  import { Newspaper, ExternalLink } from "lucide-svelte";
  import { PageHeader, Tabs, Panel, EmptyState, UiButton, type TabItem } from "../ui";
  import NewsCard from "../Components/Home/NewsCard.svelte";
  import Markdown from "../Components/Home/Markdown.svelte";
  import CommunityPanel from "../Components/Home/CommunityPanel.svelte";
  import { routeParams } from "../store/menu";
  import { patchNotesData, showDlgPatchNotes } from "../store/main";
  import { patchFeed, formatDate, notesPreview, type FeedEntry } from "../lib/news";
  import { visibleNews, newsSeen, newsSeenReady, initNewsSeen, markNewsSeen } from "../lib/media";
  import { openUrl, onMarkdownClick } from "../lib/addonPage";
  import { launchableVersions } from "../lib/launch";

  const PAGE = 8;
  const target = String(get(routeParams).id ?? "") || null;

  let filter = $state("all");
  let versionFilter = $state("");
  let limit = $state(PAGE);
  let expanded = $state<string | null>(target);

  let tabs = $derived<TabItem[]>([
    { id: "all", label: $_("ui.common.all") },
    { id: "news", label: $_("ui.home.feed.filterNews") },
    { id: "patches", label: $_("ui.home.feed.filterPatches") },
  ]);

  let newsEntries = $derived<FeedEntry[]>(
    $visibleNews.map((n) => ({ kind: "news", id: n.id, date: n.date, pinned: n.pinned, item: n })),
  );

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

  // "New" markers of this visit: what was unseen when the view opened (the view marks everything seen right away).
  let fresh = $state(new Set<string>());
  initNewsSeen();
  $effect(() => {
    if (!$newsSeenReady) return;
    const ids = $visibleNews.map((n) => n.id);
    const unseen = ids.filter((id) => !$newsSeen.has(id) && !fresh.has(id));
    if (unseen.length) fresh = new Set([...fresh, ...unseen]);
    void markNewsSeen(ids);
  });

  // Deep link from the home panel: show the entry (raise the page limit) and scroll to it once it is rendered.
  let scrolled = false;
  let feedEl = $state<HTMLDivElement>();
  $effect(() => {
    if (!target || scrolled || !feedEl) return;
    const idx = rest.findIndex((e) => e.kind === "news" && e.id === target);
    if (idx < 0 && pinned?.id !== target) return;
    if (idx >= limit) limit = Math.ceil((idx + 1) / PAGE) * PAGE;
    scrolled = true;
    // After the render and the view fly-in (App.svelte, 180 ms): a scroll during the transform lands short.
    void tick().then(() =>
      setTimeout(() => {
        const el = feedEl?.querySelector(`[data-news="${CSS.escape(target)}"]`);
        el?.scrollIntoView({ block: "start", behavior: "smooth" });
      }, 220),
    );
  });

  function toggle(id: string) {
    expanded = expanded === id ? null : id;
    void markNewsSeen([id]);
  }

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

{#snippet newsEntry(e: FeedEntry & { kind: "news" }, size: "md" | "lg")}
  {@const open = expanded === e.id}
  <div class="item" class:pinned={size === "lg"} class:open class:haslink={!!e.item.link} data-news={e.id}>
    <NewsCard
      {size}
      seed={e.id}
      path={e.item.image}
      label={labelOf(e)}
      title={e.item.title}
      text={e.item.summary ?? ""}
      fresh={fresh.has(e.id)}
      full={open}
      onclick={() => toggle(e.id)} />
    <!-- The link sits in the top right corner of the entry: seen without scrolling through a long text. -->
    {#if e.item.link}
      <div class="link">
        <UiButton size="sm" icon={ExternalLink} onclick={() => openUrl(e.item.link)}>{$_("ui.home.feed.openLink")}</UiButton>
      </div>
    {/if}
    {#if open && e.item.body}
      <div class="body">
        <div class="md-wrap" role="presentation" onclick={onMarkdownClick} onauxclick={onMarkdownClick}>
          <Markdown text={e.item.body} />
        </div>
      </div>
    {/if}
  </div>
{/snippet}

<div class="page">
  <PageHeader title={$_("ui.home.feed.title")}>
    <div class="filters">
      <Tabs items={tabs} bind:value={filter} size="sm" onchange={() => (limit = PAGE)} />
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
    <div class="feed" bind:this={feedEl}>
      {#if pinned && pinned.kind === "news"}
        {@render newsEntry(pinned, "lg")}
      {/if}
      {#each shown as e (e.kind + e.id)}
        {#if e.kind === "news"}
          {@render newsEntry(e, "md")}
        {:else}
          <div class="item">
            <NewsCard
              size="md"
              seed={e.patch}
              label={labelOf(e)}
              title={e.patch}
              text={notesPreview(e.notes) || $_("ui.home.changes.noNotes")}
              onclick={() => openPatch(e)} />
          </div>
        {/if}
      {/each}
      {#if !pinned && shown.length === 0}
        <EmptyState icon={Newspaper} title={$_("ui.home.feed.empty")} text={$_("ui.home.feed.emptyText")} />
      {/if}
      {#if rest.length > limit}
        <UiButton full onclick={() => (limit += PAGE)}>{$_("ui.home.feed.more")}</UiButton>
      {/if}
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
  /* An entry with a link: the card and the link button side by side (the button wraps under the card when the column is
     narrow), the opened text below across the whole width. */
  .item.haslink {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 8px 12px;
  }
  .item.haslink > :global(.news) {
    flex: 1 1 380px;
    min-width: 0;
  }
  .link {
    flex: none;
    margin-left: auto;
  }
  .item.haslink .body {
    flex: 1 0 100%;
  }
  .item.pinned {
    padding: 12px;
    border-color: var(--c-line-2);
  }
  .body {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--c-line-soft);
  }
  .item.open {
    border-color: var(--c-amber-line);
  }
  .md-wrap {
    width: 100%;
    min-width: 0;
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
