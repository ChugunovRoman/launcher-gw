<script lang="ts">
  // SY-D4: first start, no installed version — "Getting started" in 3 steps on the home screen.
  import { _ } from "svelte-i18n";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { Check } from "lucide-svelte";
  import { UiButton, ProgressBar } from "../../ui";
  import { versions } from "../../store/upload";
  import { showDlgAddVersion, startupState } from "../../store/main";
  import { navigate, openSection } from "../../store/menu";
  import { loadVersions } from "../../lib/versions";
  import { formatBytes, onboardingVersion } from "../../lib/startup";

  const SHOWN = 3;
  let list = $derived($versions.slice(0, SHOWN));
  let current = $derived($versions.find((v) => v.name === $onboardingVersion) ?? $versions[0]);
  let downloading = $derived($versions.find((v) => v.inProgress));
  let retrying = $state(false);

  async function retry() {
    retrying = true;
    try {
      await loadVersions(true);
    } catch (e) {
      console.error("loadVersions:", e);
    } finally {
      retrying = false;
    }
  }
</script>

<section class="ob ui-chamfer" in:fly={{ y: 12, duration: 220, easing: cubicOut }}>
  <header>
    <h3 class="ui-caption">{$_("ui.home.onboarding.title")}</h3>
  </header>

  {#if downloading}
    <div class="dl">
      <div class="dl-head">
        <b>{downloading.name}</b>
        <span>{Math.round(downloading.downloadProgress ?? 0)}%</span>
      </div>
      <ProgressBar value={downloading.downloadProgress ?? 0} height={6} />
      <UiButton size="sm" onclick={() => navigate("version", { name: downloading!.name })}>{$_("ui.home.onboarding.details")}</UiButton>
    </div>
  {:else}
    <div class="steps">
      <div class="step">
        <div class="sh"><span class="num done"><Check size={13} strokeWidth={2.2} /></span>{$_("ui.home.onboarding.step1")}</div>
        {#if list.length === 0}
          <p class="ui-muted small">
            {$startupState.releases.status === "pending" ? $_("ui.common.loading") : $_("ui.home.onboarding.noList")}
          </p>
          {#if $startupState.releases.status !== "pending"}
            <UiButton size="sm" loading={retrying} onclick={retry}>{$_("ui.common.retry")}</UiButton>
          {/if}
        {:else}
          <div class="opts">
            {#each list as v (v.name)}
              <label class="opt ui-check" class:on={current?.name === v.name}>
                <input type="radio" name="ob-version" value={v.name} checked={current?.name === v.name} onchange={() => onboardingVersion.set(v.name)} />
                <span class="opt-t">
                  <b>{v.name}</b>
                  {#if v.manifest?.compressed_size}<small>{formatBytes(v.manifest.compressed_size)}</small>{/if}
                </span>
              </label>
            {/each}
          </div>
          <button class="ui-link small" onclick={() => openSection("versions")}>{$_("ui.home.onboarding.allVersions")}</button>
        {/if}
      </div>

      <div class="step">
        <div class="sh"><span class="num">2</span>{$_("ui.home.onboarding.step2")}</div>
        {#if current}
          <span class="path ui-mono" title={current.installed_path}>{current.installed_path}</span>
          <p class="ui-dim small">{$_("ui.home.onboarding.pathHint")}</p>
        {/if}
      </div>

      <div class="step">
        <div class="sh"><span class="num">3</span>{$_("ui.home.onboarding.step3")}</div>
        {#if current?.manifest}
          <dl>
            <dt>{$_("ui.home.onboarding.download")}</dt>
            <dd>{formatBytes(current.manifest.compressed_size)}</dd>
            <dt>{$_("ui.home.onboarding.onDisk")}</dt>
            <dd>{formatBytes(current.manifest.total_size)}</dd>
          </dl>
        {/if}
        <div class="grow"></div>
        <UiButton variant="primary" full disabled={!current} onclick={() => current && navigate("version", { name: current.name })}>
          {$_("ui.home.onboarding.downloadBtn")}
        </UiButton>
      </div>
    </div>
  {/if}

  <footer>
    <span class="ui-muted">{$_("ui.home.onboarding.installed")}</span>
    <button class="ui-link" onclick={() => showDlgAddVersion.set(true)}>{$_("ui.home.onboarding.addManual")}</button>
  </footer>
</section>

<style>
  .ob {
    --_fill: rgba(20, 22, 23, 0.9);
    --_cut: 0px;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    backdrop-filter: blur(6px);
  }
  .steps {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }
  .step {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--c-line);
    background: rgba(12, 13, 14, 0.5);
    min-width: 0;
  }
  .sh {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    font-size: var(--fs-lg);
  }
  .num {
    width: 22px;
    height: 22px;
    flex: none;
    display: inline-grid;
    place-items: center;
    border: 1px solid var(--c-line-2);
    font-size: var(--fs-sm);
  }
  .num.done {
    border-color: var(--c-amber);
    color: var(--c-amber-hi);
  }
  .opts {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .opt {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border: 1px solid var(--c-line);
    cursor: pointer;
  }
  .opt.on {
    border-color: var(--c-amber-line);
    background: var(--c-amber-bg);
  }
  .opt.ui-check {
    display: flex;
    color: var(--c-text);
  }
  .opt-t {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .opt-t b {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .opt-t small {
    color: var(--c-text-2);
  }
  .path {
    word-break: break-all;
    color: var(--c-text);
  }
  .small {
    font-size: var(--fs-sm);
    margin: 0;
    align-self: flex-start;
  }
  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 4px 8px;
    margin: 0;
  }
  dt {
    color: var(--c-text-2);
  }
  dd {
    margin: 0;
    font-weight: 600;
    text-align: right;
  }
  .grow {
    flex: 1;
  }
  .dl {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: flex-start;
  }
  .dl-head {
    width: 100%;
    display: flex;
    justify-content: space-between;
    font-size: var(--fs-lg);
  }
  footer {
    display: flex;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--c-line-soft);
    font-size: var(--fs-md);
  }
</style>
