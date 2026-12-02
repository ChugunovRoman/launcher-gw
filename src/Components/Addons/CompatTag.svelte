<script lang="ts">
  // The compatibility label of 11 §6: green — loads, grey — the engine decides at the start, red — does not load.
  import { _ } from "svelte-i18n";
  import { Badge } from "../../ui";
  import { isBadCompat, isUnknownCompat, type CardCompat } from "../../lib/addons";

  let { compat }: { compat: CardCompat | null | undefined } = $props();

  let tone = $derived<"green" | "red" | "neutral">(compat === "compatible" ? "green" : isBadCompat(compat) ? "red" : isUnknownCompat(compat) ? "neutral" : "neutral");
</script>

{#if compat}
  <Badge {tone} title={$_(`app.addons.compatHint.${compat}`)}>{$_(`app.addons.compat.${compat}`)}</Badge>
{/if}