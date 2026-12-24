<script lang="ts">
  import { untrack } from "svelte";
  import { Cancel01Icon } from "@hugeicons/core-free-icons";
  import { surface as browserPage } from "$domain/surface";
  import { tabs } from "$domain/tabs";
  import { airspaceCut } from "$session/airspace.svelte";
  import * as notices from "$session/notice.svelte";
  import * as m from "$shared/i18n/messages";
  import Button from "$shared/ui/Button";
  import IconButton from "$shared/ui/IconButton";
  import SegmentedControl from "$shared/ui/SegmentedControl";
  import {
    draw,
    HANDLES,
    MIN_SIDE,
    move,
    RATIOS,
    resize,
    reshaped,
    sized,
    type Box,
    type Handle,
    type RatioName,
  } from "../lib/crop";
  import type { ScreenshotReply } from "$shared/ipc/bindings";
  import * as screenshot from "../lib/screenshot.svelte";

  /** The choice of what to keep, made over the picture already taken. It lies
   *  exactly on the page, so what is under the box is what is saved. */
  let { shot }: { shot: Extract<ScreenshotReply, { kind: "ready" }> } = $props();

  let box = $state.raw<Box | null>(null);
  let ratio = $state<RatioName>("free");
  let stage = $state<HTMLElement>();
  /** Where the page stands in the window. */
  let frame = $derived({
    x: shot.frame.x ?? 0,
    y: shot.frame.y ?? 0,
    width: shot.frame.width || 1,
    height: shot.frame.height || 1,
  });
  let bounds = $derived({ width: shot.width, height: shot.height });
  /** Picture pixels to one of the interface's. */
  let scale = $derived(shot.width / frame.width);

  // Another tab or page in front is no longer the one in the picture.
  let place = $derived(`${tabs.activeId() ?? ""}|${browserPage.currentPage() ?? ""}`);
  const opened = untrack(() => place);
  $effect(() => {
    if (place !== opened) untrack(screenshot.cancel);
  });
  $effect(() => stage?.focus({ preventScroll: true }));

  /** The longest the picture may keep the choice waiting. */
  const PICTURE_MS = 450;
  let picture = $state<HTMLImageElement>();
  /** The picture can be drawn. Before that the stage is a bare ground, and
   *  would flash over the page it is a picture of. */
  let grounded = $state(false);
  $effect(() => {
    if (!picture) return;
    const image = picture;
    let live = true;
    const ground = () => {
      if (live) grounded = true;
    };
    const late = setTimeout(ground, PICTURE_MS);
    void image.decode().then(ground, () => {
      if (image.naturalWidth > 0) return ground();
      if (!live) return;
      // There is nothing to choose from: the page is given back.
      screenshot.cancel();
      notices.show(m.screenshot_failed());
    });
    return () => {
      live = false;
      clearTimeout(late);
    };
  });

  type Drag =
    | { kind: "draw"; x: number; y: number }
    | { kind: "move"; x: number; y: number; box: Box }
    | { kind: "resize"; x: number; y: number; box: Box; handle: Handle };
  let drag: Drag | null = null;
  /** Where the pointer is while a box is drawn or pulled, for its size. */
  let pointer = $state<{ x: number; y: number } | null>(null);
  function release() {
    drag = null;
    pointer = null;
  }

  /** Where the pointer is, in the picture's pixels. */
  function at(event: PointerEvent) {
    const rect = stage?.getBoundingClientRect();
    return {
      x: (event.clientX - (rect?.left ?? 0)) * scale,
      y: (event.clientY - (rect?.top ?? 0)) * scale,
    };
  }

  function down(event: PointerEvent) {
    if (event.button !== 0 || !(event.target instanceof HTMLElement) || !stage) return;
    if (event.target.closest("[data-controls]")) return;
    const start = at(event);
    const handle = event.target.dataset.handle as Handle | undefined;
    if (handle && box) drag = { kind: "resize", ...start, box, handle };
    else if (box && event.target.closest("[data-box]")) drag = { kind: "move", ...start, box };
    else drag = { kind: "draw", ...start };
    stage.setPointerCapture(event.pointerId);
    stage.focus({ preventScroll: true });
    event.preventDefault();
  }

  function moved(event: PointerEvent) {
    if (!drag) return;
    const now = at(event);
    const [dx, dy] = [now.x - drag.x, now.y - drag.y];
    if (drag.kind === "move") box = move(drag.box, dx, dy, bounds);
    else if (drag.kind === "resize")
      box = resize(drag.box, drag.handle, dx, dy, bounds, RATIOS[ratio]);
    // A press without a stroke leaves the box that was there.
    else if (Math.hypot(dx, dy) >= MIN_SIDE) box = draw(drag, now, bounds, RATIOS[ratio]);
    if (box) pointer = { x: now.x / scale, y: now.y / scale };
  }

  function chooseRatio(next: RatioName) {
    ratio = next;
    if (box) box = reshaped(box, RATIOS[next], bounds);
  }

  function type(side: "width" | "height", event: Event) {
    const field = event.currentTarget as HTMLInputElement;
    if (box) box = sized(box, side, field.valueAsNumber, bounds, RATIOS[ratio]);
    // What was typed gives way to what the picture allows.
    if (box) field.value = String(box[side]);
  }

  const NUDGES: Record<string, [number, number]> = {
    ArrowLeft: [-1, 0],
    ArrowRight: [1, 0],
    ArrowUp: [0, -1],
    ArrowDown: [0, 1],
  };

  function keydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      screenshot.cancel();
      return;
    }
    const typing = event.target instanceof HTMLInputElement;
    if (event.key === "Enter" && !(event.target instanceof HTMLButtonElement)) {
      event.preventDefault();
      // In a size field Enter takes the number; the next one takes the picture.
      if (typing) stage?.focus({ preventScroll: true });
      else if (box) void screenshot.finish(box, "settings");
      return;
    }
    const nudge = NUDGES[event.key];
    if (nudge && box && event.target === stage) {
      event.preventDefault();
      const step = event.shiftKey ? 10 : 1;
      box = move(box, nudge[0] * step, nudge[1] * step, bounds);
    }
  }

  const px = (value: number) => `${value / scale}px`;
  // The bar stands under the box, or inside its foot where there is no room.
  const BAR = 52;
  let barTop = $derived.by(() => {
    if (!box) return 0;
    const bottom = (box.y + box.height) / scale;
    return bottom + BAR <= frame.height ? bottom + 8 : Math.max(8, bottom - BAR);
  });
  let barWidth = $state(0);
  let barLeft = $derived.by(() => {
    if (!box) return 0;
    const middle = (box.x + box.width / 2) / scale - barWidth / 2;
    return Math.max(8, Math.min(middle, frame.width - barWidth - 8));
  });
</script>

<svelte:window onkeydowncapture={keydown} />

<!-- The picture is the page's own; it is only ever shown and cut. -->
<div
  bind:this={stage}
  class="stage"
  role="dialog"
  aria-label={m.screenshot_title()}
  tabindex="0"
  data-airspace-key="screenshot"
  data-waiting={!grounded || undefined}
  style:left={`${frame.x}px`}
  style:top={`${frame.y}px`}
  style:width={`${frame.width}px`}
  style:height={`${frame.height}px`}
  use:airspaceCut={{ key: "screenshot", active: grounded, radius: 8 }}
  onpointerdown={down}
  onpointermove={moved}
  onpointerup={release}
  onpointercancel={release}
>
  <img bind:this={picture} src={shot.image} alt="" draggable="false" />
  {#if box}
    <div
      class="box"
      data-box
      style:left={px(box.x)}
      style:top={px(box.y)}
      style:width={px(box.width)}
      style:height={px(box.height)}
    >
      {#each HANDLES as handle (handle)}<span class="handle" data-handle={handle}></span>{/each}
    </div>
    {#if pointer}
      <span
        class="badge"
        data-left={pointer.x > frame.width - 130 || undefined}
        data-up={pointer.y > frame.height - 48 || undefined}
        style:left={`${pointer.x}px`}
        style:top={`${pointer.y}px`}>{box.width} × {box.height} px</span
      >
    {/if}
    <div
      class="bar"
      data-controls
      hidden={pointer !== null}
      style:left={`${barLeft}px`}
      style:top={`${barTop}px`}
      bind:clientWidth={barWidth}
    >
      <span class="size">
        <input
          type="number"
          min={MIN_SIDE}
          max={shot.width}
          aria-label={m.screenshot_width()}
          value={box.width}
          onchange={(event) => type("width", event)}
        />
        <span aria-hidden="true">×</span>
        <input
          type="number"
          min={MIN_SIDE}
          max={shot.height}
          aria-label={m.screenshot_height()}
          value={box.height}
          onchange={(event) => type("height", event)}
        />
        <span class="unit">px</span>
      </span>
      <Button size="compact" variant="ghost" onclick={() => screenshot.cancel()}
        >{m.action_cancel()}</Button
      >
      <Button size="compact" onclick={() => void screenshot.finish(box, "copy")}
        >{m.screenshot_copy_only()}</Button
      >
      <Button size="compact" onclick={() => void screenshot.finish(box, "save")}
        >{m.screenshot_save()}</Button
      >
      <Button
        size="compact"
        variant="primary"
        onclick={() => void screenshot.finish(box, "settings")}>{m.screenshot_capture()}</Button
      >
    </div>
  {:else}
    <div class="dim"></div>
    <p class="hint">{m.screenshot_hint()}</p>
  {/if}

  <div class="modes" data-controls hidden={pointer !== null}>
    <span class="mode" aria-current="true">{m.screenshot_crop()}</span>
    <Button size="compact" variant="ghost" onclick={() => void screenshot.finish(null, "settings")}
      >{m.screenshot_visible()}</Button
    >
    <Button size="compact" variant="ghost" onclick={() => void screenshot.takeFull()}
      >{m.screenshot_full()}</Button
    >
    <span class="rule" aria-hidden="true"></span>
    <SegmentedControl
      label={m.screenshot_ratio()}
      size="compact"
      value={ratio}
      options={(Object.keys(RATIOS) as RatioName[]).map((value) => ({
        value,
        label: value === "free" ? m.screenshot_ratio_free() : value,
      }))}
      onchange={(value) => chooseRatio(value as RatioName)}
    />
    <IconButton
      icon={Cancel01Icon}
      label={m.screenshot_close()}
      size={14}
      buttonSize={26}
      onclick={() => screenshot.cancel()}
    />
  </div>
</div>

<style>
  .stage {
    position: fixed;
    z-index: 70;
    overflow: hidden;
    border-radius: var(--content-radius-windows);
    background: var(--color-canvas);
    cursor: crosshair;
    outline: none;
    touch-action: none;
    user-select: none;
  }

  /* Another cut may be open over the page, such as the last screenshot's
     notice, and the bare ground would show through it. The stage keeps the
     focus, which visibility would take away. */
  .stage[data-waiting] {
    opacity: 0;
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  .dim {
    position: absolute;
    inset: 0;
    background: var(--color-shot-dim);
    pointer-events: none;
  }

  /* Its own shadow dims everything it does not cover, in one paint. */
  .box {
    position: absolute;
    box-sizing: border-box;
    outline: 1px solid var(--color-shot-line);
    box-shadow: 0 0 0 200vmax var(--color-shot-dim);
    cursor: move;
  }

  .handle {
    position: absolute;
    width: 10px;
    height: 10px;
    border: 1px solid var(--color-shot-dim);
    border-radius: var(--radius-capsule);
    background: var(--color-shot-line);
    translate: -50% -50%;
  }

  /* A larger place to take hold of than what is drawn. */
  .handle::after {
    position: absolute;
    inset: -7px;
    content: "";
  }

  .handle[data-handle*="n"] {
    top: 0;
  }

  .handle[data-handle*="s"] {
    top: 100%;
  }

  .handle[data-handle*="w"] {
    left: 0;
  }

  .handle[data-handle*="e"] {
    left: 100%;
  }

  .handle[data-handle="n"],
  .handle[data-handle="s"] {
    left: 50%;
    cursor: ns-resize;
  }

  .handle[data-handle="e"],
  .handle[data-handle="w"] {
    top: 50%;
    cursor: ew-resize;
  }

  .handle[data-handle="nw"],
  .handle[data-handle="se"] {
    cursor: nwse-resize;
  }

  .handle[data-handle="ne"],
  .handle[data-handle="sw"] {
    cursor: nesw-resize;
  }

  .bar,
  .modes {
    position: absolute;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px;
    border-radius: var(--radius-card);
    background: var(--color-raised);
    box-shadow: var(--shadow-menu);
    color: var(--color-text);
    cursor: default;
    white-space: nowrap;
  }

  .modes {
    top: 14px;
    left: 50%;
    max-width: calc(100% - 28px);
    translate: -50%;
  }

  .rule {
    width: 1px;
    height: 16px;
    background: var(--color-border-strong);
  }

  .size {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-inline: 4px;
    color: var(--color-muted);
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
  }

  input {
    box-sizing: border-box;
    width: 56px;
    height: 26px;
    padding-inline: 6px;
    border: 0;
    border-radius: var(--radius-control);
    background: var(--color-field);
    color: var(--color-text);
    font: inherit;
    text-align: center;
    appearance: textfield;
    user-select: text;
  }

  input::-webkit-inner-spin-button {
    display: none;
  }

  input:focus-visible {
    outline: 2px solid var(--color-ring);
  }

  /* Out of the way while the pointer is at work. */
  .bar[hidden],
  .modes[hidden] {
    display: none;
  }

  .mode {
    padding: 4px 10px;
    border-radius: var(--radius-control-compact);
    background: var(--color-fill-active);
    font-size: var(--text-caption);
    font-weight: 550;
  }

  .badge {
    position: absolute;
    padding: 3px 8px;
    border-radius: var(--radius-inset);
    background: var(--color-raised);
    color: var(--color-text);
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
    pointer-events: none;
    translate: 14px 16px;
    white-space: nowrap;
  }

  .badge[data-left] {
    translate: calc(-100% - 12px) 16px;
  }

  .badge[data-up] {
    translate: 14px calc(-100% - 12px);
  }

  .badge[data-left][data-up] {
    translate: calc(-100% - 12px) calc(-100% - 12px);
  }

  .hint {
    position: absolute;
    top: 50%;
    left: 50%;
    margin: 0;
    padding: 8px 14px;
    border-radius: var(--radius-capsule);
    background: var(--color-raised);
    color: var(--color-text);
    font-size: var(--text-label);
    pointer-events: none;
    translate: -50% -50%;
  }
</style>
