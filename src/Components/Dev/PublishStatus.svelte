<script lang="ts">
  // Publish result of the media / news editors (stage9.md §4.2): progress, one row per provider (ok + uploaded images,
  // or the translated error with "Retry" for that provider only), MEDIA_CONFLICT -> "Reload".
  import { _ } from "svelte-i18n";
  import { CheckCircle2, XCircle, LoaderCircle, RotateCcw } from "lucide-svelte";
  import { Alert, ProgressBar, UiButton } from "../../ui";
  import { MEDIA_CONFLICT, MEDIA_SKIPPED, mediaErrorCode, translateMediaError, type Publisher } from "./mediaPublish.svelte";

  let { publisher, onretry, onreload }: { publisher: Publisher; onretry: (provider: string) => void; onreload: () => void } = $props();

  const t = (k: string, o?: any) => $_(k, o);
  let rows = $derived(publisher.results ?? []);
</script>

{#if publisher.busy || publisher.error || rows.length}
  <div class="pub">
    {#if publisher.busy && !publisher.retrying}
      <div class="busy">
        <span class="spin"><LoaderCircle size={14} /></span>
        <span>{$_("ui.dev.pub.publishing", { values: { count: publisher.sentImages } })}</span>
      </div>
      <ProgressBar value={null} height={3} />
    {/if}

    {#if publisher.conflict}
      <Alert tone="error" compact title={$_("ui.dev.pub.conflictTitle")} text={$_("ui.dev.pub.err.MEDIA_CONFLICT")}>
        {#snippet actions()}
          <UiButton size="sm" icon={RotateCcw} onclick={onreload} disabled={publisher.busy}>{$_("ui.dev.ed.reload")}</UiButton>
        {/snippet}
      </Alert>
    {/if}

    {#if publisher.error && !publisher.conflict}
      <Alert tone="error" compact title={$_("ui.dev.pub.failed")} text={translateMediaError(publisher.error, t)} />
    {/if}

    {#if rows.length}
      <div class="rows">
        {#each rows as r (r.provider)}
          <div class="row" class:ok={r.ok} class:bad={!r.ok}>
            <span class="ic">
              {#if publisher.retrying === r.provider}
                <span class="spin"><LoaderCircle size={15} /></span>
              {:else if r.ok}
                <CheckCircle2 size={15} />
              {:else}
                <XCircle size={15} />
              {/if}
            </span>
            <b>{$_(`ui.dev.pub.provider.${r.provider}`, { default: r.provider })}</b>
            <span class="tx" title={r.error ?? ""}>
              {#if r.ok}
                {$_("ui.dev.pub.ok", { values: { count: r.uploaded } })}
              {:else if mediaErrorCode(r.error) === MEDIA_CONFLICT}
                {$_("ui.dev.pub.conflictTitle")}
              {:else}
                {translateMediaError(r.error, t)}
              {/if}
            </span>
            <!-- A skipped mirror follows the main provider: publish there again first. -->
      {#if !r.ok && mediaErrorCode(r.error) !== MEDIA_CONFLICT && mediaErrorCode(r.error) !== MEDIA_SKIPPED}
              <UiButton size="sm" variant="ghost" icon={RotateCcw} disabled={publisher.busy} onclick={() => onretry(r.provider)}>
                {$_("ui.common.retry")}
              </UiButton>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .pub {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .busy {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--c-amber-hi);
  }
  .rows {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.55);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 34px;
    padding: 4px 10px;
    border-bottom: 1px solid var(--c-line-soft);
    font-size: var(--fs-sm);
  }
  .row:last-child {
    border-bottom: none;
  }
  .ic {
    display: inline-flex;
    flex: none;
  }
  .row.ok .ic {
    color: var(--c-green);
  }
  .row.bad .ic {
    color: var(--c-red-hi);
  }
  b {
    flex: none;
    min-width: 64px;
    font-weight: 600;
  }
  .tx {
    flex: 1;
    min-width: 0;
    color: var(--c-text-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row.bad .tx {
    color: var(--c-red-hi);
  }
  .spin {
    display: inline-flex;
    animation: pub-spin 1s linear infinite;
  }
  @keyframes pub-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
