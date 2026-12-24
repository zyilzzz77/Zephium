<script lang="ts">
  import { Cancel01Icon } from "@hugeicons/core-free-icons";
  import type { ClipboardItem } from "$shared/ipc/bindings";
  import { airspaceCut } from "$session/airspace.svelte";
  import * as m from "$shared/i18n/messages";
  import { leave } from "$shared/lib/motion";
  import IconButton from "$shared/ui/IconButton";
  import { measure, pictureUrl } from "../lib/format";

  /** A copied picture as large as the window allows. Over a page, `still`: the
   *  window is cut to it and cannot blend, so it is there and gone at once. */
  let {
    item,
    from,
    still = false,
    onclose,
  }: {
    item: ClipboardItem;
    /** The thumbnail it grows out of. */
    from?: HTMLElement | undefined;
    still?: boolean;
    onclose: () => void;
  } = $props();
  let url = $derived(pictureUrl(item.image));
  let dialog: HTMLDialogElement;
  const depart = (node: Element) => (still ? { duration: 0 } : leave(node));

  $effect(() => {
    // Opened again on its way out, it may have been closed already.
    void item;
    if (dialog.open) return;
    dialog.showModal();
    const start = from?.getBoundingClientRect();
    if (still || !start?.width) return;
    const x = start.x + start.width / 2 - dialog.offsetLeft;
    const y = start.y + start.height / 2 - dialog.offsetTop;
    dialog.style.transformOrigin = `${x}px ${y}px`;
  });

  // Only close() gives the focus back, and it hides the dialog: where there is
  // a fade it waits for its end.
  function close() {
    if (still) dialog.close();
    else onclose();
  }
</script>

<!-- The platform's own modal: the rest goes inert and Escape closes it. -->
<dialog
  bind:this={dialog}
  class="preview"
  class:settings-modal={!still}
  aria-label={m.clipboard_preview()}
  data-airspace-key="clipboard-preview"
  use:airspaceCut={{ key: "clipboard-preview", active: true, radius: 18 }}
  out:depart
  onoutroend={() => dialog.close()}
  oncancel={(event) => {
    if (still) return;
    event.preventDefault();
    close();
  }}
  onclose={(event) => {
    // The platform may close it unasked; after the fade it is gone already.
    if (event.currentTarget.isConnected) onclose();
  }}
  onclick={(event) => {
    if (event.target === dialog) close();
  }}
>
  <header>
    <span>{measure(item)}</span>
    <IconButton
      icon={Cancel01Icon}
      label={m.clipboard_close()}
      size={14}
      buttonSize={26}
      onclick={close}
    />
  </header>
  {#if url}<img
      src={url}
      width={item.width}
      height={item.height}
      style:--width={item.width === null ? null : `${item.width}px`}
      style:--ratio={item.width && item.height ? item.width / item.height : null}
      alt={m.clipboard_picture({ size: measure(item) })}
    />{/if}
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

  .settings-modal[open] {
    animation: settings-dialog-in var(--motion-base) var(--ease-emphasized);
  }

  .preview:not(.settings-modal)::backdrop {
    background: transparent;
  }

  /* Inert once it is leaving: the dimming goes with it. */
  .settings-modal[open]:global([inert])::backdrop {
    opacity: 0;
    transition: opacity var(--motion-fast) var(--ease-exit);
    animation: none;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    color: var(--color-muted);
    font-size: var(--text-caption);
  }

  /* Its final size from what was recorded, before the file is read: as large as
     the window allows, in its own shape, and never enlarged. */
  img {
    width: min(var(--width), 100vw - 72px, (100vh - 124px) * var(--ratio));
    max-width: 100%;
    height: auto;
    aspect-ratio: var(--ratio);
    max-height: calc(100vh - 124px);
    border-radius: var(--radius-inset);
    background: var(--color-fill);
    object-fit: contain;
  }
</style>
