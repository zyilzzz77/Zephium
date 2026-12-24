<script lang="ts">
  import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
  import Icon from "../Icon/Icon.svelte";

  let {
    message,
    tone = "neutral",
    duration = 0,
    actionLabel,
    closeLabel,
    onaction,
    onclose,
  }: {
    message: string;
    /** Danger announces as an alert and never auto-dismisses by default. */
    tone?: "neutral" | "success" | "danger";
    /** Milliseconds until `onclose` fires on its own; 0 keeps it until dismissed. */
    duration?: number;
    actionLabel?: string;
    closeLabel: string;
    onaction?: () => void;
    onclose?: () => void;
  } = $props();

  $effect(() => {
    if (duration <= 0 || !onclose) return;
    const timer = setTimeout(onclose, duration);
    return () => clearTimeout(timer);
  });
</script>

<div class="ui-toast" role={tone === "danger" ? "alert" : "status"} data-tone={tone}>
  <span class="message">{message}</span>
  {#if actionLabel && onaction}
    <button type="button" class="action" onclick={onaction}>{actionLabel}</button>
  {/if}
  {#if onclose}
    <button type="button" class="close" aria-label={closeLabel} onclick={onclose}>
      <Icon icon={Cancel01Icon} size={14} />
    </button>
  {/if}
</div>

<style>
  .ui-toast {
    position: fixed;
    bottom: 76px;
    left: 50%;
    z-index: 60;
    display: flex;
    align-items: center;
    gap: 10px;
    box-sizing: border-box;
    max-width: min(520px, calc(100vw - 32px));
    padding: 8px 8px 8px 14px;
    border-radius: var(--radius-card);
    background: var(--color-raised);
    box-shadow: var(--shadow-menu);
    color: var(--color-text);
    font-size: var(--text-label);
    transform: translateX(-50%);
  }

  /* Over a page the window is cut to the box and cannot blend it: the box is
     there at once, and only what it says arrives. */
  .ui-toast > * {
    animation: toast-content-in var(--motion-base) var(--ease-emphasized);
  }

  @keyframes toast-content-in {
    from {
      opacity: 0;
      translate: 0 6px;
    }
  }

  .ui-toast[data-tone="success"] {
    box-shadow:
      var(--shadow-menu),
      inset 3px 0 0 var(--color-success);
  }

  .ui-toast[data-tone="danger"] {
    box-shadow:
      var(--shadow-menu),
      inset 3px 0 0 var(--color-danger);
  }

  .message {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .action,
  .close {
    flex-shrink: 0;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--color-text);
    font: inherit;
    cursor: default;
  }

  .action {
    padding: 4px 10px;
    font-weight: 600;
    background: var(--color-fill);
  }

  .close {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    color: var(--color-muted);
  }

  .action:hover,
  .close:hover {
    background: var(--color-fill-hover);
  }

  .action:focus-visible,
  .close:focus-visible {
    outline: 2px solid var(--color-ring);
    outline-offset: 1px;
  }
</style>
