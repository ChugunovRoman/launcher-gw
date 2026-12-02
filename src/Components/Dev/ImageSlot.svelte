<script lang="ts">
  // Image slot of the media / news editors: preview of a repo image (`path`, new local images are primed into the
  // image cache), "choose" / "remove", drag & drop of image files. Empty slot = a dashed drop zone.
  import { _ } from "svelte-i18n";
  import { ImagePlus, Trash2, LoaderCircle } from "lucide-svelte";
  import { Cover } from "../../ui";

  let {
    kind,
    path = null,
    src = null,
    square = false,
    label = undefined,
    multiple = false,
    busy = false,
    pending = false,
    onpick,
    onclear = undefined,
  }: {
    kind: "cover" | "banner" | "news" | "shot";
    path?: string | null;
    /** A ready image URL (a data: URL of the workshop card) instead of a repo `path`. */
    src?: string | null;
    /** 1:1 (an addon icon). */
    square?: boolean;
    label?: string;
    multiple?: boolean;
    busy?: boolean;
    /** The image is new (not published yet). */
    pending?: boolean;
    onpick: (files: File[]) => void;
    onclear?: () => void;
  } = $props();

  let input: HTMLInputElement | undefined = $state();
  let over = $state(false);

  function images(list: FileList | null | undefined): File[] {
    return Array.from(list ?? []).filter((f) => f.type.startsWith("image/"));
  }

  function changed(e: Event) {
    const el = e.currentTarget as HTMLInputElement;
    const files = images(el.files);
    el.value = "";
    if (files.length) onpick(multiple ? files : files.slice(0, 1));
  }

  function drop(e: DragEvent) {
    e.preventDefault();
    over = false;
    const files = images(e.dataTransfer?.files);
    if (files.length) onpick(multiple ? files : files.slice(0, 1));
  }
</script>

<div
  class="slot {kind}"
  class:over
  class:empty={!path && !src}
  class:square
  role="group"
  aria-label={label}
  ondragover={(e) => {
    e.preventDefault();
    over = true;
  }}
  ondragleave={() => (over = false)}
  ondrop={drop}>
  {#if path || src}
    <Cover {kind} {path} {src} class="img" />
    <div class="tools">
      {#if pending}<span class="new">{$_("ui.dev.ed.newImage")}</span>{/if}
      <span class="sp"></span>
      <button class="tb" title={$_("ui.dev.ed.replace")} onclick={() => input?.click()} disabled={busy}><ImagePlus size={14} /></button>
      {#if onclear}
        <button class="tb" title={$_("ui.dev.ed.removeImage")} onclick={onclear} disabled={busy}><Trash2 size={14} /></button>
      {/if}
    </div>
  {:else}
    <button class="pick" onclick={() => input?.click()} disabled={busy}>
      {#if busy}<span class="spin"><LoaderCircle size={20} /></span>{:else}<ImagePlus size={20} strokeWidth={1.5} />{/if}
      <span>{label ?? $_("ui.dev.ed.chooseImage")}</span>
      <small>{$_("ui.dev.ed.dropHint")}</small>
    </button>
  {/if}
  {#if busy && (path || src)}<div class="busy"><span class="spin"><LoaderCircle size={20} /></span></div>{/if}
  <input bind:this={input} type="file" accept="image/*" {multiple} hidden onchange={changed} />
</div>

<style>
  .slot {
    position: relative;
    min-width: 0;
    border: 1px solid var(--c-line);
    background: #0f1112;
  }
  .slot.cover {
    aspect-ratio: 3 / 4;
  }
  .slot.banner {
    aspect-ratio: 16 / 5;
  }
  .slot.news,
  .slot.shot {
    aspect-ratio: 16 / 9;
  }
  .slot.square {
    aspect-ratio: 1 / 1;
  }
  .slot.empty {
    border-style: dashed;
    border-color: var(--c-line-2);
  }
  .slot.over {
    border-color: var(--c-amber);
    background: var(--c-amber-bg);
  }
  .slot :global(.img) {
    position: absolute;
    inset: 0;
    aspect-ratio: auto;
  }
  .tools {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px;
    background: linear-gradient(180deg, rgba(0, 0, 0, 0.65), transparent);
  }
  .sp {
    flex: 1;
  }
  .tb {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    background: rgba(16, 18, 19, 0.85);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
    cursor: pointer;
  }
  .tb:hover:not(:disabled) {
    border-color: var(--c-amber);
    color: var(--c-amber-hi);
  }
  .new {
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    padding: 1px 5px;
    background: var(--c-amber);
    color: var(--c-text-inv);
  }
  .pick {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    padding: 6px;
    background: none;
    border: none;
    color: var(--c-text-2);
    font: inherit;
    font-size: var(--fs-sm);
    text-align: center;
    cursor: pointer;
  }
  .pick:hover:not(:disabled) {
    color: var(--c-amber-hi);
  }
  .pick small {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .busy {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.45);
    color: var(--c-text);
  }
  .spin {
    display: inline-flex;
    animation: slot-spin 1s linear infinite;
  }
  @keyframes slot-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
