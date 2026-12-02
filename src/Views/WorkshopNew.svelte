<script lang="ts">
  // "New addon" wizard of the workshop (plans/addon_workshop/plan.md §3–§6, frames 00–03): 0 environment (on the first
  // entry and by "Details"), 1 the addon form, 2 creation from the built-in template, 3 what next. Route:
  // workshopNew {step?: 0 | 1}.
  import "../Components/Workshop/workshop.css";
  import { onMount, untrack } from "svelte";
  import { _ } from "svelte-i18n";
  import { RefreshCw, ArrowRight } from "lucide-svelte";
  import { PageHeader, UiButton, Alert, ProgressBar } from "../ui";
  import WizardSteps from "../Components/Workshop/WizardSteps.svelte";
  import EnvCheckPanel from "../Components/Workshop/EnvCheckPanel.svelte";
  import NewAddonForm from "../Components/Workshop/NewAddonForm.svelte";
  import CreateProgress from "../Components/Workshop/CreateProgress.svelte";
  import CreateDone from "../Components/Workshop/CreateDone.svelte";
  import { routeParams, openSection, goBack, canGoBack } from "../store/menu";
  import { envCheck, refreshEnv, envSeen, markEnvSeen, errorText, type CreateRequest, type WorkshopAddon } from "../lib/workshop";

  const startStep = untrack(() => ($routeParams.step === 0 || $routeParams.step === "0" || !envSeen() ? 0 : 1));
  let step = $state<number>(startStep);
  let request = $state<CreateRequest | null>(null);
  let created = $state<WorkshopAddon | null>(null);
  let envBusy = $state(false);
  let envError = $state("");
  let checkedAt = $state<Date | null>(null);

  let env = $derived($envCheck);
  let envWarn = $derived(!!env && (!env.can_publish || !env.can_create));
  let publishBlocker = $derived(env?.rows.find((r) => r.needed_for === "publish" && r.status === "missing") ?? null);

  onMount(() => {
    if (!$envCheck || step === 0) void recheck();
  });

  async function recheck() {
    envBusy = true;
    envError = "";
    try {
      await refreshEnv();
      checkedAt = new Date();
    } catch (e) {
      envError = errorText($_, e);
    } finally {
      envBusy = false;
    }
  }

  function continueToForm() {
    markEnvSeen();
    step = 1;
  }

  function cancel() {
    if ($canGoBack) goBack();
    else openSection("workshop");
  }

  let title = $derived(step === 0 ? $_("ui.workshop.env.pageTitle") : $_("ui.workshop.new.title"));
</script>

<div class="ws has-bar">
  <PageHeader
    back
    crumbs={[{ label: $_("ui.workshop.title"), onclick: () => openSection("workshop") }, { label: $_("ui.workshop.new.title") }]}
    {title}
    subtitle={step === 0 ? $_("ui.workshop.env.subtitle") : undefined} />

  <WizardSteps {step} {envWarn} />

  {#if step === 0}
    {#if envError}
      <Alert tone="error" text={envError} onclose={() => (envError = "")} />
    {/if}
    {#if env}
      {#if env.can_create && env.can_publish}
        <Alert tone="ok" title={$_("ui.workshop.env.summaryOk")} />
      {:else if env.can_create}
        <Alert
          tone="warn"
          title={$_("ui.workshop.env.summaryNoPublish", {
            values: { reason: publishBlocker ? $_(`ui.workshop.env.rows.${publishBlocker.id}.title`) : "—" },
          })}
          text={$_("ui.workshop.env.summaryNoPublishText")} />
      {:else}
        <Alert tone="error" title={$_("ui.workshop.env.summaryNoCreate")} text={$_("ui.workshop.env.summaryNoCreateText")} />
      {/if}
      <EnvCheckPanel {env} bind:busy={envBusy} />
    {:else}
      <ProgressBar value={null} label={$_("ui.common.loading")} />
    {/if}
    <div class="bottombar">
      <span class="ui-dim small">
        {checkedAt ? $_("ui.workshop.env.checkedAt", { values: { time: checkedAt.toLocaleTimeString() } }) : $_("ui.workshop.env.checking")}
        · {$_("ui.workshop.env.firstEntry")}
      </span>
      <span class="sp"></span>
      <UiButton icon={RefreshCw} loading={envBusy} onclick={recheck}>{$_("ui.workshop.env.recheck")}</UiButton>
      <UiButton variant="primary" icon={ArrowRight} onclick={continueToForm}>{$_("ui.workshop.env.continue")}</UiButton>
    </div>
  {:else if step === 1}
    <NewAddonForm
      {env}
      initial={request}
      oncancel={cancel}
      oncreate={(r) => {
        request = r;
        step = 2;
      }} />
  {:else if step === 2 && request}
    <CreateProgress
      {request}
      onback={() => (step = 1)}
      ondone={(a) => {
        created = a;
        step = 3;
      }} />
  {:else if step === 3 && created && request}
    <CreateDone addon={created} {request} />
  {/if}
</div>