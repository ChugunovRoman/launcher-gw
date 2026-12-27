<script lang="ts">
  // "My build" (concept AD-B2): the load order of the chosen install always beside the catalog — drag by the handle or
  // the arrows (§8.5), on / off, the short state of every addon, the actions of the build (auto order, update all,
  // local install, verify files) and the pinned consent strip of plugins waiting for the player (E5).
  import { _ } from "svelte-i18n";
  import { ArrowUp, ArrowDown, GripVertical, ChevronsLeft, ChevronsRight, FolderPlus, ListOrdered, RefreshCw, ShieldCheck, Lock } from "lucide-svelte";
  import { UiButton, Alert } from "../../ui";
  import { observeRows } from "./observeTile";
  import AddonImage from "./AddonImage.svelte";
  import ActionMenu from "./ActionMenu.svelte";
  import { addonsUi, hasProblem, installedActions, installedSource, shortStatus, type AddonsCtl } from "./addonsCtl.svelte";
  import type { InstalledView } from "../../lib/addons";

  const { watchRow, near } = observeRows();
  let { ctl, onOpen }: { ctl: AddonsCtl; onOpen: (a: InstalledView) => void } = $props();

  let dragId = $state<string | null>(null);
  let dropId = $state<string | null>(null);

  let installed = $derived(ctl.installed);
  let enabledCount = $derived(installed.filter((a) => a.enabled).length);
  let problems = $derived(installed.filter(hasProblem).length);
  // Local plugins waiting for the consent of the player (the pinned strip)
  let waiting = $derived(installed.filter((a) => a.trust === "local" && !!a.plugin?.sha256 && !a.plugin.consentOk && a.plugin.needsConsent));

  // Dragging by the handle with the pointer (HTML5 drag and drop does not reach the page in the Windows webview
  // while the window takes file drops)
  function startDrag(id: string, e: PointerEvent) {
    if (ctl.locked) return;
    e.preventDefault();
    dragId = id;
    dropId = id;
    window.addEventListener("pointerup", endDrag, { once: true });
  }

  function endDrag() {
    const [from, to] = [dragId, dropId];
    dragId = null;
    dropId = null;
    if (from && to) ctl.dropOrder(from, to);
  }

  function pos(i: number): string {
    return String(i + 1).padStart(2, "0");
  }
</script>

{#if addonsUi.buildCollapsed}
  <aside class="rail ui-chamfer">
    <button class="icon" title={$_("ui.addons.build.expand")} onclick={() => (addonsUi.buildCollapsed = false)}><ChevronsRight size={16} /></button>
    <span class="rail-count" title={$_("ui.addons.build.title")}>{installed.length}</span>
    {#if problems > 0}<span class="rail-bad" title={$_("ui.addons.filter.problems")}>⚠{problems}</span>{/if}
  </aside>
{:else}
  <aside class="build ui-chamfer">
    <header>
      <h3 class="ui-caption">{$_("ui.addons.build.title")} · {installed.length}</h3>
      <span class="dim">{$_("ui.addons.build.enabled", { values: { count: enabledCount } })}</span>
      <button class="icon" title={$_("ui.addons.build.collapse")} onclick={() => (addonsUi.buildCollapsed = true)}><ChevronsLeft size={16} /></button>
    </header>

    <div class="btns">
      <UiButton size="sm" icon={ListOrdered} title={ctl.lockReason || $_("app.addons.order.auto")} disabled={ctl.locked || ctl.listedIds.length < 2} onclick={() => ctl.applyOrder(null)}>
        {$_("ui.addons.build.autoOrder")}
      </UiButton>
      <UiButton
        size="sm"
        icon={RefreshCw}
        title={ctl.lockReason || $_("app.addons.updateAll", { values: { count: ctl.updatable.length } })}
        disabled={ctl.locked || ctl.updatable.length === 0}
        onclick={() => ctl.openInstall({ kind: "update", ids: ctl.updatable.map((a) => a.id) })}>
        {$_("ui.addons.build.updateAll", { values: { count: ctl.updatable.length } })}
      </UiButton>
      <ActionMenu
        label={$_("ui.addons.build.local")}
        icon={FolderPlus}
        disabled={ctl.locked}
        title={ctl.lockReason || undefined}
        items={[
          { label: $_("app.addons.local.fromZip"), onclick: () => ctl.pickLocal("zip") },
          { label: $_("app.addons.local.fromFolder"), onclick: () => ctl.pickLocal("folder") },
          { label: $_("app.addons.local.link"), onclick: () => ctl.pickLocal("link") },
        ]}>
        {#snippet footer()}{$_("app.addons.local.hint")}{/snippet}
      </ActionMenu>
      <UiButton size="sm" icon={ShieldCheck} title={ctl.lockReason || undefined} disabled={ctl.locked || ctl.verifiableCount === 0} onclick={() => ctl.openVerify()}>
        {$_("app.addons.verify.all")}
      </UiButton>
    </div>

    <div class="cap" title={$_("app.addons.order.hint")}>
      <span>{$_("ui.addons.build.orderCaption")}</span>
      <span>{$_("ui.addons.build.lowerWins")}</span>
    </div>
    {#if ctl.overview && !ctl.overview.listIsList}
      <p class="dim note">{$_("app.addons.noList")}</p>
    {/if}
    {#if ctl.orderError}
      <div class="note"><Alert tone="error" compact text={ctl.orderError} /></div>
    {/if}

    <ul class="list" data-addon-scroll>
      {#if installed.length === 0 && ctl.overview}
        <li class="empty dim">{$_("app.addons.emptyInstalled")}</li>
      {/if}
      {#each installed as a, i (a.id)}
        {@const listedPos = ctl.listedIds.indexOf(a.id)}
        {@const st = shortStatus(a)}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <li
          use:watchRow={a.id}
          class="row"
          class:drop={dragId !== null && dropId === a.id && dragId !== a.id}
          class:dragging={dragId === a.id}
          class:off={!a.enabled}
          class:bad={st.tone === "bad"}
          class:hl={addonsUi.hovered === a.id}
          onpointerenter={() => {
            if (dragId && a.listed) dropId = a.id;
            addonsUi.hovered = a.id;
          }}
          onpointerleave={() => addonsUi.hovered === a.id && (addonsUi.hovered = "")}>
          {#if a.listed}
            <span class="grip" class:grip-off={ctl.locked} onpointerdown={(e) => startDrag(a.id, e)} title={$_("app.addons.order.drag")}>
              <GripVertical size={14} />
            </span>
          {:else}
            <span class="grip grip-off"></span>
          {/if}
          <span class="pos">{pos(i)}</span>
          <label class="ui-check chk" title={a.required ? $_("app.addons.requiredHint") : ctl.lockReason || $_("app.addons.enableHint")}>
            {#key ctl.loadRev}
              <input
                type="checkbox"
                checked={a.enabled}
                disabled={ctl.locked || a.required}
                onchange={(e) => {
                  const input = e.currentTarget as HTMLInputElement;
                  ctl.toggleEnabled(a, input.checked, () => (input.checked = a.enabled));
                }} />
            {/key}
          </label>
          <AddonImage id={a.id} rev={a.rev} path={near.has(a.id) ? a.icon : null} placeholder={a.name} versionName={ctl.versionName} source={installedSource(a) ?? ""} style="width: 20px; height: 20px; font-size: 11px;" />
          <button class="name" title={a.name} onclick={() => onOpen(a)}>{a.name}</button>
          {#if a.required}<span class="lock" title={$_("app.addons.requiredHint")}><Lock size={11} /></span>{/if}
          <span class="st {st.tone}" title={st.title}>{st.text}</span>
          <span class="tools">
            {#if a.listed}
              <button class="arrow" disabled={ctl.locked || listedPos <= 0} onclick={() => ctl.move(a.id, -1)} title={$_("app.addons.order.up")}><ArrowUp size={13} /></button>
              <button class="arrow" disabled={ctl.locked || listedPos < 0 || listedPos >= ctl.listedIds.length - 1} onclick={() => ctl.move(a.id, 1)} title={$_("app.addons.order.down")}>
                <ArrowDown size={13} />
              </button>
            {/if}
            <ActionMenu variant="ghost" items={installedActions(ctl, a, () => onOpen(a))} title={$_("ui.addons.actions")} />
          </span>
        </li>
      {/each}
    </ul>

    {#if waiting.length > 0}
      <div class="consent">
        <span class="consent-text">
          {waiting.length === 1
            ? $_("ui.addons.build.consentOne", { values: { name: waiting[0].name } })
            : $_("ui.addons.build.consentMany", { values: { count: waiting.length } })}
        </span>
        <UiButton size="sm" variant="outline-danger" title={ctl.lockReason || undefined} disabled={ctl.locked} onclick={() => ctl.allowPlugin(waiting[0])}>
          {$_("ui.addons.build.allow")}
        </UiButton>
      </div>
    {/if}
  </aside>
{/if}

<style>
  .build {
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
    padding: 12px 12px 10px;
  }
  .rail {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 10px 0;
    height: 100%;
    --_cut: 6px;
  }
  .rail-count {
    font-family: var(--f-head);
    font-size: var(--fs-lg);
    color: var(--c-text);
  }
  .rail-bad {
    font-size: var(--fs-sm);
    color: var(--c-red-hi);
  }
  header {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
  }
  header .ui-caption {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .icon {
    display: inline-flex;
    padding: 3px;
    background: none;
    border: 1px solid transparent;
    color: var(--c-text-2);
    cursor: pointer;
  }
  .icon:hover {
    color: var(--c-amber-hi);
    border-color: var(--c-line-2);
  }
  .btns {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
    margin-bottom: 10px;
  }
  .btns :global(.ui-btn),
  .btns :global(.am),
  .btns :global(.am .ui-btn) {
    width: 100%;
    min-width: 0;
  }
  .btns :global(.ui-btn .main) {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .cap {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    white-space: nowrap;
    padding: 0 2px 6px;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    border-bottom: 1px solid var(--c-line-soft);
    cursor: help;
  }
  .cap span:first-child {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .note {
    margin: 6px 0 2px;
    font-size: var(--fs-xs);
  }
  .dim {
    color: var(--c-text-3);
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 2px 0;
    flex: 1;
    min-height: 60px;
    overflow-y: auto;
  }
  .empty {
    padding: 16px 4px;
    font-size: var(--fs-sm);
  }
  .row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 4px 0 2px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .row:hover,
  .row.hl {
    background: var(--c-hover);
  }
  .row.hl::before {
    content: "";
    position: absolute;
    left: 0;
    top: 4px;
    bottom: 4px;
    width: 2px;
    background: var(--c-amber);
  }
  .row.drop {
    box-shadow: inset 0 2px 0 var(--c-amber);
  }
  .row.dragging {
    opacity: 0.55;
  }
  .row.off .name {
    color: var(--c-text-3);
    text-decoration: line-through;
    text-decoration-color: var(--c-line-2);
  }
  .grip {
    display: inline-flex;
    width: 14px;
    color: var(--c-text-3);
    cursor: grab;
    flex: none;
    touch-action: none;
  }
  .grip:hover {
    color: var(--c-amber-hi);
  }
  .grip-off {
    cursor: default;
    opacity: 0.35;
  }
  .pos {
    width: 18px;
    flex: none;
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .chk {
    flex: none;
  }
  .name {
    flex: 1;
    min-width: 0;
    padding: 0;
    background: none;
    border: none;
    color: var(--c-text);
    font: inherit;
    font-size: var(--fs-md);
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    cursor: pointer;
  }
  .name:hover {
    color: var(--c-amber-hi);
  }
  .lock {
    display: inline-flex;
    color: var(--c-text-3);
  }
  .st {
    flex: none;
    max-width: 84px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-xs);
    color: var(--c-text-2);
  }
  .st.value {
    font-family: var(--f-mono);
    color: var(--c-blue);
  }
  .st.warn {
    color: var(--c-amber-hi);
  }
  .st.bad {
    color: var(--c-red-hi);
  }
  .st.muted {
    color: var(--c-text-3);
  }
  .tools {
    display: none;
    align-items: center;
    gap: 1px;
    flex: none;
  }
  .row:hover .tools,
  .row:focus-within .tools {
    display: inline-flex;
  }
  .row:hover .st,
  .row:focus-within .st {
    display: none;
  }
  .tools :global(.ui-btn.sm) {
    height: 22px;
    padding: 0 4px;
  }
  .arrow {
    display: inline-flex;
    padding: 3px;
    background: none;
    border: none;
    color: var(--c-text-2);
    cursor: pointer;
  }
  .arrow:hover:not(:disabled) {
    color: var(--c-amber-hi);
  }
  .arrow:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .consent {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    padding: 8px 10px;
    border: 1px solid var(--c-red-line);
    background: var(--c-red-bg);
  }
  .consent-text {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-sm);
    color: var(--c-text);
  }
</style>
