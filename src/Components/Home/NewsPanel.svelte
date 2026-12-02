<script lang="ts">
  // "Project news" on the home screen: the latest news for the selected version (news.json, pinned first as the
  // backend sorts them). Opening home does not mark them seen — only the "All news" view does.
  import { _, locale } from "svelte-i18n";
  import { Panel } from "../../ui";
  import NewsCard from "./NewsCard.svelte";
  import { formatDate } from "../../lib/news";
  import { visibleNews, isNewsNew, initNewsSeen } from "../../lib/media";
  import { navigate } from "../../store/menu";

  let { count = 2 }: { count?: number } = $props();
  let items = $derived($visibleNews.slice(0, count));
  initNewsSeen();
</script>

<Panel title={$_("ui.home.news.title")}>
  <div class="list">
    {#each items as n (n.id)}
      <NewsCard
        seed={n.id}
        path={n.image}
        title={n.title}
        date={formatDate(n.date, $locale)}
        text={n.summary ?? ""}
        fresh={$isNewsNew(n.id)}
        onclick={() => navigate("news", { id: n.id })} />
    {/each}
  </div>
  <button class="ui-link all" onclick={() => navigate("news")}>{$_("ui.home.news.all")}</button>
</Panel>

<style>
  .list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .all {
    margin-top: 10px;
    align-self: flex-start;
  }
</style>
