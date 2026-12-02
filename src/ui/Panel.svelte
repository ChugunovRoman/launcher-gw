<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    title = undefined,
    tone = "default",
    pad = true,
    chamfer = true,
    actions = undefined,
    children,
    class: cls = "",
    id = undefined,
    style = "",
  }: {
    title?: string;
    tone?: "default" | "danger" | "flat";
    pad?: boolean;
    chamfer?: boolean;
    actions?: Snippet;
    children?: Snippet;
    class?: string;
    id?: string;
    style?: string;
  } = $props();
</script>

<section {id} {style} class="ui-panel {tone} {cls}" class:ui-chamfer={chamfer} class:plain={!chamfer} class:pad>
  {#if title || actions}
    <header>
      {#if title}<h3 class="ui-caption" class:danger={tone === "danger"}>{title}</h3>{/if}
      {#if actions}<div class="actions">{@render actions()}</div>{/if}
    </header>
  {/if}
  {@render children?.()}
</section>

<style>
  .ui-panel {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .ui-panel.pad {
    padding: 14px 16px;
  }
  .ui-panel.plain {
    background: var(--c-panel);
    border: 1px solid var(--c-line);
  }
  .ui-panel.danger {
    --_line: var(--c-red-line);
    --_fill: linear-gradient(180deg, rgba(70, 22, 17, 0.88), rgba(38, 18, 16, 0.9));
  }
  .ui-panel.flat {
    --_fill: rgba(17, 19, 20, 0.7);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
    min-height: 22px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
</style>
