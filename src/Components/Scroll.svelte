<script lang="ts">
  let { children, value, style = "" } = $props();
</script>

<div class="scroll" style="height: calc(100vh - {value}px); {style}">
  {@render children?.()}
</div>

<style>
  .scroll {
    overflow-y: auto;
    -webkit-app-region: no-drag;
    padding-right: 12px;
  }
</style>
