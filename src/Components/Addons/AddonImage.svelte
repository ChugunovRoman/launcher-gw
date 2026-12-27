<script lang="ts">
  // An image of the catalog (an icon, a screenshot): `path` is a path inside `catalog/` of the addon, loaded only
  // through the backend (addons_get_media, decision 59/4) — never a direct load of a third-party address. A
  // placeholder (the first letter of `placeholder`, else empty) until it is there or when it is not available.
  import { addonMedia, mediaRefresh } from "../../lib/addons";

  let {
    id,
    rev = null,
    path,
    alt = "",
    placeholder = "",
    style = "",
    versionName = "",
    source = "",
  }: {
    id: string;
    /** `rev` of the addon's `catalog/` (the images of another rev are other images); null — not known. */
    rev?: string | null;
    /** null — the addon has no image: the placeholder. */
    path: string | null | undefined;
    alt?: string;
    /** The text whose first letter the placeholder shows. */
    placeholder?: string;
    /** The size and the shape: applied to the image and to the placeholder alike. */
    style?: string;
    versionName?: string;
    /** The catalog of the addon (K10); "" — the source of the installed addon, else the first that lists it. */
    source?: string;
  } = $props();

  let url = $state<string | null>(null);

  $effect(() => {
    const [addon, commit, file, version, from] = [id, rev, path, versionName, source];
    url = null;
    if (!addon || !file) return;
    void $mediaRefresh;
    const abort = new AbortController();
    addonMedia(addon, commit, file, version || undefined, from || undefined, abort.signal).then((u) => {
      if (!abort.signal.aborted) url = u;
    });
    return () => abort.abort();
  });
</script>

{#if url}
  <img class="image" src={url} {alt} {style} />
{:else}
  <div class="placeholder" {style} aria-hidden="true">{placeholder.slice(0, 1)}</div>
{/if}

<style>
  .image {
    display: block;
    object-fit: cover;
  }
  .placeholder {
    display: flex;
    align-items: center;
    justify-content: center;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: 1.4em;
    text-transform: uppercase;
    color: var(--c-amber-hi);
    background: linear-gradient(180deg, var(--c-panel-3), var(--c-panel-2));
    border: 1px solid var(--c-line-2);
  }
</style>