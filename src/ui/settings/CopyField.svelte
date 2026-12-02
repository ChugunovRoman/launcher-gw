<script lang="ts">
  import { _ } from "svelte-i18n";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import { Copy, Check } from "lucide-svelte";
  import UiButton from "../Button.svelte";

  // Read-only value + "Copy" with a short confirmation.
  let { value }: { value: string } = $props();

  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function copy() {
    try {
      await writeText(value);
    } catch (e) {
      console.error("copy failed:", e);
      return;
    }
    copied = true;
    clearTimeout(timer);
    timer = setTimeout(() => (copied = false), 1500);
  }
</script>

<div class="cf">
  <input class="ui-input ui-mono val" type="text" readonly {value} />
  <UiButton size="md" icon={copied ? Check : Copy} disabled={!value} onclick={copy}>
    {copied ? $_("app.copy.1") : $_("app.copy.2")}
  </UiButton>
</div>

<style>
  .cf {
    display: flex;
    gap: 8px;
    width: 100%;
    min-width: 0;
  }
  .val {
    flex: 1;
    min-width: 0;
  }
</style>
