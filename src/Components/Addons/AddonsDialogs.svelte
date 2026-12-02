<script lang="ts">
  // The modal dialogs of the addon operations of one controller (the section and the addon page share them).
  import InstallDialog from "./InstallDialog.svelte";
  import RemoveDialog from "./RemoveDialog.svelte";
  import PluginConsentDialog from "./PluginConsentDialog.svelte";
  import LocalInstallDialog from "./LocalInstallDialog.svelte";
  import VerifyDialog from "./VerifyDialog.svelte";
  import type { AddonsCtl } from "./addonsCtl.svelte";

  let { ctl }: { ctl: AddonsCtl } = $props();
</script>

<InstallDialog request={ctl.installRequest} versionName={ctl.versionName} beforeRun={ctl.consentGate} onFinished={ctl.onInstallFinished} />
<RemoveDialog addon={ctl.removeTarget} versionName={ctl.versionName} beforeRun={ctl.consentGate} onFinished={ctl.onRemoveFinished} />
<LocalInstallDialog
  request={ctl.localRequest}
  versionName={ctl.versionName}
  beforeRun={ctl.consentGate}
  onFinished={ctl.onLocalFinished}
  onCatalogInstall={ctl.onCatalogInstall} />
<VerifyDialog request={ctl.verifyRequest} versionName={ctl.versionName} beforeRun={ctl.consentGate} onFinished={ctl.onVerifyFinished} />
<PluginConsentDialog request={ctl.consentRequest} onResolve={ctl.onConsent} />
