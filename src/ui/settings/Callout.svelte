<script lang="ts">
  import type { Snippet } from "svelte";
  import Alert from "../Alert.svelte";
  import UiButton from "../Button.svelte";

  // Page / section level warning (info / warn / error / ok): bar on the left, optional action and close.
  let {
    tone = "info",
    title = undefined,
    text = undefined,
    action = undefined,
    onclose = undefined,
    actions: moreActions = undefined,
    children = undefined,
  }: {
    tone?: "info" | "warn" | "error" | "ok";
    title?: string;
    text?: string;
    action?: { label: string; onclick: () => void; disabled?: boolean; loading?: boolean };
    onclose?: () => void;
    actions?: Snippet;
    children?: Snippet;
  } = $props();
</script>

<div class="co">
  {#if action || moreActions}
    <Alert {tone} {title} {text} {onclose}>
      {@render children?.()}
      {#snippet actions()}
        {#if action}
          <UiButton
            size="sm"
            variant={tone === "error" ? "outline-danger" : "secondary"}
            disabled={action.disabled}
            loading={action.loading}
            onclick={action.onclick}>{action.label}</UiButton>
        {/if}
        {@render moreActions?.()}
      {/snippet}
    </Alert>
  {:else}
    <Alert {tone} {title} {text} {onclose}>
      {@render children?.()}
    </Alert>
  {/if}
</div>

<style>
  .co {
    min-width: 0;
  }
  .co :global(.ui-alert .tx span) {
    overflow-wrap: anywhere;
  }
</style>
