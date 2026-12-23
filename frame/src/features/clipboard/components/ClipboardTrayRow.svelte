<script lang="ts">
  import { ClipboardIcon } from "@hugeicons/core-free-icons";
  import { keymap } from "$domain/keymap";
  import * as m from "$shared/i18n/messages";
  import { acceleratorKeys } from "$shared/lib/accelerator";
  import { IS_MAC, IS_WINDOWS } from "$shared/platform";
  import Icon from "$shared/ui/Icon";
  import * as panel from "../lib/panel.svelte";

  let keys = $derived.by(() => {
    const bound = keymap.all().find((entry) => entry.id === "clipboard.show")?.accelerator;
    return bound ? acceleratorKeys(bound, IS_MAC).join("+") : null;
  });
</script>

<!-- `data-dismiss` closes the tray, so the panel is alone in front. -->
{#if IS_WINDOWS}
  <button type="button" class="row" data-tray-tools data-dismiss onclick={() => panel.show()}>
    <Icon icon={ClipboardIcon} size={15} />
    <span class="name">{m.clipboard_title()}</span>
    {#if keys}<kbd>{keys}</kbd>{/if}
  </button>
{/if}

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    block-size: 34px;
    padding-inline: var(--menu-item-inset);
    border: 0;
    border-radius: var(--radius-inset);
    background: transparent;
    color: var(--color-text);
    cursor: default;
    font: inherit;
    font-size: var(--text-body);
    text-align: start;
    outline: none;
  }

  .row:hover,
  .row:focus-visible {
    background: var(--row-active);
  }

  .row:focus-visible {
    outline: 2px solid var(--color-ring);
    outline-offset: -2px;
  }

  .name {
    flex: 1;
  }

  kbd {
    color: var(--color-muted);
    font: inherit;
    font-size: var(--text-caption);
  }
</style>
