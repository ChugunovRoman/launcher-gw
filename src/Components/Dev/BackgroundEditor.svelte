<script module lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { get } from "svelte/store";
  import { prepareImage, type PreparedImage } from "../../lib/imageCompress";
  import { launcherBgUrl } from "../../store/ui";

  // Preserve drafts and publication results when switching to Tokens.
  let draft = $state.raw<PreparedImage | null>(null);
  let busy = $state(false);
  let error = $state("");
  let results = $state<[string, string][]>([]);

  function discard() {
    if (draft) URL.revokeObjectURL(draft.previewUrl);
    draft = null;
    results = [];
    error = "";
  }

  async function prepare(file?: File) {
    if (busy) return;
    busy = true;
    discard();
    try {
      const source = file ?? await (await fetch(get(launcherBgUrl))).blob();
      const image = await prepareImage(source, "background");
      if (image.ext !== "webp" || image.bytes.length > 1024 * 1024) {
        URL.revokeObjectURL(image.previewUrl);
        throw new Error();
      }
      draft = image;
    } catch {
      error = "invalid";
    } finally {
      busy = false;
    }
  }

  async function publish() {
    if (!draft || busy) return;
    busy = true;
    error = "";
    try {
      results = await invoke<[string, string][]>("publish_launcher_bg", { bytes: Array.from(draft.bytes) });
      if (results.length === 2 && results.every(([, status]) => status === "ok")) {
        const old = get(launcherBgUrl);
        launcherBgUrl.set(draft.previewUrl);
        draft = null;
        if (old.startsWith("blob:")) URL.revokeObjectURL(old);
      }
    } catch {
      error = "failed";
    } finally {
      busy = false;
    }
  }
</script>

<script lang="ts">
  import { _ } from "svelte-i18n";
  import { UiButton } from "../../ui";
  import { Upload, ImagePlus } from "lucide-svelte";
  let picker: HTMLInputElement;
</script>

<section>
  <h2>{$_("ui.dev.tab.background")}</h2>
  <p>{$_("ui.dev.bg.hint")}</p>
  <div class="actions">
    <input hidden type="file" accept="image/jpeg,image/png,image/webp" bind:this={picker}
      onchange={() => {
        const file = picker.files?.[0];
        if (file) void prepare(file);
        picker.value = "";
      }} />
    <UiButton icon={ImagePlus} disabled={busy} onclick={() => picker.click()}>{$_("ui.dev.bg.choose")}</UiButton>
    {#if draft}
      <UiButton variant="ghost" disabled={busy} onclick={discard}>{$_("ui.dev.bg.discard")}</UiButton>
    {:else if $launcherBgUrl}
      <UiButton variant="ghost" disabled={busy} onclick={() => prepare()}>{$_("ui.dev.bg.convert")}</UiButton>
    {/if}
    <UiButton variant="primary" icon={Upload} loading={busy} disabled={!draft || busy} onclick={publish}>
      {$_(draft && results.length ? "ui.dev.bg.retry" : "ui.dev.bg.publish")}
    </UiButton>
  </div>
  <div aria-live="polite">
    {#if error}<p class="bad">{$_("ui.dev.bg." + error)}</p>{/if}
    {#each results as [id, status]}
      <p class:bad={status !== "ok"} class:success={status === "ok"}>
        {id === "github" ? "GitHub" : "GitLab"} · {$_("ui.dev.bg." + status)}
      </p>
    {/each}
  </div>
  {#if draft || $launcherBgUrl}
    <p>{$_(draft ? "ui.dev.bg.preview" : "ui.dev.bg.current")}
      {#if draft} · WebP · {draft.width} × {draft.height} · {Math.ceil(draft.bytes.length / 1024)} KiB{/if}
    </p>
    <img src={draft?.previewUrl || $launcherBgUrl} alt={$_("ui.dev.tab.background")} />
  {/if}
</section>

<style>
  section { padding: 20px 24px; }
  h2 { margin: 0; }
  p { font-size: 13px; line-height: 1.5; opacity: .85; }
  .actions { display: flex; flex-wrap: wrap; gap: 10px; }
  img { display: block; width: 100%; max-height: 52vh; object-fit: contain; background: #0005; }
  .bad { color: #ff8877; }
  .success { color: #79d48a; }
</style>
