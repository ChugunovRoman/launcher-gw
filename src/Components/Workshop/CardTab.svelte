<script lang="ts">
  // "Card" tab (plan §8.2, frame 06): the editor of catalog/ — names and summaries ru/en, description ru/en (markdown
  // with a preview), tags, authors, maintainers, license, permission, links, the icon (256×256 WebP) and up to 10
  // screenshots (ImageSlot; images are prepared in the WebView). Saves through workshop_save_card.
  import { onMount } from "svelte";
  import { _ } from "svelte-i18n";
  import { Section, FieldRow, SaveBar } from "../../ui/settings";
  import { Alert, ProgressBar } from "../../ui";
  import ImageSlot from "../Dev/ImageSlot.svelte";
  import TokenList from "./TokenList.svelte";
  import MdEditor from "./MdEditor.svelte";
  import {
    workshopReadCard,
    workshopSaveCard,
    prepareIcon,
    isLegacyPng,
    prepareScreenshot,
    dataUrlBytes,
    formatKb,
    errorText,
    LICENSES,
    NAME_MAX,
    SUMMARY_MAX,
    TAGS_MAX,
    SHOTS_MAX,
    type Card,
    type WorkshopAddon,
  } from "../../lib/workshop";

  let {
    addon,
    active = true,
    dirty = $bindable(false),
    onsaved = undefined,
  }: { addon: WorkshopAddon; active?: boolean; dirty?: boolean; onsaved?: () => void } = $props();

  let saved = $state<Card | null>(null);
  let card = $state<Card | null>(null);
  let loadError = $state("");
  let saving = $state(false);
  let status = $state<{ tone: "ok" | "error"; text: string } | null>(null);
  let imgBusy = $state<string>("");
  let descLang = $state("ru");
  let newShots = $state<Set<string>>(new Set());

  onMount(load);

  async function load() {
    loadError = "";
    try {
      const c = await workshopReadCard(addon.path);
      saved = c;
      card = structuredClone($state.snapshot(c));
      newShots = new Set();
      // Start on an existing description, including an untagged description.md.
      descLang = c.description.ru?.trim() ? "ru" : c.description[""]?.trim() ? "" : c.description.en?.trim() ? "en" : "ru";
    } catch (e) {
      loadError = errorText($_, e);
    }
  }

  const FIELDS = ["name.ru", "name.en", "summary.ru", "summary.en", "description", "tags", "authors", "maintainers", "license", "permission", "homepage", "source", "donate", "icon", "screenshots"] as const;

  function value(c: Card, f: string): unknown {
    if (f.includes(".")) {
      const [k, l] = f.split(".");
      return (c as any)[k]?.[l] ?? "";
    }
    return (c as any)[f];
  }

  let changed = $derived.by(() => {
    if (!card || !saved) return [] as string[];
    const a = card;
    const b = saved;
    return FIELDS.filter((f) => JSON.stringify(value(a, f)) !== JSON.stringify(value(b, f)));
  });
  $effect(() => {
    dirty = changed.length > 0;
  });

  let legacyIcon = $derived(isLegacyPng(card?.icon));
  let fieldsToSave = $derived.by(() => {
    const fields = new Set(changed);
    if (legacyIcon) fields.add("icon");
    if (card?.screenshots.some(isLegacyPng)) fields.add("screenshots");
    return [...fields];
  });
  let dirtyItems = $derived(fieldsToSave.map((f) => ({ id: f, label: $_(`ui.workshop.card.fields.${f}`) })));

  let licenseChoice = $derived(card && (LICENSES as readonly string[]).includes(card.license) ? card.license : "custom");
  let maintainers = $derived(
    card
      ? card.maintainers
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean)
      : [],
  );
  let descLangs = $derived.by(() => {
    if (!card) return [];
    const list = [
      { id: "ru", label: $_("ui.workshop.card.langRu"), badge: card.description.ru?.trim() ? undefined : "!" },
      { id: "en", label: $_("ui.workshop.card.langEn"), badge: card.description.en?.trim() ? undefined : "!" },
    ];
    if (card.description[""] !== undefined) list.unshift({ id: "", label: $_("ui.workshop.card.langNone"), badge: undefined });
    return list;
  });
  let descFile = $derived(descLang === "" ? "catalog/description.md" : `catalog/description.${descLang}.md`);

  function setMaintainers(list: string[]) {
    if (card) card.maintainers = list.join(", ");
  }

  function httpNote(url: string): string | undefined {
    if (!url.trim()) return undefined;
    if (/^http:\/\//i.test(url.trim())) return $_("ui.workshop.card.httpNote");
    if (!/^https:\/\//i.test(url.trim())) return $_("ui.workshop.card.badLink");
    return undefined;
  }

  async function pickIcon(files: File[]) {
    if (!card || !files[0] || saving || imgBusy) return;
    imgBusy = "icon";
    try {
      card.icon = await prepareIcon(files[0]);
    } catch (e) {
      status = { tone: "error", text: errorText($_, e) };
    } finally {
      imgBusy = "";
    }
  }

  async function pickShots(files: File[], index: number | null) {
    if (!card || saving || imgBusy) return;
    imgBusy = index === null ? "add" : `shot${index}`;
    try {
      for (const f of files) {
        const url = await prepareScreenshot(f);
        if (index !== null) {
          card.screenshots[index] = url;
          index = null;
        } else if (card.screenshots.length < SHOTS_MAX) card.screenshots.push(url);
        newShots.add(url);
        newShots = new Set(newShots);
      }
    } catch (e) {
      status = { tone: "error", text: errorText($_, e) };
    } finally {
      imgBusy = "";
    }
  }

  async function save() {
    if (!card || saving || imgBusy || fieldsToSave.length === 0) return;
    saving = true;
    status = null;
    try {
      const snap = $state.snapshot(card) as Card;
      const iconChanged = fieldsToSave.includes("icon");
      const shotsChanged = fieldsToSave.includes("screenshots");
      if (snap.icon && isLegacyPng(snap.icon)) {
        snap.icon = await prepareIcon(snap.icon);
      }
      for (const [i, shot] of snap.screenshots.entries()) {
        if (isLegacyPng(shot)) snap.screenshots[i] = await prepareScreenshot(shot);
      }
      const result = await workshopSaveCard(addon.path, snap, {
        icon: iconChanged ? (snap.icon ?? "") : null,
        screenshots: shotsChanged ? snap.screenshots : null,
      });
      saved = result;
      card = structuredClone(result);
      newShots = new Set();
      status = { tone: "ok", text: $_("ui.workshop.saved") };
      onsaved?.();
    } catch (e) {
      status = { tone: "error", text: errorText($_, e) };
    } finally {
      saving = false;
    }
  }

  function revert() {
    if (saved) card = structuredClone($state.snapshot(saved));
    newShots = new Set();
    status = null;
  }

  function onKey(e: KeyboardEvent) {
    if (active && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      void save();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

{#if loadError}
  <Alert tone="error" text={loadError} />
{:else if !card}
  <ProgressBar value={null} label={$_("ui.common.loading")} />
{:else}
  <div class="cols main-side">
    <div class="stack">
      <Section id="names" title={$_("ui.workshop.card.names")} filterable={false}>
        <FieldRow
          label={$_("ui.workshop.form.required", { values: { label: $_("ui.workshop.form.name") } })}
          techKey="name"
          hint={$_("ui.workshop.card.counter", { values: { n: (card.name.ru ?? "").length, max: NAME_MAX } })}
          changed={changed.includes("name.ru")}
          error={(card.name.ru ?? "").length > NAME_MAX ? $_("ui.workshop.form.tooLong") : undefined}>
          <input class="ui-input" bind:value={card.name.ru} aria-label={$_("ui.workshop.form.name")} />
          <span class="mono-chip">ru</span>
        </FieldRow>
        <FieldRow label={$_("ui.workshop.card.nameEn")} techKey="name_en" hint={$_("ui.workshop.card.counter", { values: { n: (card.name.en ?? "").length, max: NAME_MAX } })} changed={changed.includes("name.en")}>
          <input class="ui-input" bind:value={card.name.en} aria-label={$_("ui.workshop.card.nameEn")} />
          <span class="mono-chip">en</span>
        </FieldRow>
        <FieldRow
          label={$_("ui.workshop.form.summary")}
          techKey="summary"
          hint={$_("ui.workshop.card.counter", { values: { n: (card.summary.ru ?? "").length, max: SUMMARY_MAX } })}
          changed={changed.includes("summary.ru")}
          error={(card.summary.ru ?? "").length > SUMMARY_MAX ? $_("ui.workshop.form.tooLong") : undefined}>
          <input class="ui-input" bind:value={card.summary.ru} aria-label={$_("ui.workshop.form.summary")} />
          <span class="mono-chip">ru</span>
        </FieldRow>
        <FieldRow
          label={$_("ui.workshop.card.summaryEn")}
          techKey="summary_en"
          hint={$_("ui.workshop.card.counter", { values: { n: (card.summary.en ?? "").length, max: SUMMARY_MAX } })}
          changed={changed.includes("summary.en")}
          error={(card.summary.en ?? "").length > SUMMARY_MAX ? $_("ui.workshop.form.tooLong") : undefined}>
          <input class="ui-input" bind:value={card.summary.en} aria-label={$_("ui.workshop.card.summaryEn")} />
          <span class="mono-chip">en</span>
        </FieldRow>
      </Section>

      <Section id="desc" title={$_("ui.workshop.form.description")} hint={!card.description.en?.trim() ? $_("ui.workshop.card.noEnDescription") : undefined} changed={changed.includes("description")} filterable={false}>
        <div class="pad">
          <MdEditor
            bind:value={() => card?.description[descLang] ?? "", (text) => { if (card) card.description[descLang] = text; }}
            langs={descLangs} bind:lang={descLang} file={descFile} placeholder={$_("ui.workshop.form.descriptionPh")} />
        </div>
      </Section>

      <Section id="tags" title={$_("ui.workshop.card.tagsAuthors")} filterable={false}>
        <FieldRow label={$_("ui.workshop.card.tags")} techKey="tags" hint={$_("ui.workshop.card.tagsHint", { values: { max: TAGS_MAX } })} changed={changed.includes("tags")}>
          <TokenList bind:values={card.tags} tag max={TAGS_MAX} label={$_("ui.workshop.card.tags")} placeholder={$_("ui.workshop.card.tagPh")} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.form.authors")} techKey="authors" hint={$_("ui.workshop.card.authorsHint")} changed={changed.includes("authors")}>
          <input class="ui-input" bind:value={card.authors} aria-label={$_("ui.workshop.form.authors")} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.card.maintainers")} techKey="maintainers" hint={$_("ui.workshop.card.maintainersHint")} changed={changed.includes("maintainers")}>
          <TokenList label={$_("ui.workshop.card.maintainers")} placeholder={$_("ui.workshop.card.maintainerPh")} pattern={/^[A-Za-z0-9-]{1,39}$/} bind:values={() => maintainers, setMaintainers} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.form.license")} techKey="license" changed={changed.includes("license")}>
          <select
            class="ui-select w-m"
            value={licenseChoice}
            aria-label={$_("ui.workshop.form.license")}
            onchange={(e) => {
              const v = (e.currentTarget as HTMLSelectElement).value;
              if (card) card.license = v === "custom" ? "" : v;
            }}>
            {#each LICENSES as l (l)}<option value={l}>{l}</option>{/each}
            <option value="custom">{$_("ui.workshop.licenses.custom")}</option>
          </select>
          {#if licenseChoice === "custom"}
            <input class="ui-input ui-mono" bind:value={card.license} placeholder={$_("ui.workshop.form.licenseCustomPh")} aria-label={$_("ui.workshop.licenses.custom")} />
          {/if}
        </FieldRow>
        <FieldRow label={$_("ui.workshop.card.permission")} techKey="permission" hint={$_("ui.workshop.card.permissionHint")} changed={changed.includes("permission")} note={httpNote(card.permission)}>
          <input class="ui-input" type="url" bind:value={card.permission} placeholder={$_("ui.workshop.card.permissionPh")} aria-label={$_("ui.workshop.card.permission")} />
        </FieldRow>
      </Section>

      <Section id="links" title={$_("ui.workshop.card.links")} filterable={false}>
        <FieldRow label={$_("ui.workshop.card.homepage")} techKey="homepage" changed={changed.includes("homepage")} note={httpNote(card.homepage)}>
          <input class="ui-input" type="url" bind:value={card.homepage} placeholder="https://" aria-label={$_("ui.workshop.card.homepage")} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.card.source")} techKey="source" hint={$_("ui.workshop.card.sourceHint")} changed={changed.includes("source")} note={httpNote(card.source)}>
          <input class="ui-input" type="url" bind:value={card.source} placeholder="https://github.com/…" aria-label={$_("ui.workshop.card.source")} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.card.donate")} techKey="donate" changed={changed.includes("donate")} note={httpNote(card.donate)}>
          <input class="ui-input" type="url" bind:value={card.donate} placeholder="https://" aria-label={$_("ui.workshop.card.donate")} />
        </FieldRow>
      </Section>
    </div>

    <div class="stack">
      <Section id="icon" title={$_("ui.workshop.card.icon")} changed={fieldsToSave.includes("icon")} filterable={false}>
        <div class="iconrow">
          <div class="slotw">
            <ImageSlot
              kind="shot"
              square
              src={card.icon}
              label={$_("ui.workshop.card.icon")}
              busy={imgBusy === "icon" || saving}
              onpick={pickIcon}
              onclear={() => card && (card.icon = null)} />
          </div>
          <div class="stack tight small">
            <span class="ui-mono">catalog/icon.webp</span>
            {#if card.icon}
              <span class="ui-muted">{$_(legacyIcon ? "ui.workshop.card.legacyIconInfo" : "ui.workshop.card.iconInfo", { values: { size: formatKb(dataUrlBytes(card.icon)) } })}</span>
            {:else}
              <span class="ui-muted">{$_("ui.workshop.card.noIcon")}</span>
            {/if}
            <span class="ui-dim xs">{$_("ui.workshop.card.iconHint")}</span>
          </div>
        </div>
      </Section>

      <Section id="shots" title={$_("ui.workshop.card.screenshots")} count={$_("ui.workshop.card.shotsCount", { values: { n: card.screenshots.length, max: SHOTS_MAX } })} changed={fieldsToSave.includes("screenshots")} filterable={false}>
        <div class="shots">
          {#each card.screenshots as s, i (i)}
            <div class="shotw">
              <ImageSlot
                kind="shot"
                src={s}
                label={$_("ui.workshop.card.shotN", { values: { n: i + 1 } })}
                pending={newShots.has(s)}
                busy={imgBusy === `shot${i}`}
                onpick={(f) => pickShots(f, i)}
                onclear={() => card && (card.screenshots = card.screenshots.filter((_x, j) => j !== i))} />
              <span class="num">{i + 1}</span>
            </div>
          {/each}
          {#if card.screenshots.length < SHOTS_MAX}
            <ImageSlot kind="shot" multiple label={$_("ui.workshop.card.addShot")} busy={imgBusy === "add"} onpick={(f) => pickShots(f, null)} />
          {/if}
        </div>
        <p class="ui-dim xs hint">{$_("ui.workshop.card.shotsHint")}</p>
      </Section>
    </div>
  </div>

  <div class="savewrap">
    <SaveBar dirty={dirtyItems} onSave={save} onRevert={revert} {saving} disabled={!!imgBusy} {status} />
  </div>
{/if}

<style>
  .pad {
    padding: 8px 0;
  }
  .iconrow {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    padding: 10px 0;
  }
  .slotw {
    width: 128px;
    flex: none;
  }
  .shots {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    padding-top: 10px;
  }
  .shotw {
    position: relative;
    min-width: 0;
  }
  .num {
    position: absolute;
    left: 6px;
    bottom: 6px;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    display: grid;
    place-items: center;
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    background: rgba(10, 11, 12, 0.85);
    border: 1px solid var(--c-line-2);
    color: var(--c-text);
    pointer-events: none;
  }
  .hint {
    margin-top: 6px;
    padding-bottom: 8px;
  }
</style>
