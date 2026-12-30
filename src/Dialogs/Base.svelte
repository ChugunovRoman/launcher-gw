<script lang="ts">
  import { fly, fade } from "svelte/transition";
  import { _ } from "svelte-i18n";
  import { X } from "lucide-svelte";

  let { showModal = $bindable(false), header, children, footer, onClose, maxWidth = "500px" } = $props();

  let dialog = $state<HTMLDialogElement>();

  $effect(() => {
    if (showModal) {
      dialog?.showModal();
    } else {
      dialog?.close();
    }
  });

  function close() {
    if (!showModal) return;
    showModal = false;
    if (onClose) onClose();
  }
</script>

{#if showModal}
  <dialog
    bind:this={dialog}
    onclose={close}
    onclick={(e) => e.target === dialog && close()}
    transition:fade={{ duration: 200 }}
    style="max-width: {maxWidth};">
    <div class="modal-content" transition:fly={{ y: -50, duration: 300 }}>
      <header>
        {#if header}
          {@render header()}
        {/if}
        <button type="button" aria-label={$_("app.dlg.close")} onclick={close} class="close-btn"><X size={16} /></button>
      </header>

      <main>
        {@render children?.()}
      </main>

      {#if footer}
        <footer>
          {@render footer()}
        </footer>
      {/if}
    </div>
  </dialog>
{/if}

<style>
  dialog {
    padding: 0;
    border: none;
    background: transparent;
    width: 90%;
    color: var(--c-text);
    overflow: visible;
  }

  dialog::backdrop {
    background: var(--c-overlay);
    backdrop-filter: blur(3px);
  }

  .modal-content {
    --_cut: 12px;
    position: relative;
    isolation: isolate;
    padding: 18px 20px 16px;
    background: var(--c-line-2);
    clip-path: polygon(var(--_cut) 0, 100% 0, 100% calc(100% - var(--_cut)), calc(100% - var(--_cut)) 100%, 0 100%, 0 var(--_cut));
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.6);
    max-height: 86vh;
    overflow-y: auto;
  }
  .modal-content::before {
    content: "";
    position: absolute;
    inset: 1px;
    z-index: -1;
    background:
      linear-gradient(180deg, rgba(255, 255, 255, 0.02), rgba(0, 0, 0, 0.2)),
      var(--c-panel-solid);
    clip-path: polygon(11.6px 0, 100% 0, 100% calc(100% - 11.6px), calc(100% - 11.6px) 100%, 0 100%, 0 11.6px);
  }

  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    margin-bottom: 14px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--c-line);
    font-family: var(--f-head);
    font-weight: 500;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .close-btn {
    border: 0;
    background: transparent;
    display: inline-flex;
    padding: 4px;
    cursor: pointer;
    color: var(--c-text-3);
  }
  .close-btn:hover {
    color: var(--c-text);
  }

  main {
    font-size: var(--fs-md);
    color: var(--c-text-2);
    line-height: 1.5;
  }

  footer {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    margin-top: 16px;
    padding-top: 12px;
    border-top: 1px solid var(--c-line-soft);
  }
</style>
