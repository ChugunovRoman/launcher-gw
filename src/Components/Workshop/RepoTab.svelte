<script lang="ts">
  // "Repository" tab (plan §8.5, D1, F1, F2, F5, F7; frames 09–11): no repo — choose the way (official catalog
  // application / own GitHub / link an existing repo); an application — its fields, "Open the application on GitHub",
  // its progress polled every few minutes while the tab is open, the invitation, linking the repo made by the bot;
  // linked — the git state, commit + push of the card, pull (only on a clean tree), the last commits.
  import { onDestroy, untrack } from "svelte";
  import { _, locale } from "svelte-i18n";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import {
    Check, X, LoaderCircle, Copy, ExternalLink, GitBranch, ArrowUp, ArrowDown, FilePen, Download, Send, Building2, Github, Link2, AlertTriangle, Minus,
  } from "lucide-svelte";
  import { Section } from "../../ui/settings";
  import { UiButton, Alert, Badge, Panel, ProgressBar } from "../../ui";
  import { OFFICIAL_ORG } from "../../lib/addonAuthor";
  import {
    envCheck,
    loadRemote,
    remoteOf,
    remoteStates,
    putAddon,
    workshopSetMode,
    workshopCreateOwnRepo,
    workshopLinkRepo,
    workshopApplicationUrl,
    workshopAcceptInvitation,
    workshopReadCard,
    workshopGitStatus,
    workshopGitCommitPush,
    workshopGitPull,
    workshopGitLog,
    refreshWorkshop,
    parseDirty,
    shortHash,
    shortDate,
    openLink,
    githubUrl,
    errorText,
    type WorkshopAddon,
    type Card,
    type GitState,
    type Commit,
  } from "../../lib/workshop";

  let {
    addon,
    active = true,
    editsDirty = false,
    repoRevision,
    pulling = $bindable(false),
    onpulled,
  }: {
    addon: WorkshopAddon;
    active?: boolean;
    /** Unsaved edits on the Card / Manifest tabs (F5: no pull then). */
    editsDirty?: boolean;
    repoRevision: number;
    pulling?: boolean;
    onpulled: () => void;
  } = $props();

  const POLL_MS = 5 * 60 * 1000;

  let error = $state("");
  let busy = $state("");
  let linkInput = $state("");
  let ownIndex = $state("");
  let card = $state<Card | null>(null);
  let maintainer = $state("");
  let git = $state<GitState | null>(null);
  let gitAt = $state<string | null>(null);
  let log = $state<Commit[] | null>(null);
  let message = $state("");
  let polledAt = $state<string | null>(null);

  let env = $derived($envCheck);
  let remote = $derived(remoteOf($remoteStates, addon));
  let app = $derived(remote?.application ?? null);
  let view = $derived(addon.repo ? "linked" : addon.mode === "official" ? "application" : "choose");
  let ownRepo = $derived(`${env?.login ?? "<login>"}/${addon.id}`);
  let officialRepo = $derived(`${OFFICIAL_ORG}/${addon.id}`);
  let lang = $derived($locale ?? "ru");
  let changes = $derived((git?.dirty ?? []).map(parseDirty));
  let pullBlocked = $derived(editsDirty || changes.length > 0 || (git?.ahead ?? 0) > 0);

  // This tab stays mounted. Re-read on every return and when a save from a previous tab finishes late.
  $effect(() => {
    if (!active) return;
    repoRevision;
    untrack(() => void enter());
  });

  // Poll the application while the tab is open (F1: the search API allows ~10 requests a minute without a token)
  let timer: ReturnType<typeof setInterval> | null = null;
  $effect(() => {
    const on = active && view === "application";
    if (on && !timer) timer = setInterval(() => void pollNow(), POLL_MS);
    if (!on && timer) {
      clearInterval(timer);
      timer = null;
    }
  });
  onDestroy(() => {
    if (timer) clearInterval(timer);
  });

  async function enter() {
    if (view === "application") {
      void pollNow();
      workshopReadCard(addon.path)
        .then((c) => {
          card = c;
          maintainer = maintainer || c.maintainers.split(",")[0]?.trim() || env?.login || "";
        })
        .catch(() => (maintainer = maintainer || env?.login || ""));
    } else if (view === "linked") {
      await loadGit();
    }
  }

  async function pollNow() {
    busy = busy || "poll";
    try {
      await loadRemote(addon, true);
      polledAt = new Date().toISOString();
    } catch (e) {
      error = errorText($_, e);
    } finally {
      if (busy === "poll") busy = "";
    }
  }

  let gitRequest = 0;
  let loadingGit = $state(false);
  async function loadGit() {
    const request = ++gitRequest;
    loadingGit = true;
    try {
      const [s, l] = await Promise.all([workshopGitStatus(addon.path), workshopGitLog(addon.path, 10)]);
      if (request !== gitRequest) return;
      git = s;
      log = l;
      gitAt = new Date().toISOString();
    } catch (e) {
      if (request === gitRequest) error = errorText($_, e);
    } finally {
      if (request === gitRequest) loadingGit = false;
    }
  }

  async function act(name: string, fn: () => Promise<void>) {
    if (busy && busy !== "poll") return;
    busy = name;
    error = "";
    try {
      await fn();
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busy = "";
    }
  }

  const chooseOfficial = () =>
    act("official", async () => {
      putAddon(await workshopSetMode(addon.path, "official"));
      await enter();
    });
  const createOwn = () =>
    act("own", async () => {
      try {
        putAddon(await workshopCreateOwnRepo(addon.path, ownIndex.trim() || null));
      } finally {
        // WORKSHOP_ERR_VARIABLE comes after the repo is linked: the list shows it
        await refreshWorkshop().catch(() => null);
      }
      await enter();
    });

  function repoFromInput(v: string): string {
    const s = v.trim().replace(/\.git$/, "").replace(/\/+$/, "");
    const m = /github\.com[/:]([^/\s]+\/[^/\s]+)$/i.exec(s);
    return m ? m[1] : s;
  }
  let linkRepo = $derived(repoFromInput(linkInput));
  let linkOk = $derived(/^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/.test(linkRepo));

  const link = (repo: string) =>
    act("link", async () => {
      putAddon(await workshopLinkRepo(addon.path, repo));
      await refreshWorkshop().catch(() => null);
      await enter();
    });

  const otherWay = () =>
    act("mode", async () => {
      putAddon(await workshopSetMode(addon.path, "none"));
    });

  async function applicationUrl(): Promise<string> {
    return workshopApplicationUrl(addon.path, maintainer.trim());
  }
  const openApplication = () => act("url", async () => openLink(await applicationUrl()));
  const copyApplication = () => act("copy", async () => writeText(await applicationUrl()));
  const accept = () =>
    act("accept", async () => {
      await workshopAcceptInvitation(addon.path);
      await loadRemote(addon, true);
    });

  const push = () =>
    act("push", async () => {
      git = await workshopGitCommitPush(addon.path, message.trim() || $_("ui.workshop.repo.defaultMessage"));
      message = "";
      log = await workshopGitLog(addon.path, 10);
      gitAt = new Date().toISOString();
      await refreshWorkshop().catch(() => null);
    });
  const pull = () =>
    act("pull", async () => {
      pulling = true;
      try {
        git = await workshopGitPull(addon.path);
        onpulled();
      } finally {
        pulling = false;
      }
      await refreshWorkshop().catch(() => null);
      log = await workshopGitLog(addon.path, 10);
      gitAt = new Date().toISOString();
    });

  let appBadge = $derived(
    !app
      ? { tone: "neutral" as const, key: "ui.workshop.repo.appUnknown" }
      : app.rejected
        ? { tone: "red" as const, key: "ui.workshop.repo.appRejected" }
        : app.member
          ? { tone: "green" as const, key: "ui.workshop.repo.appMember" }
          : app.invited
            ? { tone: "amber" as const, key: "ui.workshop.repo.appInvited" }
            : app.approved
              ? { tone: "green" as const, key: "ui.workshop.repo.appApproved" }
              : app.issue
                ? { tone: "blue" as const, key: "ui.workshop.repo.appWaiting" }
                : { tone: "neutral" as const, key: "ui.workshop.repo.appNotSent" },
  );
  type Ev = { id: string; state: "done" | "cur" | "todo" | "bad" };
  let events = $derived.by((): Ev[] => {
    const a = app;
    const sent = !!a?.issue;
    const approved = !!a && (a.approved || a.repo_exists || a.member);
    return [
      { id: "sent", state: sent ? "done" : "cur" },
      { id: "bot", state: sent ? "done" : "todo" },
      { id: "approved", state: a?.rejected ? "bad" : approved ? "done" : sent ? "cur" : "todo" },
      { id: "repo", state: a?.repo_exists ? "done" : "todo" },
      { id: "invite", state: a?.member ? "done" : a?.invited || (a?.repo_exists && !a.member) ? "cur" : "todo" },
    ];
  });
</script>

{#if error}
  <Alert tone="error" text={error} onclose={() => (error = "")} />
{/if}

{#if view === "choose"}
  <div class="row">
    <h3 class="ui-caption">{$_("ui.workshop.repo.chooseTitle")}</h3>
    <span class="ui-dim small">{$_("ui.workshop.repo.chooseHint")}</span>
  </div>
  <div class="opts">
    <div class="opt rec">
      <div class="oh">
        <span class="ico"><Building2 size={18} /></span>
        <h3>{$_("ui.workshop.repo.official")}</h3>
        <span class="sp"></span>
        <Badge tone="amber" solid>{$_("ui.workshop.repo.recommended")}</Badge>
      </div>
      <p class="lead">{$_("ui.workshop.repo.officialLead")}</p>
      <div class="res"><span>{$_("ui.workshop.repo.repoLabel")}</span><code>{officialRepo}</code></div>
      <ul class="pros">
        <li class="p"><Check size={14} /><span>{$_("ui.workshop.repo.officialP1")}</span></li>
        <li class="p"><Check size={14} /><span>{$_("ui.workshop.repo.officialP2")}</span></li>
        <li class="p"><Check size={14} /><span>{$_("ui.workshop.repo.officialP3")}</span></li>
        <li class="m"><Minus size={14} /><span>{$_("ui.workshop.repo.officialM1")}</span></li>
      </ul>
      <div class="foot">
        <UiButton variant="primary" full loading={busy === "official"} onclick={chooseOfficial}>{$_("ui.workshop.repo.apply")}</UiButton>
      </div>
    </div>
    <div class="opt">
      <div class="oh">
        <span class="ico"><Github size={18} /></span>
        <h3>{$_("ui.workshop.repo.own")}</h3>
      </div>
      <p class="lead">{$_("ui.workshop.repo.ownLead")}</p>
      <div class="res"><span>{$_("ui.workshop.repo.repoLabel")}</span><code>{ownRepo}</code></div>
      <ul class="pros">
        <li class="p"><Check size={14} /><span>{$_("ui.workshop.repo.ownP1")}</span></li>
        <li class="w"><AlertTriangle size={14} /><span>{$_("ui.workshop.repo.ownW1")}</span></li>
        <li class="m"><Minus size={14} /><span>{$_("ui.workshop.repo.ownM1")}</span></li>
      </ul>
      <div class="foot">
        <input class="ui-input ui-mono" bind:value={ownIndex} placeholder={$_("ui.workshop.repo.ownIndexPh")} aria-label={$_("ui.workshop.repo.ownIndex")} spellcheck="false" />
        <span class="ui-dim xs">{$_("ui.workshop.repo.ownIndexHint")}</span>
        <UiButton full loading={busy === "own"} disabled={!env?.can_publish} title={env?.can_publish ? undefined : $_("ui.workshop.repo.needToken")} onclick={createOwn}>{$_("ui.workshop.repo.createRepo")}</UiButton>
        {#if !env?.can_publish}<span class="ui-dim xs">{$_("ui.workshop.repo.needToken")}</span>{/if}
      </div>
    </div>
    <div class="opt">
      <div class="oh">
        <span class="ico"><Link2 size={18} /></span>
        <h3>{$_("ui.workshop.repo.existing")}</h3>
      </div>
      <p class="lead">{$_("ui.workshop.repo.existingLead")}</p>
      <div class="res"><span>{$_("ui.workshop.repo.specify")}</span><code>{$_("ui.workshop.repo.specifyWhat")}</code></div>
      <ul class="pros">
        <li class="p"><Check size={14} /><span>{$_("ui.workshop.repo.existingP1")}</span></li>
        <li class="m"><Minus size={14} /><span>{$_("ui.workshop.repo.existingM1")}</span></li>
      </ul>
      <div class="foot">
        <input class="ui-input ui-mono" bind:value={linkInput} placeholder={officialRepo} aria-label={$_("ui.workshop.repo.existing")} spellcheck="false" />
        <UiButton full loading={busy === "link"} disabled={!linkOk} onclick={() => link(linkRepo)}>{$_("ui.workshop.repo.link")}</UiButton>
      </div>
    </div>
  </div>
  <Alert tone="info" title={$_("ui.workshop.repo.whatGoesTitle")} text={$_("ui.workshop.repo.whatGoesText")} />
{:else if view === "application"}
  <div class="cols c2">
    <Panel title={$_("ui.workshop.repo.appTitle")} chamfer={false}>
      {#snippet actions()}<Badge>{$_("ui.workshop.repo.fromCard")}</Badge>{/snippet}
      <div class="kv">
        <div class="k">id</div>
        <div class="v mono">{addon.id}</div>
        <div class="k">{$_("ui.workshop.form.type")}</div>
        <div class="v mono">{addon.type ?? "—"}</div>
        <div class="k">{$_("ui.workshop.form.name")}</div>
        <div class="v">{card ? [card.name.ru, card.name.en].filter(Boolean).join(" / ") || "—" : (addon.name ?? "—")}</div>
        <div class="k">{$_("ui.workshop.form.summary")}</div>
        <div class="v">{card?.summary.ru || card?.summary.en || "—"}</div>
        <div class="k">{$_("ui.workshop.form.authors")}</div>
        <div class="v">{card?.authors || "—"}</div>
        <div class="k">{$_("ui.workshop.repo.maintainer")}</div>
        <div class="v"><input class="ui-input ui-mono mt" bind:value={maintainer} placeholder={$_("ui.workshop.form.maintainerPh")} aria-label={$_("ui.workshop.repo.maintainer")} spellcheck="false" /></div>
        <div class="k">{$_("ui.workshop.form.license")}</div>
        <div class="v mono">{card?.license || "—"}</div>
      </div>
      <p class="ui-dim xs gap">{$_("ui.workshop.repo.maintainerHint")}</p>
      <p class="small ui-muted gap">{$_("ui.workshop.repo.commentHint")}</p>
      <div class="row gap">
        <UiButton variant="primary" icon={ExternalLink} loading={busy === "url"} disabled={!maintainer.trim()} onclick={openApplication}>{$_("ui.workshop.repo.openApplication")}</UiButton>
        <UiButton icon={Copy} loading={busy === "copy"} disabled={!maintainer.trim()} title={$_("ui.workshop.repo.copyLink")} onclick={copyApplication} />
      </div>
      <p class="ui-dim xs gap">{$_("ui.workshop.repo.applicationHint")}</p>
    </Panel>

    <div class="stack">
      <Panel title={$_("ui.workshop.repo.progress")} chamfer={false}>
        {#snippet actions()}<Badge tone={appBadge.tone}>{$_(appBadge.key)}</Badge>{/snippet}
        <div class="tl">
          {#each events as ev (ev.id)}
            <div class="ev" class:done={ev.state === "done"} class:todo={ev.state === "todo"}>
              <span class="st-ic {ev.state === 'done' ? 'ok' : ev.state === 'bad' ? 'error' : ev.state === 'cur' ? 'run' : ''}">
                {#if ev.state === "done"}<Check size={12} strokeWidth={2.2} />{:else if ev.state === "bad"}<X size={12} strokeWidth={2.2} />{:else if ev.state === "cur"}<span class="spin"><LoaderCircle size={12} /></span>{/if}
              </span>
              <div>
                <b>{$_(ev.state === "bad" ? "ui.workshop.repo.ev.rejected" : `ui.workshop.repo.ev.${ev.id}`)}</b>
                <div class="d">
                  {#if ev.id === "bot" && app?.issue}
                    {@const issue = app.issue}
                    {$_("ui.workshop.repo.ev.botFound")}
                    <button class="ui-link" onclick={() => openLink(`${githubUrl(`${OFFICIAL_ORG}/index`)}/issues/${issue}`)}>#{issue}</button>
                  {:else if ev.state === "bad"}
                    {$_("ui.workshop.repo.ev.rejectedText")}
                  {:else}
                    {$_(`ui.workshop.repo.ev.${ev.id}Text`, { values: { repo: officialRepo } })}
                  {/if}
                </div>
                {#if ev.id === "approved" && ev.state === "cur"}
                  <div class="box">
                    <span class="small ui-muted">
                      {$_("ui.workshop.repo.polling", { values: { time: polledAt ? shortDate(polledAt, lang) : "—" } })}
                    </span>
                    <div class="row">
                      <UiButton size="sm" loading={busy === "poll"} onclick={pollNow}>{$_("ui.workshop.repo.checkNow")}</UiButton>
                      {#if app?.issue}{@const issue = app.issue}<UiButton size="sm" variant="ghost" onclick={() => openLink(`${githubUrl(`${OFFICIAL_ORG}/index`)}/issues/${issue}`)}>{$_("ui.workshop.repo.openIssue", { values: { issue } })}</UiButton>{/if}
                    </div>
                  </div>
                {:else if ev.state === "bad"}
                  <div class="box">
                    <div class="row">
                      <UiButton size="sm" loading={busy === "url"} onclick={openApplication}>{$_("ui.workshop.repo.applyAgain")}</UiButton>
                      <UiButton size="sm" variant="ghost" loading={busy === "mode"} onclick={otherWay}>{$_("ui.workshop.repo.otherWay")}</UiButton>
                    </div>
                  </div>
                {:else if ev.id === "invite" && ev.state === "cur"}
                  <div class="box">
                    {#if app?.invited}
                      <div class="row">
                        <UiButton size="sm" variant="primary" loading={busy === "accept"} onclick={accept}>{$_("ui.workshop.repo.accept")}</UiButton>
                        <button class="ui-link small" onclick={() => openLink(`${githubUrl(officialRepo)}/invitations`)}>{$_("ui.workshop.repo.acceptOnGithub")}</button>
                      </div>
                      <span class="ui-dim xs">{$_("ui.workshop.repo.twoFactor")}</span>
                    {:else}
                      <span class="small ui-muted">{$_("ui.workshop.repo.waitInvite")}</span>
                    {/if}
                  </div>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      </Panel>
      {#if app?.member}
        <Alert tone="ok" title={$_("ui.workshop.repo.readyToLink")} text={$_("ui.workshop.repo.readyToLinkText", { values: { repo: officialRepo } })}>
          {#snippet actions()}
            <UiButton size="sm" variant="primary" loading={busy === "link"} onclick={() => link(officialRepo)}>{$_("ui.workshop.repo.linkRepo")}</UiButton>
          {/snippet}
        </Alert>
      {/if}
      {#if !app?.rejected}
        <div class="row">
          <span class="ui-dim small">{$_("ui.workshop.repo.changedMind")}</span>
          <button class="ui-link small" onclick={otherWay}>{$_("ui.workshop.repo.otherWay")}</button>
        </div>
      {/if}
    </div>
  </div>
{:else}
  {#if !git || loadingGit}
    <ProgressBar value={null} label={$_("ui.common.loading")} />
  {:else}
    {#if !git.has_git}
      <Alert tone="warn" title={$_("ui.workshop.repo.noGitTitle")} text={$_("ui.workshop.repo.noGitText")} />
    {/if}
    <div class="gitbar">
      <span class="repo"><Github size={15} />{addon.repo}</span>
      <UiButton size="sm" variant="ghost" icon={ExternalLink} title={$_("ui.workshop.openOnGithub")} onclick={() => addon.repo && openLink(githubUrl(addon.repo))} />
      <span class="sepv" aria-hidden="true"></span>
      <span class="it"><GitBranch size={13} />{git.branch ?? "—"}</span>
      <span class="it"><ArrowUp size={13} />{$_("ui.workshop.repo.ahead", { values: { n: git.ahead } })}</span>
      <span class="it"><ArrowDown size={13} />{$_("ui.workshop.repo.behind", { values: { n: git.behind } })}</span>
      <span class="it"><FilePen size={13} />{$_("ui.workshop.repo.changed", { values: { n: changes.length } })}</span>
      <span class="sp"></span>
      {#if gitAt}<span class="ui-dim xs">{$_("ui.workshop.repo.checkedAt", { values: { time: shortDate(gitAt, lang) } })}</span>{/if}
      <UiButton
        size="sm"
        icon={Download}
        loading={busy === "pull"}
        disabled={pullBlocked || !git.has_git}
        title={pullBlocked ? $_("ui.workshop.repo.pullBlocked") : undefined}
        onclick={pull}>{$_("ui.workshop.repo.pull")}</UiButton>
    </div>
    {#if pullBlocked && git.behind > 0}
      <span class="ui-dim xs">{$_("ui.workshop.repo.pullBlocked")}</span>
    {/if}
    <div class="cols c2">
      <div class="stack">
        <Section id="changes" title={$_("ui.workshop.repo.changesTitle")} count={$_("ui.workshop.repo.files", { values: { n: changes.length } })} hint={$_("ui.workshop.repo.changesHint")} flush filterable={false}>
          {#if changes.length === 0}
            <div class="emptyst pad"><span class="small">{$_("ui.workshop.repo.noChanges")}</span></div>
          {:else}
            {#each changes as c (c.path)}
              <div class="chg"><span class="s {c.code}">{c.code}</span><span>{c.path}</span></div>
            {/each}
          {/if}
        </Section>
        <Panel title={$_("ui.workshop.repo.sendTitle")} chamfer={false}>
          <div class="field">
            <label for="ws-commit-msg">{$_("ui.workshop.repo.message")}</label>
            <input id="ws-commit-msg" class="ui-input" bind:value={message} placeholder={$_("ui.workshop.repo.defaultMessage")} />
          </div>
          <div class="row gap">
            <span class="small ui-muted">{$_("ui.workshop.repo.willSend", { values: { files: changes.length, commits: git.ahead } })}</span>
            <span class="sp"></span>
            <UiButton variant="primary" icon={Send} loading={busy === "push"} disabled={(changes.length === 0 && git.ahead === 0) || !git.has_git || !env?.can_publish} onclick={push}>{$_("ui.workshop.repo.push")}</UiButton>
          </div>
          <p class="ui-dim xs gap">{$_("ui.workshop.repo.pushHint", { values: { branch: git.branch ?? "main" } })}</p>
          {#if !env?.can_publish}<p class="xs warn-tx gap">{$_("ui.workshop.repo.needToken")}</p>{/if}
        </Panel>
      </div>
      <Section id="log" title={$_("ui.workshop.repo.lastCommits")} flush filterable={false}>
        {#snippet actions()}
          <UiButton size="sm" variant="ghost" onclick={() => addon.repo && openLink(`${githubUrl(addon.repo)}/commits`)}>{$_("ui.workshop.repo.allHistory")}</UiButton>
        {/snippet}
        {#if !log || log.length === 0}
          <div class="emptyst pad"><span class="small">{$_("ui.workshop.overview.noCommits")}</span></div>
        {:else}
          {#each log as c (c.hash)}
            <div class="commit">
              <span class="hh">{shortHash(c.hash)}</span>
              <div class="m">
                <div>{c.message} {#if !c.pushed}<Badge tone="amber">{$_("ui.workshop.repo.notPushed")}</Badge>{/if}</div>
                <div class="a">{c.author}</div>
              </div>
              <span class="w">{shortDate(c.date, lang)}</span>
            </div>
          {/each}
        {/if}
      </Section>
    </div>
  {/if}
{/if}

<style>
  .gap {
    margin-top: 10px;
  }
  .mt {
    width: 100%;
    height: 28px;
  }
  .pad {
    padding: 10px 12px;
  }
</style>
