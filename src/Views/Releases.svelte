<!-- Releases page of the development hub (concept DV-D1 "Workbench"): list -> detail.
     Every release is a workplace where a patch goes through three steps: Collect -> Upload -> Index.
     The handlers below are the ones of the former single-page view, unchanged; the markup is split
     into Components/Dev/{ReleaseList,CollectStep,UploadStep}.svelte. -->
<script lang="ts">
  import { _ } from "svelte-i18n";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { invoke } from "@tauri-apps/api/core";
  import { get } from "svelte/store";
  import { join } from "@tauri-apps/api/path";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import { RefreshCw, Plus, Fingerprint, Cpu, Copy, X, Check, ArrowRight, LoaderCircle } from "lucide-svelte";
  import { configReady, radioApiProvider } from "../store/main";
  import { showUploading, inProcess, versions, logText, releaseName, releasePath, totalFiles, uploadedFiles, uploadFilesMap } from "../store/upload";
  import { loadVersions } from "../lib/versions";
  import { choosePath } from "../utils/path";
  import { DEFAULT_EXCLUDE_PATTERNS } from "../consts";
  import {
    patchUploads,
    patchCollectProgress,
    readPatchUpload,
    updatePatchUpload,
    getPatchUpload,
    resetPatchUploadProgress,
    resetPatchUploadForm,
    isPatchUploadActive,
    type PatchUploadState,
  } from "../store/patchUpload";
  import { openEnginePublish } from "../lib/enginePublish";
  import { PATCH_STAGE_LABEL_KEYS } from "../lib/patchUpload";
  import { parseBytes } from "../utils/dwn";

  import { UiButton, ProgressBar, Alert, Badge, EmptyState } from "../ui";
  import SnapshotQueue from "../Components/Dev/SnapshotQueue.svelte";
  import { translateBackendError } from "../lib/errorCodes";
  import { gameTag, isDevChannel } from "../lib/gameSnapshot";
  import DevHead from "../Components/Dev/DevHead.svelte";
  import Field from "../Components/Dev/Field.svelte";
  import ReleaseList from "../Components/Dev/ReleaseList.svelte";
  import CollectStep from "../Components/Dev/CollectStep.svelte";
  import UploadStep from "../Components/Dev/UploadStep.svelte";
  import {
    unpublishedReleases,
    releasesFocus,
    devTabRequest,
    tokenMasks,
    tokenMasksLoaded,
  } from "../Components/Dev/devState";

  // 5.18: Use version name (or special string key) instead of numeric index
  // so that expanding a card survives a list replacement (e.g. after refresh).
  let expandedName = $state<string | null>(null);
  let refreshing = $state(false);
  // 5.20: surfaced to the user instead of console-only.
  let listError = $state("");
  let createError = $state("");
  // 5.21 / Q4: releases that exist on the provider but are missing from the
  // published index — i.e. not visible to players yet. Kept in the shared store
  // `unpublishedReleases` (also feeds the badge of the hub submenu).
  // Two-step confirmation for the forced index re-publish (it can shrink the
  // index, so it must not fire on a single stray click).
  let forceConfirm = $state(false);
  let forcePublishing = $state(false);

  // REGR-4: Reactive guard — load versions when the tab opens AND config is
  // ready.  A plain onMount reads $configReady once; if the tab is opened
  // before init completes, the load never fires.
  let loaded = $state(false);
  $effect(() => {
    if ($configReady && !loaded) {
      loaded = true;
      fetchVersions();
    }
  });
  let republishingIndex = $state(false);
  let republishIndexMsg = $state<"ok" | "err" | "">("");
  let indexPreviewJson = $state("");
  let indexCommitting = $state(false);
  let indexCommitted = $state(false);

  // --- Get SHA (developer tool: server-side asset hashes, filled into a
  // full copy of the release/patch manifest.json for a straight paste-over) ---
  let shaBusy = $state<string | null>(null);
  let shaResults = $state<Map<string, ReleaseManifest>>(new Map());
  let shaErrors = $state<Map<string, string>>(new Map());

  async function handleGetSha(releaseNameStr: string) {
    if (shaBusy) return;
    shaBusy = releaseNameStr;
    // Svelte 5 does not proxy Map: reassigning the SAME reference after
    // .delete() is a no-op for reactivity — build a new Map instead, same as
    // the Map-reactivity fix in Versions.svelte.
    shaErrors = new Map(shaErrors);
    shaErrors.delete(releaseNameStr);

    try {
      // The same updated manifest JSON is also pushed to the log panel by
      // the backend via the upload-log listener.
      const result = await invoke<ReleaseManifest>("get_release_assets_sha", { name: releaseNameStr });
      shaResults = new Map(shaResults).set(releaseNameStr, result);
    } catch (e: any) {
      const msg = typeof e === "string" ? e : String(e?.message ?? e);
      shaErrors = new Map(shaErrors).set(releaseNameStr, msg);
      logText.push(msg);
    } finally {
      shaBusy = null;
    }
  }

  function shaResultJson(manifest: ReleaseManifest): string {
    return JSON.stringify(manifest, null, 2);
  }

  // --- Patch collection (stage 1 of partial updates) ---
  let patchSourcePath = $state("");
  let patchSnapshot = $state(true);
  let snapshotBase = $state("");
  let lastPackSource = $state("");
  let collectingPatch = $state(false);
  let patchResult = $state<PatchCollectResult | null>(null);
  let patchError = $state("");
  let rebuildTags = $state<string[]>([]);
  let rebuildTag = $state("");
  let loadingTags = $state(false);
  let rebuilt = $state<{path: string; tag: string} | null>(null);

  async function toggleRebuild(name: string) {
    patchError = "";
    if (rebuildTags.length) {
      rebuildTags = [];
      rebuildTag = "";
      return;
    }
    loadingTags = true;
    try {
      const tags = await invoke<string[]>("patch_rebuild_tags", { name });
      if (expandedName !== name) return;
      rebuildTags = tags;
      rebuildTag = tags[0] ?? "";
      if (!tags.length) patchError = $_("ui.dev.rel.noRebuild");
    } catch (e) {
      patchError = errText(e);
    } finally {
      loadingTags = false;
    }
  }
  let patchExcludePatterns = $state<string[]>([...DEFAULT_EXCLUDE_PATTERNS]);
  let patchExcludeText = $state("");
  // Automatic collect mode for the selected source path: git (tag..HEAD) or
  // folder (every file under the path, when it has no git repository).
  let patchSourceMode = $state<CollectMode | null>(null);
  // Faction editor props the developer keeps in the patch fragment.  Filled
  // from every successful collect (all props enabled) and sent to upload_patch.
  // Svelte 5 does not proxy Set: every mutation must reassign a NEW Set,
  // same as the Map-reactivity pattern used above for shaResults/shaErrors.
  let feSelectedFields = $state<Set<string>>(new Set());

  function toggleFeField(field: string) {
    const next = new Set(feSelectedFields);
    if (next.has(field)) next.delete(field);
    else next.add(field);
    feSelectedFields = next;
  }

  /// Cheap probe so the form can label the automatic mode before collecting.
  async function refreshPatchSourceMode(path: string) {
    if (!path.trim()) {
      patchSourceMode = null;
      return;
    }
    try {
      const mode = await invoke<string>("detect_patch_source_mode", { sourceDir: path });
      patchSourceMode = mode === "folder" ? "folder" : "git";
    } catch (e) {
      console.error("detect_patch_source_mode failed:", e);
      patchSourceMode = null;
    }
  }

  /// Opens the folder holding the pending fragment in the system file manager
  /// (same command the version screen uses for the game/log folders).
  async function handleShowFeFragment(event: Event) {
    event.stopPropagation();

    if (!patchResult) return;

    try {
      const path = await join(patchResult.patch_dir, "appdata", "patches");
      await invoke("open_explorer", { path });
    } catch (e) {
      console.error("handleShowFeFragment failed:", e);
    }
  }

  function repoStatusClass(status: string): string {
    switch (status) {
      case "collected":
        return "repo-status collected";
      case "error":
        return "repo-status error";
      default:
        return "repo-status skipped";
    }
  }

  async function choosePatchSourcePath(event: Event) {
    event.stopPropagation();

    await choosePath((selected) => {
      patchSourcePath = selected;
      snapshotBase = "";
      invoke("set_patch_source_dir", { source: selected });
      refreshPatchSourceMode(selected);
    });
  }

  async function handleCollectPatch(event: Event, releaseName: string) {
    event.stopPropagation();

    if (!patchSourcePath.trim() || collectingPatch) return;

    // Sync textarea -> patterns array before collecting.
    syncExcludeTextToPatterns();

    const target = rebuildTag;
    collectingPatch = true;
    patchError = "";
    patchResult = null;
    patchCollectProgress.set(null);
    feSelectedFields = new Set();

    try {
      patchResult = await invoke<PatchCollectResult>("collect_patch", {
        sourceDir: patchSourcePath,
        excludePatterns: patchExcludePatterns,
        rebuildTag: target || null,
        releaseName,
      });
      rebuilt = target ? {path: patchResult.patch_dir, tag: target} : null;
      patchSourceMode = patchResult.collect_mode;
      // Every collected prop is enabled by default — the developer only has to
      // uncheck what must not reach the players.
      feSelectedFields = new Set(patchResult.fe_updated_fields);
      // Persist the source path for next session.
      invoke("set_patch_source_dir", { source: patchSourcePath });
      // Prefill the per-version "add patch" form with the collected folder.
      lastPatchUploadPath = patchResult.patch_dir;
      // If a version is expanded, also update its state directly.
      if (expandedName !== null && !expandedName.startsWith("__")) {
        const vn = expandedName;
        // Never swap the folder under a patch that is uploading right now.
        if (vn === releaseName && !isPatchUploadActive(getPatchUpload(vn))) {
          updateUploadState(vn, (s) => {
            s.uploadPath = patchResult!.patch_dir;
            s.uploadName = target;
          });
          void detectPatchEngine(vn);
        }
      }
      invoke("set_patch_upload_dir", { path: patchResult.patch_dir });
    } catch (e) {
      console.error("handleCollectPatch failed:", e);
      patchError = errText(e);
    } finally {
      collectingPatch = false;
    }
  }

  // --- Patch upload (stage 2 of partial updates) ---
  // Per-version state lives in the global store (store/patchUpload.ts) and is
  // filled by the global listeners (lib/patchUpload.ts), so it survives
  // switching tabs.
  // Global default upload path (from collect or config).
  let lastPatchUploadPath = $state("");

  /// Non-mutating read for template use.
  function readUploadState(map: Map<string, PatchUploadState>, versionName: string): PatchUploadState {
    return readPatchUpload(map, versionName, lastPatchUploadPath);
  }

  function updateUploadState(versionName: string, updater: (s: PatchUploadState) => void) {
    updatePatchUpload(versionName, updater, lastPatchUploadPath);
  }

  /// «Stop» works only while files are uploaded: the backend checks the cancel
  /// signal only in that stage (packing, index publishing and tagging go on).
  function canCancelPatchUpload(s: PatchUploadState): boolean {
    return s.status === "running" && s.currentStage === "upload";
  }

  /// Fallback for the case `patch-upload-finished` never arrives (e.g. the
  /// command failed before its first event). Events may be delivered a bit
  /// after the invoke promise settles, so give them a moment first.
  const FINISHED_FALLBACK_MS = 1500;
  function applyUploadFallback(versionName: string, outcome: { result: PatchUploadResult } | { error: string }) {
    setTimeout(() => {
      const s = getPatchUpload(versionName);
      if (!s || !isPatchUploadActive(s)) return;
      updateUploadState(versionName, (st) => {
        st.pendingStart = false;
        if ("result" in outcome) {
          st.status = "done";
          st.result = outcome.result;
          st.repos = outcome.result.repos;
          const engineMessages = new Set(st.engineWarnings.map((w) => w.message));
          st.warnings = [...new Set([...st.warnings, ...outcome.result.warnings.filter((w) => !engineMessages.has(w))])];
          st.currentStage = null;
          resetPatchUploadForm(st);
        } else {
          st.status = "failed";
          st.error = { stage: st.currentStage, message: outcome.error, code: null };
        }
      });
    }, FINISHED_FALLBACK_MS);
  }

  async function choosePatchUploadPath(event: Event, versionName: string) {
    event.stopPropagation();

    await choosePath((selected) => {
      updateUploadState(versionName, (s) => {
        s.uploadPath = selected;
        // The detection belongs to the previous folder.
        s.engineDetection = null;
        s.engineDetectError = null;
      });
      invoke("set_patch_upload_dir", { path: selected });
      void detectPatchEngine(versionName);
    });
  }

  /// Engine build of the patch folder (`<uploadPath>/bin/xrCore.dll`,
  /// fixes plan §1.2): prefills an empty engine pin and shows whether the
  /// build is published in engine_1 of the release.
  async function detectPatchEngine(versionName: string) {
    const state = readUploadState(get(patchUploads), versionName);
    if (!state.uploadPath.trim() || state.engineDetecting) return;
    const sourcePath = state.uploadPath;
    updateUploadState(versionName, (s) => {
      s.engineDetecting = true;
      s.engineDetection = null;
      s.engineDetectError = null;
    });
    try {
      const tag = await invoke<string | null>("patch_rebuild_info", { patchDir: sourcePath });
      if (getPatchUpload(versionName)?.uploadPath === sourcePath && tag) {
        rebuilt = {path: sourcePath, tag};
        updateUploadState(versionName, (s) => { s.uploadName = tag; });
      }
      const detection = await invoke<EngineDetection>("detect_engine_version", { sourcePath, releaseName: versionName });
      updateUploadState(versionName, (s) => {
        if (s.uploadPath !== sourcePath) return;
        s.engineDetection = detection;
        if (detection.version && (!s.engineVersion.trim() || tag)) s.engineVersion = detection.version;
      });
    } catch (e) {
      updateUploadState(versionName, (s) => {
        if (s.uploadPath === sourcePath) s.engineDetectError = errText(e);
      });
    } finally {
      updateUploadState(versionName, (s) => {
        s.engineDetecting = false;
      });
    }
  }

  // Detect the engine of the patch folder when a release card opens with a
  // folder that was not checked yet in this session.
  $effect(() => {
    const vn = expandedName;
    if (!vn || vn.startsWith("__")) return;
    const s = getPatchUpload(vn);
    const path = s?.uploadPath ?? lastPatchUploadPath;
    if (path.trim() && !s?.engineDetection && !s?.engineDetectError && !s?.engineDetecting && !isPatchUploadActive(s)) {
      void detectPatchEngine(vn);
    }
  });

  async function handleUploadPatch(event: Event, releaseNameStr: string) {
    event.stopPropagation();

    const state = readUploadState(get(patchUploads), releaseNameStr);
    const dev = isDevChannel(releaseNameStr);
    if (!state.uploadPath.trim() || isPatchUploadActive(state)) return;
    let replaceTag: string | null;
    try {
      replaceTag = await invoke<string | null>("patch_rebuild_info", { patchDir: state.uploadPath });
      if (replaceTag) {
        const destination = dev ? "GitHub + GitLab" : $_("app.servers." + $radioApiProvider);
        if (!await ask($_("ui.dev.rel.confirmRebuild", {values: {tag: replaceTag, destination, name: releaseNameStr}}),
          {kind: "warning", title: $_("ui.dev.rel.rebuild")})) return;
      }
    } catch (e) {
      applyUploadFallback(releaseNameStr, { error: errText(e) });
      return;
    }
    if (!replaceTag && !dev && !state.uploadName.trim()) return;
    if (!replaceTag && (dev || patchSnapshot) && (!fullGame || (!dev && !gameTag(state.uploadName)))) return;
    if (isPatchUploadActive(getPatchUpload(releaseNameStr))) return;

    // Every event carries `release_name`; the first `stage prepare running`
    // event confirms the start and resets the state again.
    updateUploadState(releaseNameStr, (s) => {
      resetPatchUploadProgress(s);
      s.uploadPath = state.uploadPath;
      s.status = "running";
      s.pendingStart = true;
    });

    // Reuse collect results (deleted files / base tag) when uploading the
    // folder produced by the collector in this session.
    const fromCollect = patchResult !== null && patchResult.patch_dir === state.uploadPath;
    // Folder-mode collects have no git repos to tag — skip TagRepos entirely.
    const collectMode: CollectMode | null = fromCollect && patchResult ? patchResult.collect_mode : null;

    try {
      const patchName = replaceTag ?? (dev ? await invoke<string>("dev_patch_tag", { patchDir: state.uploadPath }) : state.uploadName);
      if (dev) {
        updateUploadState(releaseNameStr, (s) => { s.uploadName = patchName; });
      }
      const result = await invoke<PatchUploadResult>("upload_patch", {
        name: releaseNameStr,
        patchName,
        replaceTag,
        patchDir: state.uploadPath,
        snapshotSourceDir: dev || patchSnapshot ? fullGame : null,
        gameSourceDir: collectMode === "folder" ? null : patchSourcePath || null,
        deletedFiles: fromCollect && patchResult ? patchResult.deleted_files : [],
        baseReleaseTag: fromCollect && patchResult ? patchResult.base_tag : null,
        // Faction editor props kept by the developer; the backend rebuilds the
        // fragment from them (empty list = no fragment travels with the patch).
        updatedFields: fromCollect && patchResult && patchResult.fe_updated_fields.length > 0 ? patchResult.fe_updated_fields.filter((f) => feSelectedFields.has(f)) : null,
        engineVersion: replaceTag ? null : state.engineVersion.trim() || null,
      });
      applyUploadFallback(releaseNameStr, { result });
      if (dev || replaceTag) await fetchVersions();
    } catch (e) {
      console.error("handleUploadPatch failed:", e);
      applyUploadFallback(releaseNameStr, { error: errText(e) });
    }
  }

  async function handleCancelPatchUpload(event: Event, versionName: string) {
    event.stopPropagation();

    const state = getPatchUpload(versionName);
    if (!state || !canCancelPatchUpload(state) || !state.uploadName.trim()) return;

    updateUploadState(versionName, (s) => {
      s.status = "cancelling";
      s.actionError = null;
    });

    try {
      await invoke<void>("cancel_patch_upload", { patchName: state.uploadName });
    } catch (e) {
      console.error("handleCancelPatchUpload failed:", e);
      updateUploadState(versionName, (s) => {
        // The upload keeps running unless `finished` already arrived.
        if (s.status === "cancelling") s.status = "running";
        s.actionError = `${$_("app.releases.patch.cancelFailed")}: ${errText(e)}`;
      });
    }
  }

  async function handlePreviewIndex() {
    republishingIndex = true;
    republishIndexMsg = "";
    indexPreviewJson = "";
    indexCommitted = false;
    try {
      indexPreviewJson = await invoke<string>("preview_index");
    } catch (e) {
      console.error("preview_index failed:", e);
      republishIndexMsg = "err";
    } finally {
      republishingIndex = false;
    }
  }

  async function handleCommitIndex() {
    if (!indexPreviewJson) return;
    indexCommitting = true;
    republishIndexMsg = "";
    try {
      await invoke<void>("commit_index", { json: indexPreviewJson });
      republishIndexMsg = "ok";
      indexCommitted = true;
    } catch (e) {
      console.error("commit_index failed:", e);
      republishIndexMsg = "err";
    } finally {
      indexCommitting = false;
    }
  }

  function syncExcludeTextToPatterns() {
    patchExcludePatterns = patchExcludeText
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l.length > 0);
    invoke("set_patch_exclude_patterns", { patterns: patchExcludePatterns });
  }

  function resetExcludePatterns() {
    patchExcludePatterns = [...DEFAULT_EXCLUDE_PATTERNS];
    patchExcludeText = patchExcludePatterns.join("\n");
    invoke("set_patch_exclude_patterns", { patterns: patchExcludePatterns });
  }

  async function fetchVersions() {
    try {
      // Forced: this dev-only view must also show releases that exist on the
      // provider but are not in the published index yet (freshly created, or
      // an upload that never finished).  The non-forced path is index-only,
      // so those releases would be invisible here and the "not published"
      // badge would have no row to mark.
      await loadVersions(true);
      listError = "";
    } catch (e) {
      console.error("fetchVersions failed:", e);
      listError = errText(e);
    }
    await fetchUnpublished();
  }

  async function handleRefresh() {
    if (refreshing) return;
    refreshing = true;
    try {
      await loadVersions(true);
      listError = "";
    } catch (e) {
      console.error("handleRefresh failed:", e);
      listError = errText(e);
    } finally {
      refreshing = false;
    }
    await fetchUnpublished();
  }

  function errText(e: any): string {
    return translateBackendError(e, $_);
  }

  /// Which releases are not in the published index yet (dev-only, needs a token).
  async function fetchUnpublished() {
    try {
      const names = await invoke<string[]>("get_unpublished_releases");
      unpublishedReleases.set(new Set(names));
    } catch (e) {
      console.error("get_unpublished_releases failed:", e);
      listError = errText(e);
    }
  }

  async function handleForceRepublish() {
    if (forcePublishing) return;
    if (!forceConfirm) {
      forceConfirm = true;
      return;
    }
    forcePublishing = true;
    republishIndexMsg = "";
    try {
      await invoke<void>("republish_index_force");
      republishIndexMsg = "ok";
      await fetchUnpublished();
    } catch (e) {
      console.error("republish_index_force failed:", e);
      republishIndexMsg = "err";
      listError = errText(e);
    } finally {
      forcePublishing = false;
      forceConfirm = false;
    }
  }

  async function handleCreateRelease(event: Event) {
    event.stopPropagation();

    if ($showUploading || !$releaseName.trim() || !$releasePath.trim()) return;

    showUploading.set(true);
    inProcess.set(true);
    expandedName = "__uploading__";

    console.log("handleCreateRelease, ", {
      newReleaseName: $releaseName,
      newReleasePath: $releasePath,
    });

    try {
      if (!isDevChannel($releaseName)) {
        await invoke<void>("create_release_repos", { name: $releaseName, path: $releasePath });
        await fetchVersions();
      }

      await startUploadingRelease();
    } catch (e) {
      console.error("handleCreateRelease failed:", e);
      createError = errText(e);
      showUploading.set(false);
    } finally {
      setTimeout(() => {
        inProcess.set(false);
      }, 2000);
    }
  }

  async function startUploadingRelease() {
    let uploaded = false;
    try {
      await invoke<void>("upload_v2_release", {
        name: $releaseName,
        path: $releasePath,
      });
      uploaded = true;
      createError = "";
    } catch (e) {
      console.error("startUploadingRelease failed:", e);
      createError = errText(e);
      if (isDevChannel($releaseName)) {
        const cfg = await invoke<AppConfig>("get_config").catch(() => undefined);
        if (cfg && !cfg.progress_upload) {
          showUploading.set(false);
          expandedName = "__add__";
        }
      }
    }

    await fetchVersions();

    if (uploaded) {
      // Same cleanup (and same 2s grace period) as the resume path: leaving
      // the form filled in makes the next "create release" click act on the
      // previous release's name, and the upload card must not linger next to
      // the list entry the release now has.
      setTimeout(() => {
        showUploading.set(false);
        releaseName.set("");
        releasePath.set("");
      }, 2000);
    }
  }

  async function chooseNewReleasePath(event: Event) {
    event.stopPropagation();

    await choosePath((selected) => releasePath.set(selected));
  }

  async function handleContinueUploading() {
    inProcess.set(true);

    // Read counts from config directly (get_upload_manifest was removed).
    try {
      const cfg = await invoke<AppConfig>("get_config");
      if (cfg.progress_upload) {
        totalFiles.set(cfg.progress_upload.total_files);
        uploadedFiles.set(cfg.progress_upload.uploaded_files.length);
      }
    } catch (e) {
      console.error("Failed to read upload progress:", e);
    }

    let uploadCompleted = false;
    try {
      await invoke<void>("continue_upload_v2", { name: $releaseName });
      uploadCompleted = true;
    } catch (e) {
      console.error("handleContinueUploading failed:", e);
      createError = errText(e);
    } finally {
      // Only hide the upload item if the upload actually finished (progress_upload cleared).
      // If resume failed, progress_upload is still in config and the UI item must stay visible.
      inProcess.set(false);
      expandedName = null;
      if (uploadCompleted) {
        setTimeout(() => {
          showUploading.set(false);
          // Clear the form state so it does not interfere with the next
          // release creation or the version list filter.
          releaseName.set("");
          releasePath.set("");
        }, 2000);
        await fetchVersions();
      }
    }
  }

  let confirmDiscard = $state(false);
  async function discardUpload() {
    if (!confirmDiscard) {
      confirmDiscard = true;
      return;
    }
    confirmDiscard = false;
    try {
      await invoke("discard_upload_progress", { name: $releaseName });
      showUploading.set(false);
      releaseName.set("");
      releasePath.set("");
      expandedName = null;
    } catch (e) {
      createError = errText(e);
    }
  }

  async function handleCancelUploading() {
    try {
      await invoke<void>("cancel_upload", { name: $releaseName });
    } catch (e) {
      console.error("handleCancelUploading failed:", e);
      createError = errText(e);
    }
  }

  function toggleExpand(name: string) {
    expandedName = expandedName === name ? null : name;
  }

  $effect(() => {
    // Re-check saved upload progress whenever providers init or the upload UI is hidden.
    // If progress_upload still exists in config (interrupted upload), restore the item.
    if ($configReady && !$showUploading) {
      invoke<AppConfig>("get_config").then((config) => {
        // Guard: only restore if progress_upload is a real in-progress upload
        // (name non-empty and not completed). An empty {} object from an old
        // config or a manual reset must NOT be treated as an active upload.
        if (!!config.progress_upload && !!config.progress_upload.name && !config.progress_upload.is_completed) {
          showUploading.set(true);
          releaseName.set(config.progress_upload.name);
          totalFiles.set(config.progress_upload.total_files);
          uploadedFiles.set(config.progress_upload.uploaded_files.length);
        }
      });
    }
  });

  // Load persisted patch settings from config on init.
  let patchConfigLoaded = false;
  $effect(() => {
    if ($configReady && !patchConfigLoaded) {
      patchConfigLoaded = true;
      invoke<AppConfig>("get_config").then((config) => {
        lastPackSource = config.pack_source_dir;
        if (config.patch_source_dir) {
          patchSourcePath = config.patch_source_dir;
          refreshPatchSourceMode(config.patch_source_dir);
        }
        if (config.patch_upload_dir) {
          lastPatchUploadPath = config.patch_upload_dir;
        }
        if (config.patch_exclude_patterns && config.patch_exclude_patterns.length > 0) {
          patchExcludePatterns = config.patch_exclude_patterns;
        }
        patchExcludeText = patchExcludePatterns.join("\n");
      });
    }
  });

  // ---------------- page state of the list -> detail layout (DV-D1) ----------------

  // Active step of the "New patch" wizard of the selected release.
  let step = $state<1 | 2 | 3>(1);
  let autoSelected = false;
  let shaCopied = $state<string | null>(null);

  /// Opens an item in the detail pane: a release name or "__add__" / "__republish__" / "__uploading__".
  function selectRelease(name: string) {
    rebuildTags = [];
    rebuildTag = "";
    expandedName = name === "__add__" && $showUploading ? "__uploading__" : name;
    if (name.startsWith("__")) return;
    const s = getPatchUpload(name);
    step = (s && s.status !== "idle") || patchResult ? 2 : 1;
  }

  // Requests from other hub pages / the background jobs block.
  $effect(() => {
    const focus = $releasesFocus;
    if (!focus) return;
    releasesFocus.set(null);
    autoSelected = true;
    selectRelease(focus);
  });

  // First visit: open the first release so the page is never an empty detail pane.
  $effect(() => {
    if (autoSelected || expandedName !== null || $versions.length === 0) return;
    autoSelected = true;
    selectRelease([...$versions].sort((a, b) => a.name.localeCompare(b.name))[0].name);
  });

  let current = $derived(
    expandedName && !expandedName.startsWith("__") ? ($versions.find((v) => v.name === expandedName) ?? null) : null,
  );
  let ups = $derived(current ? readUploadState($patchUploads, current.name) : null);
  const fullGame = $derived(snapshotBase.trim() ||
    (patchSourceMode === "git" && patchSourcePath !== ups?.uploadPath ? patchSourcePath.trim() : "") || lastPackSource.trim());
  let noToken = $derived($tokenMasksLoaded && !$tokenMasks[$radioApiProvider]);
  let unpublishedNames = $derived($unpublishedReleases ? [...$unpublishedReleases] : []);

  async function copySha(name: string) {
    const m = shaResults.get(name);
    if (!m) return;
    try {
      await writeText(shaResultJson(m));
      shaCopied = name;
      setTimeout(() => (shaCopied = null), 1500);
    } catch (e) {
      console.error("copy manifest failed:", e);
    }
  }

  function closeSha(name: string) {
    const next = new Map(shaResults);
    next.delete(name);
    shaResults = next;
  }

  function modeLabel(mode: CollectMode | null): string {
    return mode === "folder" ? $_("app.releases.patch.mode.folder") : $_("app.releases.patch.mode.git");
  }

  function step1Sub(): string {
    if (collectingPatch) return $_("ui.dev.rel.step1Running");
    if (patchError) return $_("ui.dev.rel.stepFailed");
    if (patchResult) return $_("ui.dev.rel.step1Done", { values: { changed: patchResult.changed, deleted: patchResult.deleted } });
    return $_("ui.dev.rel.step1Idle");
  }

  function step2Sub(s: PatchUploadState): string {
    if (isPatchUploadActive(s)) {
      return $_("ui.dev.rel.step2Running", { values: { stage: s.currentStage ? $_(PATCH_STAGE_LABEL_KEYS[s.currentStage]) : "" } });
    }
    if (s.status === "done") return $_("app.releases.patch.uploaded");
    if (s.status === "failed") return $_("app.releases.patch.headerFailed");
    if (s.status === "cancelled") return $_("app.releases.patch.cancelled");
    return $_("ui.dev.rel.step2Idle");
  }
</script>

<div class="releases-page">
  <DevHead title={$_("ui.dev.tab.releases")}>
    {#snippet actions()}
      <UiButton icon={RefreshCw} onclick={handleRefresh} loading={refreshing}>
        {refreshing ? $_("app.releases.refreshing") : $_("ui.dev.rel.refresh")}
      </UiButton>
      <UiButton disabled={$showUploading} icon={Plus} onclick={() => selectRelease("__add__")}>{$_("ui.dev.rel.newRelease")}</UiButton>
    {/snippet}
  </DevHead>
  <SnapshotQueue />

  {#if noToken || listError || createError}
    <div class="alerts">
      {#if noToken}
        <Alert tone="error" compact text={$_("ui.dev.rel.noToken", { values: { provider: $_(`app.servers.${$radioApiProvider}`, { default: $radioApiProvider }) } })}>
          {#snippet actions()}
            <UiButton size="sm" onclick={() => devTabRequest.set("tokens")}>{$_("ui.dev.tab.tokens")}</UiButton>
          {/snippet}
        </Alert>
      {/if}
      {#if listError}
        <Alert tone="warn" compact text={`${$_("app.releases.refreshFailed")}: ${listError}`}>
          {#snippet actions()}
            <UiButton size="sm" onclick={handleRefresh} loading={refreshing}>{$_("ui.common.retry")}</UiButton>
          {/snippet}
        </Alert>
      {/if}
      {#if createError}
        <Alert tone="error" compact text={createError} onclose={() => (createError = "")} />
      {/if}
    </div>
  {/if}

  <div class="body">
    <ReleaseList
      selected={expandedName}
      unpublished={$unpublishedReleases}
      {readUploadState}
      onselect={selectRelease}
      oncontinue={handleContinueUploading}
      oncancel={handleCancelUploading}
      onnew={() => selectRelease("__add__")} />

    <section class="detail">
      {#if expandedName === "__add__"}
        <!-- New release: name + folder produced by the Pack page. -->
        <div class="pane">
          <h2 class="ptitle">{$_("ui.dev.rel.newRelease")}</h2>
          <Field label={$_("app.releases.name")}>
            <input type="text" bind:value={$releaseName} placeholder={$_("app.releases.name")} class="ui-input" />
          </Field>
          <Field label={$_("app.releases.path")}>
            <input type="text" readonly value={$releasePath} placeholder={$_("app.releases.path")} class="ui-input" title={$releasePath} />
            <UiButton onclick={chooseNewReleasePath}>{$_("app.releases.browse")}</UiButton>
          </Field>
          <p class="pdesc">
            {$_("ui.dev.rel.newHint")}
            <button class="ui-link" onclick={() => devTabRequest.set("pack")}>{$_("ui.dev.rel.toPack")}</button>
          </p>
          <div class="row">
            <UiButton variant="primary" onclick={handleCreateRelease} disabled={!$releaseName.trim() || !$releasePath.trim()}>
              {$_(isDevChannel($releaseName) ? "ui.dev.rel.publishDev" : "app.releases.create")}
            </UiButton>
          </div>
        </div>
      {:else if expandedName === "__republish__"}
        <!-- Release index: preview (editable) -> commit; forced re-publish with a two-click confirmation. -->
        <div class="pane index">
          <h2 class="ptitle">{$_("ui.dev.rel.indexTitle")}</h2>
          <p class="pdesc">{$_("ui.dev.rel.indexDesc")}</p>
          {#if unpublishedNames.length > 0}
            <Alert
              tone="warn"
              compact
              title={$_("ui.dev.rel.unpublishedCount", { values: { count: unpublishedNames.length } })}
              text={unpublishedNames.join(", ")} />
          {/if}
          <div class="row">
            <UiButton onclick={handlePreviewIndex} loading={republishingIndex}>{$_("ui.dev.rel.preview")}</UiButton>
            <!-- Forced publish: skips the "index must not shrink" safety check.
                 Needed after a release was deleted, otherwise every automatic
                 publish keeps failing.  Two clicks to confirm. -->
            <UiButton variant="outline-danger" title={$_("app.releases.forceRepublishHint")} loading={forcePublishing} onclick={handleForceRepublish}>
              {forceConfirm ? $_("app.releases.forceRepublishConfirm") : $_("app.releases.forceRepublish")}
            </UiButton>
          </div>
          <p class="hint">{$_("app.releases.forceRepublishHint")}</p>

          {#if indexPreviewJson}
            <span class="lbl">index.json</span>
            <textarea class="ui-input json" bind:value={indexPreviewJson} spellcheck="false"></textarea>
            <div class="row">
              <UiButton variant="primary" disabled={indexCommitted} loading={indexCommitting} onclick={handleCommitIndex} icon={indexCommitted ? Check : undefined}>
                {indexCommitted ? $_("ui.dev.rel.committed") : $_("app.releases.commitIndex")}
              </UiButton>
            </div>
          {/if}

          {#if republishIndexMsg === "ok"}
            <Alert tone="ok" compact text={$_("app.releases.republishIndexOk")} />
          {:else if republishIndexMsg === "err"}
            <Alert tone="error" compact text={$_("app.releases.republishIndexErr")} />
          {/if}
        </div>
      {:else if expandedName === "__uploading__"}
        {#if $showUploading}
          <!-- Release upload: per-file progress, log, stop / continue. -->
          <div class="pane">
            <h2 class="ptitle">{$inProcess ? $_("app.releases.uploading") : $_("app.releases.stoped")}</h2>
            <p class="pdesc"><b>{$releaseName}</b> · {$_("app.releases.uploaded")}{$uploadedFiles} / {$totalFiles}</p>
            <ProgressBar value={$totalFiles > 0 ? ($uploadedFiles / $totalFiles) * 100 : $inProcess ? null : 0} height={5} />
            <div class="row">
              {#if $inProcess}
                <UiButton onclick={handleCancelUploading}>{$_("ui.dev.rel.stop")}</UiButton>
              {:else}
                <UiButton variant="primary" onclick={handleContinueUploading}>{$_("app.releases.continue")}</UiButton>
                <UiButton variant="outline-danger" onclick={discardUpload}>{$_(confirmDiscard ? "app.releases.confirmDiscard" : "app.releases.discard")}</UiButton>
                {#if confirmDiscard}<UiButton onclick={() => (confirmDiscard = false)}>{$_("app.dlg.no")}</UiButton>{/if}
              {/if}
            </div>
            {#if $uploadFilesMap.size > 0}
              <div class="files">
                {#each $uploadFilesMap as [name, progress]}
                  <div class="fline">
                    <span class="fname ui-mono" title={String(name)}>{name}</span>
                    <ProgressBar value={progress.progress} height={3} />
                    <span class="ui-mono fsize">
                      {parseBytes(progress.file_uploaded_size)[0]}
                      {$_(`app.common.${parseBytes(progress.file_uploaded_size)[1]}`)} / {parseBytes(progress.file_total_size)[0]}
                      {$_(`app.common.${parseBytes(progress.file_total_size)[1]}`)}
                    </span>
                    <span class="ui-mono fsize">{progress.speedValue} {progress.sfxValue}</span>
                  </div>
                {/each}
              </div>
            {/if}
            {#if $logText.length > 0}
              <div class="log ui-mono">
                {#each $logText as text}
                  <span>{text}</span>
                {/each}
              </div>
            {/if}
          </div>
        {:else}
          <EmptyState title={$_("ui.dev.rel.noUpload")} />
        {/if}
      {:else if current && ups}
        {@const name = current.name}
        <!-- Release detail: header with release-level actions, then the "New patch" wizard. -->
        <div class="rhead">
          <div class="rt">
            <div class="rname">
              <h2>{name}</h2>
              {#if $unpublishedReleases?.has(name)}
                <Badge tone="red" title={$_("app.releases.notPublishedHint")}>{$_("app.releases.notPublished")}</Badge>
              {:else if $unpublishedReleases}
                <Badge tone="green">{$_("ui.dev.rel.inIndex")}</Badge>
              {/if}
            </div>
            <div class="rsub" title={current.path}>
              {current.path} · {$_("ui.dev.rel.provider", { values: { provider: $_(`app.servers.${$radioApiProvider}`, { default: $radioApiProvider }) } })}
            </div>
          </div>
          <div class="ract">
            <UiButton icon={Fingerprint} title={$_("app.releases.getShaHint")} loading={shaBusy === name} onclick={() => handleGetSha(name)}>
              {$_("app.releases.getSha")}
            </UiButton>
            <!-- Engine publish (xray-16 -> engine_1 of this release): a
                 release-level action, not a step of the patch form. -->
            <UiButton icon={Cpu} onclick={() => openEnginePublish(name)}>{$_("app.enginePublish.button")}</UiButton>
          </div>
        </div>

        {#if shaErrors.has(name)}
          <Alert tone="error" compact text={shaErrors.get(name)} />
        {/if}
        {#if shaResults.has(name)}
          <div class="sha">
            <div class="sha-head">
              <span class="lbl">{$_("app.releases.getShaResult")}</span>
              <UiButton size="sm" icon={shaCopied === name ? Check : Copy} onclick={() => copySha(name)}>
                {shaCopied === name ? $_("ui.dev.rel.copied") : $_("ui.dev.rel.copy")}
              </UiButton>
              <UiButton size="sm" variant="ghost" icon={X} onclick={() => closeSha(name)} title={$_("ui.common.close")} />
            </div>
            <textarea class="ui-input json short" readonly value={shaResultJson(shaResults.get(name)!)}></textarea>
          </div>
        {/if}

        <div class="wizard-head">
          <h3 class="ui-caption">{$_((step === 1 ? rebuildTag : rebuilt?.path === ups.uploadPath) ? "ui.dev.rel.rebuild" : "ui.dev.rel.newPatch")}</h3>
          {#if step === 1}
            <UiButton size="sm" loading={loadingTags} disabled={collectingPatch || isPatchUploadActive(ups)} onclick={() => toggleRebuild(name)}>
              {$_(rebuildTag ? "ui.dev.rel.newPatch" : "ui.dev.rel.rebuild")}
            </UiButton>
          {/if}
          {#if patchSourceMode}<span class="mode">{$_("app.releases.patch.modeLabel")} {modeLabel(patchSourceMode)}</span>{/if}
        </div>

        <div class="stepper">
          <button class="stp" class:on={step === 1} class:ok={!!patchResult} class:bad={!!patchError} onclick={() => (step = 1)}>
            <span class="num">
              {#if collectingPatch}<span class="sp"><LoaderCircle size={13} /></span>{:else if patchResult}<Check size={13} />{:else}1{/if}
            </span>
            <span class="tx"><b>1. {$_("ui.dev.rel.step1")}</b><small>{step1Sub()}</small></span>
          </button>
          <button
            class="stp"
            class:on={step === 2}
            class:ok={ups.status === "done"}
            class:bad={ups.status === "failed"}
            onclick={() => (step = 2)}>
            <span class="num">
              {#if isPatchUploadActive(ups)}<span class="sp"><LoaderCircle size={13} /></span>{:else if ups.status === "done"}<Check size={13} />{:else}2{/if}
            </span>
            <span class="tx"><b>2. {$_("ui.dev.rel.step2")}</b><small>{step2Sub(ups)}</small></span>
          </button>
          <button class="stp" class:on={step === 3} onclick={() => (step = 3)}>
            <span class="num">{#if ups.status === "done"}<ArrowRight size={13} />{:else}3{/if}</span>
            <span class="tx">
              <b>3. {$_("ui.dev.rel.step3")}</b>
              <small>{ups.status === "done" ? $_("ui.dev.rel.step3Now") : $_("ui.dev.rel.step3Sub")}</small>
            </span>
          </button>
        </div>

        {#if patchResult?.breaks_saves && step !== 1}
          <Alert tone="error" compact text={$_("app.patches.saveBreakDevWarning")}>
            {#snippet actions()}
              <button class="ui-link" onclick={() => (step = 1)}>{$_("ui.dev.rel.list")}</button>
            {/snippet}
          </Alert>
        {/if}

        <div class="stepbody">
          {#if step === 1}
            {#if rebuildTag}
              <Field label={$_("ui.dev.rel.rebuildTag")}>
                <select class="ui-input" bind:value={rebuildTag} disabled={collectingPatch}>
                  {#each rebuildTags as tag}<option value={tag}>{tag}</option>{/each}
                </select>
              </Field>
              <Alert tone="warn" compact text={$_("ui.dev.rel.rebuildHint")} />
            {/if}
            <CollectStep
              sourcePath={patchSourcePath}
              sourceMode={patchSourceMode}
              bind:excludeText={patchExcludeText}
              collecting={collectingPatch}
              result={patchResult}
              error={patchError}
              feSelected={feSelectedFields}
              onchoose={choosePatchSourcePath}
              onreset={resetExcludePatterns}
              oncollect={(e) => handleCollectPatch(e, name)}
              ontoggle={toggleFeField}
              onshowFragment={handleShowFeFragment} />
            {#if patchResult}
              <div class="next">
                <UiButton onclick={() => (step = 2)}>{$_("ui.dev.rel.toStep2")} <ArrowRight size={14} /></UiButton>
              </div>
            {/if}
          {:else if step === 2}
            {@const replacing = rebuilt?.path === ups.uploadPath ? rebuilt?.tag : ""}
            <div class="snapshot-options">
              {#if replacing}
                <Alert tone="warn" compact text={$_("ui.dev.rel.replaceTag", {values: {tag: replacing}})} />
              {:else if isDevChannel(name)}
                <small class="ui-dim">{$_("ui.dev.rel.devPatch")}</small>
              {:else}
                <label class="ui-check">
                  <input type="checkbox" bind:checked={patchSnapshot} disabled={isPatchUploadActive(ups)} />
                  {$_("app.pack.snapshot")}
                </label>
              {/if}
              {#if !replacing && (patchSnapshot || isDevChannel(name))}
                <small class="ui-dim">{$_("app.pack.snapshotHint")}</small>
                <Field label={$_("app.pack.fullGame")}>
                  <input type="text" readonly value={fullGame} title={fullGame} class="ui-input" />
                  <UiButton disabled={isPatchUploadActive(ups)} onclick={() => choosePath((path) => (snapshotBase = path))}>
                    {$_("app.releases.browse")}
                  </UiButton>
                </Field>
                <small class="ui-dim">{$_("app.pack.patchHint")}</small>
                {#if ups.uploadName && !gameTag(ups.uploadName)}
                  <small class="ui-danger">{$_("app.backendErrors.SNAPSHOT_INVALID_TAG")}</small>
                {/if}
              {/if}
            </div>
            <UploadStep
              {ups}
              dev={isDevChannel(name)}
              replacing={!!replacing}
              snapshotInvalid={!replacing && (isDevChannel(name) ? !fullGame : patchSnapshot && (!fullGame || !gameTag(ups.uploadName)))}
              canCancel={canCancelPatchUpload(ups)}
              onchoose={(e) => choosePatchUploadPath(e, name)}
              onname={(value) =>
                updateUploadState(name, (s) => {
                  s.uploadName = value;
                })}
              onengine={(value) =>
                updateUploadState(name, (s) => {
                  s.engineVersion = value;
                })}
              ondetect={() => detectPatchEngine(name)}
              onupload={(e) => handleUploadPatch(e, name)}
              oncancel={(e) => handleCancelPatchUpload(e, name)} />
            <Alert tone="info" compact text={$_(rebuilt?.path === ups.uploadPath ? "ui.dev.rel.autoIndex" : isDevChannel(name) ? "ui.dev.rel.devPatchIndex" : "app.releases.patch.hint.indexPublishManual")}>
              {#snippet actions()}
                <button class="ui-link" onclick={() => (step = 3)}>{$_("ui.dev.rel.step3")}</button>
              {/snippet}
            </Alert>
          {:else}
            <div class="pane">
              <Alert tone="info" title={$_("ui.dev.rel.step3Title")} text={$_(rebuilt?.path === ups.uploadPath ? "ui.dev.rel.autoIndex" : isDevChannel(name) ? "ui.dev.rel.devPatchIndex" : "app.releases.patch.hint.indexPublishManual")} />
              <div class="row">
                <UiButton variant="primary" onclick={() => selectRelease("__republish__")}>
                  {$_("ui.dev.rel.openIndex")}
                  <ArrowRight size={14} />
                </UiButton>
              </div>
            </div>
          {/if}
        </div>
      {:else}
        <EmptyState title={$_("ui.dev.rel.pickTitle")} text={$_("ui.dev.rel.pickText")} />
      {/if}
    </section>
  </div>
</div>

<style>
  .snapshot-options {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-bottom: 12px;
  }
  .releases-page {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .alerts {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 20px 0;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    margin-top: 10px;
    border-top: 1px solid var(--c-line);
  }
  .detail {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    padding: 14px 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .pane {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }
  .ptitle,
  .rname h2 {
    margin: 0;
    font-family: var(--f-head);
    font-weight: 600;
    font-size: var(--fs-xl);
    letter-spacing: 0.03em;
    color: var(--c-text);
  }
  .pdesc {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .hint {
    margin: -4px 0 0;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }
  .lbl {
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .json {
    width: 100%;
    min-height: 280px;
    height: 46vh;
    padding: 8px 10px;
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
    resize: vertical;
    user-select: text;
  }
  .json.short {
    min-height: 160px;
    height: 220px;
  }
  .rhead {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }
  .rt {
    min-width: 0;
    flex: 1;
  }
  .rname {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .rsub {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ract {
    display: flex;
    gap: 8px;
    flex: none;
  }
  .sha {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    border: 1px solid var(--c-line);
    background: rgba(0, 0, 0, 0.2);
  }
  .sha-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .sha-head .lbl {
    flex: 1;
    min-width: 0;
  }
  .wizard-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-top: 4px;
  }
  .mode {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    text-align: right;
  }
  .stepper {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    border: 1px solid var(--c-line);
  }
  .stp {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    background: rgba(0, 0, 0, 0.2);
    border: none;
    border-right: 1px solid var(--c-line);
    color: var(--c-text-2);
    font: inherit;
    text-align: left;
    cursor: pointer;
    min-width: 0;
  }
  .stp:last-child {
    border-right: none;
  }
  .stp:hover {
    background: var(--c-hover);
  }
  .stp.on {
    background: var(--c-active-row);
    color: var(--c-text);
  }
  .stp.on::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    bottom: -1px;
    height: 2px;
    background: var(--c-amber);
  }
  .num {
    flex: none;
    width: 22px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--c-line-2);
    font-size: var(--fs-sm);
  }
  .stp.ok .num {
    border-color: rgba(92, 184, 92, 0.5);
    color: var(--c-green);
  }
  .stp.bad .num {
    border-color: var(--c-red-line);
    color: var(--c-red-hi);
  }
  .tx {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .tx b {
    font-weight: 600;
    font-size: var(--fs-md);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tx small {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .stp.bad small {
    color: var(--c-red-hi);
  }
  .sp {
    display: inline-flex;
    animation: rel-spin 1s linear infinite;
  }
  @keyframes rel-spin {
    to {
      transform: rotate(360deg);
    }
  }
  .stepbody {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .next {
    display: flex;
    justify-content: flex-end;
  }
  .files {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px 10px;
    border: 1px solid var(--c-line);
    background: rgba(0, 0, 0, 0.2);
  }
  .fline {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 100px auto auto;
    gap: 8px;
    align-items: center;
  }
  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--c-text-2);
  }
  .fsize {
    white-space: nowrap;
    color: var(--c-text-3);
    font-size: var(--fs-xs);
  }
  .log {
    display: flex;
    flex-direction: column;
    max-height: 260px;
    overflow-y: auto;
    padding: 8px 10px;
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid var(--c-line);
    color: var(--c-text-2);
    user-select: text;
    word-break: break-all;
  }
</style>
