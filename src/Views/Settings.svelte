<script lang="ts">
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { sep } from "@tauri-apps/api/path";
  import { getVersion } from "@tauri-apps/api/app";
  import { RefreshCw } from "lucide-svelte";
  import { appConfig, updateConfig, configReady, radioApiProvider, providers, startupState } from "../store/main";
  import { choosePath } from "../utils/path";
  import { updateEachVersion } from "../store/upload";
  import { switchProvider, pingProvider, getBackendProviderSwitch, setBackendProviderSwitch } from "../lib/providers";

  import { Badge, UiButton } from "../ui";
  import { SettingsPage, Section, FieldRow, Callout, PathField, CopyField, Slider, type SaveStatus } from "../ui/settings";

  let uuid = $state("");
  let providerSwitchError = $state("");
  let pingingProvider = $state<string | null>(null);
  let appVersion = $state("");
  /// Last automatic write (paths, provider): shown in the save line.
  let lastSaved = $state<SaveStatus>(null);

  function markSaved() {
    lastSaved = { tone: "ok", text: $_("ui.service.save.savedAt", { values: { time: new Date().toLocaleTimeString() } }) };
  }

  async function selectInstallPath() {
    // choosePath resolves to undefined when the dialog is cancelled; without
    // this guard the code below still rewrote installed_path of EVERY version
    // from the default, wiping per-version custom paths.
    const picked = await choosePath((selected) => updateConfig("default_installed_path", selected));
    if (!picked) return;
    await invoke<void>("set_default_install_path", { path: $appConfig?.default_installed_path });
    const s = await sep();

    updateEachVersion((version) => {
      return {
        ...version,
        installed_path: `${$appConfig?.default_installed_path}${s}${version.path}`,
      };
    });
    markSaved();
  }
  async function selectDownloadPath() {
    const picked = await choosePath((selected) => updateConfig("default_download_path", selected));
    if (!picked) return;
    await invoke<void>("set_default_download_path", { path: $appConfig?.default_download_path });
    const s = await sep();

    updateEachVersion((version) => {
      return {
        ...version,
        download_path: `${$appConfig?.default_download_path}${s}${version.path}_data`,
      };
    });
    markSaved();
  }

  $effect(() => {
    if ($configReady) {
      invoke<AppConfig>("get_config").then((config) => {
        uuid = config.client_uuid;
      });
    }
  });

  // UI scale (webview zoom). Applied once the slider rests: zooming mid-drag moves the track under the cursor.
  const UI_SCALE_DEFAULT = 1;
  const UI_SCALE_APPLY_DELAY_MS = 400;
  let uiScale = $state(UI_SCALE_DEFAULT);
  let uiScaleSeeded = false;
  let uiScaleTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!uiScaleSeeded && $configReady && $appConfig) {
      uiScaleSeeded = true;
      uiScale = $appConfig.ui_scale ?? UI_SCALE_DEFAULT;
    }
  });
  // Leaving the page with a value still waiting for the slider to rest: apply it now, the slider already shows it.
  $effect(() => () => {
    if (uiScaleTimer === undefined) return;
    clearTimeout(uiScaleTimer);
    uiScaleTimer = undefined;
    void applyUiScale(uiScale);
  });

  function setUiScale(v: number, now = false) {
    uiScale = v;
    clearTimeout(uiScaleTimer);
    uiScaleTimer = setTimeout(
      () => {
        uiScaleTimer = undefined;
        void applyUiScale(v);
      },
      now ? 0 : UI_SCALE_APPLY_DELAY_MS,
    );
  }
  async function applyUiScale(v: number) {
    try {
      const applied = await invoke<number>("set_ui_scale", { scale: v });
      updateConfig("ui_scale", applied);
      markSaved();
    } catch (e) {
      console.error("set_ui_scale:", e);
    }
  }

  $effect(() => {
    getVersion()
      .then((v) => (appVersion = v))
      .catch(() => {});
  });

  // React to provider radio changes — centralized switch via lib/providers.ts.
  // Skip the initial run to avoid refetching on Settings mount.
  // Track the last value the effect acted on to prevent re-triggering from
  // the rollback `radioApiProvider.set(saved)` (R6 fix).
  // Also skip when the backend already switched (provider-fallback event, R7).
  let providerInitialized = false;
  let previousProvider: string | undefined;
  let lastEffectValue: string | undefined;
  $effect(() => {
    const provider = $radioApiProvider;
    if (!providerInitialized) {
      providerInitialized = true;
      previousProvider = provider;
      lastEffectValue = provider;
      return;
    }
    // Skip if this value was already processed (e.g. rollback from catch).
    if (provider === lastEffectValue) return;
    // Skip if the backend initiated this switch (provider-fallback event).
    // main.ts stores the expected provider id before radioApiProvider.set, so
    // only that exact value is skipped — a stale expectation can no longer eat
    // a real user switch (R7 / R11 fix).
    if (provider === getBackendProviderSwitch()) {
      setBackendProviderSwitch(null);
      previousProvider = provider;
      lastEffectValue = provider;
      return;
    }
    lastEffectValue = provider;
    // Clear error only at the start of a user-initiated switch, not on rollback.
    providerSwitchError = "";
    const saved = previousProvider;
    switchProvider(provider)
      .then(() => {
        previousProvider = provider;
        markSaved();
      })
      .catch(async () => {
        providerSwitchError = $_("app.settings.providerSwitchError");
        // Roll back the radio to the last known-good provider.
        if (saved) {
          lastEffectValue = saved;
          radioApiProvider.set(saved);
          // set_current_api_provider already cleared the cache and persisted the
          // new provider before the failure (which normally happens later, in
          // loadVersions), so the radio alone is not enough: without this the UI
          // shows one provider while the backend and config.json hold another.
          try {
            await invoke("set_current_api_provider", { provider: saved });
          } catch (e) {
            console.error("provider rollback failed:", e);
            providerSwitchError = $_("app.settings.providerRollbackError");
          }
        }
      });
  });

  async function handlePingProvider(id: string) {
    if (pingingProvider) return;
    pingingProvider = id;
    try {
      await pingProvider(id);
    } catch (e) {
      console.error("pingProvider failed:", e);
    } finally {
      pingingProvider = null;
    }
  }

  async function retryAllPings() {
    for (const [id] of $providers) await handlePingProvider(id);
  }

  let providerList = $derived([...$providers]);
  let allDown = $derived(providerList.length > 0 && $startupState.providers.status !== "pending" && providerList.every(([, s]) => !s.available));
</script>

<SettingsPage
  over={$_("ui.service.over.launcher")}
  title={$_("ui.nav.settings")}
  subtitle={$_("ui.service.st.subtitle")}
  saveMode="auto"
  colWidth={720}
  saveTitle={$_("ui.service.st.saveTitle")}
  saveText={$_("ui.service.st.saveText")}
  status={lastSaved}>
  {#snippet aside()}
    <div class="aside-box">
      <h3 class="ui-caption">{$_("ui.service.st.launcher")}</h3>
      <div class="kv"><span>{$_("ui.service.st.version")}</span><b class="ui-value">{appVersion || "—"}</b></div>
      <p class="dim">{$_("ui.service.st.langHint")}</p>
    </div>
  {/snippet}

  <Section id="servers" title={$_("ui.service.st.servers")} hint={$_("app.settings.servers")} filterable={false}>
    {#if allDown}
      <Callout tone="error" text={$_("ui.service.st.allDown")} action={{ label: $_("ui.common.retry"), onclick: retryAllPings, loading: !!pingingProvider }} />
    {/if}
    <div class="servers" role="radiogroup">
      {#each providerList as [id, stats] (id)}
        <div class="srv" class:on={$radioApiProvider === id} class:off={!stats.available}>
          <label class="ui-check">
            <input type="radio" name="provider" value={id} disabled={!stats.available} bind:group={$radioApiProvider} />
            <span class="name">{$_(`app.servers.${id}`)}</span>
          </label>
          <span class="ping">
            {#if stats.available}
              <Badge tone={(stats.latency_ms ?? 0) < 150 ? "green" : (stats.latency_ms ?? 0) < 400 ? "amber" : "red"}>{$_("ui.common.ms", { values: { value: stats.latency_ms ?? "?" } })}</Badge>
            {:else if $startupState.providers.status === "pending"}
              <span class="dim">{$_("app.settings.measuring")}</span>
            {:else}
              <Badge tone="red">{$_("app.settings.noAvailable")}</Badge>
            {/if}
          </span>
          <button class="ping-btn" title={$_("app.settings.retryPing")} aria-label={$_("app.settings.retryPing")} onclick={() => handlePingProvider(id)}>
            <span class:spin={pingingProvider === id}><RefreshCw size={14} strokeWidth={1.8} /></span>
          </button>
        </div>
      {/each}
    </div>
    {#if providerSwitchError}
      <Callout tone="error" text={providerSwitchError} />
    {/if}
  </Section>

  <Section id="interface" title={$_("ui.service.st.interface")} filterable={false}>
    <FieldRow label={$_("ui.service.st.uiScale")} hint={$_("ui.service.st.uiScaleHint")}>
      <div class="scale">
        <Slider value={uiScale} min={0.5} max={1.5} step={0.05} unit={$_("ui.service.st.uiScaleUnit")} onchange={(v) => setUiScale(v)} />
        <UiButton size="sm" variant="ghost" disabled={uiScale === UI_SCALE_DEFAULT} onclick={() => setUiScale(UI_SCALE_DEFAULT, true)}>
          {$_("ui.service.st.uiScaleReset")}
        </UiButton>
      </div>
    </FieldRow>
  </Section>

  <Section id="paths" title={$_("ui.service.st.paths")} filterable={false}>
    <FieldRow label={$_("app.download.defaultInstallPath")} hint={$_("ui.service.st.installHint")} layout="stack">
      <PathField value={$appConfig?.default_installed_path ?? ""} placeholder={$_("app.download.installPath")} onBrowse={selectInstallPath} />
    </FieldRow>
    <FieldRow label={$_("app.download.defaultDownloadDataPath")} hint={$_("ui.service.st.downloadHint")} layout="stack">
      <PathField value={$appConfig?.default_download_path ?? ""} placeholder={$_("app.download.downloadDataPath")} onBrowse={selectDownloadPath} />
    </FieldRow>
  </Section>

  <Section id="client" title={$_("ui.service.st.client")} filterable={false}>
    <FieldRow label={$_("app.settings.clientUuid")} hint={$_("ui.service.st.uuidHint")} layout="stack">
      <CopyField value={uuid} />
    </FieldRow>
  </Section>
</SettingsPage>

<style>
  .scale {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .servers {
    display: flex;
    flex-direction: column;
    padding: 4px 0;
  }
  .srv {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 4px 8px 4px 10px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .srv:last-child {
    border-bottom: none;
  }
  .srv.on {
    background: var(--c-active-row);
    box-shadow: inset 3px 0 0 var(--c-amber);
  }
  .srv.off .name {
    color: var(--c-text-3);
  }
  .name {
    color: var(--c-text);
  }
  .ping {
    display: inline-flex;
    align-items: center;
  }
  .ping-btn {
    display: inline-flex;
    padding: 5px;
    background: none;
    border: 1px solid transparent;
    color: var(--c-text-2);
    cursor: pointer;
  }
  .ping-btn:hover {
    color: var(--c-text);
    border-color: var(--c-line-2);
  }
  .spin {
    display: inline-flex;
    animation: st-spin 0.9s linear infinite;
  }
  @keyframes st-spin {
    to {
      transform: rotate(360deg);
    }
  }
  .dim {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
    margin: 0;
  }
  .aside-box {
    padding: 12px 14px;
    background: var(--c-panel);
    border: 1px solid var(--c-line);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .kv {
    display: flex;
    justify-content: space-between;
    color: var(--c-text-2);
  }
</style>
