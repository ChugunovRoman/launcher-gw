<script lang="ts">
  // "Manifest" tab (plan §8.3, frame 07): the form of addon.ltx — version with +patch/+minor/+major, type, api_min,
  // game (the releases of the game, plans/addon_game_compat/plan.md: a hint of the format only — the tags of the
  // releases are not known to the view),
  // depends / load_after / conflicts, [capabilities] (a new one is checked by a moderator), [lua] entry; a preview of
  // the file with the unsaved lines highlighted. Saves through workshop_save_manifest.
  import { onMount, untrack } from "svelte";
  import { _ } from "svelte-i18n";
  import { Check, AlertTriangle, FileCode } from "lucide-svelte";
  import { Section, FieldRow, SaveBar } from "../../ui/settings";
  import { Alert, Badge, Panel, ProgressBar, UiButton } from "../../ui";
  import TokenList from "./TokenList.svelte";
  import { envCheck, gamesValid } from "../../lib/workshop";
  import {
    workshopReadManifest,
    workshopSaveManifest,
    bumpVersion,
    errorText,
    openInEditor,
    ADDON_TYPES,
    CAPABILITIES,
    SCRIPT_TYPES,
    SEMVER_RE,
    type Manifest,
    type WorkshopAddon,
  } from "../../lib/workshop";

  let {
    addon,
    active = true,
    dirty = $bindable(false),
    onsaved = undefined,
    external = null,
  }: { addon: WorkshopAddon; active?: boolean; dirty?: boolean; onsaved?: (m: Manifest) => void; external?: Manifest | null } = $props();

  let saved = $state<Manifest | null>(null);
  let m = $state<Manifest | null>(null);
  let loadError = $state("");
  let saving = $state(false);
  let status = $state<{ tone: "ok" | "error"; text: string } | null>(null);
  let bumped = $state<string>("");

  const DEP_RE = /^[a-z0-9_]+(\s*(>=|<=|=|>|<)\s*\d+(\.\d+){0,2})?$/;
  const ID_ONLY = /^[a-z0-9_]+$/;
  const FIELDS = ["version", "type", "api_min", "game", "depends", "load_after", "conflicts", "capabilities", "lua_entry"] as const;

  onMount(load);

  // The manifest changed by another tab (the version of the publish tab): taken over, else the next save of this tab
  // would write the old version back. Unsaved edits stay; the version follows when it was not edited here.
  let lastExternal: Manifest | null = null;
  $effect(() => {
    const ext = external;
    if (!ext || ext === lastExternal) return;
    lastExternal = ext;
    untrack(() => {
      if (!saved || !m) return;
      const versionKept = m.version === saved.version;
      const wasDirty = changed.length > 0;
      // `ext` is a state proxy of the page: structuredClone cannot copy it
      const plain = $state.snapshot(ext) as Manifest;
      saved = plain;
      if (!wasDirty) m = structuredClone(plain);
      else if (versionKept) m.version = plain.version;
    });
  });

  async function load() {
    loadError = "";
    try {
      const r = await workshopReadManifest(addon.path);
      saved = r;
      m = structuredClone(r);
      bumped = "";
    } catch (e) {
      loadError = errorText($_, e);
    }
  }

  let changed = $derived.by(() => {
    if (!m || !saved) return [] as string[];
    const a = m as any;
    const b = saved as any;
    return FIELDS.filter((f) => JSON.stringify(a[f] ?? null) !== JSON.stringify(b[f] ?? null));
  });
  $effect(() => {
    dirty = changed.length > 0;
  });
  let dirtyItems = $derived(changed.map((f) => ({ id: f, label: f === "capabilities" ? "[capabilities]" : f === "lua_entry" ? "[lua] entry" : f })));

  let versionOk = $derived(!!m && SEMVER_RE.test(m.version.trim()));
  let apiOk = $derived(!m?.api_min || /^\d+\.\d+\.\d+$/.test(m.api_min.trim()));
  let gameOk = $derived(gamesValid(m?.game));
  let needsApi = $derived(!!m && (SCRIPT_TYPES.includes(m.type) || !!m.lua_entry));
  let entryOk = $derived(!m?.lua_entry || m.lua_entry.startsWith(m.id));
  let envApi = $derived($envCheck?.api_version ?? "");
  // api_min above the API of the launcher's engine: the installed game would not load the addon
  let apiAhead = $derived(!!m?.api_min && !!envApi && cmp(m.api_min, envApi) > 0);
  let newCaps = $derived(m && saved ? m.capabilities.filter((c) => !saved!.capabilities.includes(c)) : []);
  let types = $derived(m && !(ADDON_TYPES as readonly string[]).includes(m.type) ? [...ADDON_TYPES, m.type] : [...ADDON_TYPES]);

  function cmp(a: string, b: string): number {
    const pa = a.split(".").map(Number);
    const pb = b.split(".").map(Number);
    for (let i = 0; i < 3; i++) if ((pa[i] ?? 0) !== (pb[i] ?? 0)) return (pa[i] ?? 0) - (pb[i] ?? 0);
    return 0;
  }

  function bump(part: "patch" | "minor" | "major") {
    if (!m || !saved) return;
    m.version = bumpVersion(saved.version, part);
    bumped = part;
  }

  function toggleCap(c: string, on: boolean) {
    if (!m) return;
    m.capabilities = on ? [...m.capabilities, c] : m.capabilities.filter((x) => x !== c);
  }

  async function save() {
    if (!m || saving || changed.length === 0 || !versionOk || !apiOk || !gameOk) return;
    saving = true;
    status = null;
    try {
      const snap = $state.snapshot(m) as Manifest;
      snap.api_min = snap.api_min?.trim() || null;
      snap.game = snap.game?.trim() || null;
      snap.lua_entry = snap.lua_entry?.trim() || null;
      const r = await workshopSaveManifest(addon.path, snap);
      saved = r;
      m = structuredClone(r);
      bumped = "";
      status = { tone: "ok", text: $_("ui.workshop.saved") };
      onsaved?.(r);
    } catch (e) {
      status = { tone: "error", text: errorText($_, e) };
    } finally {
      saving = false;
    }
  }

  function revert() {
    if (saved) m = structuredClone($state.snapshot(saved));
    bumped = "";
    status = null;
  }

  function onKey(e: KeyboardEvent) {
    if (active && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      void save();
    }
  }

  type Line = { kind: "c" | "s" | "kv"; key?: string; value?: string; text?: string; changed: boolean };
  let preview = $derived.by((): Line[] => {
    if (!m) return [];
    const has = (f: string) => changed.includes(f);
    const out: Line[] = [{ kind: "c", text: "; addon.ltx", changed: false }, { kind: "s", text: "[addon]", changed: false }];
    out.push({ kind: "kv", key: "id", value: m.id, changed: false });
    out.push({ kind: "kv", key: "version", value: m.version, changed: has("version") });
    out.push({ kind: "kv", key: "type", value: m.type, changed: has("type") });
    if (m.api_min) out.push({ kind: "kv", key: "api_min", value: m.api_min, changed: has("api_min") });
    if (m.game) out.push({ kind: "kv", key: "game", value: m.game, changed: has("game") });
    if (m.depends.length) out.push({ kind: "kv", key: "depends", value: m.depends.join(", "), changed: has("depends") });
    if (m.load_after.length) out.push({ kind: "kv", key: "load_after", value: m.load_after.join(", "), changed: has("load_after") });
    if (m.conflicts.length) out.push({ kind: "kv", key: "conflicts", value: m.conflicts.join(", "), changed: has("conflicts") });
    if (m.capabilities.length) {
      out.push({ kind: "s", text: "[capabilities]", changed: has("capabilities") });
      for (const c of m.capabilities) out.push({ kind: "kv", key: c, value: "true", changed: newCaps.includes(c) });
    }
    if (m.lua_entry) {
      out.push({ kind: "s", text: "[lua]", changed: has("lua_entry") });
      out.push({ kind: "kv", key: "entry", value: m.lua_entry, changed: has("lua_entry") });
    }
    return out;
  });
</script>

<svelte:window onkeydown={onKey} />

{#if loadError}
  <Alert tone="error" text={loadError} />
{:else if !m || !saved}
  <ProgressBar value={null} label={$_("ui.common.loading")} />
{:else}
  <div class="cols main-side">
    <div class="stack">
      <Section id="version" title={$_("ui.workshop.manifest.versionType")} filterable={false}>
        <FieldRow
          label={$_("ui.workshop.form.required", { values: { label: $_("ui.workshop.manifest.version") } })}
          techKey="version"
          hint={$_("ui.workshop.manifest.versionHint", { values: { tag: `v${m.version}` } })}
          changed={changed.includes("version")}
          error={versionOk ? undefined : $_("ui.workshop.manifest.badVersion")}>
          <input class="ui-input ui-mono w-s" bind:value={m.version} aria-label={$_("ui.workshop.manifest.version")} spellcheck="false" />
          <div class="bumps" role="group" aria-label={$_("ui.workshop.manifest.bump")}>
            {#each ["patch", "minor", "major"] as const as p (p)}
              <button class:on={bumped === p} onclick={() => bump(p)}>+{p}</button>
            {/each}
          </div>
          {#if changed.includes("version")}
            <span class="ui-dim small">{$_("ui.workshop.manifest.was", { values: { version: saved.version } })}</span>
          {/if}
        </FieldRow>
        <FieldRow label={$_("ui.workshop.form.required", { values: { label: $_("ui.workshop.form.type") } })} techKey="type" changed={changed.includes("type")}>
          <select class="ui-select w-m" bind:value={m.type} aria-label={$_("ui.workshop.form.type")}>
            {#each types as tp (tp)}
              <option value={tp}>{tp} — {$_(`ui.workshop.types.${tp}.name`, { default: tp })}</option>
            {/each}
          </select>
        </FieldRow>
        <FieldRow
          label={$_("ui.workshop.manifest.apiMin")}
          techKey="api_min"
          hint={$_("ui.workshop.manifest.apiMinHint")}
          changed={changed.includes("api_min")}
          error={apiOk ? (needsApi && !m.api_min ? $_("ui.workshop.manifest.apiNeeded") : undefined) : $_("ui.workshop.manifest.badApi")}
          note={apiAhead ? $_("ui.workshop.manifest.apiAhead", { values: { api: envApi } }) : undefined}>
          <input class="ui-input ui-mono w-s" value={m.api_min ?? ""} oninput={(e) => m && (m.api_min = (e.currentTarget as HTMLInputElement).value)} aria-label={$_("ui.workshop.manifest.apiMin")} spellcheck="false" />
          {#if envApi}
            <UiButton size="sm" disabled={m.api_min === envApi} onclick={() => m && (m.api_min = envApi)}>{$_("ui.workshop.manifest.apiFromLauncher", { values: { api: envApi } })}</UiButton>
          {/if}
        </FieldRow>
        <FieldRow
          label={$_("ui.workshop.manifest.game")}
          techKey="game"
          hint={$_("ui.workshop.manifest.gameHint")}
          changed={changed.includes("game")}
          error={gameOk ? undefined : $_("ui.workshop.manifest.badGame")}
          note={m.game?.trim() ? undefined : $_("ui.workshop.manifest.noGame")}>
          <input
            class="ui-input ui-mono"
            value={m.game ?? ""}
            oninput={(e) => m && (m.game = (e.currentTarget as HTMLInputElement).value)}
            placeholder="Global-War-Dev"
            aria-label={$_("ui.workshop.manifest.game")}
            spellcheck="false" />
        </FieldRow>
      </Section>

      <Section id="relations" title={$_("ui.workshop.manifest.relations")} filterable={false}>
        <FieldRow label={$_("ui.workshop.manifest.depends")} techKey="depends" hint={$_("ui.workshop.manifest.dependsHint")} changed={changed.includes("depends")}>
          <TokenList bind:values={m.depends} pattern={DEP_RE} label={$_("ui.workshop.manifest.depends")} placeholder={$_("ui.workshop.manifest.dependsPh")} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.manifest.loadAfter")} techKey="load_after" hint={$_("ui.workshop.manifest.loadAfterHint")} changed={changed.includes("load_after")}>
          <TokenList bind:values={m.load_after} pattern={ID_ONLY} label={$_("ui.workshop.manifest.loadAfter")} placeholder={$_("ui.workshop.manifest.idPh")} />
        </FieldRow>
        <FieldRow label={$_("ui.workshop.manifest.conflicts")} techKey="conflicts" hint={$_("ui.workshop.manifest.conflictsHint")} changed={changed.includes("conflicts")}>
          <TokenList bind:values={m.conflicts} pattern={ID_ONLY} label={$_("ui.workshop.manifest.conflicts")} placeholder={$_("ui.workshop.manifest.idPh")} />
        </FieldRow>
      </Section>

      <Section id="caps" title={$_("ui.workshop.manifest.capabilities")} hint={$_("ui.workshop.manifest.capabilitiesHint")} changed={changed.includes("capabilities")} problem={newCaps.length > 0} problemTone="warn" filterable={false}>
        <div class="pad">
          {#if newCaps.length > 0}
            <Alert tone="warn" compact title={$_("ui.workshop.manifest.newCapsTitle")} text={$_("ui.workshop.manifest.newCapsText", { values: { list: newCaps.join(", ") } })} />
          {/if}
          <div class="capbox">
            {#each CAPABILITIES as c (c)}
              {@const on = m.capabilities.includes(c)}
              <label class="cap" class:on>
                <span class="ui-check"><input type="checkbox" checked={on} onchange={(e) => toggleCap(c, (e.currentTarget as HTMLInputElement).checked)} /></span>
                <div>
                  <b>{c}</b>
                  <div class="d">{$_(`ui.workshop.manifest.caps.${c}`)}</div>
                </div>
                {#if newCaps.includes(c)}<Badge tone="amber">{$_("ui.workshop.manifest.newCap")}</Badge>{/if}
              </label>
            {/each}
          </div>
        </div>
      </Section>

      <Section id="lua" title="Lua" filterable={false}>
        <FieldRow label={$_("ui.workshop.manifest.entry")} techKey="[lua] entry" hint={$_("ui.workshop.manifest.entryHint")} changed={changed.includes("lua_entry")}>
          <input class="ui-input ui-mono" value={m.lua_entry ?? ""} oninput={(e) => m && (m.lua_entry = (e.currentTarget as HTMLInputElement).value)} placeholder={`${m.id}_main`} aria-label={$_("ui.workshop.manifest.entry")} spellcheck="false" />
          {#snippet extra()}
            {#if m?.lua_entry}
              <div class="checks">
                {#if entryOk}
                  <span class="ok"><Check size={13} />{$_("ui.workshop.manifest.entryOk", { values: { file: `gamedata\\scripts\\${m.lua_entry}.script` } })}</span>
                {:else}
                  <span class="warn"><AlertTriangle size={13} />{$_("ui.workshop.manifest.entryPrefix", { values: { id: m.id } })}</span>
                {/if}
              </div>
            {/if}
          {/snippet}
        </FieldRow>
      </Section>
    </div>

    <div class="stack">
      <Panel title={$_("ui.workshop.manifest.preview")} chamfer={false}>
        {#snippet actions()}
          <UiButton size="sm" icon={FileCode} onclick={() => openInEditor(addon.path, "addon.ltx").catch(() => null)}>{$_("ui.workshop.manifest.openFile")}</UiButton>
        {/snippet}
        <div class="codeview" aria-label={$_("ui.workshop.manifest.preview")}>
          {#each preview as l, i (i)}<div class:chl={l.changed}>{#if l.kind === "c"}<span class="c">{l.text}</span>{:else if l.kind === "s"}<span class="s">{l.text}</span>{:else}<span class="k">{l.key}</span> = <span class="v">{l.value}</span>{/if}</div>{/each}
        </div>
        <p class="ui-dim xs hint">{$_("ui.workshop.manifest.previewHint")}</p>
      </Panel>
      <Alert tone="info" title={$_("ui.workshop.manifest.versionChangedTitle")} text={$_("ui.workshop.manifest.versionChangedText")} />
    </div>
  </div>

  <div class="savewrap">
    <SaveBar dirty={dirtyItems} onSave={save} onRevert={revert} {saving} {status} disabled={!versionOk || !apiOk || !gameOk} />
  </div>
{/if}

<style>
  .pad {
    padding: 10px 0;
  }
  .capbox {
    margin-top: 8px;
    border: 1px solid var(--c-line);
  }
  .hint {
    margin-top: 6px;
  }
  .bumps {
    display: inline-flex;
    border: 1px solid var(--c-line-2);
  }
  .bumps button {
    height: 28px;
    padding: 0 10px;
    background: #0f1112;
    border: none;
    color: var(--c-text-2);
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    cursor: pointer;
    transition:
      background-color var(--t-fast),
      color var(--t-fast);
  }
  .bumps button + button {
    border-left: 1px solid var(--c-line-2);
  }
  .bumps button:hover {
    color: var(--c-amber-hi);
    background: var(--c-panel-2);
  }
  .bumps button:active {
    transform: translateY(1px);
  }
  .bumps button.on {
    color: var(--c-text-inv);
    background: var(--c-amber);
  }
</style>