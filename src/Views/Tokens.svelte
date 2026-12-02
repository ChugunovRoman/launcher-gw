<script lang="ts">
  // Tokens of the release providers (concept DV-D1t): one card per provider, write-only input.
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { ExternalLink } from "lucide-svelte";
  import { loadedTokens, configReady, tokens, radioApiProvider } from "../store/main";
  import { navigate } from "../store/menu";
  import { authorTokenState, type TokenState } from "../lib/addonAuthor";
  import { Panel, UiButton, Badge } from "../ui";
  import DevHead from "../Components/Dev/DevHead.svelte";
  import { tokenMasks, refreshTokenMasks } from "../Components/Dev/devState";

  // Tokens are write-only now: get_tokens() returns masked values only,
  // the input is used exclusively to enter a NEW token.
  let saving: Record<string, boolean> = $state({});
  let errors: Record<string, string> = $state({});
  let shown: Record<string, boolean> = $state({});
  let authorToken = $state<TokenState | null>(null);

  function updateToken(id: string, newValue: string) {
    tokens.update((m) => {
      const next = new Map(m);
      next.set(id, newValue);
      return next;
    });
  }

  /// Error codes returned by set_token_for_provider (src-tauri/src/consts.rs).
  const ERR_INVALID_TOKEN = "INVALID_TOKEN";

  function tokenErrorText(e: unknown): string {
    const text = `${e}`;
    if (text.includes(ERR_INVALID_TOKEN)) return $_("app.tokens.errors.invalidToken");

    return text;
  }

  async function refreshMasks() {
    await refreshTokenMasks([...$tokens.keys()]);
  }

  async function saveToken(id: string) {
    const value = $tokens.get(id) || "";
    if (!value) return;

    saving[id] = true;
    errors[id] = "";
    checks[id] = undefined;
    try {
      await invoke("set_token_for_provider", {
        token: value,
        providerId: id,
      });
      updateToken(id, "");
      await refreshMasks();
    } catch (e) {
      errors[id] = tokenErrorText(e);
      console.error(`Failed to save token for ${id}:`, e);
    } finally {
      saving[id] = false;
    }
  }

  async function deleteToken(id: string) {
    saving[id] = true;
    errors[id] = "";
    checks[id] = undefined;
    try {
      await invoke("set_token_for_provider", {
        token: "",
        providerId: id,
      });
      updateToken(id, "");
      await refreshMasks();
    } catch (e) {
      errors[id] = tokenErrorText(e);
      console.error(`Failed to delete token for ${id}:`, e);
    } finally {
      saving[id] = false;
    }
  }

  /** `check_provider_token` (handlers/service.rs). */
  interface TokenCheckResult {
    ok: boolean;
    login: string | null;
    scopes: string[];
    error: string | null;
  }

  let checking: Record<string, boolean> = $state({});
  let checks: Record<string, TokenCheckResult | undefined> = $state({});

  /// Error codes of check_provider_token (TOKEN_*), TOKEN_HTTP_<status> and INVALID_TOKEN.
  const CHECK_CODES = ["TOKEN_NOT_SET", "TOKEN_INVALID", "TOKEN_FORBIDDEN", "TOKEN_NETWORK", "TOKEN_UNKNOWN_PROVIDER", "INVALID_TOKEN"];

  function checkErrorText(code: string | null): string {
    const c = code ?? "";
    if (CHECK_CODES.includes(c)) return $_(`ui.dev.tokens.checkErr.${c}`);
    const http = /^TOKEN_HTTP_(\d+)$/.exec(c);
    if (http) return $_("ui.dev.tokens.checkErr.http", { values: { status: http[1] } });
    return $_("ui.dev.tokens.checkErr.unknown", { values: { error: c } });
  }

  async function checkToken(id: string) {
    checking[id] = true;
    checks[id] = undefined;
    try {
      checks[id] = await invoke<TokenCheckResult>("check_provider_token", { providerId: id });
    } catch (e) {
      checks[id] = { ok: false, login: null, scopes: [], error: `${e}` };
    } finally {
      checking[id] = false;
    }
  }

  async function loadProviders() {
    try {
      const providerIds = await invoke<string[]>("get_provider_ids");
      const tokensMap = await invoke<Dict<string>>("get_tokens");

      const masks: Record<string, string> = {};
      for (const id of providerIds) {
        updateToken(id, "");
        masks[id] = tokensMap[id] || "";
      }
      tokenMasks.set(masks);

      loadedTokens.set(true);
    } catch (e) {
      console.error("Failed to load providers:", e);
    }
  }

  $effect(() => {
    if ($configReady && !$loadedTokens) {
      loadProviders();
    }
  });

  // The providers are loaded once per session; the masks are re-read on every visit.
  let masksRefreshed = false;
  $effect(() => {
    if ($configReady && $loadedTokens && !masksRefreshed) {
      masksRefreshed = true;
      void refreshMasks();
    }
  });

  // Addon author token (separate, DPAPI): shown for reference only.
  $effect(() => {
    if ($configReady && authorToken === null) {
      authorTokenState()
        .then((s) => (authorToken = s))
        .catch((e) => console.info("author_token_state:", e));
    }
  });
</script>

<div class="tokens-page">
  <DevHead title={$_("ui.dev.tab.tokens")} note={$_("ui.dev.tokens.headNote")} />

  <div class="body">
    <div class="cards">
      {#each Array.from($tokens.entries()) as [id, token] (id)}
        {@const mask = $tokenMasks[id] ?? ""}
        {@const active = id === $radioApiProvider}
        {@const danger = active && !mask}
        <Panel tone={danger ? "danger" : "default"}>
          <div class="card-head">
            <b class="card-title">{$_(`app.tokens.label.${id}`)}</b>
            {#if mask}
              <Badge tone="green">{$_("ui.dev.tokens.set")}</Badge>
            {:else}
              <Badge tone={danger ? "red" : "neutral"}>{$_("ui.dev.tokens.notSet")}</Badge>
            {/if}
            <span class="prov">
              {$_("ui.dev.tokens.provider", { values: { id } })}{#if active}&nbsp;·&nbsp;<span class="act">{$_("ui.dev.tokens.active")}</span>{/if}
            </span>
          </div>

          {#if danger}
            <div class="danger-text">{$_("ui.dev.tokens.activeMissing")}</div>
          {/if}
          {#if mask}
            <div class="current">{$_("app.tokens.current")}: <span class="ui-mono">{mask}</span></div>
          {/if}

          <div class="row">
            <input
              type={shown[id] ? "text" : "password"}
              value={token}
              oninput={(e: any) => updateToken(id, e.target.value)}
              placeholder={mask ? $_("ui.dev.tokens.replacePlaceholder") : $_(`app.tokens.label.${id}`)}
              disabled={saving[id]}
              class="ui-input"
              class:invalid={!!errors[id]}
              autocomplete="off"
              spellcheck="false" />
            <UiButton onclick={() => (shown[id] = !shown[id])}>
              {shown[id] ? $_("app.tokens.hide") : $_("app.tokens.show")}
            </UiButton>
          </div>

          {#if errors[id]}
            <div class="err">{$_("app.tokens.saveFailed")}{errors[id]}</div>
          {/if}

          <div class="row actions">
            <UiButton variant="primary" onclick={() => saveToken(id)} disabled={!token || saving[id]} loading={saving[id]}>
              {$_("app.tokens.save")}
            </UiButton>
            {#if mask}
              <UiButton onclick={() => checkToken(id)} disabled={saving[id] || checking[id]} loading={checking[id]}>
                {checking[id] ? $_("ui.dev.tokens.checking") : $_("ui.dev.tokens.check")}
              </UiButton>
              <UiButton variant="outline-danger" onclick={() => deleteToken(id)} disabled={saving[id]}>
                {$_("app.tokens.delete")}
              </UiButton>
            {/if}
          </div>

          {#if checks[id] && !checking[id]}
            {@const c = checks[id]}
            {#if c.ok}
              <div class="check ok">
                {$_("ui.dev.tokens.checkOk", { values: { login: c.login ?? "—" } })}
                <span class="ui-dim">
                  · {c.scopes.length
                    ? $_("ui.dev.tokens.scopes", { values: { scopes: c.scopes.join(", ") } })
                    : $_("ui.dev.tokens.noScopes")}
                </span>
              </div>
            {:else}
              <div class="check bad">{checkErrorText(c.error)}</div>
            {/if}
          {/if}
        </Panel>
      {/each}
    </div>

    <aside class="side">
      <section>
        <h3 class="ui-caption">{$_("ui.dev.tokens.whereTitle")}</h3>
        <p><b>{$_("ui.dev.tab.releases")}</b> — {$_("ui.dev.tokens.whereReleases")}</p>
        <p><b>{$_("ui.dev.tokens.whereIndexTitle")}</b> — {$_("ui.dev.tokens.whereIndex")}</p>
        <p><b>{$_("ui.dev.tokens.wherePackTitle")}</b> — {$_("ui.dev.tokens.wherePack")}</p>
      </section>
      <section>
        <h3 class="ui-caption">{$_("ui.dev.tokens.authorTitle")}</h3>
        <p>{$_("ui.dev.tokens.authorText")}</p>
        {#if authorToken}
          <p>
            {$_("ui.dev.tokens.authorNow")}:
            {#if authorToken.hasToken}
              <span class="ui-mono">{authorToken.masked || "—"}</span>
              {#if authorToken.launcherToken}· {$_("ui.dev.tokens.authorLauncher")}{/if}
              {#if authorToken.saved && authorToken.encrypted}· {$_("ui.dev.tokens.authorEncrypted")}{/if}
            {:else}
              <span class="ui-dim">{$_("ui.dev.tokens.notSet")}</span>
            {/if}
          </p>
        {/if}
        <button class="ui-link link" onclick={() => navigate("addonAuthor")}>
          {$_("ui.dev.tokens.openAuthor")}
          <ExternalLink size={12} />
        </button>
      </section>
      <section>
        <h3 class="ui-caption">{$_("ui.dev.tokens.activeTitle")}</h3>
        <p>
          {$_(`app.servers.${$radioApiProvider}`, { default: $radioApiProvider })} ({$radioApiProvider}) · {$_("ui.dev.tokens.activeWhere")}
        </p>
      </section>
    </aside>
  </div>
</div>

<style>
  .tokens-page {
    display: flex;
    flex-direction: column;
    min-height: 100%;
  }
  .body {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 260px;
    min-height: 0;
  }
  .cards {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 18px 20px;
    min-width: 0;
  }
  .card-head {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 8px;
    flex-wrap: wrap;
  }
  .card-title {
    font-weight: 600;
    font-size: var(--fs-lg);
    color: var(--c-text);
  }
  .prov {
    margin-left: auto;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
  .prov .act {
    color: var(--c-amber-hi);
  }
  .danger-text {
    color: var(--c-red-hi);
    font-size: var(--fs-sm);
    margin-bottom: 8px;
  }
  .current {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    margin-bottom: 8px;
  }
  .current .ui-mono {
    color: var(--c-text);
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .row .ui-input {
    flex: 1;
  }
  .row.actions {
    margin-top: 10px;
  }
  .err {
    margin-top: 8px;
    padding-left: 10px;
    border-left: 2px solid var(--c-red);
    color: var(--c-red-hi);
    font-size: var(--fs-sm);
    white-space: pre-wrap;
    word-break: break-word;
  }
  .check {
    margin-top: 8px;
    padding-left: 10px;
    font-size: var(--fs-sm);
    word-break: break-word;
  }
  .check.ok {
    border-left: 2px solid var(--c-green);
    color: var(--c-text);
  }
  .check.bad {
    border-left: 2px solid var(--c-red);
    color: var(--c-red-hi);
  }
  .side {
    border-left: 1px solid var(--c-line);
    background: rgba(16, 18, 19, 0.55);
    padding: 18px 16px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  .side .ui-caption {
    font-size: var(--fs-sm);
    margin-bottom: 8px;
  }
  .side p {
    margin: 0 0 6px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    word-break: break-word;
  }
  .side p b {
    color: var(--c-text);
  }
  .link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-sm);
  }
</style>
