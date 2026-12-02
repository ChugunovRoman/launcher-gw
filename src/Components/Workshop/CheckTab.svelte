<script lang="ts">
  // "Check" tab (plan §8.4, frame 08): author_check of the folder — the counts, the findings by level with the
  // validator code, the file and a way to fix it; "Check again". The same rules as the catalog CI.
  import { _, locale } from "svelte-i18n";
  import { XCircle, AlertTriangle, Info, RefreshCw, CheckCircle2 } from "lucide-svelte";
  import { Section } from "../../ui/settings";
  import { UiButton, ProgressBar } from "../../ui";
  import { formatBytes, type Finding, type FolderCheck } from "../../lib/addonAuthor";
  import { openFolder, shortDate } from "../../lib/workshop";

  let {
    check,
    checkedAt,
    busy = false,
    path,
    onrecheck,
    ontab,
  }: {
    check: FolderCheck | null;
    checkedAt: string | null;
    busy?: boolean;
    path: string;
    onrecheck: () => void;
    ontab: (tab: string) => void;
  } = $props();

  let groups = $derived(
    check
      ? ([
          { level: "error", title: $_("ui.workshop.check.errors"), list: check.findings.filter((f) => f.level === "error") },
          { level: "warning", title: $_("ui.workshop.check.warnings"), list: check.findings.filter((f) => f.level === "warning") },
          { level: "note", title: $_("ui.workshop.check.notes"), list: check.findings.filter((f) => f.level === "note") },
        ] as const)
      : [],
  );

  function fix(f: Finding): { label: string; run: () => void } | null {
    const p = f.path.replace(/\\/g, "/");
    if (p.startsWith("catalog/")) return { label: $_("ui.workshop.check.fixCard"), run: () => ontab("card") };
    if (p === "addon.ltx") return { label: $_("ui.workshop.check.fixManifest"), run: () => ontab("manifest") };
    if (p) {
      const dir = p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "";
      return { label: $_("ui.workshop.check.showInFolder"), run: () => void openFolder(dir ? `${path}\\${dir.replace(/\//g, "\\")}` : path).catch(() => null) };
    }
    return null;
  }
</script>

{#if !check}
  {#if busy}
    <ProgressBar value={null} label={$_("ui.workshop.check.running")} />
  {:else}
    <div class="row">
      <span class="ui-muted">{$_("ui.workshop.check.never")}</span>
      <UiButton variant="primary" icon={RefreshCw} onclick={onrecheck}>{$_("ui.workshop.check.run")}</UiButton>
    </div>
  {/if}
{:else}
  <div class="counts">
    <div class="cn e" class:bad={check.errors > 0}>
      <span class="v">{check.errors}</span>
      <span class="l"><b>{$_("ui.workshop.check.errors")}</b>{$_("ui.workshop.check.errorsHint")}</span>
    </div>
    <div class="cn w">
      <span class="v">{groups[1].list.length}</span>
      <span class="l"><b>{$_("ui.workshop.check.warnings")}</b>{$_("ui.workshop.check.warningsHint")}</span>
    </div>
    <div class="cn n">
      <span class="v">{groups[2].list.length}</span>
      <span class="l"><b>{$_("ui.workshop.check.notes")}</b>{$_("ui.workshop.check.notesHint")}</span>
    </div>
    <div class="cn meta">
      <span class="l">
        <b>{checkedAt ? $_("ui.workshop.check.checkedAt", { values: { time: shortDate(checkedAt, $locale ?? "ru") } }) : $_("ui.workshop.check.checked")}</b>
        {$_("ui.workshop.check.files", { values: { count: check.fileCount, size: formatBytes(check.totalSize) } })}
        <span class="ui-dim xs">{$_("ui.workshop.check.sameRules")}</span>
      </span>
      <span class="sp"></span>
      <UiButton icon={RefreshCw} loading={busy} onclick={onrecheck}>{$_("ui.workshop.check.again")}</UiButton>
    </div>
  </div>

  {#each groups as g (g.level)}
    {#if g.level !== "note" || g.list.length > 0}
      <Section id={`f-${g.level}`} title={g.title} count={g.list.length} flush problem={g.level !== "note" && g.list.length > 0} problemTone={g.level === "error" ? "danger" : "warn"} filterable={false}>
        {#if g.list.length === 0}
          <div class="row small ui-ok none">
            <CheckCircle2 size={14} />{g.level === "error" ? $_("ui.workshop.check.noErrors") : $_("ui.workshop.check.noWarnings")}
          </div>
        {:else}
          {#each g.list as f, i (i)}
            {@const fx = fix(f)}
            <div class="finding {f.level}">
              <span class="lv">
                {#if f.level === "error"}<XCircle size={15} />{:else if f.level === "warning"}<AlertTriangle size={15} />{:else}<Info size={15} />{/if}
              </span>
              <div>
                <div class="h">
                  <b>{$_(`app.addonAuthor.codes.${f.code}`, { default: f.code })}</b>
                  <span class="code">{f.code}</span>
                  {#if f.path}<span class="path">{f.path}</span>{/if}
                </div>
                {#if f.message}<div class="d">{f.message}</div>{/if}
              </div>
              <div class="fx">
                {#if fx}<UiButton size="sm" onclick={fx.run}>{fx.label}</UiButton>{/if}
              </div>
            </div>
          {/each}
        {/if}
      </Section>
    {/if}
  {/each}
{/if}

<style>
  .none {
    padding: 10px 12px;
  }
</style>