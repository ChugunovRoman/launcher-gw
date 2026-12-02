<script lang="ts">
  // "Update template files" (plan §13, menu "More" of the addon page): the service files of the built-in template
  // that changed since the addon was created — new / changed / same; a file the author edited himself ("changed by
  // you") is not replaced by default, a blocked one (a .gitignore that would stop hiding gamedata/) cannot be.
  // The diff old/new of the file under the cursor; "Apply" -> workshop_template_apply with the checked files.
  import { onMount } from "svelte";
  import { _ } from "svelte-i18n";
  import { UiButton, Alert, Badge, ProgressBar } from "../../ui";
  import { workshopTemplateDiff, workshopTemplateApply, putAddon, errorText, type TemplateDiff, type WorkshopAddon } from "../../lib/workshop";

  let { addon, onclose }: { addon: WorkshopAddon; onclose: () => void } = $props();

  let diff = $state<TemplateDiff | null>(null);
  let picked = $state<Set<string>>(new Set());
  let current = $state("");
  let error = $state("");
  let busy = $state(false);
  let done = $state(false);

  onMount(async () => {
    try {
      diff = await workshopTemplateDiff(addon.path);
      picked = new Set(diff.files.filter((f) => f.state === "new" || f.state === "changed").map((f) => f.path));
      current = diff.files.find((f) => f.state !== "same")?.path ?? diff.files[0]?.path ?? "";
    } catch (e) {
      error = errorText($_, e);
    }
  });

  let file = $derived(diff?.files.find((f) => f.path === current) ?? null);
  let changes = $derived(diff ? diff.files.filter((f) => f.state !== "same") : []);

  // A plain line diff: the longest common subsequence of the lines (the files are small)
  type DL = { kind: "same" | "add" | "del"; text: string };
  let lines = $derived.by((): DL[] => {
    if (!file) return [];
    const a = (file.old ?? "").split(/\r?\n/);
    const b = file.new.split(/\r?\n/);
    if (file.old === null) return b.map((text) => ({ kind: "add", text }));
    const n = a.length;
    const m = b.length;
    const lcs: number[][] = Array.from({ length: n + 1 }, () => new Array(m + 1).fill(0));
    for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    const out: DL[] = [];
    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (a[i] === b[j]) {
        out.push({ kind: "same", text: a[i] });
        i++;
        j++;
      } else if (lcs[i + 1][j] >= lcs[i][j + 1]) out.push({ kind: "del", text: a[i++] });
      else out.push({ kind: "add", text: b[j++] });
    }
    while (i < n) out.push({ kind: "del", text: a[i++] });
    while (j < m) out.push({ kind: "add", text: b[j++] });
    return out;
  });

  function toggle(path: string, on: boolean) {
    const next = new Set(picked);
    if (on) next.add(path);
    else next.delete(path);
    picked = next;
  }

  async function apply() {
    if (busy || picked.size === 0) return;
    busy = true;
    error = "";
    try {
      putAddon(await workshopTemplateApply(addon.path, [...picked]));
      done = true;
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busy = false;
    }
  }

  const TONE = { new: "green", changed: "amber", same: "neutral", user_changed: "blue", blocked: "red" } as const;
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="ovl" onclick={onclose}>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div class="box ui-chamfer ws-dialog" role="dialog" aria-modal="true" aria-labelledby="ws-tpl-title" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <h3 id="ws-tpl-title" class="ui-caption">{$_("ui.workshop.template.title")}</h3>
    {#if diff}
      <p class="sub">{$_("ui.workshop.template.versions", { values: { from: diff.from ?? "?", to: diff.to } })}</p>
    {/if}
    {#if error}<Alert tone="error" text={error} />{/if}
    {#if done}
      <Alert tone="ok" title={$_("ui.workshop.template.applied", { values: { n: picked.size } })} text={$_("ui.workshop.template.appliedText", { values: { to: diff?.to ?? "" } })} />
    {:else if !diff && !error}
      <ProgressBar value={null} label={$_("ui.common.loading")} />
    {:else if diff}
      {#if changes.length === 0}
        <p class="sub">{$_("ui.workshop.template.upToDate")}</p>
      {/if}
      <div class="body">
        <ul class="files" role="listbox" aria-label={$_("ui.workshop.template.files")}>
          {#each diff.files as f (f.path)}
            <li class:cur={f.path === current} class:same={f.state === "same"}>
              <label class="ui-check small">
                <input type="checkbox" checked={picked.has(f.path)} disabled={f.state === "blocked" || f.state === "same"} onchange={(e) => toggle(f.path, (e.currentTarget as HTMLInputElement).checked)} />
              </label>
              <button class="fn" role="option" aria-selected={f.path === current} onclick={() => (current = f.path)}>
                <span class="ui-mono p">{f.path}</span>
                <Badge tone={TONE[f.state]}>{$_(`ui.workshop.template.state.${f.state}`)}</Badge>
              </button>
            </li>
          {/each}
        </ul>
        <div class="diffw">
          {#if file}
            {#if file.state === "user_changed"}<p class="xs note">{$_("ui.workshop.template.userChangedHint")}</p>{/if}
            {#if file.state === "blocked"}<p class="xs err">{$_("ui.workshop.template.blockedHint")}</p>{/if}
            <div class="ws-diff">{#each lines as l, i (i)}<div class="dl {l.kind}">{l.kind === "add" ? "+ " : l.kind === "del" ? "- " : "  "}{l.text}</div>{/each}</div>
          {/if}
        </div>
      </div>
      <p class="xs hint">{$_("ui.workshop.template.never")}</p>
    {/if}
    <div class="act">
      <UiButton variant="ghost" onclick={onclose}>{done ? $_("ui.common.close") : $_("ui.workshop.cancel")}</UiButton>
      {#if !done}
        <UiButton variant="primary" loading={busy} disabled={!diff || picked.size === 0} onclick={apply}>{$_("ui.workshop.template.apply", { values: { n: picked.size } })}</UiButton>
      {/if}
    </div>
  </div>
</div>

<style>
  .ovl {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: grid;
    place-items: center;
    background: var(--c-overlay);
  }
  .box {
    width: min(880px, calc(100vw - 40px));
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    padding: 18px 20px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    animation: dlg-in 180ms var(--ease) both;
  }
  @keyframes dlg-in {
    from {
      opacity: 0;
      transform: translateY(6px) scale(0.99);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .box {
      animation: none;
    }
  }
  h3 {
    margin: 0;
  }
  .sub {
    margin: 0;
    font-size: var(--fs-md);
    color: var(--c-text-2);
  }
  .body {
    display: grid;
    grid-template-columns: minmax(0, 300px) minmax(0, 1fr);
    gap: 12px;
    min-height: 200px;
  }
  .files {
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--c-line);
    max-height: 300px;
    overflow-y: auto;
  }
  .files li {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 8px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .files li.cur {
    background: var(--c-active-row);
    box-shadow: inset 2px 0 0 var(--c-amber);
  }
  .files li.same .p {
    color: var(--c-text-3);
  }
  .fn {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 7px 0;
    background: none;
    border: none;
    color: var(--c-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .p {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .diffw {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .note {
    margin: 0;
    color: var(--c-blue);
  }
  .err {
    margin: 0;
    color: var(--c-red-hi);
  }
  .hint {
    margin: 0;
    color: var(--c-text-3);
  }
  .xs {
    font-size: var(--fs-xs);
  }
  .act {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }
</style>