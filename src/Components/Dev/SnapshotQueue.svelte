<script lang="ts">
  import { onMount } from "svelte";
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { translateBackendError } from "../../lib/errorCodes";
  import { Alert, UiButton } from "../../ui";

  type Job = { id: string; tag: string; running: boolean; error: string };
  let jobs = $state<Job[]>([]);
  let failed = $state("");
  let registered = $state("");
  let revision = 0;

  async function refresh() {
    const current = ++revision;
    try {
      const next = await invoke<Job[]>("pending_game_snapshots");
      if (current !== revision) return;
      const done = jobs.filter((job) => !next.some((item) => item.id === job.id));
      if (done.length) registered = done.map((job) => job.tag).join(", ");
      jobs = next;
      failed = "";
    } catch (e) {
      if (current === revision) failed = translateBackendError(e, $_);
    }
  }

  async function retry(id: string) {
    try {
      await invoke("retry_game_snapshot", { id });
      await refresh();
    } catch (e) {
      failed = translateBackendError(e, $_);
    }
  }

  onMount(() => {
    const subscription = listen("game-snapshot-changed", () => void refresh());
    void subscription.then(refresh);
    return () => { void subscription.then((stop) => stop()); };
  });
</script>

{#if failed}
  <Alert compact tone="error" text={failed} />
{/if}
{#if registered}
  <Alert compact tone="ok" text={$_("app.pack.registered", { values: { tag: registered } })} />
{/if}
{#each jobs as job (job.id)}
  <Alert compact tone={job.running ? "info" : "warn"}
    title={job.running ? $_("app.pack.publishing", { values: { tag: job.tag } }) : $_("app.pack.pending", { values: { tag: job.tag } })}
    text={!job.running && job.error ? translateBackendError(job.error, $_) : ""}>
    {#snippet actions()}
      {#if !job.running}
        <UiButton size="sm" onclick={() => retry(job.id)}>{$_("app.pack.retry")}</UiButton>
      {/if}
    {/snippet}
  </Alert>
{/each}
