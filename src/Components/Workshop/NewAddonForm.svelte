<script lang="ts">
  // Step 1 of the wizard — the new addon (plan §4, frame 01): names, id with live checks (debounced
  // workshop_check_id), type cards (no total_conversion), authorship, license, the folder of addons and, optionally,
  // the game version (api_min of script types). "Create" passes the request to step 2.
  import { onMount, untrack } from "svelte";
  import { _ } from "svelte-i18n";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { Check, X, AlertTriangle, LoaderCircle, FolderOpen } from "lucide-svelte";
  import { Section, FieldRow } from "../../ui/settings";
  import { UiButton } from "../../ui";
  import { localVersions } from "../../store/main";
  import {
    workshopCheckId,
    workshopGameReleases,
    gamesValid,
    DEFAULT_GAME,
    SCRIPT_ID_MAX,
    idFromName,
    joinPath,
    ADDON_TYPES,
    LICENSES,
    ID_MAX,
    NAME_MAX,
    SUMMARY_MAX,
    type EnvCheck,
    type IdCheck,
    type CreateRequest,
  } from "../../lib/workshop";

  let {
    env,
    initial = null,
    oncreate,
    oncancel,
  }: {
    env: EnvCheck | null;
    /** The request of a failed attempt (back from step 2): the form keeps it. */
    initial?: CreateRequest | null;
    oncreate: (request: CreateRequest) => void;
    oncancel: () => void;
  } = $props();

  const init = untrack(() => initial);
  const envNow = untrack(() => env);
  let name = $state(init?.name ?? "");
  let nameEn = $state(init?.name_en ?? "");
  let id = $state(init?.id ?? "");
  let idTouched = $state(!!init);
  let summary = $state(init?.summary ?? "");
  let description = $state(init?.description ?? "");
  let type = $state(init?.type ?? "script");
  let maintainer = $state(init?.maintainer ?? envNow?.login ?? "");
  let authors = $state(init?.authors ?? envNow?.login ?? envNow?.git_name ?? "");
  let licenseChoice = $state<string>(init && !(LICENSES as readonly string[]).includes(init.license) ? "custom" : (init?.license ?? LICENSES[0]));
  let licenseCustom = $state(init && !(LICENSES as readonly string[]).includes(init.license) ? init.license : "");
  let root = $state(init?.root ?? envNow?.root ?? "");
  let game = $state(init?.game ?? DEFAULT_GAME);
  let releaseTags = $state<string[]>([]);
  onMount(() => {
    void workshopGameReleases().then((tags) => (releaseTags = tags)).catch(() => {});
  });
  let gameVersion = $state(init?.game_version ?? "");

  let check = $state<IdCheck | null>(null);
  let checking = $state(false);
  let checkFailed = $state(false);

  let versionNames = $derived([...$localVersions.keys()].sort((a, b) => a.localeCompare(b)));
  let license = $derived(licenseChoice === "custom" ? licenseCustom.trim() : licenseChoice);

  // The environment may come after the form: its defaults fill the fields still empty
  $effect(() => {
    const e = env;
    if (!e) return;
    untrack(() => {
      if (!root) root = e.root ?? "";
      if (!maintainer) maintainer = e.login ?? "";
      if (!authors) authors = e.login ?? e.git_name ?? "";
    });
  });

  // The id follows the name until the author edits it
  $effect(() => {
    if (!idTouched) id = idFromName(name, type);
  });

  // Live id check, debounced (format, reserved, the folder, my addons, the official catalog)
  let seq = 0;
  $effect(() => {
    const value = id.trim();
    const r = root.trim();
    const mine = ++seq;
    check = null;
    checkFailed = false;
    if (!value) {
      checking = false;
      return;
    }
    checking = true;
    const timer = setTimeout(() => {
      workshopCheckId(value, r || null)
        .then((c) => {
          if (mine === seq) check = c;
        })
        .catch(() => {
          if (mine === seq) checkFailed = true;
        })
        .finally(() => {
          if (mine === seq) checking = false;
        });
    }, 350);
    return () => clearTimeout(timer);
  });

  let scriptIdOk = $derived(type !== "script" || (!/^\d/.test(id) && id.length <= SCRIPT_ID_MAX));
  let formatOk = $derived(scriptIdOk && /^[a-z0-9_]+$/.test(id) && id.length <= ID_MAX && (check ? check.format_ok : true));
  let idOk = $derived(
    !!check && formatOk && !check.reserved && !check.folder_taken && !check.workshop_taken && check.catalog_taken !== true,
  );
  let nameOk = $derived(!!name.trim() && name.trim().length <= NAME_MAX);
  let summaryOk = $derived(summary.trim().length <= SUMMARY_MAX);
  let gameOk = $derived(!!game.trim() && gamesValid(game));
  let valid = $derived(nameOk && summaryOk && idOk && gameOk && !checking && !!type && !!license && !!root.trim());

  function idFromNameNow() {
    idTouched = false;
    id = idFromName(name, type);
  }

  async function browseRoot() {
    const picked = await openDialog({ directory: true, multiple: false, defaultPath: root || undefined }).catch(() => null);
    if (typeof picked === "string" && picked) root = picked;
  }

  function submit() {
    if (!valid) return;
    oncreate({
      id: id.trim(),
      type,
      name: name.trim(),
      name_en: nameEn.trim() || null,
      summary: summary.trim() || null,
      description: description.trim() || null,
      authors: authors.trim() || null,
      maintainer: maintainer.trim() || null,
      license,
      root: root.trim(),
      game: game.trim(),
      game_version: gameVersion || null,
    });
  }

  const req = (key: string) => $_("ui.workshop.form.required", { values: { label: $_(key) } });
</script>

<Section id="basic" title={$_("ui.workshop.form.basic")} filterable={false}>
  <FieldRow label={req("ui.workshop.form.name")} techKey="name" hint={$_("ui.workshop.form.nameHint", { values: { n: name.trim().length, max: NAME_MAX } })} error={name.trim().length > NAME_MAX ? $_("ui.workshop.form.tooLong") : undefined}>
    <input class="ui-input" bind:value={name} maxlength={NAME_MAX + 20} aria-label={$_("ui.workshop.form.name")} />
  </FieldRow>
  <FieldRow label={$_("ui.workshop.form.nameEn")} techKey="name_en" hint={$_("ui.workshop.form.nameEnHint")}>
    <input class="ui-input" bind:value={nameEn} placeholder={$_("ui.workshop.form.optional")} aria-label={$_("ui.workshop.form.nameEn")} />
  </FieldRow>
  <FieldRow label={req("ui.workshop.form.id")} techKey="id" hint={$_("ui.workshop.form.idHint")} error={scriptIdOk ? undefined : $_("ui.workshop.errors.WORKSHOP_ERR_SCRIPT_ID")}>
    <input
      class="ui-input ui-mono"
      class:invalid={!!id && !checking && !!check && !idOk}
      bind:value={id}
      oninput={() => (idTouched = true)}
      maxlength={ID_MAX}
      spellcheck="false"
      aria-label={$_("ui.workshop.form.id")} />
    <UiButton size="sm" onclick={idFromNameNow} disabled={!name.trim()}>{$_("ui.workshop.form.idFromName")}</UiButton>
    {#snippet extra()}
      <div class="checks" aria-live="polite">
        {#if !id}
          <span>{$_("ui.workshop.form.idEmpty")}</span>
        {:else}
          <span class:ok={formatOk} class:err={!formatOk}>
            {#if formatOk}<Check size={13} />{:else}<X size={13} />{/if}
            {$_("ui.workshop.form.checkFormat", { values: { n: id.length, max: type === "script" ? SCRIPT_ID_MAX : ID_MAX } })}
          </span>
          {#if checking}
            <span><span class="spin"><LoaderCircle size={13} /></span>{$_("ui.workshop.form.checking")}</span>
          {:else if checkFailed}
            <span class="warn"><AlertTriangle size={13} />{$_("ui.workshop.form.checkFailed")}</span>
          {:else if check}
            <span class:ok={!check.reserved} class:err={check.reserved}>
              {#if !check.reserved}<Check size={13} />{:else}<X size={13} />{/if}
              {$_(check.reserved ? "ui.workshop.form.checkReserved" : "ui.workshop.form.checkNotReserved")}
            </span>
            <span class:ok={check.catalog_taken === false} class:err={check.catalog_taken === true} class:warn={check.catalog_taken === null}>
              {#if check.catalog_taken === false}<Check size={13} />{:else if check.catalog_taken}<X size={13} />{:else}<AlertTriangle size={13} />{/if}
              {$_(check.catalog_taken === null ? "ui.workshop.form.checkCatalogOffline" : check.catalog_taken ? "ui.workshop.form.checkCatalogTaken" : "ui.workshop.form.checkCatalogFree")}
            </span>
            <span class:ok={!check.folder_taken} class:err={check.folder_taken}>
              {#if !check.folder_taken}<Check size={13} />{:else}<X size={13} />{/if}
              {$_(check.folder_taken ? "ui.workshop.form.checkFolderTaken" : "ui.workshop.form.checkFolderFree")}
            </span>
            {#if check.workshop_taken}
              <span class="err"><X size={13} />{$_("ui.workshop.form.checkWorkshopTaken")}</span>
            {/if}
          {/if}
        {/if}
      </div>
    {/snippet}
  </FieldRow>
  <FieldRow label={$_("ui.workshop.form.summary")} techKey="summary" hint={$_("ui.workshop.form.summaryHint", { values: { n: summary.trim().length, max: SUMMARY_MAX } })} error={summaryOk ? undefined : $_("ui.workshop.form.tooLong")}>
    <input class="ui-input" bind:value={summary} placeholder={$_("ui.workshop.form.optional")} aria-label={$_("ui.workshop.form.summary")} />
  </FieldRow>
  <FieldRow label={$_("ui.workshop.form.description")} techKey="description.md" hint={$_("ui.workshop.form.descriptionHint")}>
    <textarea class="ui-input area" rows="4" bind:value={description} placeholder={$_("ui.workshop.form.descriptionPh")} aria-label={$_("ui.workshop.form.description")}></textarea>
  </FieldRow>
</Section>

<Section id="type" title={$_("ui.workshop.form.type")} hint={$_("ui.workshop.form.typeHint")} filterable={false}>
  <div class="pad">
    <div class="types" role="radiogroup" aria-label={$_("ui.workshop.form.type")}>
      {#each ADDON_TYPES as tp (tp)}
        <button class="type" class:on={type === tp} role="radio" aria-checked={type === tp} onclick={() => (type = tp)}>
          <span class="h"><b>{$_(`ui.workshop.types.${tp}.name`)}</b><code>{tp}</code></span>
          <p>{$_(`ui.workshop.types.${tp}.text`)}</p>
        </button>
      {/each}
    </div>
    {#if type === "script"}
      <p class="ui-dim small note">{$_("ui.workshop.form.scriptNote", { values: { file: `gamedata\\scripts\\${id || "<id>"}_main.script` } })}</p>
    {/if}
  </div>
</Section>

<Section id="author" title={$_("ui.workshop.form.authorship")} filterable={false}>
  <FieldRow label={$_("ui.workshop.form.maintainer")} techKey="maintainers" hint={$_("ui.workshop.form.maintainerHint")}>
    <input class="ui-input ui-mono w-m" bind:value={maintainer} placeholder={$_("ui.workshop.form.maintainerPh")} spellcheck="false" aria-label={$_("ui.workshop.form.maintainer")} />
  </FieldRow>
  <FieldRow label={$_("ui.workshop.form.authors")} techKey="authors" hint={$_("ui.workshop.form.authorsHint")}>
    <input class="ui-input" bind:value={authors} aria-label={$_("ui.workshop.form.authors")} />
  </FieldRow>
  <FieldRow label={$_("ui.workshop.form.license")} techKey="license" hint={$_("ui.workshop.form.licenseHint")}>
    <select class="ui-select w-m" bind:value={licenseChoice} aria-label={$_("ui.workshop.form.license")}>
      {#each LICENSES as l (l)}
        <option value={l}>{$_(`ui.workshop.licenses.${l}`)}</option>
      {/each}
      <option value="custom">{$_("ui.workshop.licenses.custom")}</option>
    </select>
    {#if licenseChoice === "custom"}
      <input class="ui-input ui-mono" bind:value={licenseCustom} placeholder={$_("ui.workshop.form.licenseCustomPh")} aria-label={$_("ui.workshop.licenses.custom")} />
    {/if}
  </FieldRow>
</Section>

<Section id="place" title={$_("ui.workshop.form.placement")} filterable={false}>
  <FieldRow label={req("ui.workshop.form.root")} techKey="workshop.root" hint={$_("ui.workshop.form.rootHint")}>
    <input class="ui-input ui-mono" bind:value={root} placeholder={$_("ui.workshop.form.rootPh")} aria-label={$_("ui.workshop.form.root")} />
    <UiButton size="sm" icon={FolderOpen} onclick={browseRoot}>{$_("ui.workshop.browse")}</UiButton>
    {#snippet extra()}
      {#if root.trim()}
        <div class="path-preview">{$_("ui.workshop.form.willBeIn")} <code>{joinPath(root.trim(), id || "<id>")}</code></div>
      {/if}
    {/snippet}
  </FieldRow>
  <FieldRow label={req("ui.workshop.manifest.game")} techKey="game" hint={$_("ui.workshop.manifest.gameHint")}
    error={gameOk ? undefined : $_(game.trim() ? "ui.workshop.manifest.badGame" : "ui.workshop.manifest.noGame")}>
    <input class="ui-input ui-mono" bind:value={game} list="ws-game-releases" spellcheck="false" aria-label={$_("ui.workshop.manifest.game")} />
    <datalist id="ws-game-releases">
      {#each releaseTags as tag}<option value={tag}></option>{/each}
    </datalist>
  </FieldRow>
  {#if versionNames.length > 0}
    <FieldRow label={$_("ui.workshop.form.gameVersion")} techKey="api_min" hint={$_("ui.workshop.form.gameVersionHint")}>
      <select class="ui-select w-m" bind:value={gameVersion} aria-label={$_("ui.workshop.form.gameVersion")}>
        <option value="">{$_("ui.workshop.form.gameVersionNone")}</option>
        {#each versionNames as v (v)}
          <option value={v}>{v}</option>
        {/each}
      </select>
      <span class="ui-dim xs">{$_("ui.workshop.form.optionalLower")}</span>
    </FieldRow>
  {/if}
</Section>

<div class="bottombar">
  <span class="ui-dim small">{$_("ui.workshop.form.requiredNote")}</span>
  <span class="sp"></span>
  <UiButton onclick={oncancel}>{$_("ui.workshop.cancel")}</UiButton>
  <UiButton variant="primary" disabled={!valid} onclick={submit}>{$_("ui.workshop.list.create")}</UiButton>
</div>

<style>
  .pad {
    padding: 8px 0 4px;
  }
  .note {
    margin-top: 8px;
  }
  .area {
    flex: 1;
    min-width: 200px;
    height: auto;
    min-height: 80px;
    padding: 8px 10px;
    resize: vertical;
    font-family: inherit;
  }
</style>
