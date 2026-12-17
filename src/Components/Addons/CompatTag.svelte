<script lang="ts">
  // The compatibility label of 11 §6: green — loads, grey — the engine decides at the start (or the release of the
  // install is not known), red — does not load, amber — not installed here from the catalog: made for another release
  // of the game or none named (`[addon] game`, plans/addon_game_compat/plan.md). `games` — the releases of the
  // version: named in the hint, and on the label of another release.
  import { _ } from "svelte-i18n";
  import { Badge } from "../../ui";
  import { isBadCompat, isBlockedCompat, isUnknownCompat, type CardCompat } from "../../lib/addons";

  let { compat, games = "" }: { compat: CardCompat | null | undefined; games?: string | null } = $props();

  let tone = $derived<"green" | "red" | "amber" | "neutral">(
    compat === "compatible" ? "green" : isBadCompat(compat) ? "red" : isBlockedCompat(compat) ? "amber" : isUnknownCompat(compat) ? "neutral" : "neutral",
  );
  let title = $derived(
    compat ? [$_(`app.addons.compatHint.${compat}`), games ? $_("app.addons.card.games", { values: { games } }) : ""].filter((s) => s).join("\n") : "",
  );
</script>

{#if compat}
  <Badge {tone} {title}>{$_(`app.addons.compat.${compat}`)}{#if compat === "otherGame" && games}&nbsp;· {games}{/if}</Badge>
{/if}
