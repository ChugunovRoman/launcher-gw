<script lang="ts">
  let {
    children,
    isDisabled = $bindable(false),
    isRed = $bindable(false),
    isYellow = $bindable(false),
    onclick,
    style = "",
    size = $bindable<"slim" | "normal">("normal"),
  } = $props();

  const sizes: any = {
    slim: "padding: 6px 20px;",
    normal: "padding: 10px 40px;",
  };
</script>

<button
  type="button"
  disabled={isDisabled}
  class="btn"
  class:btn_inactive={isDisabled}
  class:btn_red={isRed}
  class:btn_yellow={isYellow}
  style="{style} {sizes[size]}"
  {onclick}>
  {@render children?.()}
</button>

<style>
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    color: var(--c-text);
    background: var(--c-panel-2);
    border: 1px solid var(--c-line-2);
    font-family: var(--f-body);
    font-size: var(--fs-md);
    line-height: 1.2;
    white-space: nowrap;
    transition: background var(--t-fast), border-color var(--t-fast);
    clip-path: polygon(5px 0, 100% 0, 100% calc(100% - 5px), calc(100% - 5px) 100%, 0 100%, 0 5px);
    -webkit-app-region: no-drag;
    user-select: none;
  }
  .btn:hover {
    cursor: pointer;
    background: var(--c-panel-3);
    border-color: var(--c-text-3);
  }
  .btn_inactive {
    cursor: default;
    opacity: 0.45;
  }
  .btn_inactive:hover {
    background: var(--c-panel-2);
    border-color: var(--c-line-2);
    cursor: default;
  }
  .btn_red {
    background: rgba(40, 14, 11, 0.6);
    border-color: var(--c-red-line);
    color: #f3d6d1;
  }
  .btn_red:hover {
    background: rgba(90, 24, 18, 0.7);
    border-color: var(--c-red-hi);
  }
  .btn_yellow {
    background: linear-gradient(180deg, var(--c-amber-hi), var(--c-amber) 55%, var(--c-amber-lo));
    border-color: var(--c-amber-hi);
    color: var(--c-text-inv);
    font-weight: 600;
  }
  .btn_yellow:hover {
    background: linear-gradient(180deg, #f2b043, var(--c-amber-hi) 55%, var(--c-amber));
  }
</style>
