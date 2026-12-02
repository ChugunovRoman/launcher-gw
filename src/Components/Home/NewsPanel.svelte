<script lang="ts">
  // "Project news" on the home screen: placeholder cards from lib/news.ts until get_news exists (plan §9.2).
  import { _, locale } from "svelte-i18n";
  import { Panel } from "../../ui";
  import NewsCard from "./NewsCard.svelte";
  import { NEWS, newsTitleKey, newsTextKey, formatDate } from "../../lib/news";
  import { navigate } from "../../store/menu";

  let { count = 2 }: { count?: number } = $props();
  let items = $derived(NEWS.slice(0, count));
</script>

<Panel title={$_("ui.home.news.title")}>
  <div class="list">
    {#each items as n (n.id)}
      <NewsCard
        seed={n.id}
        title={$_(newsTitleKey(n.id))}
        date={formatDate(n.date, $locale)}
        text={$_(newsTextKey(n.id))}
        onclick={() => navigate("news")} />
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
