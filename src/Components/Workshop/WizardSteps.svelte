<script lang="ts">
  // Step indicator of the "New addon" wizard (frames 00–03): 0 environment, 1 addon, 2 creation, 3 done.
  import { _ } from "svelte-i18n";
  import { Check } from "lucide-svelte";

  let { step, envWarn = false }: { step: number; envWarn?: boolean } = $props();
  const STEPS = ["env", "addon", "create", "done"];
</script>

<ol class="wiz" aria-label={$_("ui.workshop.wizard.aria")}>
  {#each STEPS as s, i (s)}
    <li class="wst" class:cur={i === step} class:done={i < step} class:warn={i < step && i === 0 && envWarn} aria-current={i === step ? "step" : undefined}>
      <span class="n">
        {#if i < step}<Check size={13} strokeWidth={2} />{:else}{i}{/if}
      </span>
      <span class="t">
        <b>{$_(`ui.workshop.wizard.${s}`)}</b>
        <span>{$_(`ui.workshop.wizard.${s}Hint`)}</span>
      </span>
    </li>
  {/each}
</ol>

<style>
  ol {
    margin: 0;
    padding: 0;
    list-style: none;
  }
</style>