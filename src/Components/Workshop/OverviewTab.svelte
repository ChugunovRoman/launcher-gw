<script lang="ts">
  // "Overview" tab of a workshop addon (plan §8.1, F6, F7; frame 05): the ladder to publication with a status and an
  // action per rung, test in the game (connected installs), the last releases with their catalog status, activity
  // (the last commits).
  import { onMount } from "svelte";
  import { _, locale } from "svelte-i18n";
  import { Check, Plug, ExternalLink } from "lucide-svelte";
  import { Section } from "../../ui/settings";
  import { UiButton, Panel } from "../../ui";
  import StatusChip from "./StatusChip.svelte";
  import VersionChips from "./VersionChips.svelte";
  import { localVersions, gameStatus } from "../../store/main";
  import type { FolderCheck } from "../../lib/addonAuthor";
  import {
    workshopGitLog,
    releaseChip,
    latestRelease,
    shortHash,
    shortDate,
    openLink,
    type WorkshopAddon,
    type RemoteState,
    type Commit,
  } from "../../lib/workshop";

  let {
    addon,
    remote,
    check,
    connecting = false,
    ontab,
    onconnect,
    ondisconnect,
  }: {
    addon: WorkshopAddon;
    remote: RemoteState | null;
    check: FolderCheck | null;
    connecting?: boolean;
    ontab: (tab: string) => void;
    onconnect: (version: string) => void;
    ondisconnect: (version: string) => void;
  } = $props();

  type Rung = { id: string; state: "done" | "warn" | "todo"; title: string; text: string; action?: { label: string; tab: string } };

  let commits = $state<Commit[] | null>(null);
  let target = $state("");
  let free = $derived([...$localVersions.keys()].filter((v) => !addon.linked_versions.includes(v)).sort((a, b) => a.localeCompare(b)));
  let releases = $derived(remote?.releases ?? []);
  let own = $derived(addon.mode === "own");
  let lang = $derived($locale ?? "ru");

  $effect(() => {
    if (!free.includes(target)) target = free[0] ?? "";
  });

  onMount(() => {
    if (addon.git?.has_git)
      workshopGitLog(addon.path, 5)
        .then((c) => (commits = c))
        .catch(() => (commits = []));
    else commits = [];
  });

  function cardText(c: FolderCheck): string {
    const card = c.card;
    if (!card) return $_("ui.workshop.overview.cardMissing");
    const parts: string[] = [];
    const langs = Object.keys(card.name).filter((k) => card.name[k]);
    if (langs.length) parts.push($_("ui.workshop.overview.cardNames", { values: { langs: langs.join("/") } }));
    if (Object.values(card.summary).some(Boolean)) parts.push($_("ui.workshop.overview.cardSummary"));
    if (card.icon) parts.push($_("ui.workshop.overview.cardIcon"));
    parts.push($_("ui.workshop.overview.cardShots", { values: { n: card.screenshots } }));
    if (card.license) parts.push(card.license);
    return parts.join(", ");
  }

  let rungs = $derived.by((): Rung[] => {
    const out: Rung[] = [];
    out.push({ id: "created", state: "done", title: $_("ui.workshop.overview.created"), text: addon.path });
    const cardOk = !!check?.card && Object.values(check.card.name).some(Boolean) && Object.values(check.card.summary).some(Boolean);
    out.push({
      id: "card",
      state: check === null ? "todo" : cardOk ? "done" : "todo",
      title: $_("ui.workshop.overview.card"),
      text: check ? cardText(check) : $_("ui.workshop.overview.notChecked"),
      action: { label: cardOk ? $_("ui.common.open") : $_("ui.workshop.overview.fill"), tab: "card" },
    });
    const warnings = check?.findings.filter((f) => f.level === "warning").length ?? 0;
    out.push({
      id: "check",
      state: !check ? "todo" : check.errors > 0 ? "todo" : warnings > 0 ? "warn" : "done",
      title: $_("ui.workshop.overview.check"),
      text: !check
        ? $_("ui.workshop.overview.notChecked")
        : $_("ui.workshop.overview.checkText", { values: { errors: check.errors, warnings } }),
      action: { label: $_("ui.workshop.overview.view"), tab: "check" },
    });
    let repoText = $_("ui.workshop.overview.repoNeed");
    if (addon.repo) repoText = addon.repo;
    else if (addon.mode === "official") repoText = $_("ui.workshop.overview.repoApplied", { values: { issue: remote?.application?.issue ?? addon.issue ?? "?" } });
    out.push({
      id: "repo",
      state: addon.repo ? "done" : "todo",
      title: $_("ui.workshop.overview.repo"),
      text: repoText,
      action: { label: addon.repo ? $_("ui.common.open") : $_("ui.workshop.overview.doIt"), tab: "repo" },
    });
    const last = latestRelease(releases);
    out.push({
      id: "published",
      state: last ? "done" : "todo",
      title: own ? $_("ui.workshop.overview.githubRelease") : $_("ui.workshop.overview.published"),
      text: last
        ? $_("ui.workshop.overview.lastRelease", { values: { version: last.version } })
        : $_("ui.workshop.overview.firstRelease", { values: { version: addon.version ?? "?" } }),
      action: { label: last ? $_("ui.common.open") : $_("ui.workshop.overview.doIt"), tab: "publish" },
    });
    if (own) {
      out.push({ id: "share", state: last ? "done" : "todo", title: $_("ui.workshop.overview.share"), text: $_("ui.workshop.overview.shareText") });
    } else {
      const listed = releases.some((r) => r.status === "listed");
      const pending = releases.some((r) => r.status === "pending");
      out.push({
        id: "catalog",
        state: listed ? "done" : pending ? "warn" : "todo",
        title: $_("ui.workshop.overview.inCatalog"),
        text: $_(pending && !listed ? "ui.workshop.overview.catalogPending" : "ui.workshop.overview.catalogText"),
      });
    }
    return out;
  });

  // The first rung that is not done is the current one: it alone gets the main button
  let current = $derived(rungs.findIndex((r) => r.state === "todo"));
  let doneCount = $derived(rungs.filter((r) => r.state === "done").length);
</script>

<div class="cols main-side">
  <Section id="ladder" title={$_("ui.workshop.overview.ladder")} count={$_("ui.workshop.overview.count", { values: { done: doneCount, total: rungs.length } })} flush filterable={false}>
    <div class="ladder">
      {#each rungs as r, i (r.id)}
        {@const locked = current >= 0 && i > current}
        <div class="rung" class:done={r.state === "done"} class:warn={r.state === "warn"} class:cur={i === current} class:lock={locked}>
          <span class="node">{#if r.state === "done"}<Check size={14} strokeWidth={2.2} />{:else}{i + 1}{/if}</span>
          <div class="t">
            <b>{r.title}</b>
            <div class="d">{r.text}</div>
          </div>
          <div class="st">
            {#if r.state === "done" && !r.action}
              <span class="ui-ok small">{$_("ui.workshop.overview.ready")}</span>
            {:else if locked}
              <span class="ui-dim small">{$_("ui.workshop.overview.after", { values: { n: i } })}</span>
            {:else if r.action}
              {@const act = r.action}
              <UiButton size="sm" variant={i === current ? "primary" : r.state === "done" ? "ghost" : "secondary"} onclick={() => ontab(act.tab)}>{act.label}</UiButton>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  </Section>

  <div class="stack">
    <Panel title={$_("ui.workshop.overview.test")} chamfer={false}>
      {#snippet actions()}
        <span class="ui-dim xs">{$_("ui.workshop.addon.linkedCount", { values: { n: addon.linked_versions.length } })}</span>
      {/snippet}
      <div class="stack tight">
        <VersionChips versions={addon.linked_versions} disabled={connecting || $gameStatus.running} onremove={ondisconnect} />
        <span class="ui-dim xs">{$_("ui.workshop.overview.testHint")}</span>
        {#if free.length > 0}
          <div class="row">
            <select class="ui-select grow" bind:value={target} aria-label={$_("ui.workshop.connect.version")}>
              {#each free as v (v)}<option value={v}>{v}</option>{/each}
            </select>
            <UiButton size="sm" icon={Plug} loading={connecting} disabled={!target || !addon.exists || $gameStatus.running} onclick={() => onconnect(target)}>{$_("ui.workshop.connect.connect")}</UiButton>
          </div>
        {:else if $localVersions.size === 0}
          <span class="small ui-muted">{$_("ui.workshop.connect.noGame")}</span>
        {/if}
      </div>
    </Panel>

    <Panel title={$_("ui.workshop.overview.releases")} chamfer={false}>
      {#if releases.length === 0}
        <div class="emptyst">
          <b>{$_("ui.workshop.overview.noReleases")}</b>
          <span class="small">{$_("ui.workshop.overview.noReleasesText")}</span>
        </div>
      {:else}
        <div class="rel">
          {#each releases.slice(0, 5) as r (r.version)}
            <div class="rr">
              <span class="ui-value ui-mono">v{r.version}</span>
              <StatusChip chip={releaseChip(r)} />
              <span class="sp"></span>
              <span class="ui-dim xs">{shortDate(r.date, lang)}</span>
              {#if r.url}{@const url = r.url}<button class="ui-link xs" title={url} aria-label={$_("ui.workshop.openOnGithub")} onclick={() => openLink(url)}><ExternalLink size={12} /></button>{/if}
            </div>
            {#if r.reason}<div class="ui-muted xs reason">{r.reason}</div>{/if}
          {/each}
        </div>
      {/if}
    </Panel>

    <Panel title={$_("ui.workshop.overview.activity")} chamfer={false}>
      {#if commits === null}
        <span class="ui-dim small">{$_("ui.common.loading")}</span>
      {:else if commits.length === 0}
        <div class="emptyst">
          <b>{$_(addon.git?.has_git ? "ui.workshop.overview.noCommits" : "ui.workshop.overview.noGit")}</b>
        </div>
      {:else}
        <div class="tl">
          {#each commits as c (c.hash)}
            <div class="ev done">
              <span class="st-ic {c.pushed || !addon.repo ? 'ok' : 'warn'}"><Check size={12} strokeWidth={2.2} /></span>
              <div>
                <b class="small">{c.message}</b>
                <div class="tm">{shortHash(c.hash)} · {shortDate(c.date, lang)}{c.pushed || !addon.repo ? "" : ` · ${$_("ui.workshop.repo.notPushed")}`}</div>
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </Panel>
  </div>
</div>

<style>
  .grow {
    flex: 1;
    min-width: 140px;
  }
  .rel {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .rr {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .reason {
    margin: -2px 0 4px;
    overflow-wrap: anywhere;
  }
</style>