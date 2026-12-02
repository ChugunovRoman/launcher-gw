<script lang="ts">
  // Step 3 of the wizard — what next (plan §6, frame 03): where the files go (the tree of the folder: what is in git,
  // what stays local), test in the game (connect to an install, play), documentation, the way out.
  import { onMount, untrack } from "svelte";
  import { _ } from "svelte-i18n";
  import { FolderOpen, FileCode, Plug, Play, BookOpen, AlertTriangle, ArrowRight } from "lucide-svelte";
  import { UiButton, Alert, Panel } from "../../ui";
  import ConnectFlow from "./ConnectFlow.svelte";
  import VersionChips from "./VersionChips.svelte";
  import { localVersions, gameStatus } from "../../store/main";
  import { selectedVersion } from "../../store/upload";
  import { navigate, openSection } from "../../store/menu";
  import { chooseVersion, launchApp } from "../../lib/launch";
  import {
    workshopAddons,
    workshopGitLog,
    openFolder,
    openInEditor,
    openLink,
    errorText,
    shortHash,
    samePath,
    folderName,
    type WorkshopAddon,
    type CreateRequest,
  } from "../../lib/workshop";

  let { addon: created, request }: { addon: WorkshopAddon; request: CreateRequest } = $props();

  const DOCS = [
    { key: "howto", url: "https://github.com/Global-War-Addons/template#readme" },
    { key: "rules", url: "https://github.com/Global-War-Addons/index#readme" },
  ];

  let error = $state("");
  let commit = $state("");
  let connecting = $state(false);
  let connector = $state<ConnectFlow | null>(null);
  let versionNames = $derived([...$localVersions.keys()].sort((a, b) => a.localeCompare(b)));
  let target = $state(untrack(() => request.game_version || $selectedVersion || ""));
  // The addon as the list knows it now (connections change it)
  let addon = $derived($workshopAddons?.find((a) => samePath(a.path) === samePath(created.path)) ?? created);
  let dir = $derived(folderName(addon.path));
  let isScript = $derived((addon.type ?? request.type) === "script");
  let linked = $derived(addon.linked_versions);

  onMount(() => {
    if (!target && versionNames.length > 0) target = versionNames[0];
    workshopGitLog(created.path, 1)
      .then((c) => (commit = c[0]?.hash ? shortHash(c[0].hash) : ""))
      .catch(() => null);
  });

  async function run(fn: () => Promise<void>) {
    error = "";
    try {
      await fn();
    } catch (e) {
      error = errorText($_, e);
    }
  }

  async function play() {
    const v = linked.includes($selectedVersion ?? "") ? $selectedVersion : linked[0];
    if (!v) return;
    await run(async () => {
      if (v !== $selectedVersion) await chooseVersion(v);
      await launchApp();
    });
  }
</script>

<Alert
  tone="ok"
  title={$_("ui.workshop.done.created", { values: { name: addon.name ?? addon.id } })}
  text={[addon.path, commit ? $_("ui.workshop.done.commit", { values: { hash: commit } }) : ""].filter(Boolean).join(" · ")} />

{#if error}
  <Alert tone="error" text={error} onclose={() => (error = "")} />
{/if}

<div class="cols c2">
  <Panel title={$_("ui.workshop.done.filesTitle")} chamfer={false}>
    {#snippet actions()}
      <UiButton size="sm" icon={FolderOpen} onclick={() => run(() => openFolder(addon.path))}>{$_("ui.workshop.openFolder")}</UiButton>
      <UiButton size="sm" icon={FileCode} onclick={() => run(() => openInEditor(addon.path))}>{$_("ui.workshop.openEditor")}</UiButton>
    {/snippet}
    <div class="tree" aria-label={$_("ui.workshop.done.filesTitle")}>
      <div class="ln"><span class="dir">{dir}\</span></div>
      <div class="ln"><span class="g">├─</span><span>addon.ltx</span><span class="tagg git">{$_("ui.workshop.done.inGit")}</span><span class="cm">{$_("ui.workshop.done.manifest")}</span></div>
      <div class="ln"><span class="g">├─</span><span class="dir">catalog\</span><span class="tagg git">{$_("ui.workshop.done.inGit")}</span><span class="cm">{$_("ui.workshop.done.card")}</span></div>
      <div class="ln"><span class="g">│  ├─</span><span>catalog.ltx</span></div>
      <div class="ln"><span class="g">│  └─</span><span>description.md</span></div>
      <div class="ln"><span class="g">├─</span><span class="dir hl">gamedata\</span><span class="tagg loc">{$_("ui.workshop.done.localOnly")}</span><span class="cm">{$_("ui.workshop.done.yourFiles")}</span></div>
      {#if isScript}
        <div class="ln"><span class="g">│  └─</span><span class="dir">scripts\</span></div>
        <div class="ln"><span class="g">│     └─</span><span class="hl">{addon.id}_main.script</span><span class="cm">on_load(ctx)</span></div>
      {/if}
      <div class="ln"><span class="g">├─</span><span>README.md</span><span class="tagg git">{$_("ui.workshop.done.inGit")}</span></div>
      <div class="ln"><span class="g">└─</span><span class="dim">.github\  .gitignore</span><span class="tagg git">{$_("ui.workshop.done.inGit")}</span></div>
    </div>
    <p class="small ui-muted note">{$_("ui.workshop.done.filesNote")}</p>
  </Panel>

  <div class="stack">
    <Panel title={$_("ui.workshop.done.testTitle")} chamfer={false}>
      <ol class="howto">
        <li>
          <div class="b">
            <b>{$_("ui.workshop.done.step1")}</b>
            <span class="small ui-muted">{$_("ui.workshop.done.step1Text")}</span>
            {#if versionNames.length > 0}
              <div class="row">
                <select class="ui-select grow" bind:value={target} aria-label={$_("ui.workshop.connect.version")}>
                  {#each versionNames as v (v)}<option value={v}>{v}</option>{/each}
                </select>
                <UiButton
                  icon={Plug}
                  loading={connecting}
                  disabled={!target || linked.includes(target) || $gameStatus.running}
                  onclick={() => connector?.connect(addon, target)}>{$_("ui.workshop.connect.connect")}</UiButton>
              </div>
              <VersionChips versions={linked} disabled={connecting || $gameStatus.running} onremove={(v) => connector?.disconnect(addon, v)} />
              <span class="xs warnline"><AlertTriangle size={12} />{$_("ui.workshop.connect.replaceWarn")}</span>
            {:else}
              <div class="row">
                <span class="small ui-dim">{$_("ui.workshop.connect.noGame")}</span>
                <UiButton size="sm" onclick={() => openSection("versions")}>{$_("ui.workshop.env.toVersions")}</UiButton>
              </div>
            {/if}
          </div>
        </li>
        <li>
          <div class="b">
            <b>{$_("ui.workshop.done.step2")}</b>
            <span class="small ui-muted">{$_("ui.workshop.done.step2Text")}</span>
            <div class="row">
              <UiButton variant="primary" icon={Play} disabled={linked.length === 0 || $gameStatus.running} onclick={play}>{$_("ui.workshop.done.play")}</UiButton>
              {#if linked.length === 0}<span class="ui-dim small">{$_("ui.workshop.done.playAfter")}</span>{/if}
            </div>
          </div>
        </li>
      </ol>
    </Panel>
    <Panel title={$_("ui.workshop.done.docsTitle")} chamfer={false}>
      <div class="links">
        {#each DOCS as d (d.key)}
          <button class="ui-link" onclick={() => openLink(d.url)}><BookOpen size={14} />{$_(`ui.workshop.done.docs.${d.key}`)}</button>
        {/each}
      </div>
    </Panel>
  </div>
</div>

<div class="bottombar">
  <span class="sp"></span>
  <UiButton onclick={() => openSection("workshop")}>{$_("ui.workshop.done.toList")}</UiButton>
  <UiButton icon={ArrowRight} onclick={() => navigate("workshopAddon", { path: addon.path })}>{$_("ui.workshop.done.toPage")}</UiButton>
</div>

<ConnectFlow bind:this={connector} bind:busy={connecting} onerror={(t) => (error = t)} />

<style>
  .note {
    margin-top: 10px;
  }
  .grow {
    flex: 1;
    min-width: 160px;
  }
</style>