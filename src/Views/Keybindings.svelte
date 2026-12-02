<script lang="ts" module>
  type Binds = Record<string, [string, string]>;
  /** Snapshot of the profiles as saved on disk, shared by every mount of the page. */
  let keptSnapshot: Record<string, Binds> = {};
</script>

<script lang="ts">
  import { onMount } from "svelte";
  import { _ } from "svelte-i18n";
  import { invoke } from "@tauri-apps/api/core";
  import { save, open } from "@tauri-apps/plugin-dialog";
  import { join } from "@tauri-apps/api/path";
  import { Plus, Pencil, Upload, Download, FolderInput, Trash2, Check, X, SearchX } from "lucide-svelte";
  import {
    profiles,
    profileKeyMap,
    applyKeyProfile,
    selectedProfile,
    showDlgRemoveProfile,
    removeProfileName,
    selectedProfileMap,
    updateCurrentBindsMap,
    showDlgApplyProfile,
    showDlgApplyProfileOk,
  } from "../store/profiles";
  import { DEFAULT_BIND_LTX, KEYS_MAP, NO_KEY } from "../consts";
  import { sortOptions, transformToKeymapArray, persistProfileSelection } from "../lib/profiles";
  import { appConfig } from "../store/main";

  import { Toggle, UiButton, EmptyState } from "../ui";
  import { SettingsPage, Section, ProfileBar, Callout, KeyCap, keyLabel, type NavItem, type BarAction, type SaveStatus } from "../ui/settings";

  let nameExist = $state(false);
  let renameDefaultError = $state(false);
  let invalidNameError = $state(false);
  let saving = $state(false);
  let saveStatus = $state<SaveStatus>(null);
  let selectedProfileName = $state("");
  /// Last failed profile operation, shown above the table.
  /// Before this, every failure ended in a bare `console.error` the user never saw.
  let opError = $state("");
  let query = $state("");
  let onlyConflicts = $state(false);
  /// Inline name form in the profile bar (instead of a permanent input).
  let nameMode = $state<"new" | "rename" | null>(null);
  let nameInput = $state("");

  /// Error codes returned by the keybind commands (src-tauri/src/consts.rs).
  const ERR_EXPORT_NOT_LTX = "EXPORT_NOT_LTX";

  function keybindErrorText(e: unknown, fallbackKey: string): string {
    if (`${e}`.includes(ERR_EXPORT_NOT_LTX)) return $_("app.keys.errors.exportNotLtx");

    return $_(fallbackKey);
  }

  const FORBIDDEN_NAME_RE = /[\\/:*?"<>|]/;
  const RESERVED_NAMES = /^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)/i;

  function isValidProfileName(name: string): boolean {
    const trimmed = name.trim();
    if (!trimmed || FORBIDDEN_NAME_RE.test(trimmed) || RESERVED_NAMES.test(trimmed.split(".")[0])) return false;
    if (trimmed.endsWith(".") || trimmed.endsWith(" ")) return false;
    return true;
  }

  // ---- Unsaved changes: a snapshot of every profile as it is on disk ----
  // Kept at module level: profileKeyMap outlives the page, so a remount must not take unsaved edits as saved.
  let snapshot = $state<Record<string, Binds>>(keptSnapshot);
  $effect(() => {
    keptSnapshot = snapshot;
  });

  function toBinds(list: KeybindingMap[] | undefined): Binds {
    const out: Binds = {};
    for (const b of list ?? []) out[b.action] = [b.key || NO_KEY, b.altkey || NO_KEY];
    return out;
  }

  // Profiles loaded / imported later get their snapshot when they first appear.
  $effect(() => {
    const missing = [...$profileKeyMap.keys()].filter((p) => !(p in snapshot));
    if (!missing.length) return;
    const next = { ...snapshot };
    for (const p of missing) next[p] = toBinds($profileKeyMap.get(p));
    snapshot = next;
  });

  type Change = { profile: string; action: string; was: [string, string] };
  let changes = $derived.by(() => {
    const out: Change[] = [];
    for (const [p, list] of $profileKeyMap) {
      const snap = snapshot[p];
      if (!snap) continue;
      for (const b of list) {
        const was = snap[b.action] ?? [NO_KEY, NO_KEY];
        if ((b.key || NO_KEY) !== was[0] || (b.altkey || NO_KEY) !== was[1]) out.push({ profile: p, action: b.action, was });
      }
    }
    return out;
  });
  let changedHere = $derived(new Map(changes.filter((c) => c.profile === $selectedProfile).map((c) => [c.action, c.was])));
  let dirty = $derived(
    changes.map((c) => ({
      id: `${c.profile}|${c.action}`,
      label: actionLabel(c.action) + (c.profile === $selectedProfile ? "" : ` (${c.profile.replace(".ltx", "")})`),
    })),
  );

  function revert() {
    for (const p of new Set(changes.map((c) => c.profile))) {
      const snap = snapshot[p];
      const current = $profileKeyMap.get(p) ?? [];
      profileKeyMap.setItem(
        p,
        current.map((b) => ({ ...b, key: snap[b.action]?.[0] ?? b.key, altkey: snap[b.action]?.[1] ?? b.altkey })),
      );
    }
    updateCurrentBindsMap();
  }

  function actionLabel(action: string): string {
    return $_(`app.keys.actions.${action}`, { default: action });
  }

  async function addProfileHandler() {
    nameExist = false;
    invalidNameError = false;
    opError = "";

    if (!$selectedProfile) return;
    if (!isValidProfileName(selectedProfileName)) {
      invalidNameError = true;
      return;
    }
    if ($profiles.find((p) => p.label === selectedProfileName || p.value === selectedProfileName)) {
      nameExist = true;
      return;
    }

    const name = `${selectedProfileName}.ltx`;
    const base = $selectedProfile;
    try {
      await invoke<void>("add_profile", { name, basedOnProfile: base });
    } catch (e) {
      console.error("add_profile failed:", e);
      opError = keybindErrorText(e, "app.keys.errors.addProfile");

      return;
    }

    // The backend copies the base profile as it is on disk.
    snapshot = { ...snapshot, [name]: { ...(snapshot[base] ?? toBinds($profileKeyMap.get(base))) } };
    profileKeyMap.setItem(name, $profileKeyMap.get(base)!);
    profiles.push({
      label: selectedProfileName.replace(".ltx", ""),
      value: name,
    });
    selectedProfile.set(name);
    updateCurrentBindsMap();
    sortOptions();
    await persistSelection(name);
  }

  /// persistProfileSelection with the error surfaced: an unhandled rejection
  /// left the config and the UI disagreeing about the selected profile.
  async function persistSelection(name: string): Promise<boolean> {
    try {
      await persistProfileSelection(name, $applyKeyProfile);

      return true;
    } catch (e) {
      console.error("persistProfileSelection failed:", e);
      opError = $_("app.keys.errors.selectProfile");

      return false;
    }
  }

  async function handleCheckApply() {
    if (!$selectedProfile) return;

    opError = "";
    // The backend saves nothing when applying the profile fails, so the
    // checkbox must go back to the value the config still holds — reading it
    // from the config store instead of negating the current one keeps the
    // rollback correct no matter when the binding updated the store.
    if (!(await persistSelection($selectedProfile))) {
      applyKeyProfile.set($appConfig.apply_key_profile ?? false);
    }
  }
  async function renameHandler() {
    nameExist = false;
    invalidNameError = false;
    opError = "";

    const oldName = $selectedProfile!;
    if (oldName === DEFAULT_BIND_LTX) {
      renameDefaultError = true;
      setTimeout(() => {
        renameDefaultError = false;
      }, 5000);
      return;
    }
    if (!isValidProfileName(selectedProfileName)) {
      invalidNameError = true;
      return;
    }
    if ($profiles.find((p) => p.label === selectedProfileName || p.value === selectedProfileName)) {
      nameExist = true;
      return;
    }

    const name = `${selectedProfileName.replace(".ltx", "")}.ltx`;
    try {
      await invoke<void>("rename_profile", { oldName, newName: name });
    } catch (e) {
      console.error("rename_profile failed:", e);
      opError = keybindErrorText(e, "app.keys.errors.renameProfile");

      return;
    }

    const nextSnap = { ...snapshot, [name]: snapshot[oldName] ?? toBinds($profileKeyMap.get(oldName)) };
    delete nextSnap[oldName];
    snapshot = nextSnap;
    const oldValue = $profileKeyMap.get(oldName)!;
    profileKeyMap.delItem(oldName);
    profileKeyMap.setItem(name, oldValue);
    profiles.set($profiles.filter((p) => p.value !== oldName));
    profiles.push({
      label: selectedProfileName.replace(".ltx", ""),
      value: name,
    });
    selectedProfile.set(name);
    updateCurrentBindsMap();
    sortOptions();
    await persistSelection(name);
  }

  async function handleSave() {
    if (saving) return;
    const payload: ProfileItem[] = [];

    // Every profile we have is written
    for (const profileName of $profileKeyMap.keys()) {
      const keymapArray = $profileKeyMap.get(profileName)!;

      const keybindsMap: Record<string, any> = {};
      keymapArray.forEach((item) => {
        keybindsMap[item.action] = {
          key: item.key,
          altkey: item.altkey,
        };
      });

      payload.push({
        name: profileName,
        keybinds: keybindsMap,
      });
    }

    opError = "";
    saving = true;
    try {
      await invoke("save_key_profiles", { profiles: payload });
      console.log("All profiles saved successfully");
      const next: Record<string, Binds> = {};
      for (const [p, list] of $profileKeyMap) next[p] = toBinds(list);
      snapshot = next;
      saveStatus = { tone: "ok", text: $_("ui.service.save.savedAt", { values: { time: new Date().toLocaleTimeString() } }) };
    } catch (err) {
      // The "Saved" state used to show here too: the profiles stayed
      // unwritten (or unapplied) while the button reported success.
      console.error("Failed to save profiles:", err);
      opError = keybindErrorText(err, "app.keys.errors.saveProfiles");
      saveStatus = { tone: "error", text: opError };
    } finally {
      saving = false;
    }
  }
  async function handleApplyToOther() {
    opError = "";
    const path = await open({ multiple: false, directory: true });

    if (!path || Array.isArray(path)) return;

    const userltxPath = await join(path, "appdata", "user.ltx");

    // Both invokes can reject (missing permissions, a broken user.ltx); without
    // a catch the failure was an unhandled rejection and the user saw nothing.
    try {
      const fileExists = await invoke("check_file_exists", { path: userltxPath });
      if (!fileExists) {
        showDlgApplyProfile.set(true);
        return;
      }

      await invoke<void>("apply_profile_to_ltx", { profileName: $selectedProfile, ltxPath: userltxPath });
    } catch (e) {
      console.error("apply_profile_to_ltx failed:", e);
      opError = keybindErrorText(e, "app.keys.errors.applyToOther");

      return;
    }

    showDlgApplyProfileOk.set(true);
  }
  async function handleImport() {
    opError = "";
    try {
      const path = await open({
        multiple: false,
        filters: [
          {
            name: "Keybind Profile",
            extensions: ["ltx"],
          },
        ],
      });

      if (!path || Array.isArray(path)) return;

      const newProfile: ProfileItem = await invoke("import_profile", { path });
      console.log("profile imported:", newProfile);

      profileKeyMap.setItem(newProfile.name, transformToKeymapArray(newProfile.keybinds));
      profiles.push({ label: newProfile.name.replace(".ltx", ""), value: newProfile.name });

      updateCurrentBindsMap();
      sortOptions();

      return newProfile;
    } catch (err) {
      console.error("import failed:", err);
      opError = keybindErrorText(err, "app.keys.errors.import");
    }
  }
  async function handleExport() {
    opError = "";
    try {
      const path = await save({
        filters: [
          {
            name: "Keybind Profile",
            extensions: ["ltx"],
          },
        ],
        defaultPath: $selectedProfile,
      });

      if (!path) return;

      await invoke("export_profile", { name: $selectedProfile, path });
      console.log("export done");
    } catch (err) {
      console.error("export failed:", err);
      opError = keybindErrorText(err, "app.keys.errors.export");
    }
  }
  async function handleSelectProfile(name: string) {
    opError = "";
    await persistSelection(name);
  }
  async function handleRemove(value: string) {
    removeProfileName.set(value);
    showDlgRemoveProfile.set(true);
  }

  // ---- Inline name form ----
  function openNameForm(mode: "new" | "rename") {
    nameExist = false;
    invalidNameError = false;
    renameDefaultError = false;
    if (mode === "rename" && $selectedProfile === DEFAULT_BIND_LTX) {
      renameDefaultError = true;
      setTimeout(() => (renameDefaultError = false), 5000);
      return;
    }
    nameMode = mode;
    nameInput = mode === "rename" ? ($selectedProfile ?? "").replace(".ltx", "") : "";
  }

  async function submitNameForm() {
    if (!nameMode) return;
    selectedProfileName = nameInput;
    if (nameMode === "new") await addProfileHandler();
    else await renameHandler();
    if (!nameExist && !invalidNameError && !renameDefaultError && !opError) nameMode = null;
  }

  function cancelNameForm() {
    nameMode = null;
    nameExist = false;
    invalidNameError = false;
    selectedProfileName = ($selectedProfile ?? "").replace(".ltx", "");
  }

  // ---- Key capture: [action, slot (0 main / 1 alt)] ----
  let editingTarget = $state<{ action: string; index: number } | null>(null);
  let unsupportedAction = $state<string | null>(null);
  let unsupportedTimer: ReturnType<typeof setTimeout> | undefined;

  function flagUnsupported(action: string) {
    // Key not supported by the engine — ignore and tell the user in the row.
    unsupportedAction = action;
    clearTimeout(unsupportedTimer);
    unsupportedTimer = setTimeout(() => (unsupportedAction = null), 3000);
  }

  function handleGlobalInput(event: KeyboardEvent | MouseEvent) {
    if (!editingTarget) return;

    // Cancel on Esc
    if (event instanceof KeyboardEvent && event.code === "Escape") {
      editingTarget = null;
      return;
    }
    if (event instanceof KeyboardEvent && event.code === "Delete") {
      updateBinding(editingTarget.action, editingTarget.index, NO_KEY);
      editingTarget = null;
      return;
    }

    event.preventDefault();
    let pressedKey = "";

    if (event instanceof KeyboardEvent) {
      // event.code gives KeyQ, Digit1, Space… regardless of the layout
      pressedKey = KEYS_MAP[event.code] || "";
      if (!pressedKey) {
        flagUnsupported(editingTarget.action);
        editingTarget = null;
        return;
      }
    } else if (event instanceof MouseEvent) {
      // Mouse buttons (0: Left, 1: Middle, 2: Right)
      pressedKey = KEYS_MAP[`Mouse${event.button}`] || "";
      if (!pressedKey) {
        flagUnsupported(editingTarget.action);
        editingTarget = null;
        return;
      }
    }

    if (pressedKey) {
      // Detect key conflicts: if the pressed key is already bound to ANY
      // slot (main or alt) of ANY action, remove it from there first.
      const currentMap = $profileKeyMap.get($selectedProfile ?? "");
      if (currentMap) {
        for (const binding of currentMap) {
          // Check the same action's other slot (e.g. setting main key that
          // matches the alt key of the same action).
          if (binding.action === editingTarget.action) {
            const otherSlot = editingTarget.index === 0 ? 1 : 0;
            const otherKey = otherSlot === 0 ? binding.key : binding.altkey;
            if (otherKey === pressedKey) {
              updateBinding(binding.action, otherSlot, NO_KEY);
            }
            continue;
          }
          // Check both slots of other actions.
          if (binding.key === pressedKey) {
            updateBinding(binding.action, 0, NO_KEY);
          }
          if (binding.altkey === pressedKey) {
            updateBinding(binding.action, 1, NO_KEY);
          }
        }
      }

      updateBinding(editingTarget.action, editingTarget.index, pressedKey);
      editingTarget = null;
    }
  }

  function updateBinding(action: string, index: number, newKey: string) {
    if (!$selectedProfile) {
      return;
    }

    const currentProfileName = $selectedProfile;
    const currentMap = $profileKeyMap.get(currentProfileName);

    if (currentMap) {
      const nextMap = currentMap.map((b) => ({ ...b }));
      let bindingIndex = nextMap.findIndex((b) => b.action === action);
      if (bindingIndex === -1) {
        nextMap.push({ action, key: index === 0 ? newKey : NO_KEY, altkey: index === 1 ? newKey : NO_KEY });
      } else {
        if (index === 0) nextMap[bindingIndex].key = newKey;
        else nextMap[bindingIndex].altkey = newKey;
      }

      profileKeyMap.setItem(currentProfileName, nextMap);
      updateCurrentBindsMap();
    }
  }

  // Reset when the window loses focus or the pointer leaves the table
  function stopEditing() {
    editingTarget = null;
  }

  $effect(() => {
    $selectedProfile = $selectedProfile;
    if ($selectedProfile) {
      selectedProfileName = $selectedProfile.replace(".ltx", "");
      updateCurrentBindsMap();
    }
  });

  onMount(() => {
    updateCurrentBindsMap();
  });

  // ---- Table model: groups, conflicts, filter ----
  let readOnly = $derived($selectedProfile === DEFAULT_BIND_LTX);
  let hasProfile = $derived(!!$selectedProfile && $profileKeyMap.has($selectedProfile));

  /// key -> actions bound to it (both slots) in the selected profile
  let keyUsers = $derived.by(() => {
    const m = new Map<string, string[]>();
    for (const [, list] of $selectedProfileMap) {
      for (const action of Object.keys(list)) {
        for (const k of list[action]) {
          if (!k || k === NO_KEY) continue;
          const arr = m.get(k) ?? [];
          if (!arr.includes(action)) arr.push(action);
          m.set(k, arr);
        }
      }
    }
    return m;
  });

  function conflictsOf(action: string, binds: [string, string]): string[] {
    const out = new Set<string>();
    for (const k of binds) {
      if (!k || k === NO_KEY) continue;
      for (const other of keyUsers.get(k) ?? []) if (other !== action) out.add(other);
    }
    return [...out];
  }

  type Row = { action: string; label: string; binds: [string, string]; conflicts: string[] };
  type Group = { id: string; name: string; label: string; rows: Row[]; total: number; conflicts: number; changed: boolean };

  let groups = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const out: Group[] = [];
    for (const [groupName, list] of $selectedProfileMap) {
      const all: Row[] = Object.keys(list).map((action) => ({
        action,
        label: actionLabel(action),
        binds: list[action],
        conflicts: conflictsOf(action, list[action]),
      }));
      const rows = all.filter((r) => {
        if (onlyConflicts && r.conflicts.length === 0) return false;
        if (!q) return true;
        return (
          r.label.toLowerCase().includes(q) ||
          r.action.toLowerCase().includes(q) ||
          r.binds.some((k) => k !== NO_KEY && (k.toLowerCase().includes(q) || keyLabel(k).toLowerCase() === q || keyLabel(k).toLowerCase().includes(q)))
        );
      });
      out.push({
        id: `g-${groupName}`,
        name: groupName,
        label: $_(`app.keys.group.${groupName}`, { default: groupName }),
        rows,
        total: all.length,
        conflicts: all.filter((r) => r.conflicts.length > 0).length,
        changed: all.some((r) => changedHere.has(r.action)),
      });
    }
    return out;
  });

  let visibleRows = $derived(groups.reduce((n, g) => n + g.rows.length, 0));
  let totalConflicts = $derived(groups.reduce((n, g) => n + g.conflicts, 0));

  let nav = $derived<NavItem[]>(
    groups.map((g) => ({
      id: g.id,
      label: g.label,
      count: g.total,
      changed: g.changed,
      problem: g.conflicts > 0,
      problemTone: "warn" as const,
      hidden: g.rows.length === 0,
    })),
  );

  let profileItems = $derived($profiles.map((p) => ({ value: p.value, label: p.label })));
  let barActions = $derived<BarAction[]>([
    { id: "new", label: $_("ui.service.kb.new"), icon: Plus, onclick: () => openNameForm("new"), disabled: !$selectedProfile },
    {
      id: "rename",
      label: $_("app.btn.rename"),
      icon: Pencil,
      onclick: () => openNameForm("rename"),
      disabled: !$selectedProfile,
      title: readOnly ? $_("app.input.checks.renameDefaultError") : undefined,
    },
    { id: "import", label: $_("ui.service.kb.import"), icon: Upload, onclick: handleImport },
    { id: "export", label: $_("ui.service.kb.export"), icon: Download, onclick: handleExport, disabled: !$selectedProfile },
    { id: "exportTo", label: $_("ui.service.kb.toOther"), icon: FolderInput, onclick: handleApplyToOther, disabled: !$selectedProfile, title: $_("app.btn.applyToOther") },
    {
      id: "delete",
      label: $_("ui.service.kb.delete"),
      icon: Trash2,
      danger: true,
      disabled: !$selectedProfile || readOnly,
      onclick: () => $selectedProfile && handleRemove($selectedProfile),
    },
  ]);
</script>

<svelte:window onkeydown={editingTarget ? handleGlobalInput : null} onmousedown={editingTarget ? handleGlobalInput : null} onblur={stopEditing} />

<SettingsPage
  over={$_("ui.service.over.setup")}
  title={$_("ui.nav.keybindings")}
  subtitle={$_("ui.service.kb.subtitle")}
  saveMode="explicit"
  {nav}
  searchable
  searchPlaceholder={$_("ui.service.kb.search")}
  bind:query
  colWidth={980}
  {dirty}
  onSave={handleSave}
  onRevert={revert}
  {saving}
  status={saveStatus}>
  {#snippet actions()}
    <Toggle
      checked={$applyKeyProfile}
      label={$_("app.params.applyKeyProfile")}
      onchange={(v) => {
        applyKeyProfile.set(v);
        handleCheckApply();
      }} />
  {/snippet}

  {#snippet bar()}
    <ProfileBar
      caption={$_("ui.service.kb.profile")}
      items={profileItems}
      value={$selectedProfile}
      onchange={(v) => {
        selectedProfile.set(v);
        handleSelectProfile(v);
      }}
      actions={barActions}
      form={nameMode ? nameForm : undefined}>
      {#snippet below()}
        {#if nameExist}<span class="err">{$_("app.input.checks.profileExists")}</span>{/if}
        {#if renameDefaultError}<span class="err">{$_("app.input.checks.renameDefaultError")}</span>{/if}
        {#if invalidNameError}<span class="err">{$_("app.input.checks.invalidProfileName")}</span>{/if}
        {#if readOnly && !nameMode}<span class="note">{$_("ui.service.kb.readOnly")}</span>{/if}
      {/snippet}
    </ProfileBar>
  {/snippet}

  {#snippet navFooter()}
    <Toggle bind:checked={onlyConflicts} label={$_("ui.service.kb.onlyConflicts", { values: { count: totalConflicts } })} />
  {/snippet}

  {#if opError}
    <Callout tone="error" text={opError} onclose={() => (opError = "")} />
  {/if}

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="tables" onmouseleave={stopEditing}>
    {#if hasProfile}
      {#each groups as g (g.id)}
        {#if g.rows.length > 0}
          <Section id={g.id} title={g.label} count={g.total} changed={g.changed} problem={g.conflicts > 0} problemTone="warn" filterable={false} flush>
            <div class="kb">
              <div class="kb-head">
                <span>{$_("app.keys.header.action")}</span>
                <span>{$_("app.keys.header.key")}</span>
                <span>{$_("app.keys.header.altkey")}</span>
                <span></span>
              </div>
              {#each g.rows as r (r.action)}
                {@const was = changedHere.get(r.action)}
                <div class="kb-row" class:changed={!!was} title={was ? $_("ui.service.page.was", { values: { value: `${keyLabel(was[0])} / ${keyLabel(was[1])}` } }) : undefined}>
                  <span class="act">{r.label}</span>
                  {#each [0, 1] as slot (slot)}
                    {@const k = r.binds[slot]}
                    <span>
                      <KeyCap
                        value={k}
                        state={editingTarget?.action === r.action && editingTarget?.index === slot
                          ? "waiting"
                          : readOnly
                            ? "readonly"
                            : k === NO_KEY || !k
                              ? "empty"
                              : r.conflicts.length && (keyUsers.get(k)?.length ?? 0) > 1
                                ? "shared"
                                : "set"}
                        onclick={() => {
                          if (!readOnly) editingTarget = { action: r.action, index: slot };
                        }} />
                    </span>
                  {/each}
                  <span class="st">
                    {#if unsupportedAction === r.action}
                      <span class="err">{$_("app.dlg.keyNotSupported")}</span>
                    {:else if editingTarget?.action === r.action}
                      <span class="dim">{$_("ui.service.kb.editHint")}</span>
                    {:else if r.conflicts.length}
                      <span class="shared-note">⚠ {$_("ui.service.kb.alsoOn", { values: { list: r.conflicts.map(actionLabel).join(", ") } })}</span>
                    {/if}
                  </span>
                </div>
              {/each}
            </div>
          </Section>
        {/if}
      {/each}
      {#if visibleRows === 0}
        <EmptyState icon={SearchX} title={$_("ui.service.kb.nothing")} text={onlyConflicts ? $_("ui.service.kb.noConflicts") : undefined} />
      {/if}
    {:else}
      <EmptyState title={$_("ui.service.kb.noProfile")} />
    {/if}
  </div>
</SettingsPage>

{#snippet nameForm()}
  {#if nameMode}
    <input
      class="ui-input name-input"
      class:invalid={nameExist || invalidNameError}
      placeholder={$_("app.labels.profile_name_holder")}
      bind:value={nameInput}
      onkeydown={(e) => {
        if (e.key === "Enter") submitNameForm();
        if (e.key === "Escape") cancelNameForm();
      }} />
    <UiButton size="sm" variant="primary" icon={Check} onclick={submitNameForm}>
      {nameMode === "new" ? $_("ui.service.kb.create") : $_("app.btn.rename")}
    </UiButton>
    <UiButton size="sm" variant="ghost" icon={X} onclick={cancelNameForm}>{$_("ui.service.kb.cancel")}</UiButton>
    {#if nameMode === "new"}<span class="hint">{$_("ui.service.kb.basedOn", { values: { name: ($selectedProfile ?? "").replace(".ltx", "") } })}</span>{/if}
  {/if}
{/snippet}

<style>
  .tables {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .kb {
    display: flex;
    flex-direction: column;
  }
  .kb-head,
  .kb-row {
    display: grid;
    grid-template-columns: minmax(200px, 300px) 150px 150px minmax(0, 1fr);
    align-items: center;
    column-gap: 12px;
    padding: 0 12px 0 18px;
  }
  .kb-head {
    min-height: 28px;
    font-family: var(--f-head);
    font-size: var(--fs-xs);
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--c-text-3);
    border-bottom: 1px solid var(--c-line);
  }
  .kb-row {
    position: relative;
    min-height: 34px;
    padding-top: 4px;
    padding-bottom: 4px;
    border-bottom: 1px solid var(--c-line-soft);
  }
  .kb-row:last-child {
    border-bottom: none;
  }
  .kb-row:hover {
    background: var(--c-hover);
  }
  .kb-row.changed::before {
    content: "";
    position: absolute;
    left: 6px;
    top: 50%;
    margin-top: -3px;
    width: 6px;
    height: 6px;
    background: var(--c-text);
  }
  .act {
    color: var(--c-text);
    line-height: 1.3;
  }
  .st {
    font-size: var(--fs-sm);
    min-width: 0;
    text-align: right;
  }
  .err {
    color: var(--c-red-hi);
    font-size: var(--fs-sm);
  }
  /* A key shared with other actions: the engine allows it, so it is a note, not an error. */
  .shared-note {
    color: var(--c-yellow);
    font-size: var(--fs-sm);
  }
  .note,
  .hint,
  .dim {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }
  .name-input {
    width: 240px;
  }
</style>
