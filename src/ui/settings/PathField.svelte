<script lang="ts">
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { FolderOpen } from "lucide-svelte";
  import UiButton from "../Button.svelte";

  // Path + "Browse…". The browse logic stays with the caller (onBrowse). Warnings under the field:
  // spaces / Cyrillic (front-end check) and Temp / WinRAR temp (backend check_install_path).
  let {
    value,
    placeholder = undefined,
    onBrowse,
    disabled = false,
    checks = true,
  }: {
    value: string;
    placeholder?: string;
    onBrowse: () => void | Promise<unknown>;
    disabled?: boolean;
    checks?: boolean;
  } = $props();

  let busy = $state(false);
  let codes = $state<string[]>([]);
  let badChars = $derived(!!value && /[\s\u0400-\u04FF]/.test(value));

  // Temp / rar$ detection is the same backend command the download dialog uses.
  let seq = 0;
  $effect(() => {
    const path = value;
    const mine = ++seq;
    if (!checks || !path) {
      codes = [];
      return;
    }
    invoke<string[]>("check_install_path", { path })
      .then((c) => {
        if (mine === seq) codes = Array.isArray(c) ? c : [];
      })
      .catch((e) => console.error("check_install_path failed:", e));
  });

  async function browse() {
    if (busy) return;
    busy = true;
    try {
      await onBrowse();
    } finally {
      busy = false;
    }
  }
</script>

<div class="pf">
  <div class="row">
    <input class="ui-input ui-mono path" type="text" readonly {value} {placeholder} title={value} />
    <UiButton size="md" icon={FolderOpen} loading={busy} {disabled} onclick={browse}>{$_("app.releases.browse")}</UiButton>
  </div>
  {#if checks}
    {#if codes.includes("temp_dir")}<p class="warn">{$_("app.dlg.tempPathWarning")}</p>{/if}
    {#if codes.includes("rar_temp")}<p class="warn">{$_("app.dlg.rarTempWarning")}</p>{/if}
    {#if badChars}<p class="warn">{$_("app.input.checks.badPath")}</p>{/if}
  {/if}
</div>

<style>
  .pf {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
    min-width: 0;
  }
  .row {
    display: flex;
    gap: 8px;
    min-width: 0;
  }
  .path {
    flex: 1;
    min-width: 0;
  }
  .warn {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--c-yellow);
    line-height: 1.35;
  }
</style>
