<script lang="ts">
  import { _ } from "svelte-i18n";
  import Wrap from "./wrap.svelte";

  export let color = "#FFF";
  export let size = 16;
  export let onclick = () => {};
</script>

<!-- Puzzle piece: the "Addons" screen (the catalog and the installed addons). -->
<Wrap {onclick} {size}>
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg">
    <title>{$_("app.menu.addons")}</title>
    <path
      d="M10 3.5C10 2.67 10.67 2 11.5 2C12.33 2 13 2.67 13 3.5V5H17C17.55 5 18 5.45 18 6V10H19.5C20.33 10 21 10.67 21 11.5C21 12.33 20.33 13 19.5 13H18V18C18 18.55 17.55 19 17 19H13V17.5C13 16.67 12.33 16 11.5 16C10.67 16 10 16.67 10 17.5V19H5C4.45 19 4 18.55 4 18V13H5.5C6.33 13 7 12.33 7 11.5C7 10.67 6.33 10 5.5 10H4V6C4 5.45 4.45 5 5 5H10V3.5Z"
      stroke={color}
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round" />
  </svg>
</Wrap>
