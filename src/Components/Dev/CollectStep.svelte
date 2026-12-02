<script lang="ts">
  // Step 1 of "New patch": collect the patch from the game repos (or a folder). Logic lives in Releases.svelte.
  import { _ } from "svelte-i18n";
  import { Check } from "lucide-svelte";
  import { patchCollectProgress } from "../../store/patchUpload";
  import { factionFieldKey } from "../../lib/factionSettings";
  import { UiButton, ProgressBar, Alert, Badge } from "../../ui";
  import Field from "./Field.svelte";

  let {
    sourcePath,
    sourceMode,
    excludeText = $bindable(),
    collecting,
    result,
    error,
    feSelected,
    onchoose,
    onreset,
    oncollect,
    ontoggle,
    onshowFragment,
  }: {
    sourcePath: string;
    sourceMode: CollectMode | null;
    excludeText: string;
    collecting: boolean;
    result: PatchCollectResult | null;
    error: string;
    feSelected: Set<string>;
    onchoose: (e: Event) => void;
    onreset: () => void;
    oncollect: (e: Event) => void;
    ontoggle: (field: string) => void;
    onshowFragment: (e: Event) => void;
  } = $props();

  function modeLabel(mode: CollectMode | null): string {
    return mode === "folder" ? $_("app.releases.patch.mode.folder") : $_("app.releases.patch.mode.git");
  }
</script>

<div class="collect">
  <Field label={$_("app.releases.patch.source")}>
    <input type="text" readonly value={sourcePath} placeholder={$_("app.releases.patch.source")} class="ui-input" title={sourcePath} />
    <UiButton onclick={onchoose} disabled={collecting}>{$_("app.releases.browse")}</UiButton>
  </Field>
  {#if sourceMode}
    <div><Badge tone={sourceMode === "folder" ? "amber" : "blue"}>{modeLabel(sourceMode)}</Badge></div>
  {/if}

  <details class="masks">
    <summary>{$_("app.releases.patch.excludePatterns")} · {excludeText.split("\n").filter((l) => l.trim()).length}</summary>
    <textarea class="ui-input area" bind:value={excludeText} placeholder={$_("app.releases.patch.excludePatterns")} rows="6"></textarea>
    <div><UiButton size="sm" variant="ghost" onclick={onreset}>{$_("app.releases.patch.resetDefaults")}</UiButton></div>
  </details>

  <div class="go">
    <UiButton variant={result ? "secondary" : "primary"} onclick={oncollect} disabled={!sourcePath.trim()} loading={collecting}>
      {result ? $_("ui.dev.rel.recollect") : $_("app.releases.patch.collect")}
    </UiButton>
  </div>

  {#if collecting}
    <div class="progress">
      <ProgressBar value={null} height={3} />
      {#if $patchCollectProgress}
        {@const cp = $patchCollectProgress}
        <span>{$_(`app.releases.patch.collectStage.${cp.stage === "fe_fragment" ? "feFragment" : cp.stage}`)}</span>
        {#if cp.repos_total > 0 && cp.repo}
          <span>
            {$_("app.releases.patch.collectProgress", {
              values: { done: Math.min(cp.repos_done + 1, cp.repos_total), total: cp.repos_total, repo: cp.repo },
            })}
          </span>
        {/if}
        {#if cp.stage === "copy" && cp.files_total > 0}
          <span>{$_("app.releases.patch.collectFiles", { values: { done: cp.files_done, total: cp.files_total } })}</span>
        {/if}
      {/if}
    </div>
  {/if}

  {#if error}
    <Alert tone="error" title={$_("ui.dev.rel.collectFailed")} text={error} />
  {/if}

  {#if result}
    <div class="summary">
      <span class="ok"><Check size={14} /> {$_("app.releases.patch.done")}</span>
      <span>{$_("app.releases.patch.changed")}<b class="ui-value">{result.changed}</b></span>
      <span>{$_("app.releases.patch.deleted")}<b class="ui-value">{result.deleted}</b></span>
      <span>{$_("app.releases.patch.modeLabel")} {modeLabel(result.collect_mode)}</span>
    </div>
    <div class="dir ui-mono" title={result.patch_dir}>{$_("app.releases.patch.patchDir")}{result.patch_dir}</div>

    <!-- Save-break detector: the patch carries level/spawn files, so
         players' old saves stop working after installing it. Shown
         before upload so such a patch is never published unnoticed.
         Capped at the first 20 markers — enough to see the cause. -->
    {#if result.breaks_saves}
      <details class="block bad" open>
        <summary>{$_("app.patches.saveBreakDevWarning")}</summary>
        <ul>
          {#each result.save_breaking_files.slice(0, 20) as file}
            <li class="ui-mono">{file}</li>
          {/each}
          {#if result.save_breaking_files.length > 20}
            <li>… +{result.save_breaking_files.length - 20}</li>
          {/if}
        </ul>
      </details>
    {/if}

    <details class="block">
      <summary>{$_("app.releases.patch.reposReport")} {result.repos.length}</summary>
      {#each result.repos as repo}
        <div class="repo">
          <span class="ui-mono path">{repo.repo_rel_path || "(root)"}</span>
          <span class={repo.status === "collected" ? "ui-ok" : repo.status === "error" ? "ui-danger" : "ui-dim"}>
            {#if repo.status === "collected"}
              {$_("app.releases.patch.statusCollected")}: {repo.changed}+/{repo.deleted}-
            {:else if repo.status === "no_tags"}
              {$_("app.releases.patch.statusNoTags")}
            {:else if repo.status === "no_changes"}
              {$_("app.releases.patch.statusNoChanges")}
            {:else}
              {$_("app.releases.patch.statusError")}{repo.message ? `: ${repo.message}` : ""}
            {/if}
          </span>
        </div>
      {/each}
    </details>

    <!-- Faction editor settings carried by the patch: the developer
         reviews the changed props and can drop any of them before uploading. -->
    {#if result.fe_updated_fields.length === 0}
      <div class="ui-dim small">{$_("app.releases.fePatchNone")}</div>
    {:else}
      <details class="block">
        <summary>
          {$_("app.releases.fePatchTitle")} ·
          {$_("app.releases.fePatchSummary", {
            values: { fields: result.fe_updated_fields.length, entries: result.fe_fragment_entries },
          })}
        </summary>
        <div class="fe">
          {#each result.fe_updated_fields as field}
            <label class="ui-check">
              <input type="checkbox" checked={feSelected.has(field)} onchange={() => ontoggle(field)} />
              <span>{$_(factionFieldKey(field), { default: field })}</span>
            </label>
          {/each}
        </div>
        <div><UiButton size="sm" variant="ghost" onclick={onshowFragment}>{$_("app.releases.fePatchShowFragment")}</UiButton></div>
      </details>
    {/if}
  {/if}
</div>

<style>
  .collect {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .masks summary,
  .block summary {
    cursor: pointer;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .masks[open] summary,
  .block[open] summary {
    margin-bottom: 8px;
  }
  .area {
    width: 100%;
    height: auto;
    padding: 8px 10px;
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    resize: vertical;
    margin-bottom: 6px;
  }
  .go {
    display: flex;
    gap: 8px;
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .summary {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .summary .ok {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--c-green);
    font-weight: 600;
  }
  .dir {
    color: var(--c-text-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .block {
    padding: 8px 10px;
    border: 1px solid var(--c-line);
    background: rgba(0, 0, 0, 0.2);
  }
  .block.bad {
    border-color: var(--c-red-line);
    background: rgba(56, 20, 16, 0.55);
  }
  .block.bad summary {
    color: var(--c-red-hi);
  }
  .block ul {
    margin: 0;
    padding-left: 18px;
    color: var(--c-text-2);
  }
  .repo {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 10px;
    font-size: var(--fs-sm);
    padding: 2px 0;
  }
  .repo .path {
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--c-text-2);
  }
  .fe {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    gap: 4px 12px;
    margin-bottom: 8px;
  }
  .small {
    font-size: var(--fs-sm);
  }
</style>
