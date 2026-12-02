<script lang="ts">
  let { children, value = $bindable(""), name = $bindable(""), group = $bindable(""), disabled = $bindable(false) } = $props();
</script>

<label class="checkbox-label radio-variant" class:radio-disabled={disabled}>
  <input {disabled} type="radio" {name} {value} bind:group />
  {@render children?.()}
</label>

<style>
  .checkbox-label {
    -webkit-app-region: no-drag;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 6px;
    color: var(--c-text-2);
  }
  .checkbox-label:hover {
    cursor: pointer;
    color: var(--c-text);
  }
  .radio-variant input[type="radio"] {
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
    flex: none;
  }
  .radio-variant input[type="radio"]::after {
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
  .radio-variant input[type="radio"]:checked {
    border-color: var(--c-amber);
  }
  .radio-variant input[type="radio"]:checked::after {
    opacity: 1;
    transform: translate(-50%, -50%) scale(1);
  }
  .radio-disabled {
    opacity: 0.45;
  }
</style>
