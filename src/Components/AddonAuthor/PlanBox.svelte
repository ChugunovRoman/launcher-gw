<script lang="ts">
  // The plan of a release (author_plan): the repo, the tag, what happens to each asset, what blocks it. Shared by the
  // author mode (Views/AddonAuthor.svelte) and the publish tab of the workshop.
  import { _ } from "svelte-i18n";
  import { formatBytes, type PlanView } from "../../lib/addonAuthor";

  let {
    plan,
    prerelease,
    onopen,
  }: { plan: PlanView; prerelease: boolean; onopen: (url: string) => void } = $props();

  function sizeOf(local: number | null, remote: number | null): string {
    const n = local ?? remote;
    return n === null ? "—" : formatBytes(n);
  }
</script>

<div class="pl">
  <p>
    <b>{plan.repo.fullName}</b> · {plan.plan.tag} ·
    {$_(`app.addonAuthor.release.${plan.plan.release}`)}
    {#if plan.plan.releaseUrl}<button class="ui-link link" onclick={() => onopen(plan.plan.releaseUrl)}>{$_("app.addonAuthor.publish.openRelease")}</button>{/if}
  </p>
  {#if plan.repo.private}<p class="warn small">{$_("app.addonAuthor.access.private")}</p>{/if}
  {#if plan.plan.release === "published" && plan.plan.releasePrerelease !== null && plan.plan.releasePrerelease !== prerelease}
    <p class="warn small">
      {$_(plan.plan.releasePrerelease ? "app.addonAuthor.publish.prereleaseKeptBeta" : "app.addonAuthor.publish.prereleaseKeptStable")}
    </p>
  {/if}
  {#if plan.plan.steps.length > 0}
    <div class="tw">
      <table class="ui-table">
        <thead>
          <tr>
            <th>{$_("ui.workshop.publish.planFile")}</th>
            <th>{$_("ui.workshop.publish.planAction")}</th>
            <th>{$_("ui.workshop.publish.planSize")}</th>
            <th>{$_("ui.workshop.publish.planReason")}</th>
          </tr>
        </thead>
        <tbody>
          {#each plan.plan.steps as s (s.name)}
            <tr class:warn={s.action === "conflict"}>
              <td class="ui-mono name">{s.name}</td>
              <td><span class="act {s.action}">{$_(`app.addonAuthor.action.${s.action}`)}</span></td>
              <td class="nowrap">{sizeOf(s.localSize, s.remoteSize)}</td>
              <td class="ui-muted small">{$_(`app.addonAuthor.reason.${s.reason}`, { default: s.reason })}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
  {#if plan.plan.otherAssets.length > 0}
    <p class="muted small">{$_("app.addonAuthor.publish.otherAssets", { values: { list: plan.plan.otherAssets.join(", ") } })}</p>
  {/if}
  {#if plan.plan.upToDate}
    <p class="ok">{$_("app.addonAuthor.publish.upToDate")}</p>
  {:else if plan.plan.blocked}
    <p class="error">{$_(`app.addonAuthor.errors.${plan.plan.blocked}`, { default: plan.plan.blocked })}</p>
  {:else}
    <p class="small">
      {$_("app.addonAuthor.publish.uploadSize", { values: { size: formatBytes(plan.plan.uploadBytes) } })}
      · {plan.plan.willPublish ? $_("app.addonAuthor.publish.willPublish") : $_("app.addonAuthor.publish.staysDraft")}
    </p>
  {/if}
</div>

<style>
  .pl {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  p {
    margin: 0;
    color: var(--c-text);
    font-size: var(--fs-md);
    overflow-wrap: anywhere;
  }
  .tw {
    overflow-x: auto;
  }
  .name {
    overflow-wrap: anywhere;
  }
  .nowrap {
    white-space: nowrap;
  }
  .act {
    display: inline-block;
    padding: 1px 6px;
    font-size: var(--fs-xs);
    border: 1px solid var(--c-line-2);
    color: var(--c-text-2);
    white-space: nowrap;
  }
  .act.upload,
  .act.replace {
    border-color: var(--c-amber-line);
    color: var(--c-amber-hi);
  }
  .act.delete,
  .act.conflict {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .muted {
    color: var(--c-text-3);
  }
  .error {
    color: var(--c-red-hi);
  }
  .warn {
    color: var(--c-amber-hi);
  }
  .ok {
    color: var(--c-green);
  }
  .link {
    margin-left: 6px;
    font-size: inherit;
  }
</style>