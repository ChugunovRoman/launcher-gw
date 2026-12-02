<script lang="ts">
  import type { HTMLAttributes } from "svelte/elements";
  interface Props extends HTMLAttributes<HTMLInputElement> {
    checked: boolean;
  }

  let { children, checked = $bindable(false), ...rest }: Props = $props();
</script>

<label class="checkbox-label">
  <div class="opt check">
    <div class="checkbox-label">
      <input type="checkbox" bind:checked {...rest} />
    </div>
    <span>
      {@render children?.()}
    </span>
  </div>
</label>

<style>
  .opt {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 10px;
  }
  .opt > span {
    color: var(--c-text-2);
    font-size: var(--fs-md);
  }
  .checkbox-label {
    -webkit-app-region: no-drag;
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .checkbox-label:hover {
    cursor: pointer;
  }
  .checkbox-label input[type="checkbox"] {
    -webkit-app-region: no-drag;
    appearance: none;
    width: 16px;
    height: 16px;
    margin: 0;
    border: 1px solid var(--c-line-2);
    background: #0f1112;
    outline: none;
    cursor: pointer;
    position: relative;
    transition: background var(--t-fast), border-color var(--t-fast);
  }
  .checkbox-label input[type="checkbox"]::after {
    content: "";
    position: absolute;
    left: 4px;
    top: 1px;
    width: 5px;
    height: 9px;
    border: solid var(--c-text-inv);
    border-width: 0 2px 2px 0;
    transform: rotate(45deg);
    opacity: 0;
  }
  .checkbox-label input[type="checkbox"]:checked {
    background: var(--c-amber);
    border-color: var(--c-amber);
  }
  .checkbox-label input[type="checkbox"]:checked::after {
    opacity: 1;
  }
  .checkbox-label input[type="checkbox"]:hover {
    border-color: var(--c-text-3);
  }
  .checkbox-label input[type="checkbox"]:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
