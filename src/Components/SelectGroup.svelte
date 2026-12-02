<script lang="ts">
  import { Trash2 } from "lucide-svelte";

  let { options = [] as Option[], value = $bindable(), name = "radio-group", ondelete = () => {}, onchange = (_v: string) => {}, excludeDeleteFor = [] } = $props();
</script>

<div class="select-group">
  {#each options as option}
    <div class="item">
      <label class="item-label">
        <div class="radio-wrapper">
          <input type="radio" {name} value={option.value} bind:group={value} onchange={() => onchange(option.value)} />
        </div>
        <span class="label-text">{option.label}</span>
      </label>
      {#if !excludeDeleteFor.includes(option.value)}
        <div class="icon">
          <Trash2 size={22} onclick={() => ondelete(option)} />
        </div>
      {/if}
    </div>
  {/each}
</div>

<style>
  .select-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 6px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .item:hover {
    background: var(--c-hover);
  }
  .icon {
    margin-left: auto;
    color: var(--c-text-3);
    display: inline-flex;
  }
  .icon:hover {
    cursor: pointer;
    color: var(--c-red-hi);
  }
  .item-label {
    -webkit-app-region: no-drag;
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    padding: 6px 0;
  }
  .radio-wrapper input[type="radio"] {
    -webkit-app-region: no-drag;
    appearance: none;
    width: 16px;
    height: 16px;
    margin: 0;
    border: 1px solid var(--c-line-2);
    border-radius: 50%;
    background: #0f1112;
    outline: none;
    cursor: pointer;
    position: relative;
    display: block;
  }
  .radio-wrapper input[type="radio"]::after {
    content: "";
    position: absolute;
    top: 50%;
    left: 50%;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--c-amber-hi);
    opacity: 0;
    transform: translate(-50%, -50%) scale(0.6);
    transition: opacity var(--t-fast), transform var(--t-fast);
  }
  .radio-wrapper input[type="radio"]:checked {
    border-color: var(--c-amber);
  }
  .radio-wrapper input[type="radio"]:checked::after {
    opacity: 1;
    transform: translate(-50%, -50%) scale(1);
  }
  .label-text {
    color: var(--c-text);
    font-size: var(--fs-md);
    user-select: none;
  }
</style>
