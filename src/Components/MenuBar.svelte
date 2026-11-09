<script lang="ts">
  import { Home, Settings, RunParams, Keybindings, Pack, Unpack, Releases, Versions, Tokens, FactionEditor, Slots, Merge, Addons } from "../Icons";
  import { allowPackMod } from "../store/main";
  import { currentView } from "../store/menu";
  import { addonUpdates } from "../store/addons";
  import { selectedVersion } from "../store/upload";

  const { onSelect } = $props<{ onSelect: (view: string) => void }>();

  // The updates of the addons of the version chosen for launching (11 §8.8)
  let updates = $derived(($selectedVersion && $addonUpdates[$selectedVersion]?.count) || 0);
</script>

<div class="menubar">
  <div class="baritem" class:active={$currentView === "home"}>
    <Home
      size={40}
      onclick={() => {
        onSelect("home");
      }} />
  </div>
  <div class="baritem" class:active={$currentView === "runParams"}>
    <RunParams
      size={40}
      onclick={() => {
        onSelect("runParams");
      }} />
  </div>
  <div class="baritem" class:active={$currentView === "keybindings"}>
    <Keybindings
      size={40}
      onclick={() => {
        onSelect("keybindings");
      }} />
  </div>
  <div class="baritem" class:active={$currentView === "versions"}>
    <Versions
      size={54}
      onclick={() => {
        onSelect("versions");
      }} />
  </div>
  <div class="baritem" class:active={$currentView === "factionSettings"}>
    <FactionEditor
      size={40}
      onclick={() => {
        onSelect("factionSettings");
      }} />
  </div>
  <div class="baritem" class:active={$currentView === "addons" || $currentView === "addonAuthor"}>
    <Addons
      size={40}
      onclick={() => {
        onSelect("addons");
      }} />
    {#if updates > 0}
      <span class="badge">{updates}</span>
    {/if}
  </div>
  <div class="baritem" class:active={$currentView === "slots"}>
    <Slots
      size={40}
      onclick={() => {
        onSelect("slots");
      }} />
  </div>
  <div class="baritem" class:active={$currentView === "merge"}>
    <Merge
      size={40}
      onclick={() => {
        onSelect("merge");
      }} />
  </div>
  {#if $allowPackMod}
    <div class="baritem" class:active={$currentView === "pack"}>
      <Pack
        size={40}
        onclick={() => {
          onSelect("pack");
        }} />
    </div>
    <div class="baritem" class:active={$currentView === "unpack"}>
      <Unpack
        size={40}
        onclick={() => {
          onSelect("unpack");
        }} />
    </div>
    <div class="baritem" class:active={$currentView === "releases"}>
      <Releases
        size={40}
        onclick={() => {
          onSelect("releases");
        }} />
    </div>
    <div class="baritem" class:active={$currentView === "tokens"}>
      <Tokens
        size={40}
        onclick={() => {
          onSelect("tokens");
        }} />
    </div>
  {:else}
    <div></div>
    <div></div>
    <div></div>
    <div></div>
  {/if}
  <div class="baritem baritem__latest" class:active={$currentView === "settings"}>
    <Settings
      size={40}
      onclick={() => {
        onSelect("settings");
      }} />
  </div>
</div>

<style>
  .menubar {
    margin-top: 20px;
    display: flex;
    flex-direction: column;
    align-items: center;
    background-color: rgba(0, 0, 0, 0);
    justify-items: anchor-center;
    height: 100%;
  }

  .baritem {
    position: relative;
    display: flex;
    align-items: center;
    padding-left: 16px; /* отступ для места под кружок */
    height: 72px;
  }
  .baritem.active::before {
    content: "";
    position: absolute;
    left: 0;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background-color: white;
  }

  /* The number of addon updates on the item "Addons" */
  .badge {
    position: absolute;
    top: 10px;
    right: -8px;
    min-width: 18px;
    padding: 0 5px;
    font-size: 0.75em;
    line-height: 18px;
    text-align: center;
    color: white;
    border-radius: 9px;
    background-color: rgba(200, 150, 40, 0.95);
    pointer-events: none;
  }

  .baritem__latest {
    margin-top: auto;
    margin-bottom: 40px;
  }
</style>
