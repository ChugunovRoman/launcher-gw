<script lang="ts">
  // The GitHub token of the addon author (author_token_state / author_set_token, lib/addonAuthor.ts): the current
  // state, a field to set it, "remember". Shared by the author mode (Views/AddonAuthor.svelte) and the workshop (the
  // environment check of the wizard, the publish tab).
  import type { Snippet } from "svelte";
  import { _ } from "svelte-i18n";
  import { UiButton } from "../../ui";
  import { authorSetToken, type TokenState } from "../../lib/addonAuthor";

  let {
    tokenState = $bindable(null),
    disabled = false,
    showState = true,
    primary = false,
    autofocus = false,
    onchanged = undefined,
    onerror = undefined,
    children = undefined,
  }: {
    tokenState?: TokenState | null;
    disabled?: boolean;
    /** The line "Token: ghp_…3f9a (saved) — Forget". */
    showState?: boolean;
    /** The save button is the main action of its area. */
    primary?: boolean;
    autofocus?: boolean;
    onchanged?: (state: TokenState, kind: "set" | "forget") => void;
    onerror?: (e: unknown) => void;
    /** Extra rows under the field (hints, more options). */
    children?: Snippet;
  } = $props();

  let input = $state("");
  // Remember by default where the token is encrypted (DPAPI); elsewhere it is only masked on disk.
  let remember = $state(true);
  let busy = $state(false);
  let field = $state<HTMLInputElement | null>(null);

  $effect(() => {
    if (tokenState && !tokenState.encrypted) remember = false;
  });
  $effect(() => {
    if (autofocus && field) field.focus();
  });

  async function save() {
    if (busy || disabled || !input.trim()) return;
    busy = true;
    try {
      tokenState = await authorSetToken(input.trim(), remember);
      input = "";
      onchanged?.(tokenState, "set");
    } catch (e) {
      onerror?.(e);
    } finally {
      busy = false;
    }
  }

  async function forget() {
    if (busy || disabled) return;
    busy = true;
    try {
      tokenState = await authorSetToken("", false);
      onchanged?.(tokenState, "forget");
    } catch (e) {
      onerror?.(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="tf">
  {#if showState}
    <p class="small">
      {#if tokenState?.hasToken}
        {$_("app.addonAuthor.token.current", { values: { token: tokenState.masked } })}
        {tokenState.saved
          ? $_(tokenState.encrypted ? "app.addonAuthor.token.saved" : "app.addonAuthor.token.savedObfuscated")
          : $_("app.addonAuthor.token.session")}
        <button class="ui-link link" onclick={forget} disabled={busy || disabled}>{$_("app.addonAuthor.token.forget")}</button>
      {:else}
        {$_("app.addonAuthor.token.none")}
        <!-- A saved token that cannot be decrypted (another user, another machine) can still be removed -->
        {#if tokenState?.saved}<button class="ui-link link" onclick={forget} disabled={busy || disabled}>{$_("app.addonAuthor.token.forget")}</button>{/if}
      {/if}
    </p>
  {/if}
  <form
    class="row"
    onsubmit={(e) => {
      e.preventDefault();
      save();
    }}>
    <input
      bind:this={field}
      class="ui-input"
      type="password"
      autocomplete="off"
      bind:value={input}
      {disabled}
      aria-label={$_("app.addonAuthor.token.placeholder")}
      placeholder={$_("app.addonAuthor.token.placeholder")} />
    <UiButton type="submit" size="sm" variant={primary ? "primary" : "secondary"} loading={busy} disabled={disabled || !input.trim()}>
      {$_("app.addonAuthor.token.set")}
    </UiButton>
  </form>
  <label class="ui-check small"
    ><input type="checkbox" bind:checked={remember} {disabled} />
    {$_(tokenState && !tokenState.encrypted ? "app.addonAuthor.token.rememberObfuscated" : "app.addonAuthor.token.remember")}</label>
  {@render children?.()}
</div>

<style>
  .tf {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  p {
    margin: 0;
    color: var(--c-text);
  }
  .small {
    font-size: var(--fs-sm);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin: 0;
  }
  .ui-input {
    flex: 1;
    min-width: 240px;
  }
  .link {
    margin-left: 6px;
    font-size: inherit;
  }
</style>