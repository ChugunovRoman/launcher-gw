<script lang="ts">
  // The header of a workshop addon page, shared by every tab (plan §8, frames 05–13): icon, name, id, version, type,
  // folder, status chips, "Open folder", "Connect to game" (a menu of the installs), "More" (open in editor, update
  // template files, remove from the workshop, delete the folder), "Play with the addon".
  import { _ } from "svelte-i18n";
  import { FolderOpen, Plug, Ellipsis, FileCode, RefreshCw, Trash2, Unlink, Play } from "lucide-svelte";
  import { UiButton, Cover } from "../../ui";
  import StatusChip from "./StatusChip.svelte";
  import { localVersions, gameStatus } from "../../store/main";
  import { statusChip, type WorkshopAddon, type RemoteState, type Manifest } from "../../lib/workshop";

  let {
    addon,
    remote,
    manifest,
    busy = false,
    onopenfolder,
    onconnect,
    oneditor,
    ontemplate,
    onforget,
    ondelete,
    onplay,
  }: {
    addon: WorkshopAddon;
    remote: RemoteState | null;
    manifest: Manifest | null;
    busy?: boolean;
    onopenfolder: () => void;
    onconnect: (version: string) => void;
    oneditor: () => void;
    ontemplate: () => void;
    onforget: () => void;
    ondelete: () => void;
    onplay: () => void;
  } = $props();

  let menu = $state<"" | "connect" | "more">("");
  let chip = $derived(statusChip(addon, remote));
  let dirtyFiles = $derived(addon.git ? addon.git.dirty : 0);
  let free = $derived([...$localVersions.keys()].filter((v) => !addon.linked_versions.includes(v)).sort((a, b) => a.localeCompare(b)));

  function toggle(which: "connect" | "more") {
    menu = menu === which ? "" : which;
  }

  function pick(fn: () => void) {
    menu = "";
    fn();
  }

  function onWindowClick(e: MouseEvent) {
    if (menu && !(e.target as HTMLElement).closest?.(".menu-anchor")) menu = "";
  }
</script>

<svelte:window onclick={onWindowClick} onkeydown={(e) => e.key === "Escape" && (menu = "")} />

<section class="hero">
  <div class="inner">
    <div class="icon"><Cover src={addon.icon} kind="shot" alt={addon.name ?? addon.id} /></div>
    <div class="info">
      <div class="over">{$_("ui.workshop.addon.over", { values: { type: addon.type ?? "?" } })}</div>
      <h1 title={addon.name ?? addon.id}>{addon.name ?? addon.id}</h1>
      <div class="meta" title={addon.path}>
        <span class="ui-mono">{addon.id}</span>
        {#if addon.version}· <span class="ui-value">v{addon.version}</span>{/if}
        · <span>{addon.path}</span>
      </div>
      <div class="chips">
        <StatusChip {chip} />
        {#if dirtyFiles > 0}
          <span class="chip"><i class="dt" aria-hidden="true"></i>{$_("ui.workshop.status.dirty", { values: { n: dirtyFiles } })}</span>
        {/if}
        {#if addon.repo && addon.git && addon.git.ahead > 0}
          <span class="chip amber">{$_("ui.workshop.status.ahead", { values: { n: addon.git.ahead } })}</span>
        {/if}
        {#if addon.template_update}
          <span class="chip amber"><RefreshCw size={11} strokeWidth={2} />{$_("ui.workshop.status.templateUpdate")}</span>
        {/if}
        {#if addon.id_mismatch}
          <span class="chip red">{$_("ui.workshop.status.idMismatch")}</span>
        {/if}
      </div>
    </div>
    <div class="actions">
      <div class="row">
        <UiButton icon={FolderOpen} disabled={!addon.exists} onclick={onopenfolder}>{$_("ui.workshop.openFolder")}</UiButton>
        <div class="menu-anchor">
          <UiButton
            icon={Plug}
            disabled={!addon.exists || busy || $gameStatus.running || free.length === 0}
            title={$gameStatus.running ? $_("app.addons.errors.ADDONS_ERR_GAME_RUNNING") : free.length === 0 ? $_("ui.workshop.connect.allConnected") : undefined}
            onclick={() => toggle("connect")}>{$_("ui.workshop.connect.connect")}</UiButton>
          {#if menu === "connect"}
            <div class="menu" role="menu">
              <div class="mh">{$_("ui.workshop.connect.pick")}</div>
              {#each free as v (v)}
                <button role="menuitem" onclick={() => pick(() => onconnect(v))}><Plug size={14} />{v}</button>
              {/each}
            </div>
          {/if}
        </div>
        <div class="menu-anchor">
          <UiButton icon={Ellipsis} title={$_("ui.workshop.addon.more")} onclick={() => toggle("more")} />
          {#if menu === "more"}
            <div class="menu" role="menu">
              <button role="menuitem" disabled={!addon.exists} onclick={() => pick(oneditor)}><FileCode size={14} />{$_("ui.workshop.openEditor")}</button>
              <button role="menuitem" disabled={!addon.exists} onclick={() => pick(ontemplate)}><RefreshCw size={14} />{$_("ui.workshop.template.menu")}</button>
              <hr />
              <button role="menuitem" onclick={() => pick(onforget)}><Unlink size={14} />{$_("ui.workshop.addon.forget")}</button>
              <button role="menuitem" class="danger" disabled={!addon.exists} onclick={() => pick(ondelete)}><Trash2 size={14} />{$_("ui.workshop.addon.delete")}</button>
            </div>
          {/if}
        </div>
      </div>
      <div class="row">
        <UiButton size="sm" icon={Play} disabled={addon.linked_versions.length === 0 || $gameStatus.running} onclick={onplay}>{$_("ui.workshop.addon.play")}</UiButton>
        <span class="ui-dim small">
          {[
            manifest?.api_min ? `api_min ${manifest.api_min}` : "",
            addon.linked_versions.length > 0
              ? $_("ui.workshop.addon.linkedCount", { values: { n: addon.linked_versions.length } })
              : $_("ui.workshop.addon.notLinked"),
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </div>
    </div>
  </div>
</section>