<script lang="ts">
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";
  import { Search, X } from "lucide-svelte";
  import PageHeader from "../PageHeader.svelte";
  import Toggle from "../Toggle.svelte";
  import SectionNav from "./SectionNav.svelte";
  import SaveBar from "./SaveBar.svelte";
  import { SettingsPageState, provideSettingsPage, type DirtyItem, type NavItem, type SaveStatus } from "./context.svelte";

  // Frame of a service page (concept RP-C1): header, optional profile bar, anchor menu + scrolling sections,
  // the save line at the bottom; the right `aside` column appears when the content is at least 1400px wide.
  let {
    over = undefined,
    title,
    subtitle = undefined,
    saveMode = "explicit",
    nav = [],
    searchable = false,
    searchPlaceholder = undefined,
    query = $bindable(""),
    changedFilter = false,
    onlyChanged = $bindable(false),
    dirty = [],
    onSave = undefined,
    onRevert = undefined,
    saving = false,
    saveDisabled = false,
    status = null,
    saveTitle = undefined,
    saveText = undefined,
    colWidth = 880,
    loading = false,
    actions: headActions = undefined,
    bar = undefined,
    aside = undefined,
    navFooter = undefined,
    children = undefined,
  }: {
    over?: string;
    title: string;
    subtitle?: string;
    saveMode?: "explicit" | "auto" | "immediate";
    nav?: NavItem[];
    searchable?: boolean;
    searchPlaceholder?: string;
    query?: string;
    changedFilter?: boolean;
    onlyChanged?: boolean;
    dirty?: DirtyItem[];
    onSave?: () => void;
    onRevert?: () => void;
    saving?: boolean;
    saveDisabled?: boolean;
    status?: SaveStatus;
    saveTitle?: string;
    saveText?: string;
    colWidth?: number;
    loading?: boolean;
    actions?: Snippet;
    bar?: Snippet;
    aside?: Snippet;
    navFooter?: Snippet;
    children?: Snippet;
  } = $props();

  const page = new SettingsPageState();
  provideSettingsPage(page);
  $effect.pre(() => {
    page.query = query;
    page.onlyChanged = onlyChanged;
  });

  let scrollEl = $state<HTMLDivElement>();
  let searchEl = $state<HTMLInputElement>();
  let active = $state<string | undefined>(undefined);
  let lockSpyUntil = 0;

  let visibleNav = $derived(nav.filter((n) => !n.hidden));
  let showNav = $derived(visibleNav.length >= 3 || (visibleNav.length > 0 && (!!navFooter || changedFilter)));

  $effect(() => {
    if (active === undefined && visibleNav.length) active = visibleNav[0].id;
  });

  function sections(): HTMLElement[] {
    return scrollEl ? Array.from(scrollEl.querySelectorAll<HTMLElement>("[data-section]")) : [];
  }

  function onScroll() {
    if (!scrollEl || Date.now() < lockSpyUntil) return;
    const top = scrollEl.getBoundingClientRect().top;
    const list = sections().filter((s) => s.offsetParent !== null);
    if (!list.length) return;
    // At the very bottom the last (possibly short) section wins.
    if (scrollEl.scrollTop + scrollEl.clientHeight >= scrollEl.scrollHeight - 4) {
      active = list[list.length - 1].dataset.section;
      return;
    }
    let current = list[0].dataset.section;
    for (const s of list) {
      if (s.getBoundingClientRect().top - top <= 48) current = s.dataset.section;
    }
    active = current;
  }

  function jump(id: string) {
    const el = scrollEl?.querySelector<HTMLElement>(`[data-section="${CSS.escape(id)}"]`);
    active = id;
    if (!el || !scrollEl) return;
    lockSpyUntil = Date.now() + 700;
    const top = el.getBoundingClientRect().top - scrollEl.getBoundingClientRect().top + scrollEl.scrollTop - 4;
    scrollEl.scrollTo({ top, behavior: "smooth" });
  }

  function onKey(e: KeyboardEvent) {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const k = e.key.toLowerCase();
    if ((k === "s" || e.code === "KeyS") && saveMode === "explicit" && onSave) {
      e.preventDefault();
      if (dirty.length && !saving && !saveDisabled) onSave();
    } else if ((k === "f" || e.code === "KeyF") && searchable && searchEl) {
      e.preventDefault();
      searchEl.focus();
      searchEl.select();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="sp" style="--sp-col: {colWidth}px">
  <div class="head">
    <PageHeader {title} overline={over} {subtitle}>
      {#snippet actions()}
        <div class="acts">
          {@render headActions?.()}
          {#if searchable}
            <label class="search">
              <Search size={14} strokeWidth={1.8} />
              <input
                bind:this={searchEl}
                class="ui-input"
                type="search"
                placeholder={searchPlaceholder ?? $_("ui.service.page.search")}
                bind:value={query}
                onkeydown={(e) => e.key === "Escape" && (query = "")} />
              {#if query}
                <button class="clr" aria-label={$_("ui.common.close")} onclick={() => (query = "")}><X size={13} /></button>
              {:else}
                <span class="hk">Ctrl+F</span>
              {/if}
            </label>
          {/if}
        </div>
      {/snippet}
    </PageHeader>
  </div>

  {#if bar}
    <div class="bar">{@render bar()}</div>
  {/if}

  <div class="body" class:with-nav={showNav} class:with-aside={!!aside}>
    {#if showNav}
      <div class="nav">
        <SectionNav items={nav} {active} onselect={jump}>
          {#snippet footer()}
            {#if navFooter}{@render navFooter()}{/if}
            {#if changedFilter}
              <Toggle bind:checked={onlyChanged} label={$_("ui.service.page.onlyChanged")} />
            {/if}
          {/snippet}
        </SectionNav>
      </div>
    {/if}
    <div class="scroll" bind:this={scrollEl} onscroll={onScroll} class:searching={!!query.trim() || onlyChanged}>
      <div class="col">
        {#if loading}
          {#each [0, 1, 2] as i (i)}
            <div class="skel" style="height: {i === 0 ? 120 : 180}px"></div>
          {/each}
        {:else}
          {@render children?.()}
        {/if}
        <div class="nomatch">{$_("ui.service.page.noMatch")}</div>
      </div>
    </div>
    {#if aside}
      <aside class="aside">{@render aside()}</aside>
    {/if}
  </div>

  <SaveBar
    mode={saveMode}
    {dirty}
    {onSave}
    {onRevert}
    {saving}
    disabled={saveDisabled}
    {status}
    title={saveTitle}
    text={saveText} />
</div>

<style>
  .sp {
    container-type: inline-size;
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 18px 24px 12px;
  }
  .head,
  .bar,
  .body,
  .sp > :global(.sb) {
    width: 100%;
    max-width: 1440px;
  }
  .acts {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  .search {
    position: relative;
    display: inline-flex;
    align-items: center;
    color: var(--c-text-3);
  }
  .search :global(svg:first-child) {
    position: absolute;
    left: 9px;
    pointer-events: none;
  }
  .search input {
    width: 270px;
    padding-left: 28px;
    padding-right: 48px;
    text-overflow: ellipsis;
  }
  .search input::-webkit-search-cancel-button {
    display: none;
  }
  .hk {
    position: absolute;
    right: 9px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    pointer-events: none;
  }
  .clr {
    position: absolute;
    right: 6px;
    display: inline-flex;
    padding: 3px;
    background: none;
    border: none;
    color: var(--c-text-2);
    cursor: pointer;
  }
  .clr:hover {
    color: var(--c-text);
  }

  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
  }
  .body.with-nav {
    grid-template-columns: 176px minmax(0, 1fr);
  }
  .nav {
    min-height: 0;
  }
  .scroll {
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding-right: 6px;
  }
  .col {
    max-width: var(--sp-col);
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-bottom: 8px;
  }
  .aside {
    display: none;
    min-height: 0;
    overflow-y: auto;
  }
  @container (min-width: 1400px) {
    .body.with-nav {
      grid-template-columns: 200px minmax(0, 1fr);
    }
    .body.with-aside {
      grid-template-columns: minmax(0, var(--sp-col)) minmax(260px, 1fr);
    }
    .body.with-nav.with-aside {
      grid-template-columns: 200px minmax(0, var(--sp-col)) minmax(260px, 1fr);
    }
    .aside {
      display: flex;
      flex-direction: column;
      gap: 12px;
    }
  }

  /* search / "only changed": hide sections without visible rows; show a note when nothing matches */
  .nomatch {
    display: none;
    padding: 24px;
    text-align: center;
    color: var(--c-text-3);
  }
  .searching :global([data-section][data-filterable]:not(:has(.fr:not(.fr-hidden)))) {
    display: none;
  }
  .searching .col:not(:has([data-section]:not([data-filterable]))):not(:has(.fr:not(.fr-hidden))) .nomatch {
    display: block;
  }

  .skel {
    background: linear-gradient(90deg, var(--c-panel) 0%, var(--c-panel-2) 50%, var(--c-panel) 100%);
    background-size: 200% 100%;
    border: 1px solid var(--c-line);
    animation: sp-skel 1.4s linear infinite;
  }
  @keyframes sp-skel {
    from {
      background-position: 100% 0;
    }
    to {
      background-position: -100% 0;
    }
  }
</style>
