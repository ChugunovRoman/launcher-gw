<script lang="ts">
  export let isButton = true;
  export let size = 16;
  export let onclick = () => {};
</script>

{#if isButton}
  <button type="button" class="btn" style:width={size + "px"} style:height={size + "px"} {onclick}>
    <slot />
  </button>
{:else}
  <span><slot /></span>
{/if}

<style>
  .btn {
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    display: flex;
    align-items: center;
    justify-content: center;
    transition: filter 0.15s ease;
  }

  .btn:hover {
    filter: drop-shadow(0 0 10px rgba(61, 93, 236, 0.993));
    cursor: pointer;
  }
</style>
