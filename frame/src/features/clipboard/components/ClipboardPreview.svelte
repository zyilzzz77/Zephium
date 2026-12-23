<script lang="ts">
  import { Cancel01Icon } from "@hugeicons/core-free-icons";
  import type { ClipboardItem } from "$shared/ipc/bindings";
  import { airspaceCut } from "$session/airspace.svelte";
  import * as m from "$shared/i18n/messages";
  import IconButton from "$shared/ui/IconButton";
  import { measure, pictureUrl } from "../lib/format";

  /** A copied picture as large as the window allows. */
  let { item, onclose }: { item: ClipboardItem; onclose: () => void } = $props();
  let url = $derived(pictureUrl(item.image));
  let dialog: HTMLDialogElement;

  $effect(() => {
    dialog.showModal();
  });
</script>

<!-- The platform's own modal: the rest goes inert and Escape closes it. -->
<dialog
  bind:this={dialog}
  class="preview"
  aria-label={m.clipboard_preview()}
  data-airspace-key="clipboard-preview"
  use:airspaceCut={{ key: "clipboard-preview", active: true, radius: 18 }}
  onclose={() => onclose()}
  onclick={(event) => {
    if (event.target === dialog) dialog.close();
  }}
>
  <header>
    <span>{measure(item)}</span>
    <IconButton
      icon={Cancel01Icon}
      label={m.clipboard_close()}
      size={14}
      buttonSize={26}
      onclick={() => dialog.close()}
    />
  </header>
  {#if url}<img src={url} alt={m.clipboard_picture({ size: measure(item) })} />{/if}
</dialog>

<style>
  .preview {
    max-width: calc(100vw - 48px);
    max-height: calc(100vh - 48px);
    padding: 12px;
    border: 0;
    border-radius: var(--radius-card);
    background: var(--color-surface);
    color: var(--color-text);
    box-shadow: var(--shadow-menu);
  }

  .preview[open] {
    display: grid;
    gap: 10px;
  }

  .preview::backdrop {
    background: transparent;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    color: var(--color-muted);
    font-size: var(--text-caption);
  }

  img {
    max-width: 100%;
    max-height: calc(100vh - 124px);
    border-radius: var(--radius-inset);
    background: var(--color-fill);
    object-fit: contain;
  }
</style>
