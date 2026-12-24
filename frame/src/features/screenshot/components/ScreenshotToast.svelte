<script lang="ts">
  import {
    Cancel01Icon,
    Copy01Icon,
    FolderOpenIcon,
    LinkSquare02Icon,
    Tick02Icon,
  } from "@hugeicons/core-free-icons";
  import { airspaceCut } from "$session/airspace.svelte";
  import { fileDrag } from "$session/file-handoff";
  import { commands, type ScreenshotAction, type ScreenshotView } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
  import IconButton from "$shared/ui/IconButton";

  /** The screenshot just taken: seen, dragged out, copied or opened for a
   *  few seconds, longer while the pointer or the keyboard is on it. */
  let { shot, onclose }: { shot: ScreenshotView; onclose: () => void } = $props();
  const SHOWN_MS = 6000;

  let held = $state(false);
  let dragging = $state(false);
  let copiedAgain = $state(false);
  let failed = $state(false);
  let left = SHOWN_MS;

  $effect(() => {
    if (held || dragging) return;
    const since = performance.now();
    const timer = setTimeout(onclose, left);
    return () => {
      clearTimeout(timer);
      // Never gone the moment the pointer leaves.
      left = Math.max(1500, left - (performance.now() - since));
    };
  });

  let status = $derived.by(() => {
    if (failed) return m.screenshot_action_failed();
    if (shot.save_failed) return m.screenshot_save_failed();
    if (shot.file_name) return shot.copied ? m.screenshot_saved_copied() : m.screenshot_saved();
    return shot.copied ? m.screenshot_copied() : m.screenshot_failed();
  });

  async function act(action: ScreenshotAction) {
    failed = !(await commands.screenshotAction(shot.token, action).catch(() => false));
    if (action === "copy") copiedAgain = !failed;
  }
</script>

<div
  class="shot-toast"
  role="status"
  data-airspace-key="screenshot-toast"
  use:airspaceCut={{ key: "screenshot-toast", active: true, radius: 14 }}
  onpointerenter={() => (held = true)}
  onpointerleave={() => (held = false)}
  onfocusin={() => (held = true)}
  onfocusout={() => (held = false)}
>
  <div
    class="picture"
    title={shot.file_name ? m.file_drag_hint() : undefined}
    use:fileDrag={{
      file: shot.file_name ? { kind: "screenshot", token: shot.token } : null,
      onstart: () => (dragging = true),
      onend: (outcome) => {
        dragging = false;
        failed = outcome === "missing" || outcome === "failed";
      },
    }}
  >
    <img src={shot.thumbnail} alt="" draggable="false" />
  </div>
  <div class="copy">
    <p class="name" title={shot.file_name}>{shot.file_name ?? m.screenshot_title()}</p>
    <p class="line" data-tone={failed || shot.save_failed ? "danger" : undefined}>
      {shot.width} × {shot.height} · {status}
    </p>
    {#if shot.clamped}<p class="line">{m.screenshot_clamped()}</p>{/if}
    <div class="actions">
      <IconButton
        icon={copiedAgain ? Tick02Icon : Copy01Icon}
        label={m.screenshot_copy()}
        size={15}
        buttonSize={28}
        onclick={() => void act("copy")}
      />
      {#if shot.file_name}
        <IconButton
          icon={LinkSquare02Icon}
          label={m.screenshot_open()}
          size={15}
          buttonSize={28}
          onclick={() => void act("open")}
        />
        <IconButton
          icon={FolderOpenIcon}
          label={m.screenshot_open_folder()}
          size={15}
          buttonSize={28}
          onclick={() => void act("reveal")}
        />
      {/if}
    </div>
  </div>
  <div class="close">
    <IconButton
      icon={Cancel01Icon}
      label={m.screenshot_close()}
      size={13}
      buttonSize={24}
      onclick={onclose}
    />
  </div>
</div>

<style>
  .shot-toast {
    position: fixed;
    right: 20px;
    bottom: 20px;
    z-index: 65;
    display: grid;
    grid-template-columns: 112px minmax(0, 1fr) auto;
    gap: 12px;
    box-sizing: border-box;
    width: min(380px, calc(100vw - 40px));
    padding: 12px;
    border-radius: var(--radius-control);
    background: var(--color-raised);
    color: var(--color-text);
  }

  /* The window is cut to the box and cannot blend it with the page: the box is
     there at once, its words arrive and the picture settles in its frame. */
  .copy,
  .close {
    animation: shot-content-in var(--motion-base) var(--ease-emphasized);
  }

  @keyframes shot-content-in {
    from {
      opacity: 0;
      translate: 0 6px;
    }
  }

  @keyframes shot-settle {
    from {
      scale: 0.9;
    }
  }

  .picture {
    display: grid;
    place-items: center;
    width: 112px;
    height: 84px;
    overflow: hidden;
    border-radius: var(--radius-control);
    background: var(--color-fill);
  }

  .picture:global([data-file-drag]) {
    cursor: grab;
  }

  .picture:global([data-dragging]) {
    cursor: grabbing;
    opacity: 0.6;
  }

  img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    animation: shot-settle var(--motion-base) var(--ease-snap);
  }

  .copy {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
  }

  p {
    margin: 0;
  }

  .name {
    overflow: hidden;
    font-size: var(--text-label);
    font-weight: 550;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .line {
    color: var(--color-muted);
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
  }

  .line[data-tone="danger"] {
    color: var(--color-danger);
  }

  .actions {
    display: flex;
    gap: 4px;
    margin-block-start: 4px;
    margin-inline-start: -6px;
  }

  .close {
    margin: -4px -4px 0 0;
  }
</style>
