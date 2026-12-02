<script lang="ts">
  import RestartApp from "./RestartApp.svelte";
  import RemoveVersion from "./RemoveVersion.svelte";
  import RemoveProfile from "./RemoveProfile.svelte";
  import CannotApplyProfile from "./CannotApplyProfile.svelte";
  import ApplyProfileOk from "./ApplyProfileOk.svelte";
  import AddVersion from "./AddVersion.svelte";
  import PatchNotes from "./PatchNotes.svelte";
  import PatchSaveWarning from "./PatchSaveWarning.svelte";
  import MaxPerformancePresetWarning from "./MaxPerformancePresetWarning.svelte";
  import LaunchError from "./LaunchError.svelte";
  import TempPathWarning from "./TempPathWarning.svelte";
  import FactionMeta from "./FactionMeta.svelte";
  import FactionRename from "./FactionRename.svelte";
  import FactionDelete from "./FactionDelete.svelte";
  import FactionApplyConfirm from "./FactionApplyConfirm.svelte";
  import FactionPatchApply from "./FactionPatchApply.svelte";
  import FactionGameRunning from "./FactionGameRunning.svelte";
  import FactionResult from "./FactionResult.svelte";
  import EnginePublish from "./EnginePublish.svelte";
  import StartupCheck from "./StartupCheck.svelte";
</script>

<RestartApp />
<RemoveVersion />
<RemoveProfile />
<CannotApplyProfile />
<ApplyProfileOk />
<AddVersion maxWidth="90%" />
<PatchNotes />
<PatchSaveWarning />
<MaxPerformancePresetWarning />
<LaunchError />
<TempPathWarning />
<FactionMeta />
<FactionRename />
<FactionDelete />
<FactionApplyConfirm />
<FactionPatchApply />
<FactionGameRunning />
<FactionResult />
<EnginePublish />
<StartupCheck />

<style></style>
