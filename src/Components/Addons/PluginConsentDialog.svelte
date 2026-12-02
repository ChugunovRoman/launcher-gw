<script lang="ts">
  // The consent of the player to load the plugins (native DLL code) of local addons (E5, decision 00 §5а №58/6):
  // - "firstList": the first appdata\addons.ltx is about to be written — every local addon with a plugin at once
  //   (until now the engine loaded them unchecked, from now on only with the consent);
  // - "enable": a local addon with a plugin is switched on.
  // The answer: id -> agree; null — the operation is cancelled.
  import { _ } from "svelte-i18n";
  import Modal from "../../Dialogs/Base.svelte";
  import { UiButton } from "../../ui";
  import type { ConsentMode, InstalledView } from "../../lib/addons";

  let {
    request,
    onResolve,
  }: {
    request: { addons: InstalledView[]; mode: ConsentMode } | null;
    onResolve: (decisions: Record<string, boolean> | null) => void;
  } = $props();

  let show = $state(false);
  let checked = $state<Record<string, boolean>>({});
  let answered = false;

  $effect(() => {
    if (request) {
      // Nothing is allowed by default: the player opts in
      checked = Object.fromEntries(request.addons.map((a) => [a.id, false]));
      answered = false;
      show = true;
    } else {
      show = false;
    }
  });

  function answer(decisions: Record<string, boolean> | null) {
    answered = true;
    show = false;
    onResolve(decisions);
  }

  function onClose() {
    // The cross or the backdrop: the operation is cancelled
    if (!answered) answer(null);
  }

  function shortHash(hash: string | null | undefined): string {
    return hash ? `${hash.slice(0, 12)}…` : "";
  }
</script>

<Modal bind:showModal={show} {onClose} maxWidth="720px">
  {#snippet header()}
    <span class="title">{$_("app.addons.consent.title")}</span>
  {/snippet}

  {#if request}
    <p>{request.mode === "firstList" ? $_("app.addons.consent.firstList") : $_("app.addons.consent.enable")}</p>
    <p class="risk">{$_("app.addons.consent.risk")}</p>
    <ul class="list">
      {#each request.addons as a (a.id)}
        <li>
          {#if request.mode === "firstList"}
            <label class="row ui-check">
              <input type="checkbox" bind:checked={checked[a.id]} />
              <span><b>{a.name}</b> <span class="mono">{a.id} {a.version ?? ""}</span></span>
            </label>
          {:else}
            <span><b>{a.name}</b> <span class="mono">{a.id} {a.version ?? ""}</span></span>
          {/if}
          <div class="muted small mono">{a.plugin?.library ?? a.dir}</div>
          <div class="muted small mono">SHA-256 {shortHash(a.plugin?.sha256)}</div>
        </li>
      {/each}
    </ul>
    <p class="muted small">{$_("app.addons.consent.later")}</p>
  {/if}

  {#snippet footer()}
    {#if request?.mode === "firstList"}
      <UiButton size="sm" variant="primary" onclick={() => answer({ ...checked })}>{$_("app.addons.consent.continue")}</UiButton>
    {:else if request}
      <UiButton size="sm" variant="primary" onclick={() => answer({ [request.addons[0].id]: true })}>{$_("app.addons.consent.allow")}</UiButton>
      <UiButton size="sm" onclick={() => answer({ [request.addons[0].id]: false })}>{$_("app.addons.consent.withoutPlugin")}</UiButton>
    {/if}
    <UiButton size="sm" onclick={() => answer(null)}>{$_("app.addons.cancel")}</UiButton>
  {/snippet}
</Modal>

<style>
  .title {
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--c-text);
  }
  p,
  span,
  div,
  label,
  b,
  li {
    color: var(--c-text);
  }
  p {
    margin: 0 0 8px 0;
    text-align: left;
    word-break: break-word;
  }
  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    word-break: break-all;
  }
  .small {
    font-size: var(--fs-sm);
  }
  .muted {
    color: var(--c-text-2);
  }
  p {
    margin: 0 0 10px 0;
  }
  .risk {
    color: var(--c-amber-hi);
  }
  .list {
    text-align: left;
    padding-left: 1rem;
    max-height: 40vh;
    overflow-y: auto;
  }
  .list li {
    margin-bottom: 8px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }
</style>
