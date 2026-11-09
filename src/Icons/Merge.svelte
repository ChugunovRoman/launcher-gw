<script lang="ts">
  import { _ } from "svelte-i18n";
  import Wrap from "./wrap.svelte";

  export let color = "#FFF";
  export let size = 16;
  export let onclick = () => {};
</script>

<!-- Two branches into one: the "Addon conflicts" screen (the report of the merge of the addons). -->
<Wrap {onclick} {size}>
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg">
    <title>{$_("app.menu.merge")}</title>
    <circle cx="6" cy="5" r="2.2" stroke={color} stroke-width="1.8" />
    <circle cx="18" cy="5" r="2.2" stroke={color} stroke-width="1.8" />
    <circle cx="12" cy="19" r="2.2" stroke={color} stroke-width="1.8" />
    <path d="M6 7.2V9C6 11.5 12 12 12 14.5V16.8" stroke={color} stroke-width="1.8" stroke-linecap="round" />
    <path d="M18 7.2V9C18 11.5 12 12 12 14.5" stroke={color} stroke-width="1.8" stroke-linecap="round" />
  </svg>
</Wrap>
