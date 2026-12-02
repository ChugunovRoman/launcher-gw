<script lang="ts">
  // "Version look" of a version the player added himself (not from the catalog): cover, banner, screenshots, tagline
  // and description in one language. Kept only on this PC (lib/media.ts `localMedia`, backend local_media.rs).
  // Route params: { name }. Images are scaled and encoded in the WebView (lib/imageCompress) like in the dev editor.
  import { _ } from "svelte-i18n";
  import { untrack } from "svelte";
  import { ChevronLeft, ChevronRight, X, Save, Trash2, Image as ImageIcon } from "lucide-svelte";
  import { PageHeader, UiButton, Alert, Badge, EmptyState } from "../ui";
  import ImageSlot from "../Components/Dev/ImageSlot.svelte";
  import { bytesToBase64 } from "../Components/Dev/mediaPublish.svelte";
  import { routeParams, goBack, backTarget, navigate, openSection } from "../store/menu";
  import { localVersions } from "../store/main";
  import { mainVersion } from "../store/upload";
  import { localMedia, localMediaReady, saveLocalMedia, primeIndexImage, forgetIndexImage, type VersionMedia } from "../lib/media";
  import { prepareImage, type ImageKind, type PreparedImage } from "../lib/imageCompress";
  import { canEditLocalMedia } from "../lib/versionActions";
  import { errorText } from "../lib/errorCodes";

  type Draft = { cover: string | null; banner: string | null; screenshots: string[]; description: string; tagline: string };

  const NEW_PREFIX = "local/_new/";
  const TAGLINE_MAX = 200;
  /** Same limit as the backend (local_media.rs MAX_SCREENSHOTS). */
  const SHOTS_MAX = 40;

  let name = $derived<string>($routeParams.name ?? "");
  let version = $derived($localVersions.get(name) ?? [...$localVersions.values()].find((v) => v.name === name));
  let editable = $derived(canEditLocalMedia(version, $mainVersion));

  function toDraft(m: VersionMedia | undefined): Draft {
    return {
      cover: m?.cover ?? null,
      banner: m?.banner ?? null,
      screenshots: [...(m?.screenshots ?? [])],
      description: m?.description ?? "",
      tagline: m?.tagline ?? "",
    };
  }
  const key = (d: Draft) => JSON.stringify({ ...d, description: d.description.trim(), tagline: d.tagline.trim() });

  let draft = $state<Draft>(toDraft(undefined));
  let base = $state(key(toDraft(undefined)));
  let seededFor = "";
  /** New images, not saved yet: path -> prepared bytes. */
  let pending = $state.raw<Map<string, PreparedImage>>(new Map());
  let busySlot = $state<string | null>(null);
  let saving = $state(false);
  let error = $state("");

  let dirty = $derived(key(draft) !== base);
  let empty = $derived(!draft.cover && !draft.banner && !draft.screenshots.length && !draft.description.trim() && !draft.tagline.trim());

  /** Forgets the new images (their previews are object URLs held by the image cache). */
  function dropPending() {
    for (const [path, img] of pending) {
      forgetIndexImage(path);
      URL.revokeObjectURL(img.previewUrl);
    }
    pending = new Map();
  }
  $effect(() => () => untrack(dropPending));

  // The saved media of the version fills the form once it is read from disk (the form is shown only then, so a save
  // never drops images the player has not seen); again when it changes, unless the player already edits.
  $effect(() => {
    if (!$localMediaReady) return;
    const saved = $localMedia.get(name);
    const n = name;
    untrack(() => {
      if (seededFor === n && dirty) return;
      seededFor = n;
      draft = toDraft(saved);
      base = key(draft);
      dropPending();
    });
  });

  async function pick(kind: ImageKind, slot: string, files: File[], apply: (paths: string[]) => void) {
    busySlot = slot;
    error = "";
    const paths: string[] = [];
    try {
      for (const f of files) {
        const img = await prepareImage(f, kind);
        const path = `${NEW_PREFIX}${img.hash8}.${img.ext}`;
        primeIndexImage(path, img.previewUrl);
        pending = new Map(pending).set(path, img);
        paths.push(path);
      }
    } catch (e) {
      error = $_("ui.versions.media.imageFailed", { values: { error: errorText(e) } });
    } finally {
      busySlot = null;
    }
    if (paths.length) apply(paths);
  }

  function move(i: number, d: number) {
    const s = draft.screenshots;
    const j = i + d;
    if (j < 0 || j >= s.length) return;
    [s[i], s[j]] = [s[j], s[i]];
  }

  function clearAll() {
    draft = toDraft(undefined);
  }

  /** To the page of the version: "back" when the editor was opened from it, else straight there. */
  function back() {
    if ($backTarget?.view === "version" && $backTarget.params.name === name) goBack();
    else openSection("version", { name });
  }

  async function save() {
    if (saving) return;
    saving = true;
    error = "";
    try {
      const used = new Set([draft.cover, draft.banner, ...draft.screenshots].filter((p): p is string => !!p));
      const images = [...pending].filter(([p]) => used.has(p)).map(([path, img]) => ({ path, data: bytesToBase64(img.bytes) }));
      const saved = await saveLocalMedia(
        name,
        {
          cover: draft.cover,
          banner: draft.banner,
          screenshots: [...draft.screenshots],
          description: draft.description.trim() || null,
          tagline: draft.tagline.trim() || null,
        },
        images,
      );
      draft = toDraft(saved ?? undefined);
      base = key(draft);
      dropPending();
      back();
    } catch (e) {
      error = $_("ui.versions.media.saveFailed", { values: { error: errorText(e) } });
    } finally {
      saving = false;
    }
  }
</script>

<div class="page">
  <PageHeader
    back
    crumbs={[
      { label: $_("ui.versions.title"), onclick: () => openSection("versions") },
      { label: name, onclick: () => navigate("version", { name }) },
      { label: $_("ui.versions.media.title") },
    ]}
    title={$_("ui.versions.media.title")}
    subtitle={$_("ui.versions.media.subtitle")}>
    {#snippet actions()}
      {#if editable}
        {#if dirty}<Badge tone="amber">{$_("ui.versions.media.unsaved")}</Badge>{/if}
        <UiButton variant="ghost" icon={Trash2} disabled={empty || saving} onclick={clearAll}>{$_("ui.versions.media.clearAll")}</UiButton>
        <UiButton variant="ghost" onclick={back} disabled={saving}>{$_("app.dlg.cancel")}</UiButton>
        <UiButton variant="primary" icon={Save} disabled={!dirty || !!busySlot} loading={saving} onclick={save}>{$_("ui.versions.media.save")}</UiButton>
      {/if}
    {/snippet}
  </PageHeader>

  {#if !version || !editable}
    <EmptyState icon={ImageIcon} title={$_("ui.versions.media.notEditableTitle")} text={$_("ui.versions.media.notEditable")} />
  {:else if !$localMediaReady}
    <p class="hint">{$_("ui.common.loading")}</p>
  {:else}
    {#if error}<Alert tone="error" compact text={error} onclose={() => (error = "")} />{/if}

    <div class="top">
      <div class="col">
        <span class="lbl">{$_("ui.versions.media.cover")}</span>
        <ImageSlot
          kind="cover"
          path={draft.cover}
          busy={busySlot === "cover"}
          onpick={(f) => pick("cover", "cover", f, (p) => (draft.cover = p[0]))}
          onclear={() => (draft.cover = null)} />
        <span class="hint">{$_("ui.versions.media.coverHint")}</span>
      </div>
      <div class="side">
        <div class="col">
          <span class="lbl">{$_("ui.versions.media.banner")}</span>
          <ImageSlot
            kind="banner"
            path={draft.banner}
            busy={busySlot === "banner"}
            onpick={(f) => pick("banner", "banner", f, (p) => (draft.banner = p[0]))}
            onclear={() => (draft.banner = null)} />
          <span class="hint">{$_("ui.versions.media.bannerHint")}</span>
        </div>
        <label class="col">
          <span class="lbl">{$_("ui.versions.media.tagline")}</span>
          <input class="ui-input" type="text" maxlength={TAGLINE_MAX} bind:value={draft.tagline} placeholder={$_("ui.versions.media.taglinePh")} />
        </label>
      </div>
    </div>

    <div class="col">
      <div class="shead">
        <span class="lbl">{$_("ui.versions.media.screenshots")} · {draft.screenshots.length}</span>
        <span class="hint">{$_("ui.versions.media.shotsHint")}</span>
      </div>
      <div class="grid">
        {#each draft.screenshots as s, i (s + i)}
          <div class="shot">
            <ImageSlot kind="shot" path={s} busy={busySlot === `shot${i}`} onpick={(f) => pick("screenshot", `shot${i}`, f, (p) => (draft.screenshots[i] = p[0]))} />
            <div class="sbar">
              <span class="num">{i + 1}</span>
              <button class="sb" title={$_("ui.versions.media.moveLeft")} disabled={i === 0} onclick={() => move(i, -1)}><ChevronLeft size={14} /></button>
              <button class="sb" title={$_("ui.versions.media.moveRight")} disabled={i === draft.screenshots.length - 1} onclick={() => move(i, 1)}>
                <ChevronRight size={14} />
              </button>
              <span class="sp"></span>
              <button class="sb del" title={$_("ui.versions.media.removeShot")} onclick={() => draft.screenshots.splice(i, 1)}><X size={14} /></button>
            </div>
          </div>
        {/each}
        {#if draft.screenshots.length < SHOTS_MAX}
          <div class="shot">
            <ImageSlot
              kind="shot"
              multiple
              label={$_("ui.versions.media.addShots")}
              busy={busySlot === "shots"}
              onpick={(f) => pick("screenshot", "shots", f.slice(0, SHOTS_MAX - draft.screenshots.length), (p) => draft.screenshots.push(...p))} />
          </div>
        {/if}
      </div>
    </div>

    <label class="col">
      <span class="lbl">{$_("ui.versions.media.description")}</span>
      <textarea class="ui-input desc" rows="10" bind:value={draft.description} placeholder={$_("ui.versions.media.descriptionPh")}></textarea>
      <span class="hint">{$_("ui.versions.media.descriptionHint")}</span>
    </label>
  {/if}
</div>

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-width: 1148px;
    padding: 20px 24px 28px;
  }
  .col {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .lbl {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .hint {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .top {
    display: grid;
    grid-template-columns: 190px minmax(0, 1fr);
    gap: 18px;
    align-items: start;
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }
  .shead {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
    gap: 10px;
  }
  .shot {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .sbar {
    display: flex;
    align-items: center;
    gap: 3px;
  }
  .num {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    min-width: 14px;
  }
  .sp {
    flex: 1;
  }
  .sb {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    background: none;
    border: 1px solid var(--c-line);
    color: var(--c-text-2);
    cursor: pointer;
  }
  .sb:hover:not(:disabled) {
    border-color: var(--c-amber);
    color: var(--c-amber-hi);
  }
  .sb.del:hover:not(:disabled) {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .sb:disabled {
    opacity: 0.35;
    cursor: default;
  }
  .desc {
    resize: vertical;
    min-height: 140px;
    font-family: inherit;
    line-height: 1.5;
  }
</style>
