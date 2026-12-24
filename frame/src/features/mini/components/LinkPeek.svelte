<script lang="ts">
  import { flushSync, onMount, untrack } from "svelte";
  import {
    Alert02Icon,
    ArrowLeft02Icon,
    ArrowRight02Icon,
    ArrowExpand01Icon,
    ArrowShrink01Icon,
    Cancel01Icon,
    LayoutTwoColumnIcon,
    Link01Icon,
    LinkSquare02Icon,
    Refresh01Icon,
    SquareLock02Icon,
    Tick02Icon,
  } from "@hugeicons/core-free-icons";
  import * as m from "$shared/i18n/messages";
  import { commands, type PeekIntent, type PeekView, type TabView } from "$shared/ipc/bindings";
  import { events } from "$shared/ipc/native-events";
  import Icon from "$shared/ui/Icon";
  import IconButton from "$shared/ui/IconButton";
  import { acceptMiniTab, hostOf } from "../lib/mini-model";
  import {
    EDGES,
    layoutOf,
    loosened,
    moved,
    placed,
    secure,
    surroundings,
    tabOf,
    type Hold,
    type Rect,
  } from "../lib/peek-model";

  /** The bar and the dimmed ground of a link preview. The previewed page is
   *  native and lies in the hole the ground leaves; its title and address are
   *  untrusted and only ever text. */
  let { onfail }: { onfail: () => void } = $props();
  const KEY = "peek";
  /** The longest the page beneath may keep the preview waiting. */
  const BACKDROP_MS = 450;
  /** The longest native may take to lay the page where it was let go. */
  const SETTLE_MS = 250;

  let view = $state.raw<PeekView | null>(null);
  let tab = $state.raw<TabView | null>(null);
  let backdrop = $state<string | null>(null);
  /** The picture of the page beneath is there, or will not come in time. */
  let grounded = $state(false);
  let copied = $state(false);

  let window_ = $derived(view?.mini.window ?? null);
  let layout = $derived(layoutOf(view?.layout));

  /** How far a pressed bar may stray before it is dragged, not clicked. */
  const SLOP = 4;
  type Grip = {
    hold: Hold;
    pointer: number;
    from: { x: number; y: number };
    /** The card as it was taken hold of; none until it moves. */
    start: Rect | null;
  };
  let grip: Grip | null = null;
  /** Where the hand has the card; native follows a frame at a time. */
  let held = $state.raw<Rect | null>(null);
  let frame = 0;
  let card = $derived(held ?? layout?.card ?? null);

  function place(settled: boolean) {
    if (!held || !layout) return;
    void commands.peekPlace(placed(held, layout.area), settled).catch(() => {});
  }

  function take(event: PointerEvent, hold: Hold) {
    if (event.button !== 0 || !layout || grip) return;
    if (hold === "bar" && (event.target as Element).closest("button")) return;
    grip = {
      hold,
      pointer: event.pointerId,
      from: { x: event.clientX, y: event.clientY },
      start: null,
    };
    // The page is a window of its own: held, the pointer stays ours over it.
    (event.currentTarget as Element).setPointerCapture(event.pointerId);
  }

  function drag(event: PointerEvent) {
    if (grip?.pointer !== event.pointerId || !layout) return;
    const by = { x: event.clientX - grip.from.x, y: event.clientY - grip.from.y };
    if (!grip.start) {
      if (Math.hypot(by.x, by.y) < SLOP) return;
      grip.start = view?.expanded ? loosened(layout, grip.from) : layout.card;
    }
    held = moved(grip.start, layout.area, grip.hold, by);
    frame ||= requestAnimationFrame(() => {
      frame = 0;
      place(false);
    });
  }

  function release(event: PointerEvent) {
    if (grip?.pointer !== event.pointerId) return;
    grip = null;
    cancelAnimationFrame(frame);
    frame = 0;
    // The card stays in the hand's place until native tells of its own.
    place(true);
    if (!held) return;
    const mine = held;
    setTimeout(() => {
      if (held === mine) held = null;
    }, SETTLE_MS);
  }

  /** A control native does not take up says so instead of doing nothing. */
  function act(intent: PeekIntent) {
    void commands
      .peekAction(intent)
      .then((admission) => admission.accepted)
      .catch(() => false)
      .then((taken) => {
        if (!taken && view) onfail();
      });
  }

  function show(next: PeekView | null) {
    // Native reads this back in the same turn before the page may appear.
    flushSync(() => {
      tab = next ? tabOf(tab, next) : null;
      view = next;
      if (!next) {
        grip = null;
        held = null;
      }
    });
  }

  onMount(() => {
    const stops = [
      events.peek.listen(({ payload }) => show(payload)),
      events.miniPresentation.listen(({ payload }) => {
        if (view && acceptMiniTab(tab, payload.tab))
          flushSync(() => {
            tab = payload.tab;
          });
      }),
    ];
    return () => {
      for (const stop of stops) void stop.then((end) => end());
    };
  });

  // One picture of the page beneath for as long as one preview is open.
  $effect(() => {
    if (window_ === null) return;
    let live = true;
    const late = setTimeout(() => (grounded = true), BACKDROP_MS);
    void commands
      .peekBackdrop(true)
      .catch(() => null)
      .then((image) => {
        if (!live) return;
        backdrop = image;
        if (!image) grounded = true;
      });
    return () => {
      live = false;
      clearTimeout(late);
      backdrop = null;
      grounded = false;
      copied = false;
      void commands.peekBackdrop(false).catch(() => {});
    };
  });

  let last = "[]";
  $effect(() => {
    // While it is held the ground is whole, with the page above it: nothing
    // of the page beneath shows where the card has just been.
    const cuts =
      !layout || !grounded ? [] : held ? [{ ...layout.area, radius: 0 }] : surroundings(layout);
    const encoded = JSON.stringify(cuts);
    untrack(() => {
      if (encoded === last) return;
      last = encoded;
      void commands.airspaceCuts(KEY, cuts).catch(() => {});
    });
  });
  $effect(() => () => {
    if (last !== "[]") void commands.airspaceCuts(KEY, []).catch(() => {});
  });

  async function copyUrl() {
    const url = tab?.url;
    if (!url) return;
    try {
      await navigator.clipboard.writeText(url);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      copied = false;
    }
  }

  function keydown(event: KeyboardEvent) {
    if (view === null || event.key !== "Escape" || event.isComposing) return;
    // What lies over the preview answers Escape first.
    if (document.querySelector("dialog[open], [data-airspace-key='screenshot']")) return;
    event.preventDefault();
    event.stopPropagation();
    act("close");
  }

  const at = (rect: Rect) =>
    `left: ${rect.x}px; top: ${rect.y}px; width: ${rect.width}px; height: ${rect.height}px`;
</script>

<svelte:window onkeydowncapture={keydown} />

{#if view}
  <div class="peek" data-hidden={!layout || undefined}>
    {#if layout}
      <!-- Escape and the bar's own button close it for the keyboard. -->
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="ground" style={at(layout.area)} onclick={() => act("close")}>
        {#if backdrop}<img
            src={backdrop}
            alt=""
            draggable="false"
            onload={() => (grounded = true)}
            onerror={() => {
              backdrop = null;
              grounded = true;
            }}
          />{/if}
        <span class="dim"></span>
      </div>
      {#if card}<div class="card" style={at(card)}></div>{/if}
    {/if}
    <header
      class="bar"
      role="dialog"
      tabindex="-1"
      aria-label={m.peek_title()}
      style={card ? `left: ${card.x}px; top: ${card.y}px; width: ${card.width}px` : undefined}
      onpointerdown={(event) => take(event, "bar")}
      onpointermove={drag}
      onpointerup={release}
      onlostpointercapture={release}
      ondblclick={(event) => {
        if (!(event.target as Element).closest("button")) act("resize");
      }}
    >
      <div class="group" role="group" aria-label={m.ui_navigation()}>
        <IconButton
          icon={ArrowLeft02Icon}
          label={m.ui_back()}
          size={16}
          buttonSize={28}
          disabled={tab?.can_go_back !== true}
          onclick={() => act("back")}
        />
        <IconButton
          icon={ArrowRight02Icon}
          label={m.ui_forward()}
          size={16}
          buttonSize={28}
          disabled={tab?.can_go_forward !== true}
          onclick={() => act("forward")}
        />
        <IconButton
          icon={Refresh01Icon}
          label={m.ui_reload()}
          size={15}
          buttonSize={28}
          disabled={!tab}
          onclick={() => act("reload")}
        />
      </div>
      {#if tab}
        <div
          class="page"
          title={tab.url}
          data-zephium-mini-tab={tab.id}
          data-zephium-tab-url={tab.url ?? ""}
          data-zephium-projection-revision={tab.projection_revision}
        >
          {#if tab.url}<span
              class="lock"
              role="img"
              data-secure={secure(tab.url) || undefined}
              aria-label={secure(tab.url) ? m.peek_secure() : m.peek_not_secure()}
              title={secure(tab.url) ? m.peek_secure() : m.peek_not_secure()}
              ><Icon icon={secure(tab.url) ? SquareLock02Icon : Alert02Icon} size={13} /></span
            >{/if}
          <span class="host" title={hostOf(tab.url)}
            ><bdo dir="ltr" data-zephium-address>{hostOf(tab.url)}</bdo></span
          >
          <span class="title" data-zephium-tab-label>{tab.title}</span>
        </div>
      {/if}
      <div class="group end">
        <span class="extra"
          ><IconButton
            icon={copied ? Tick02Icon : Link01Icon}
            label={copied ? m.peek_url_copied() : m.peek_copy_url()}
            size={15}
            buttonSize={28}
            disabled={!tab?.url}
            onclick={() => void copyUrl()}
          /></span
        >
        <IconButton
          icon={view.expanded ? ArrowShrink01Icon : ArrowExpand01Icon}
          label={view.expanded ? m.peek_restore() : m.peek_expand()}
          size={15}
          buttonSize={28}
          onclick={() => act("resize")}
        />
        <span class="extra"
          ><IconButton
            icon={LayoutTwoColumnIcon}
            label={m.peek_open_split()}
            size={15}
            buttonSize={28}
            disabled={!tab}
            onclick={() => act("open_in_split")}
          /></span
        >
        <IconButton
          icon={LinkSquare02Icon}
          label={m.peek_open_tab()}
          size={15}
          buttonSize={28}
          disabled={!tab}
          onclick={() => act("open_as_tab")}
        />
        <IconButton
          icon={Cancel01Icon}
          label={m.peek_close()}
          size={14}
          buttonSize={28}
          onclick={() => act("close")}
        />
      </div>
      {#if tab?.loading}<span class="loading" role="progressbar" aria-label={m.surface_loading()}
        ></span>{/if}
    </header>
    {#if card && !view.expanded}
      {#each EDGES as edge (edge)}
        <span
          class="edge"
          data-edge={edge}
          role="presentation"
          style={at(card)}
          onpointerdown={(event) => take(event, edge)}
          onpointermove={drag}
          onpointerup={release}
          onlostpointercapture={release}
        ></span>
      {/each}
    {/if}
  </div>
{/if}

<style>
  .ground,
  .card,
  .bar {
    position: fixed;
    z-index: 50;
    box-sizing: border-box;
  }

  .peek[data-hidden] {
    visibility: hidden;
  }

  .ground {
    overflow: hidden;
    border-radius: var(--content-radius-windows);
    background: var(--color-canvas);
  }

  .ground img {
    display: block;
    width: 100%;
    height: 100%;
  }

  .dim {
    position: absolute;
    inset: 0;
    background: var(--color-peek-dim);
  }

  .card {
    border-radius: var(--content-radius);
    background: var(--color-raised);
    box-shadow: var(--shadow-overlay);
  }

  /* `PEEK_BAR_HEIGHT` in zephium-core keeps this much clear of the page. */
  .bar {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 44px;
    padding-inline: 8px;
    container: peek-bar / inline-size;
    touch-action: none;
    user-select: none;
    color: var(--color-text);
  }

  /* Each edge covers the card's place and is cut down to its own strip, in
     the room the page leaves inside the card and a little outside it. */
  .edge {
    --grip: 8px;
    --out: 3px;
    --corner: 16px;

    position: fixed;
    z-index: 51;
    pointer-events: none;
    touch-action: none;
  }

  .edge::after {
    position: absolute;
    pointer-events: auto;
    content: "";
  }

  .edge[data-edge="n"]::after,
  .edge[data-edge="s"]::after {
    right: var(--corner);
    left: var(--corner);
    height: var(--grip);
    cursor: ns-resize;
  }

  .edge[data-edge="e"]::after,
  .edge[data-edge="w"]::after {
    top: var(--corner);
    bottom: var(--corner);
    width: var(--grip);
    cursor: ew-resize;
  }

  .edge:is([data-edge="ne"], [data-edge="nw"], [data-edge="se"], [data-edge="sw"])::after {
    width: var(--corner);
    height: var(--corner);
  }

  .edge:is([data-edge="nw"], [data-edge="se"])::after {
    cursor: nwse-resize;
  }

  .edge:is([data-edge="ne"], [data-edge="sw"])::after {
    cursor: nesw-resize;
  }

  .edge[data-edge^="n"]::after {
    top: calc(-1 * var(--out));
  }

  .edge[data-edge^="s"]::after {
    bottom: calc(-1 * var(--out));
  }

  .edge[data-edge$="e"]::after {
    right: calc(-1 * var(--out));
  }

  .edge[data-edge$="w"]::after {
    left: calc(-1 * var(--out));
  }

  .group {
    display: flex;
    flex: none;
    gap: 2px;
  }

  .page {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: var(--text-label);
    white-space: nowrap;
  }

  .lock {
    display: grid;
    flex: none;
    color: var(--color-warning);
  }

  .lock[data-secure] {
    color: var(--color-muted);
  }

  /* Who a page belongs to is told by the end of its host, so a long one loses
     its beginning: `accounts.google.com.evil.test` never reads as Google. */
  .host {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    font-weight: 550;
    direction: rtl;
    text-overflow: ellipsis;
  }

  .title {
    flex: 1 1 0;
    min-width: 0;
    overflow: hidden;
    color: var(--color-muted);
    text-overflow: ellipsis;
  }

  .end {
    margin-inline-start: auto;
  }

  /* In a narrow card the host comes before what can be done elsewhere. */
  @container peek-bar (width < 560px) {
    .title,
    .extra {
      display: none;
    }
  }

  .loading {
    position: absolute;
    right: 12px;
    bottom: 0;
    left: 12px;
    height: 2px;
    overflow: hidden;
    border-radius: var(--radius-capsule);
  }

  .loading::after {
    position: absolute;
    inset: 0;
    width: 40%;
    border-radius: inherit;
    background: var(--color-info);
    animation: peek-loading 1.1s var(--ease-smooth) infinite;
    content: "";
  }

  @keyframes peek-loading {
    from {
      translate: -100%;
    }

    to {
      translate: 250%;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .loading::after {
      width: 100%;
      animation: none;
    }
  }

  :global(:root[data-reduce-motion="true"]) .loading::after {
    width: 100%;
    animation: none;
  }
</style>
