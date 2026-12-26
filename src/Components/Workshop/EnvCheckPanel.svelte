<script lang="ts">
  // Step 0 of the wizard — the environment check (plan §3, frame 00): a row per check with its status, what it is
  // needed for and the action that fixes it. The token and the git identity are entered right in their rows; nothing
  // here locks the wizard (D7): git and the token are needed only to publish, the game only to test.
  import { tick } from "svelte";
  import { _ } from "svelte-i18n";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { Check, X, Minus, Info, AlertTriangle, RefreshCw, ExternalLink } from "lucide-svelte";
  import { Section } from "../../ui/settings";
  import { UiButton, Alert } from "../../ui";
  import TokenForm from "../AddonAuthor/TokenForm.svelte";
  import { openSection } from "../../store/menu";
  import { authorTokenState, type TokenState } from "../../lib/addonAuthor";
  import {
    refreshEnv,
    envCheck,
    workshopSetGitIdentity,
    workshopSetRoot,
    openLink,
    errorText,
    type EnvCheck,
    type EnvRow,
  } from "../../lib/workshop";

  let { env, busy = $bindable(false) }: { env: EnvCheck; busy?: boolean } = $props();

  const GIT_URL = "https://git-scm.com/downloads";
  const TWO_FA_URL = "https://github.com/settings/security";
  const NEW_TOKEN_URL = "https://github.com/settings/tokens/new?scopes=public_repo,workflow&description=Global%20War%20addon%20workshop";

  let tokenState = $state<TokenState | null>(null);
  let tokenOpen = $state<boolean | null>(null);
  let identityOpen = $state(false);
  let gitName = $state("");
  let gitEmail = $state("");
  let error = $state("");
  let rowBusy = $state("");

  let tokenRow = $derived(env.rows.find((r) => r.id === "token"));
  // The token form is open by default while there is no token (frame 00)
  let showToken = $derived(tokenOpen ?? tokenRow?.status === "missing");
  let ready = $derived(env.rows.filter((r) => r.status === "ok").length);

  $effect(() => {
    authorTokenState()
      .then((s) => (tokenState = s))
      .catch((e) => console.info("workshop: author_token_state", e));
  });

  function glyph(r: EnvRow): "ok" | "warn" | "missing" | "info" | "skip" {
    if (r.status === "unknown") return r.needed_for === "info" ? "info" : "skip";
    return r.status;
  }

  function describe(r: EnvRow): string {
    // A detail may be an error code with its text (WORKSHOP_ERR_GIT_OLD: 2.25): the translated one
    const detail = r.detail && /^[A-Z]+_ERR_/.test(r.detail) ? errorText($_, r.detail) : (r.detail ?? "");
    return $_(`ui.workshop.env.rows.${r.id}.${r.status}`, { values: { detail }, default: detail || $_("ui.workshop.env.notChecked") });
  }

  async function recheck() {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await refreshEnv();
    } catch (e) {
      error = errorText($_, e);
    } finally {
      busy = false;
    }
  }

  async function saveIdentity() {
    if (!gitName.trim() || !gitEmail.trim()) return;
    rowBusy = "git_identity";
    error = "";
    try {
      envCheck.set(await workshopSetGitIdentity(gitName.trim(), gitEmail.trim()));
      identityOpen = false;
    } catch (e) {
      error = errorText($_, e);
    } finally {
      rowBusy = "";
    }
  }

  async function pickRoot() {
    const picked = await openDialog({ directory: true, multiple: false }).catch(() => null);
    if (typeof picked !== "string" || !picked) return;
    rowBusy = "root";
    error = "";
    try {
      envCheck.set(await workshopSetRoot(picked));
    } catch (e) {
      error = errorText($_, e);
    } finally {
      rowBusy = "";
    }
  }

  function openIdentity() {
    gitName = env.git_name ?? "";
    gitEmail = env.git_email ?? "";
    identityOpen = !identityOpen;
  }

  /** The token form lives in the token row: show it, bring it into view and put the cursor into the field. */
  async function openTokenForm() {
    tokenOpen = true;
    await tick();
    const form = document.getElementById("ws-env-token");
    form?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    form?.querySelector<HTMLInputElement>('input[type="password"]')?.focus();
  }
</script>

{#if error}
  <Alert tone="error" text={error} onclose={() => (error = "")} />
{/if}

<Section id="env" title={$_("ui.workshop.env.title")} count={$_("ui.workshop.env.ready", { values: { ready, total: env.rows.length } })} flush filterable={false}>
  {#snippet actions()}
    <div class="env-legend">
      <span><span class="st-ic ok"></span>{$_("ui.workshop.env.legend.ok")}</span>
      <span><span class="st-ic warn"></span>{$_("ui.workshop.env.legend.warn")}</span>
      <span><span class="st-ic missing"></span>{$_("ui.workshop.env.legend.missing")}</span>
      <span><span class="st-ic"></span>{$_("ui.workshop.env.legend.skip")}</span>
      <span><span class="st-ic info"></span>{$_("ui.workshop.env.legend.info")}</span>
    </div>
  {/snippet}
  {#each env.rows as r (r.id)}
    {@const g = glyph(r)}
    <div class="env" class:focus={(r.id === "token" && showToken) || (r.id === "git_identity" && identityOpen)}>
      <span class="st-ic {g}" aria-label={$_(`ui.workshop.env.legend.${g}`)}>
        {#if g === "ok"}<Check size={13} strokeWidth={2.2} />{:else if g === "warn"}<AlertTriangle size={12} strokeWidth={2} />{:else if g === "missing"}<X size={13} strokeWidth={2.2} />{:else if g === "info"}<Info size={13} strokeWidth={2} />{:else}<Minus size={13} strokeWidth={2} />{/if}
      </span>
      <div class="what">
        <b>{$_(`ui.workshop.env.rows.${r.id}.title`)}</b>
        <div class="d" class:warn={r.status === "missing" || r.status === "warn"}>{describe(r)}</div>
      </div>
      <div class="need">
        {$_("ui.workshop.env.neededFor")}<br /><i>{$_(`ui.workshop.env.need.${r.needed_for}`)}</i>
      </div>
      <div class="act">
        {#if r.id === "git" && r.status !== "ok"}
          <UiButton size="sm" icon={ExternalLink} onclick={() => openLink(GIT_URL)}>{$_("ui.workshop.env.downloadGit")}</UiButton>
        {:else if r.id === "git_identity" && env.git_version}
          <UiButton size="sm" variant={identityOpen ? "ghost" : "secondary"} onclick={openIdentity}>
            {identityOpen ? $_("ui.common.hide") : r.status === "ok" ? $_("ui.workshop.env.change") : $_("ui.workshop.env.set")}
          </UiButton>
        {:else if r.id === "token"}
          <UiButton size="sm" variant={showToken ? "ghost" : "secondary"} onclick={() => (tokenOpen = !showToken)}>
            {showToken ? $_("ui.common.hide") : r.status === "missing" ? $_("ui.workshop.env.setToken") : $_("ui.workshop.env.change")}
          </UiButton>
        {:else if r.id === "token_rights" && tokenRow && tokenRow.status !== "missing"}
          <!-- The capabilities of the token belong to the token itself: the same form, opened from this row -->
          <UiButton size="sm" variant={r.status === "warn" ? "primary" : "secondary"} onclick={openTokenForm}>
            {r.status === "warn" ? $_("ui.workshop.env.reissueToken") : $_("ui.workshop.env.changeToken")}
          </UiButton>
        {:else if r.id === "two_factor"}
          <button class="ui-link small" onclick={() => openLink(TWO_FA_URL)}>{$_("ui.workshop.env.setup2fa")}</button>
        {:else if r.id === "github"}
          <UiButton size="sm" icon={RefreshCw} loading={busy} title={$_("ui.workshop.env.recheck")} onclick={recheck}>{$_("ui.workshop.env.check")}</UiButton>
        {:else if r.id === "root"}
          <UiButton size="sm" loading={rowBusy === "root"} onclick={pickRoot}>{$_("ui.workshop.env.pickRoot")}</UiButton>
        {:else if r.id === "game" && r.status !== "ok"}
          <UiButton size="sm" onclick={() => openSection("versions")}>{$_("ui.workshop.env.toVersions")}</UiButton>
        {/if}
      </div>
      {#if r.id === "token" && showToken}
        <div class="env-form" id="ws-env-token">
          <TokenForm
            bind:tokenState
            showState={!!tokenState?.hasToken || !!tokenState?.saved}
            primary
            autofocus={r.status === "missing"}
            onchanged={() => recheck()}
            onerror={(e) => (error = errorText($_, e))}>
            <div class="row small">
              <span class="sp"></span>
              <button class="ui-link small" onclick={() => openLink(NEW_TOKEN_URL)}>{$_("ui.workshop.env.createToken")}</button>
            </div>
            <span class="ui-dim xs">{$_("ui.workshop.env.tokenHint")}</span>
          </TokenForm>
        </div>
      {:else if r.id === "git_identity" && identityOpen}
        <form
          class="env-form"
          onsubmit={(e) => {
            e.preventDefault();
            saveIdentity();
          }}>
          <div class="row">
            <input class="ui-input" style="flex:1;min-width:160px" bind:value={gitName} placeholder={$_("ui.workshop.env.gitName")} aria-label={$_("ui.workshop.env.gitName")} />
            <input class="ui-input" style="flex:1;min-width:200px" type="email" bind:value={gitEmail} placeholder={$_("ui.workshop.env.gitEmail")} aria-label={$_("ui.workshop.env.gitEmail")} />
            <UiButton type="submit" size="sm" variant="primary" loading={rowBusy === "git_identity"} disabled={!gitName.trim() || !gitEmail.trim()}>{$_("ui.workshop.save")}</UiButton>
          </div>
          <span class="ui-dim xs">{$_("ui.workshop.env.gitHint")}</span>
        </form>
      {/if}
    </div>
  {/each}
</Section>