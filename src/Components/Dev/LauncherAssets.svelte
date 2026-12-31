<script lang="ts">
  // Dev tool: copy the launcher release assets from GitHub into GitLab (by hand, one
  // asset at a time or all of them). For the case the GitLab CI minutes are over and the
  // launcher release exists only on GitHub. The backend mirrors the selected assets into
  // the GitLab launcher project (Generic Packages + release links) and re-publishes the
  // release index, so the GitLab provider gives players the same launcher.
  import { onMount, onDestroy } from "svelte";
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { Alert, ProgressBar, UiButton } from "../../ui";
  import { translateBackendError } from "../../lib/errorCodes";

  type LauncherSourceAsset = {
    name: string;
    size: number;
    sha256: string | null;
    platform: string;
    arch: string | null;
    on_gitlab: boolean;
  };
  type LauncherSourceVersion = { version: string; assets: LauncherSourceAsset[]; gitlab_release: boolean };
  type MirrorResult = { uploaded: number; skipped: number; index_republished: boolean; index_error: string | null };
  type MirrorLog = { tag: string; line: string };
  type MirrorProgress = {
    tag: string;
    name: string;
    phase: string;
    done: number;
    total: number;
    file_index: number;
    files_total: number;
  };

  let versions = $state<LauncherSourceVersion[]>([]);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let selectedVersion = $state<string | null>(null);
  let checked = $state<Record<string, boolean>>({});
  let running = $state(false);
  let error = $state<string | null>(null);
  let result = $state<MirrorResult | null>(null);
  let log = $state<string[]>([]);
  let progress = $state<Record<string, MirrorProgress>>({});
  let logBox: HTMLDivElement | undefined = $state();
  let unlisteners: UnlistenFn[] = [];

  let current = $derived(versions.find((v) => v.version === selectedVersion) ?? null);
  let chosen = $derived(current ? current.assets.filter((a) => checked[a.name]).map((a) => a.name) : []);
  let canMirror = $derived(!running && !loading && chosen.length > 0);

  function selectVersion(v: LauncherSourceVersion) {
    if (running) return;
    selectedVersion = v.version;
    result = null;
    error = null;
    // Default: everything that is not on GitLab yet with the same size.
    const next: Record<string, boolean> = {};
    for (const a of v.assets) next[a.name] = !a.on_gitlab;
    checked = next;
  }

  function toggle(name: string) {
    if (running) return;
    checked = { ...checked, [name]: !checked[name] };
  }

  function mb(bytes: number): string {
    return `${(bytes / 1048576).toFixed(1)} MB`;
  }

  function percent(p: MirrorProgress | undefined): number {
    if (!p || p.total <= 0) return 0;
    return Math.min(100, (p.done / p.total) * 100);
  }

  function platformLabel(a: LauncherSourceAsset): string {
    return a.arch ? `${a.platform} · ${a.arch}` : `${a.platform} · universal`;
  }

  async function load(force: boolean) {
    loading = true;
    loadError = null;
    try {
      const list = await invoke<LauncherSourceVersion[]>("list_launcher_source_versions", { force });
      versions = list ?? [];
      const keep = versions.find((v) => v.version === selectedVersion);
      if (keep) selectVersion(keep);
      else if (versions.length > 0) selectVersion(versions[0]);
      else selectedVersion = null;
    } catch (e) {
      loadError = translateBackendError(e, $_);
    } finally {
      loading = false;
    }
  }

  async function mirror() {
    if (!canMirror || !selectedVersion) return;
    running = true;
    error = null;
    result = null;
    progress = {};
    log = [];
    try {
      const res = await invoke<MirrorResult>("mirror_launcher_assets", {
        tag: selectedVersion,
        names: chosen,
      });
      // Refresh the "on GitLab" marks after the upload; selectVersion() clears the
      // result, so the summary is set afterwards.
      await load(true);
      result = res;
    } catch (e) {
      error = translateBackendError(e, $_);
    } finally {
      running = false;
    }
  }

  onMount(async () => {
    unlisteners.push(
      await listen<MirrorLog>("launcher-mirror-log", (e) => {
        log = [...log, e.payload.line];
        queueMicrotask(() => {
          if (logBox) logBox.scrollTop = logBox.scrollHeight;
        });
      }),
    );
    unlisteners.push(
      await listen<MirrorProgress>("launcher-mirror-progress", (e) => {
        progress = { ...progress, [e.payload.name]: e.payload };
      }),
    );
    await load(false);
  });

  onDestroy(() => {
    for (const u of unlisteners) u();
  });
</script>

<div class="lm">
  <div class="head">
    <div>
      <div class="ui-caption">{$_("ui.dev.launcherMirror.title")}</div>
      <div class="ui-muted">{$_("ui.dev.launcherMirror.hint")}</div>
    </div>
    <UiButton size="sm" disabled={running || loading} onclick={() => load(true)}>
      {$_("ui.dev.launcherMirror.refresh")}
    </UiButton>
  </div>

  {#if loading && versions.length === 0}
    <div class="state">
      <ProgressBar value={null} height={3} />
    </div>
  {:else if loadError}
    <Alert tone="error" compact title={$_("ui.dev.launcherMirror.loadFailed")} text={loadError} />
  {:else if versions.length === 0}
    <div class="state ui-muted">{$_("ui.dev.launcherMirror.noVersions")}</div>
  {:else}
    <div class="cols">
      <div class="versions">
        <div class="gtitle">{$_("ui.dev.launcherMirror.versionsTitle")}</div>
        {#each versions as v (v.version)}
          <label class="ui-check vrow" class:on={selectedVersion === v.version}>
            <input type="radio" name="launcher-mirror-version" value={v.version} checked={selectedVersion === v.version} onchange={() => selectVersion(v)} disabled={running} />
            <span class="vtag">{v.version}</span>
            <span class="vassets" class:ok={v.gitlab_release}>
              {v.gitlab_release ? $_("ui.dev.launcherMirror.releaseOnGitlab") : $_("ui.dev.launcherMirror.releaseMissing")}
            </span>
          </label>
        {/each}
      </div>

      <div class="assets">
        {#if current}
          <div class="gtitle">{$_("ui.dev.launcherMirror.assetsTitle")}</div>
          {#each current.assets as a (a.name)}
            <label class="ui-check arow" class:on={checked[a.name]}>
              <input type="checkbox" checked={!!checked[a.name]} onchange={() => toggle(a.name)} disabled={running} />
              <span class="aname ui-mono" title={a.name}>{a.name}</span>
              <span class="aplat">{$_(`ui.dev.launcherMirror.platform.${a.platform}`)} · {a.arch ?? $_("ui.dev.launcherMirror.universal")}</span>
              <span class="asize">{mb(a.size)}</span>
              {#if a.on_gitlab}
                <span class="badge ok">{$_("ui.dev.launcherMirror.onGitlab")}</span>
              {/if}
            </label>
          {/each}

          <div class="actions">
            <UiButton disabled={!canMirror} onclick={mirror}>
              {$_("ui.dev.launcherMirror.mirror")} ({chosen.length})
            </UiButton>
            <span class="ui-muted selhint">{$_("ui.dev.launcherMirror.selectionHint")}</span>
          </div>
        {/if}
      </div>
    </div>

    {#if error}
      <Alert tone="error" compact title={$_("ui.dev.launcherMirror.failed")} text={error} />
    {/if}

    {#if running}
      <div class="files">
        {#each Object.values(progress).filter((p) => p.file_index > 0 || p.done > 0) as p (p.name)}
          <div class="pfile">
            <span class="pname ui-mono" title={p.name}>{p.name}</span>
            <span class="pphase ui-muted">{$_(`ui.dev.launcherMirror.phase.${p.phase}`)}</span>
            <ProgressBar value={percent(p)} height={3} />
          </div>
        {/each}
      </div>
    {/if}

    {#if log.length > 0}
      <div class="log" bind:this={logBox}>
        {#each log as line, i (i)}
          <div class="line">{line}</div>
        {/each}
      </div>
    {/if}

    {#if result}
      <Alert tone="ok" compact text={$_("ui.dev.launcherMirror.done", { values: { uploaded: result.uploaded, skipped: result.skipped } })} />
      {#if result.index_republished}
        <Alert tone="ok" compact text={$_("ui.dev.launcherMirror.indexRepublished")} />
      {:else if result.index_error}
        <Alert tone="error" compact title={$_("ui.dev.launcherMirror.indexFailed")} text={result.index_error} />
      {/if}
    {/if}
  {/if}
</div>

<style>
  .lm {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px 18px;
    min-height: 0;
    overflow: auto;
  }
  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }
  .state {
    padding: 8px 0;
  }
  .cols {
    display: grid;
    grid-template-columns: 260px 1fr;
    gap: 16px;
    align-items: start;
  }
  .gtitle {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    opacity: 0.6;
    margin-bottom: 6px;
  }
  .vrow,
  .arow {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    border-radius: 4px;
    cursor: pointer;
  }
  .vrow.on,
  .arow.on {
    background: rgba(255, 255, 255, 0.06);
  }
  .vtag {
    font-family: monospace;
    font-size: 12px;
  }
  .vassets {
    margin-left: auto;
    font-size: 11px;
    opacity: 0.65;
  }
  .vassets.ok {
    color: #7bc47f;
    opacity: 0.9;
  }
  .aname {
    font-size: 12px;
    min-width: 190px;
  }
  .aplat {
    font-size: 11px;
    opacity: 0.65;
  }
  .asize {
    font-size: 11px;
    opacity: 0.65;
    margin-left: auto;
  }
  .badge.ok {
    font-size: 10px;
    color: #7bc47f;
    border: 1px solid rgba(123, 196, 127, 0.4);
    border-radius: 3px;
    padding: 0 4px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
  }
  .selhint {
    font-size: 11px;
  }
  .files {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .pfile {
    display: grid;
    grid-template-columns: 220px 90px 1fr;
    gap: 10px;
    align-items: center;
  }
  .pname {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pphase {
    font-size: 11px;
  }
  .log {
    max-height: 220px;
    overflow: auto;
    background: rgba(0, 0, 0, 0.35);
    border-radius: 4px;
    padding: 8px 10px;
    font-family: monospace;
    font-size: 11px;
    line-height: 1.5;
    white-space: pre-wrap;
  }
  .line {
    opacity: 0.85;
  }
</style>
