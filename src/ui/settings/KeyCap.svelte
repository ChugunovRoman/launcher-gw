<script lang="ts">
  import { _ } from "svelte-i18n";
  import { keyLabel } from "./keys";

  // A key in the binds table. States: empty, set, waiting for input (dashed), conflict (red), shared (yellow: the
  // key also drives other actions — allowed by the engine, shown for information), read-only.
  let {
    value,
    state = "set",
    title = undefined,
    onclick = undefined,
  }: {
    /** engine key name (kA, mouse1, ---) */
    value: string;
    state?: "empty" | "set" | "waiting" | "conflict" | "shared" | "readonly";
    title?: string;
    onclick?: () => void;
  } = $props();

  let text = $derived(state === "waiting" ? $_("ui.service.kb.pressKey") : keyLabel(value));
</script>

<button class="kc {state}" type="button" {title} disabled={state === "readonly"} onclick={() => onclick?.()}>
  {text}
</button>

<style>
  .kc {
    min-width: 34px;
    max-width: 100%;
    height: 24px;
    padding: 0 8px;
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    color: var(--c-text);
    background: #0f1112;
    border: 1px solid var(--c-line-2);
    cursor: pointer;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .kc:hover:not(:disabled) {
    border-color: var(--c-text-3);
  }
  .empty {
    color: var(--c-text-3);
    border-color: var(--c-line);
  }
  .waiting {
    border-style: dashed;
    border-color: var(--c-amber);
    color: var(--c-amber-hi);
    background: var(--c-amber-bg);
    font-family: var(--f-body);
    animation: kc-blink 1s ease-in-out infinite;
  }
  .conflict {
    border-color: var(--c-red);
    color: var(--c-red-hi);
    background: var(--c-red-bg);
  }
  .shared {
    border-color: rgba(224, 179, 65, 0.7);
    color: var(--c-yellow);
    background: rgba(224, 179, 65, 0.1);
  }
  .readonly {
    cursor: default;
    color: var(--c-text-2);
    border-color: var(--c-line);
  }
  @keyframes kc-blink {
    50% {
      opacity: 0.55;
    }
  }
</style>
