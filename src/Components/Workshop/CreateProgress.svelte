<script lang="ts">
  // Step 2 of the wizard — creation (plan §5, frame 02): workshop_create with the progress of its steps
  // (`workshop-create-progress` { step, state, detail }) and a log of the details. A failed step rolls the created
  // folder back in the backend; here — the error, "Back to the form" and "Try again".
  import { onDestroy, onMount, untrack } from "svelte";
  import { _ } from "svelte-i18n";
  import { Check, X, Minus, LoaderCircle, Copy } from "lucide-svelte";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import { Section } from "../../ui/settings";
  import { UiButton, Alert, Panel, ProgressBar } from "../../ui";
  import {
    workshopCreate,
    onCreateProgress,
    putAddon,
    errorText,
    joinPath,
    type CreateRequest,
    type CreateProgress,
    type WorkshopAddon,
  } from "../../lib/workshop";

  let {
    request,
    ondone,
    onback,
  }: { request: CreateRequest; ondone: (addon: WorkshopAddon) => void; onback: () => void } = $props();

  const STEPS = ["folder", "template", "fill", "git", "list"] as const;
  type ItemState = "todo" | "run" | "ok" | "skip" | "error";
  type Item = { state: ItemState; detail: string; started: number; ms: number | null };

  const fresh = (): Record<string, Item> => Object.fromEntries(STEPS.map((s) => [s, { state: "todo", detail: "", started: 0, ms: null }]));
  let items = $state<Record<string, Item>>(fresh());
  let log = $state<{ step: string; state: string; text: string }[]>([]);
  let error = $state("");
  let running = $state(false);
  let created = $state<WorkshopAddon | null>(null);
  let off: (() => void) | null = null;
  let destroyed = false;

  let done = $derived(STEPS.filter((s) => items[s].state === "ok" || items[s].state === "skip").length);
  const req = untrack(() => request);

  function onProgress(p: CreateProgress) {
    const it = items[p.step];
    if (!it) return;
    const state: ItemState = p.state === "done" || p.state === "ok" ? "ok" : p.state === "skipped" || p.state === "skip" ? "skip" : p.state === "error" ? "error" : "run";
    if (state === "run") it.started = performance.now();
    else if (it.started) it.ms = performance.now() - it.started;
    it.state = state;
    // A detail may be an error code (a skipped git step): its text
    const text = p.detail && /^[A-Z]+_ERR_/.test(p.detail) ? errorText($_, p.detail) : p.detail;
    if (text) it.detail = text;
    if (text || state !== "run") log.push({ step: p.step, state, text: text || $_(`ui.workshop.create.state.${state}`) });
  }

  onMount(async () => {
    const unlisten = await onCreateProgress(onProgress);
    if (destroyed) {
      unlisten();
      return;
    }
    off = unlisten;
    void run();
  });
  onDestroy(() => {
    destroyed = true;
    off?.();
  });

  async function run() {
    items = fresh();
    log = [];
    error = "";
    running = true;
    try {
      const addon = await workshopCreate(req);
      // A backend that reports no steps: the result says they are done
      for (const s of STEPS) if (items[s].state === "todo" || items[s].state === "run") items[s].state = "ok";
      putAddon(addon);
      created = addon;
    } catch (e) {
      for (const s of STEPS) if (items[s].state === "run") items[s].state = "error";
      error = errorText($_, e);
    } finally {
      running = false;
    }
  }

  function seconds(ms: number | null): string {
    if (ms === null) return "";
    return $_("ui.workshop.create.seconds", { values: { s: (ms / 1000).toFixed(1) } });
  }

  function copyLog() {
    void writeText(log.map((l) => `[${l.step}] ${l.text}`).join("\n")).catch(() => null);
  }
</script>

{#if error}
  <Alert tone="error" title={$_("ui.workshop.create.failed")} text={error}>
    {#snippet actions()}
      <UiButton size="sm" onclick={onback}>{$_("ui.workshop.create.backToForm")}</UiButton>
      <UiButton size="sm" onclick={run}>{$_("ui.common.retry")}</UiButton>
    {/snippet}
  </Alert>
{/if}

<div class="cols main-side">
  <Section id="progress" title={$_("ui.workshop.create.title")} count={$_("ui.workshop.create.count", { values: { done, total: STEPS.length } })} flush filterable={false}>
    {#each STEPS as s (s)}
      {@const it = items[s]}
      <div class="pitem" class:run={it.state === "run"} class:todo={it.state === "todo"}>
        <span class="st-ic {it.state === 'ok' ? 'ok' : it.state === 'error' ? 'error' : it.state === 'run' ? 'run' : ''}">
          {#if it.state === "ok"}<Check size={13} strokeWidth={2.2} />{:else if it.state === "error"}<X size={13} strokeWidth={2.2} />{:else if it.state === "run"}<span class="spin"><LoaderCircle size={13} /></span>{:else if it.state === "skip"}<Minus size={13} />{/if}
        </span>
        <div>
          <b>{$_(`ui.workshop.create.steps.${s}`)}</b>
          <div class="d">
            {#if it.state === "skip"}
              {it.detail || $_(`ui.workshop.create.skip.${s}`, { default: "" })}
            {:else if it.detail}
              {it.detail}
            {:else}
              {$_(`ui.workshop.create.hints.${s}`, { values: { path: joinPath(req.root, req.id), id: req.id } })}
            {/if}
          </div>
          {#if it.state === "run"}<ProgressBar value={null} />{/if}
        </div>
        <span class="tm">{seconds(it.ms)}</span>
      </div>
    {/each}
  </Section>
  <div class="stack">
    <Panel title={$_("ui.workshop.create.log")} chamfer={false}>
      {#snippet actions()}
        <UiButton size="sm" icon={Copy} disabled={log.length === 0} onclick={copyLog}>{$_("ui.workshop.copy")}</UiButton>
      {/snippet}
      <div class="log" aria-live="polite">
        {#if log.length === 0}<span class="dim">{running ? $_("ui.workshop.create.waiting") : "—"}</span>{/if}
        {#each log as l, i (i)}<div class:ok={l.state === "ok"} class:err={l.state === "error"}><span class="dim">[{l.step}]</span> {l.text}</div>{/each}
      </div>
    </Panel>
    <Alert tone="info" title={$_("ui.workshop.create.safeTitle")} text={$_("ui.workshop.create.safeText")} />
  </div>
</div>

<div class="bottombar">
  <span class="ui-dim small">{running ? $_("ui.workshop.create.usually") : created ? $_("ui.workshop.create.finished") : ""}</span>
  <span class="sp"></span>
  <UiButton variant="primary" disabled={!created} onclick={() => created && ondone(created)}>{$_("ui.workshop.create.next")}</UiButton>
</div>