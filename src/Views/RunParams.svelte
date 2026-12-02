<script lang="ts">
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { RotateCcw, Eraser } from "lucide-svelte";
  import { appConfig, configReady, startupState } from "../store/main";
  import { selectedVersion } from "../store/upload";
  import { ALIFE_DEFAULTS, ALIFE_RANGES, FPS_LIMIT_DEFAULT, FPS_LIMIT_OPTIONS, FPS_LIMIT_UNLIMITED, LangType, RenderType, ScopeType } from "../consts";
  import { BiMap } from "../utils/BiMap";

  import { Toggle, UiButton } from "../ui";
  import { SettingsPage, Section, FieldRow, ProfileBar, Callout, Segmented, Slider, type NavItem, type SaveStatus, type BarAction } from "../ui/settings";

  const langMap = new BiMap<LangType, string>([
    [LangType.Rus, "Русский"],
    [LangType.Eng, "English"],
  ]);
  const renderersMap = new BiMap<RenderType, string>([
    [RenderType.RendererR2, "renderer_r2"],
    [RenderType.RendererR25, "renderer_r2_5"],
    [RenderType.RendererR3, "renderer_r3"],
    [RenderType.RendererR4, "renderer_r4"],
    [RenderType.RendererRgl, "renderer_rgl"],
  ]);
  const scopesMap = new BiMap<ScopeType, string>([
    [ScopeType.Scopes2dStatic, "g_3d_scopes_0"],
    [ScopeType.Scopes3d, "g_3d_scopes_1"],
    [ScopeType.Scopes2dRenderTarget, "g_3d_scopes_2"],
  ]);

  const MAX_PERFORMANCE_PRESET_ID = "max_performance";

  /// Mirrors handlers::user_ltx::ApplyOutcome (serde camelCase).
  type ApplyOutcome = "applied" | "skippedNoVersion" | "skippedNoFile" | "skippedNoSection" | "skippedDisabled" | "failed";
  type RunParamsApplyStatus = { userLtx: ApplyOutcome; alifeLtx: ApplyOutcome };

  /// Result of the last save: empty while everything was written, otherwise a
  /// localized line saying what the launcher could NOT apply. The command used
  /// to answer plain success even when nothing had been patched.
  function applyStatusText(status: RunParamsApplyStatus): string {
    // user.ltx is only ever skipped when no installed version is active —
    // then nothing at all was patched, so this message wins.
    if (status.userLtx !== "applied") return $_("app.runParams.apply.noVersion");

    switch (status.alifeLtx) {
      case "applied":
        return "";
      case "skippedNoVersion":
        return $_("app.runParams.apply.noVersion");
      case "skippedNoFile":
        return $_("app.runParams.apply.alifeNoFile");
      case "skippedNoSection":
        return $_("app.runParams.apply.alifeNoSection");
      case "skippedDisabled":
        return $_("app.runParams.apply.alifeDisabled");
      default:
        return $_("app.runParams.apply.alifeFailed");
    }
  }

  // The whole form is one object; `initial` is the copy loaded from (or last written to) the config.
  type Form = {
    launchArgs: string;
    selectedResolution: string;
    windowedMode: boolean;
    selectedRenderer: string;
    selectedFpsLimit: number;
    vsyncEnabled: boolean;
    selectedLang: string;
    fontLegacy: boolean;
    fov: number;
    hudFov: number;
    selectedScope: string;
    waitForKeypress: boolean;
    noStaging: boolean;
    noPrefetch: boolean;
    useSpawner: boolean;
    uiDebug: boolean;
    checks: boolean;
    debugSpawn: boolean;
    showFps: boolean;
    showIds: boolean;
    godMode: boolean;
    unlimitedAmmo: boolean;
    selectedPresetId: string;
    applyPresetOnLaunch: boolean;
    // User-editable A-Life settings; they override the preset values in alife.ltx
    objectsPerUpdate: number;
    positionUpdateIntervalMs: number;
    processTime: number;
    switchDistance: number;
  };
  type Key = keyof Form;

  function defaults(): Form {
    return {
      launchArgs: "",
      selectedResolution: "",
      windowedMode: true,
      selectedRenderer: renderersMap.getValue(RenderType.RendererR4) || "",
      selectedFpsLimit: FPS_LIMIT_DEFAULT,
      vsyncEnabled: true,
      selectedLang: langMap.getValue(LangType.Rus) || "",
      fontLegacy: false,
      fov: 50,
      hudFov: 60,
      selectedScope: scopesMap.getValue(ScopeType.Scopes2dStatic) || "",
      waitForKeypress: true,
      noStaging: false,
      noPrefetch: false,
      useSpawner: false,
      uiDebug: false,
      checks: false,
      debugSpawn: false,
      showFps: false,
      showIds: false,
      godMode: false,
      unlimitedAmmo: false,
      selectedPresetId: "",
      applyPresetOnLaunch: true,
      objectsPerUpdate: ALIFE_DEFAULTS.objects_per_update,
      positionUpdateIntervalMs: ALIFE_DEFAULTS.position_update_interval_ms,
      processTime: ALIFE_DEFAULTS.process_time,
      switchDistance: ALIFE_DEFAULTS.switch_distance,
    };
  }

  let form = $state<Form>(defaults());
  let initial = $state<Form>(defaults());
  let loaded = $state(false);
  let saving = $state(false);
  let saveStatus = $state<SaveStatus>(null);
  let query = $state("");
  let onlyChanged = $state(false);
  let showMaxPerfWarning = $state(false);
  let hidingWarning = $state(false);

  let presets = $state<IndexPreset[]>([]);
  let resolutions = $state(["800x600 (60Hz)"]);

  // Field registry: section, label, tech key (separate mono chip), how a value is shown in "was: X".
  type Field = { section: string; label: () => string; techKey?: string; fmt?: (v: any) => string };
  const onOff = (v: boolean) => (v ? $_("ui.service.page.on") : $_("ui.service.page.off"));
  const FIELDS: Record<Key, Field> = {
    launchArgs: { section: "args", label: () => $_("ui.service.rp.f.args"), fmt: (v) => v || "—" },
    selectedResolution: { section: "screen", label: () => $_("ui.service.rp.f.resolution") },
    windowedMode: { section: "screen", label: () => $_("app.params.windowed"), fmt: onOff },
    selectedRenderer: { section: "screen", label: () => $_("ui.service.rp.f.renderer"), fmt: (v) => $_(`app.renderer.${v}`) },
    selectedFpsLimit: { section: "screen", label: () => $_("ui.service.rp.f.fpsLimit"), techKey: "rs_fps_limit", fmt: (v) => fpsLabel(v) },
    vsyncEnabled: { section: "screen", label: () => $_("app.params.vsync"), fmt: onOff },
    selectedLang: { section: "lang", label: () => $_("ui.service.rp.f.lang") },
    fontLegacy: { section: "lang", label: () => $_("ui.service.rp.f.fontLegacy"), techKey: "r_font_legacy", fmt: onOff },
    fov: { section: "camera", label: () => $_("app.params.fov") },
    hudFov: { section: "camera", label: () => $_("app.params.hudFov") },
    selectedScope: { section: "camera", label: () => $_("ui.service.rp.f.scope"), fmt: (v) => $_(`app.scopes.${v}`) },
    waitForKeypress: { section: "loading", label: () => $_("app.params.presskey"), fmt: onOff },
    noStaging: { section: "loading", label: () => $_("ui.service.rp.f.noStaging"), techKey: "-no_staging", fmt: onOff },
    noPrefetch: { section: "loading", label: () => $_("ui.service.rp.f.noPrefetch"), techKey: "-noprefetch", fmt: onOff },
    useSpawner: { section: "debug", label: () => $_("ui.service.rp.f.dbg"), techKey: "-dbg", fmt: onOff },
    uiDebug: { section: "debug", label: () => $_("ui.service.rp.f.uidbg"), techKey: "-uidbg", fmt: onOff },
    checks: { section: "debug", label: () => $_("ui.service.rp.f.checks"), techKey: "-checks", fmt: onOff },
    debugSpawn: { section: "debug", label: () => $_("ui.service.rp.f.dbgsspwn"), techKey: "-dbgsspwn", fmt: onOff },
    showFps: { section: "debug", label: () => $_("ui.service.rp.f.showFps"), techKey: "rs_fps", fmt: onOff },
    showIds: { section: "debug", label: () => $_("ui.service.rp.f.showIds"), techKey: "rs_ids", fmt: onOff },
    godMode: { section: "cheats", label: () => $_("ui.service.rp.f.godMode"), techKey: "g_god", fmt: onOff },
    unlimitedAmmo: { section: "cheats", label: () => $_("ui.service.rp.f.unlimitedAmmo"), techKey: "g_unlimitedammo", fmt: onOff },
    selectedPresetId: { section: "preset", label: () => $_("ui.service.rp.f.preset"), fmt: (v) => (v ? $_(`app.presets.${v}`) : "—") },
    applyPresetOnLaunch: { section: "preset", label: () => $_("app.params.applyPresetOnLaunch"), fmt: onOff },
    objectsPerUpdate: { section: "alife", label: () => $_("app.params.objectsPerUpdate"), techKey: "objects_per_update" },
    positionUpdateIntervalMs: { section: "alife", label: () => $_("app.params.positionUpdateIntervalMs"), techKey: "position_update_interval" },
    processTime: { section: "alife", label: () => $_("app.params.processTime"), techKey: "process_time" },
    switchDistance: { section: "alife", label: () => $_("app.params.switchDistance"), techKey: "switch_distance" },
  };
  const KEYS = Object.keys(FIELDS) as Key[];

  function fpsLabel(limit: number): string {
    return limit === FPS_LIMIT_UNLIMITED ? $_("app.params.fpsLimitUnlimited") : String(limit);
  }

  let changedKeys = $derived(loaded ? KEYS.filter((k) => form[k] !== initial[k]) : []);
  let dirty = $derived(changedKeys.map((k) => ({ id: k, label: FIELDS[k].label() })));

  const isChanged = (k: Key) => changedKeys.includes(k);
  const was = (k: Key) => {
    const f = FIELDS[k];
    return f.fmt ? f.fmt(initial[k]) : String(initial[k]);
  };
  const sectionChanged = (s: string) => changedKeys.some((k) => FIELDS[k].section === s);
  const sectionKeys = (s: string) => KEYS.filter((k) => FIELDS[k].section === s);

  function resetSection(s: string) {
    for (const k of sectionKeys(s)) (form as any)[k] = initial[k];
  }

  function revert() {
    form = { ...initial };
    showMaxPerfWarning = false;
  }

  // Preset alife values come as strings from the index — parse, fall back to
  // the default and clamp into the UI range (a value beyond max would push
  // the slider thumb outside the track).
  function num(raw: unknown, key: keyof typeof ALIFE_DEFAULTS): number {
    const range = ALIFE_RANGES[key];
    const parsed = typeof raw === "string" ? Number(raw) : raw;
    const value = typeof parsed === "number" && Number.isFinite(parsed) ? parsed : ALIFE_DEFAULTS[key];
    return Math.min(range.max, Math.max(range.min, value));
  }

  // Selecting a preset resets manual alife edits to the preset's values;
  // keys missing from the preset fall back to the defaults.
  function applyPresetToAlifeControls() {
    const alife = presets.find((p) => p.id === form.selectedPresetId)?.alife ?? {};
    form.objectsPerUpdate = num(alife.objects_per_update, "objects_per_update");
    form.positionUpdateIntervalMs = num(alife.position_update_interval_ms, "position_update_interval_ms");
    form.processTime = num(alife.process_time, "process_time");
    form.switchDistance = num(alife.switch_distance, "switch_distance");
  }

  // The "max performance" warning is an inline callout now (was a modal); "don't show again" keeps the same flag.
  function handlePresetChange(id: string) {
    form.selectedPresetId = id;
    applyPresetToAlifeControls();
    showMaxPerfWarning = id === MAX_PERFORMANCE_PRESET_ID && !$appConfig.hide_max_perf_preset_warning;
  }

  async function hideMaxPerfWarningForever() {
    hidingWarning = true;
    try {
      await invoke<void>("set_hide_max_perf_preset_warning", { value: true });
      appConfig.update((cfg) => ({ ...cfg, hide_max_perf_preset_warning: true }));
      showMaxPerfWarning = false;
    } catch (e) {
      console.error("set_hide_max_perf_preset_warning failed:", e);
    } finally {
      hidingWarning = false;
    }
  }

  async function handleSave() {
    if (saving) return;
    const f = form;
    const runParams = toRunParams(f);
    const written = { ...f };
    saving = true;
    try {
      const status = await invoke<RunParamsApplyStatus>("update_run_params", { runParams });
      const text = applyStatusText(status);
      initial = written;
      saveStatus = text ? { tone: "warn", text } : { tone: "ok", text: $_("ui.service.save.savedAt", { values: { time: new Date().toLocaleTimeString() } }) };
    } catch (e) {
      console.error("update_run_params failed:", e);
      saveStatus = { tone: "error", text: $_("app.runParams.apply.error") };
    } finally {
      saving = false;
    }
  }

  function toRunParams(f: Form): RunParams {
    return {
      cmd_params: f.launchArgs,
      check_spawner: f.useSpawner,
      check_wait_press_any_key: f.waitForKeypress,
      check_without_cache: f.noPrefetch,
      check_vsync: f.vsyncEnabled,
      rs_fps_limit: f.selectedFpsLimit,
      check_no_staging: f.noStaging,
      windowed_mode: f.windowedMode,
      ui_debug: f.uiDebug,
      checks: f.checks,
      debug_spawn: f.debugSpawn,
      vid_mode: f.selectedResolution,
      lang: langMap.getKey(f.selectedLang) || LangType.Rus,
      render: renderersMap.getKey(f.selectedRenderer) || RenderType.RendererR4,
      fov: f.fov,
      hud_fov: Number(Number(f.hudFov / 100).toFixed(2)),
      god_mode: f.godMode,
      unlimited_ammo: f.unlimitedAmmo,
      show_fps: f.showFps,
      show_ids: f.showIds,
      font_legacy: f.fontLegacy,
      scope_type: scopesMap.getKey(f.selectedScope) || ScopeType.Scopes2dStatic,
      selected_preset_id: f.selectedPresetId,
      apply_preset_on_launch: f.applyPresetOnLaunch,
      alife_objects_per_update: f.objectsPerUpdate,
      alife_position_update_interval_ms: f.positionUpdateIntervalMs,
      alife_process_time: f.processTime,
      alife_switch_distance: f.switchDistance,
      alife_overrides_initialized: true,
    };
  }

  function formFromRunParams(rp: RunParams, vidModes: string[]): Form {
    return {
      ...defaults(),
      launchArgs: rp.cmd_params,
      useSpawner: rp.check_spawner,
      waitForKeypress: rp.check_wait_press_any_key,
      noPrefetch: rp.check_without_cache,
      vsyncEnabled: rp.check_vsync,
      // An unknown saved value (hand-edited config) would leave the select
      // blank — fall back to the default so the next save writes a valid one.
      selectedFpsLimit: FPS_LIMIT_OPTIONS.includes(rp.rs_fps_limit) ? rp.rs_fps_limit : FPS_LIMIT_DEFAULT,
      noStaging: rp.check_no_staging,
      windowedMode: rp.windowed_mode,
      uiDebug: rp.ui_debug,
      checks: rp.checks,
      debugSpawn: rp.debug_spawn,
      // An empty/unknown saved value left the select blank, and saving then
      // wrote an empty vid_mode — default to the best mode (list is sorted best-first).
      selectedResolution: vidModes.includes(rp.vid_mode) ? rp.vid_mode : (vidModes[0] ?? rp.vid_mode),
      selectedLang: langMap.getValue(rp.lang as LangType)!,
      selectedRenderer: renderersMap.getValue(rp.render as RenderType)!,
      fov: rp.fov,
      hudFov: Math.round(rp.hud_fov * 100),
      godMode: rp.god_mode,
      unlimitedAmmo: rp.unlimited_ammo,
      showFps: rp.show_fps,
      showIds: rp.show_ids,
      fontLegacy: rp.font_legacy,
      selectedScope: scopesMap.getValue(rp.scope_type as ScopeType)!,
      selectedPresetId: rp.selected_preset_id || "",
      applyPresetOnLaunch: rp.apply_preset_on_launch,
      objectsPerUpdate: num(rp.alife_objects_per_update, "objects_per_update"),
      positionUpdateIntervalMs: num(rp.alife_position_update_interval_ms, "position_update_interval_ms"),
      processTime: num(rp.alife_process_time, "process_time"),
      switchDistance: num(rp.alife_switch_distance, "switch_distance"),
    };
  }

  // ---- Preview of the command line (stage 9 A13): the engine arguments of the form as it is now ----
  let previewArgs = $state<string[]>([]);
  $effect(() => {
    const params = toRunParams(form);
    const t = setTimeout(() => {
      invoke<string[]>("preview_run_params", { params })
        .then((a) => (previewArgs = a))
        .catch((e) => console.error("preview_run_params:", e));
    }, 150);
    return () => clearTimeout(t);
  });

  // ---- The player's own presets (stage 9 A13): named copies of every run param ----
  type MyPreset = { name: string; params: RunParams };
  let myPresets = $state<MyPreset[]>([]);
  let presetName = $state("");
  let mineError = $state("");
  let confirmDeleteMine = $state<string | null>(null);
  $effect(() => {
    if ($configReady) {
      invoke<MyPreset[]>("get_run_presets")
        .then((list) => (myPresets = list))
        .catch((e) => console.error("get_run_presets:", e));
    }
  });
  function applyMyPreset(p: MyPreset) {
    // Fills the form; nothing is written until "Save" (the usual dirty state shows the difference).
    form = formFromRunParams(p.params, resolutions);
    presetName = p.name;
  }
  async function saveMyPreset() {
    mineError = "";
    try {
      myPresets = await invoke<MyPreset[]>("save_run_preset", { name: presetName, params: toRunParams(form) });
    } catch (e) {
      mineError = String(e).includes("RUN_PRESET_BAD_NAME") ? $_("ui.service.rp.mineBadName") : String(e);
    }
  }
  async function deleteMyPreset(name: string) {
    confirmDeleteMine = null;
    try {
      myPresets = await invoke<MyPreset[]>("delete_run_preset", { name });
    } catch (e) {
      mineError = String(e);
    }
  }

  $effect(() => {
    if ($configReady) {
      Promise.all([invoke<AppConfig>("get_config"), invoke<IndexPreset[]>("get_presets")]).then(([config, loadedPresets]) => {
        presets = loadedPresets;
        resolutions = config.vid_modes;
        const rp = config.run_params;
        const next: Form = formFromRunParams(rp, config.vid_modes);
        form = next;
        // Migration: a config saved before the overrides existed keeps the
        // preset's values in the controls until the first explicit save, so
        // what the user sees matches what actually goes into alife.ltx.
        if (!rp.alife_overrides_initialized && form.selectedPresetId) {
          applyPresetToAlifeControls();
        }
        initial = { ...form };
        loaded = true;
        // Browser mock only (`?demoDirty=1`): a few unsaved edits for UI screenshots.
        if (import.meta.env.MODE === "mock" && new URLSearchParams(window.location.search).has("demoDirty")) {
          form.fov = form.fov + 15;
          form.selectedFpsLimit = FPS_LIMIT_OPTIONS.find((l) => l !== form.selectedFpsLimit) ?? form.selectedFpsLimit;
          form.useSpawner = !form.useSpawner;
          form.objectsPerUpdate = Math.min(ALIFE_RANGES.objects_per_update.max, form.objectsPerUpdate + 10);
        }
      });
    }
  });

  // Reload the preset list once the release index refresh finishes — the
  // fresh index may carry new/updated presets. Only the dropdown list is
  // refreshed; form fields keep their current values.
  $effect(() => {
    if ($startupState.releases.status === "ok") {
      invoke<IndexPreset[]>("get_presets")
        .then((loadedPresets) => {
          presets = loadedPresets;
        })
        .catch((e) => console.error("get_presets refresh failed:", e));
    }
  });

  let presetItems = $derived(presets.map((p) => ({ value: p.id, label: $_(`app.presets.${p.id}`) })));
  let presetActions = $derived<BarAction[]>([
    {
      id: "resetAlife",
      label: $_("ui.service.rp.resetAlife"),
      icon: RotateCcw,
      disabled: !form.selectedPresetId || presets.length === 0,
      title: $_("ui.service.rp.resetAlifeHint"),
      onclick: applyPresetToAlifeControls,
    },
  ]);

  const SECTIONS = ["mine", "args", "screen", "lang", "camera", "loading", "debug", "cheats", "alife"] as const;
  const sectionTitle = (s: string) => $_(`ui.service.rp.s.${s}`);
  let nav = $derived<NavItem[]>(
    SECTIONS.map((s) => ({
      id: s,
      label: sectionTitle(s),
      count: sectionKeys(s).length,
      changed: sectionChanged(s),
    })),
  );
  let langOptions = $derived([...langMap].map(([, name]) => ({ value: name, label: name })));
</script>

<SettingsPage
  over={$_("ui.service.over.game", { values: { version: $selectedVersion ?? "—" } })}
  title={$_("ui.nav.runParams")}
  subtitle={$_("ui.service.rp.subtitle")}
  saveMode="explicit"
  {nav}
  searchable
  searchPlaceholder={$_("ui.service.rp.search")}
  bind:query
  changedFilter
  bind:onlyChanged
  {dirty}
  onSave={handleSave}
  onRevert={revert}
  {saving}
  status={saveStatus}
  loading={!loaded}>
  {#snippet bar()}
    <ProfileBar
      caption={$_("ui.service.rp.preset")}
      items={presetItems}
      value={form.selectedPresetId}
      placeholder={$_("app.presets.placeholder")}
      onchange={handlePresetChange}
      selectTitle={presets.length === 0 ? $_("ui.service.rp.noPresets") : undefined}
      actions={presetActions}>
      {#snippet extra()}
        <Toggle bind:checked={form.applyPresetOnLaunch} label={$_("app.params.applyPresetOnLaunch")} />
        {#if isChanged("selectedPresetId") || isChanged("applyPresetOnLaunch")}<span class="mk" title={$_("ui.service.page.changed")}></span>{/if}
      {/snippet}
      {#snippet below()}
        {#if loaded && presets.length === 0}
          <span class="note">{$_("ui.service.rp.noPresets")}</span>
        {/if}
        {#if showMaxPerfWarning}
          <Callout tone="warn" text={$_("app.dlg.presetMaxPerformanceWarning")} onclose={() => (showMaxPerfWarning = false)}>
            {#snippet actions()}
              <UiButton size="sm" loading={hidingWarning} onclick={hideMaxPerfWarningForever}>{$_("app.dlg.dontShowAgain")}</UiButton>
            {/snippet}
          </Callout>
        {/if}
      {/snippet}
    </ProfileBar>
  {/snippet}

  {#snippet aside()}
    <div class="aside-box">
      <h3 class="ui-caption">{$_("ui.service.page.changes", { values: { count: changedKeys.length } })}</h3>
      {#if changedKeys.length === 0}
        <p class="dim">{$_("ui.service.save.clean")}</p>
      {:else}
        <ul class="chg">
          {#each changedKeys as k (k)}
            <li>
              <span class="cl">{FIELDS[k].label()}</span>
              <span class="cv"><s>{was(k)}</s> → <b>{FIELDS[k].fmt ? FIELDS[k].fmt!(form[k]) : String(form[k])}</b></span>
            </li>
          {/each}
        </ul>
      {/if}
      <p class="dim small">{$_("ui.service.rp.asideHint")}</p>
    </div>
  {/snippet}

  {#if !$selectedVersion}
    <Callout tone="warn" text={$_("app.runParams.apply.noVersion")} />
  {/if}

  <Section id="mine" title={sectionTitle("mine")} hint={$_("ui.service.rp.mineHint")} count={myPresets.length} filterable={false}>
    <div class="mine">
      {#each myPresets as p (p.name)}
        <div class="mine-row">
          <span class="mine-name">{p.name}</span>
          {#if confirmDeleteMine === p.name}
            <span class="dim">{$_("ui.service.rp.mineDeleteConfirm")}</span>
            <UiButton size="sm" variant="outline-danger" onclick={() => deleteMyPreset(p.name)}>{$_("app.dlg.yes")}</UiButton>
            <UiButton size="sm" variant="ghost" onclick={() => (confirmDeleteMine = null)}>{$_("app.dlg.no")}</UiButton>
          {:else}
            <UiButton size="sm" onclick={() => applyMyPreset(p)}>{$_("ui.service.rp.mineApply")}</UiButton>
            <UiButton size="sm" variant="ghost" onclick={() => (confirmDeleteMine = p.name)}>{$_("ui.service.rp.mineDelete")}</UiButton>
          {/if}
        </div>
      {:else}
        <span class="dim">{$_("ui.service.rp.mineEmpty")}</span>
      {/each}
      <div class="mine-save">
        <input type="text" class="ui-input" maxlength="60" bind:value={presetName} placeholder={$_("ui.service.rp.mineName")} />
        <UiButton disabled={!presetName.trim()} onclick={saveMyPreset}>{$_("ui.service.rp.mineSave")}</UiButton>
      </div>
      {#if mineError}<span class="err">{mineError}</span>{/if}
    </div>
  </Section>

  <Section id="args" title={sectionTitle("args")} hint={$_("ui.service.rp.argsHint")} changed={sectionChanged("args")}>
    <FieldRow label={FIELDS.launchArgs.label()} keywords="cmd_params" changed={isChanged("launchArgs")} initial={was("launchArgs")} layout="stack">
      <div class="args">
        <input type="text" class="ui-input ui-mono" bind:value={form.launchArgs} placeholder={$_("app.labels.runparams_holder")} />
        <UiButton size="md" icon={Eraser} disabled={!form.launchArgs} onclick={() => (form.launchArgs = "")}>{$_("app.btn.clear")}</UiButton>
      </div>
    </FieldRow>
    <div class="preview" title={$_("ui.service.rp.previewHint")}>
      <span class="dim">{$_("ui.service.rp.preview")}</span>
      <code class="ui-mono">{previewArgs.length ? previewArgs.join(" ") : "—"}</code>
    </div>
  </Section>

  <Section id="screen" title={sectionTitle("screen")} count={sectionKeys("screen").length} changed={sectionChanged("screen")}>
    {#snippet actions()}{@render resetBtn("screen")}{/snippet}
    <FieldRow label={FIELDS.selectedResolution.label()} keywords="vid_mode" changed={isChanged("selectedResolution")} initial={was("selectedResolution")}>
      <select class="ui-select ctl" bind:value={form.selectedResolution}>
        {#each resolutions as res (res)}
          <option value={res}>{res}</option>
        {/each}
      </select>
    </FieldRow>
    {@render toggleRow("windowedMode")}
    <FieldRow label={FIELDS.selectedRenderer.label()} keywords="renderer" changed={isChanged("selectedRenderer")} initial={was("selectedRenderer")}>
      <select class="ui-select ctl" bind:value={form.selectedRenderer}>
        {#each [...renderersMap] as [, name] (name)}
          <option value={name}>{$_(`app.renderer.${name}`)}</option>
        {/each}
      </select>
    </FieldRow>
    <FieldRow label={FIELDS.selectedFpsLimit.label()} techKey="rs_fps_limit" changed={isChanged("selectedFpsLimit")} initial={was("selectedFpsLimit")}>
      <select class="ui-select ctl" bind:value={form.selectedFpsLimit}>
        {#each FPS_LIMIT_OPTIONS as limit (limit)}
          <option value={limit}>{fpsLabel(limit)}</option>
        {/each}
      </select>
    </FieldRow>
    {@render toggleRow("vsyncEnabled")}
  </Section>

  <Section id="lang" title={sectionTitle("lang")} count={sectionKeys("lang").length} changed={sectionChanged("lang")}>
    {#snippet actions()}{@render resetBtn("lang")}{/snippet}
    <FieldRow label={FIELDS.selectedLang.label()} changed={isChanged("selectedLang")} initial={was("selectedLang")}>
      <Segmented options={langOptions} bind:value={form.selectedLang} />
    </FieldRow>
    {@render toggleRow("fontLegacy")}
  </Section>

  <Section id="camera" title={sectionTitle("camera")} count={sectionKeys("camera").length} changed={sectionChanged("camera")}>
    {#snippet actions()}{@render resetBtn("camera")}{/snippet}
    <FieldRow label={FIELDS.fov.label()} keywords="fov" changed={isChanged("fov")} initial={was("fov")}>
      <Slider bind:value={form.fov} min={50} max={200} step={1} />
    </FieldRow>
    <FieldRow label={FIELDS.hudFov.label()} keywords="hud_fov" changed={isChanged("hudFov")} initial={was("hudFov")}>
      <Slider bind:value={form.hudFov} min={10} max={100} step={1} />
    </FieldRow>
    <FieldRow label={FIELDS.selectedScope.label()} keywords="g_3d_scopes" changed={isChanged("selectedScope")} initial={was("selectedScope")} layout="stack">
      <select class="ui-select ctl" bind:value={form.selectedScope}>
        {#each [...scopesMap] as [, name] (name)}
          <option value={name}>{$_(`app.scopes.${name}`)}</option>
        {/each}
      </select>
      {#snippet extra()}
        <img src={`/static/g_3d_scopes/${form.selectedScope}.png`} alt={$_(`app.scopes.${form.selectedScope}`)} class="scope-img" />
      {/snippet}
    </FieldRow>
  </Section>

  <Section id="loading" title={sectionTitle("loading")} count={sectionKeys("loading").length} changed={sectionChanged("loading")}>
    {#snippet actions()}{@render resetBtn("loading")}{/snippet}
    {@render toggleRow("waitForKeypress")}
    {@render toggleRow("noStaging")}
    {@render toggleRow("noPrefetch")}
  </Section>

  <Section id="debug" title={sectionTitle("debug")} count={sectionKeys("debug").length} changed={sectionChanged("debug")}>
    {#snippet actions()}{@render resetBtn("debug")}{/snippet}
    {@render toggleRow("useSpawner")}
    {@render toggleRow("uiDebug")}
    {@render toggleRow("checks", $_("ui.service.rp.checksHint"))}
    {@render toggleRow("debugSpawn")}
    {@render toggleRow("showFps")}
    {@render toggleRow("showIds")}
  </Section>

  <Section id="cheats" title={sectionTitle("cheats")} count={sectionKeys("cheats").length} changed={sectionChanged("cheats")}>
    {#snippet actions()}{@render resetBtn("cheats")}{/snippet}
    {@render toggleRow("godMode")}
    {@render toggleRow("unlimitedAmmo")}
  </Section>

  <Section
    id="alife"
    title={sectionTitle("alife")}
    count={sectionKeys("alife").length}
    changed={sectionChanged("alife")}
    hint={form.applyPresetOnLaunch ? $_("app.params.alifeNote") : $_("app.params.alifeDisabledNote")}>
    {#snippet actions()}{@render resetBtn("alife")}{/snippet}
    {@render sliderRow("objectsPerUpdate", ALIFE_RANGES.objects_per_update)}
    {@render sliderRow("positionUpdateIntervalMs", ALIFE_RANGES.position_update_interval_ms)}
    {@render sliderRow("processTime", ALIFE_RANGES.process_time)}
    {@render sliderRow("switchDistance", ALIFE_RANGES.switch_distance)}
  </Section>
</SettingsPage>

{#snippet toggleRow(k: Key, hint?: string)}
  <FieldRow label={FIELDS[k].label()} techKey={FIELDS[k].techKey} {hint} changed={isChanged(k)} initial={was(k)}>
    <Toggle checked={form[k] as boolean} onchange={(v) => ((form as any)[k] = v)} />
  </FieldRow>
{/snippet}

{#snippet sliderRow(k: Key, range: { min: number; max: number; step: number })}
  <FieldRow label={FIELDS[k].label()} techKey={FIELDS[k].techKey} changed={isChanged(k)} initial={was(k)}>
    <Slider value={form[k] as number} onchange={(v) => ((form as any)[k] = v)} min={range.min} max={range.max} step={range.step} />
  </FieldRow>
{/snippet}

{#snippet resetBtn(s: string)}
  {#if sectionChanged(s)}
    <button class="ui-link small" onclick={() => resetSection(s)}>{$_("ui.service.page.resetSection")}</button>
  {/if}
{/snippet}

<style>
  .ctl {
    width: 260px;
    max-width: 100%;
  }
  .args {
    display: flex;
    gap: 8px;
    width: 100%;
  }
  .args input {
    flex: 1;
    min-width: 0;
  }
  .scope-img {
    width: 160px;
    height: 160px;
    object-fit: contain;
    border: 1px solid var(--c-line);
    background: rgba(0, 0, 0, 0.35);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .note {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .mk {
    width: 6px;
    height: 6px;
    background: var(--c-text);
  }
  .aside-box {
    padding: 12px 14px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .chg {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .chg li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-left: 10px;
    border-left: 2px solid var(--c-line-2);
  }
  .cl {
    color: var(--c-text);
    font-size: var(--fs-sm);
  }
  .cv {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }
  .cv s {
    color: var(--c-text-3);
  }
  .cv b {
    color: var(--c-blue);
    font-weight: 500;
  }
  .dim {
    margin: 0;
    color: var(--c-text-3);
  }
  .mine {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 6px 0;
  }
  .mine-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .mine-name {
    flex: 1;
    min-width: 0;
    color: var(--c-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mine-save {
    display: flex;
    gap: 8px;
    margin-top: 4px;
  }
  .mine-save .ui-input {
    flex: 1;
    max-width: 320px;
  }
  .preview {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 6px 0 10px;
    font-size: var(--fs-sm);
    min-width: 0;
  }
  .preview code {
    color: var(--c-amber-hi);
    overflow-wrap: anywhere;
  }
  .err {
    color: var(--c-red-hi);
    font-size: var(--fs-sm);
  }
</style>
