<script lang="ts">
  import { _ } from "svelte-i18n";
  import Wrap from "./wrap.svelte";

  export let color = "#FFF";
  export let size = 16;
  export let onclick = () => {};
</script>

<!-- Palette: the "Appearance" screen (slots with a choice of provider). -->
<Wrap {onclick} {size}>
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg">
    <title>{$_("app.menu.slots")}</title>
    <path
      d="M12 3C7.03 3 3 7.03 3 12C3 16.97 7.03 21 12 21C12.83 21 13.5 20.33 13.5 19.5C13.5 19.11 13.35 18.76 13.11 18.49C12.88 18.23 12.73 17.88 12.73 17.5C12.73 16.67 13.4 16 14.23 16H16C18.76 16 21 13.76 21 11C21 6.58 16.97 3 12 3Z"
      stroke={color}
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round" />
    <circle cx="7.5" cy="11.5" r="1.4" fill={color} />
    <circle cx="10.5" cy="7.5" r="1.4" fill={color} />
    <circle cx="15" cy="7.5" r="1.4" fill={color} />
    <circle cx="17.5" cy="11" r="1.4" fill={color} />
  </svg>
</Wrap>
