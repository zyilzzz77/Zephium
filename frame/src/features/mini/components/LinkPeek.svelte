<script lang="ts">
  import { flushSync, onMount, tick, untrack } from "svelte";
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
  import { duration, reducedMotion } from "$shared/lib/motion";
  import Icon from "$shared/ui/Icon";
  import IconButton from "$shared/ui/IconButton";
  import { acceptMiniTab, hostOf } from "../lib/mini-model";
  import {
    drawnIn,
    EDGES,
    flight,
    layoutOf,
    loosened,
    moved,
    placed,
    posed,
    rest,
    secure,
    seed,
    sprung,
    tabOf,
    within,
    type Hold,
    type Pose,
    type Rect,
  } from "../lib/peek-model";

  /** The bar and the dimmed ground of a link preview. The previewed page is
   *  native: its window is cut out of the ground by native itself, wherever it
   *  is shown. Its title and address are untrusted and only ever text. */
  let {
    front = null,
    onfail,
  }: {
    /** The tab in front, over which a preview lies. */
    front?: string | null;
    onfail: () => void;
  } = $props();
  /** The whole pages' area, for as long as the preview lies over it. */
  const GROUND = "peek";
  /** The same area while the card moves: it hides the page as well. */
  const COVER = "peek-cover";
  /** The longest the page beneath may keep the preview waiting. */
  const BACKDROP_MS = 450;
  /** The longest native may take to lay the page where it was let go. */
  const SETTLE_MS = 250;

  /**
   * waiting: read back by native, but not drawn; the page beneath is pictured.
   * raised: that picture lies over the page, and nothing of it is seen yet.
   * entering, open, leaving: the card comes, stands and goes.
   * gone: the chrome is lowered; what was drawn stays until that is done.
   */
  type Phase = "waiting" | "raised" | "entering" | "open" | "leaving" | "gone";
  let phase = $state<Phase>("waiting");
  /** The preview drawn, which outlives its page while it leaves. */
  let view = $state.raw<PeekView | null>(null);
  /** The page of `view` is still there: only then does anything answer. */
  let live = $state(false);
  let tab = $state.raw<TabView | null>(null);
  let backdrop = $state<string | null>(null);
  let copied = $state(false);

  let layout = $derived(layoutOf(view?.layout));

  /** The step under way, and the preview: what was awaited for an earlier one
   *  no longer counts. */
  let step = 0;
  let opening = 0;
  let late: ReturnType<typeof setTimeout> | undefined;
  /** The tab in front as the preview opened. */
  let over: string | null = null;
  /** It becomes a tab, which is not to be seen through a card going away. */
  let kept = false;

  let ground_ = $state<HTMLElement>();
  let card_ = $state<HTMLElement>();
  let bar_ = $state<HTMLElement>();
  const UNSEEN = { dim: "0", card: "0", scale: "1", back: "1" };
  /** How it looks where no phase says so itself: before it comes, as it starts
   *  to leave, and once it has. */
  let look = $state.raw(UNSEEN);

  /** How it looks at this moment, also in the middle of a motion. */
  function seen(): typeof UNSEEN {
    const dim = ground_?.querySelector(".dim");
    if (!dim || !card_) return UNSEEN;
    const { opacity, scale } = getComputedStyle(card_);
    const picture = ground_?.querySelector("img");
    return {
      dim: getComputedStyle(dim).opacity,
      card: opacity,
      scale,
      back: picture ? getComputedStyle(picture).scale : look.back,
    };
  }

  /** The link the preview was opened from, where the pointer pressed it: the
   *  card comes out of it and goes back in. Without one it grows in place. */
  let link: { x: number; y: number } | null = null;
  /** The card comes from the link, or has. */
  let flown = $state(false);
  /** The page beneath has stepped back for it, for as long as it is pictured. */
  let back = $state(false);
  let flights: Animation[] = [];

  function endFlight() {
    for (const flying of flights) flying.cancel();
    flights = [];
  }

  /** The card and its bar on their way, as one. The bar's marks are nothing but
   *  specks at first: it shows once there is something to read. */
  function fly(way: [Pose, Pose], leaving: boolean) {
    // Turned back on its way in, neither is more solid than it had become.
    const most = [card_, bar_].map((part) =>
      leaving && part ? Number(getComputedStyle(part).opacity) : 1,
    );
    endFlight();
    if (!card || !layout) return;
    const parts: [HTMLElement | undefined, (gone: number) => number][] = leaving
      ? [
          [card_, (gone) => 1 - (gone - 0.45) / 0.5],
          [bar_, (gone) => 1 - gone / 0.6],
        ]
      : [
          [card_, (gone) => gone / 0.2],
          [bar_, (gone) => (gone - 0.35) / 0.45],
        ];
    for (const [index, [part, solid]] of parts.entries()) {
      const seen = (gone: number) => Math.min(1, solid(gone)) * (most[index] ?? 1);
      const frames = flight(card, layout.area, way, leaving ? drawnIn : sprung, seen);
      const flying = part?.animate(frames, {
        duration: duration(leaving ? "slow" : "page"),
        fill: leaving ? "forwards" : "none",
      });
      if (flying) flights.push(flying);
    }
  }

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
  /** Pressed before the page was uncovered, which now waits for the hand. */
  let pressed = $state(false);
  let frame = 0;
  let card = $derived(held ?? layout?.card ?? null);

  function place(settled: boolean) {
    if (!live || !held || !layout) return;
    void commands.peekPlace(placed(held, layout.area), settled).catch(() => {});
  }

  function take(event: PointerEvent, hold: Hold) {
    if (event.button !== 0 || !live || !layout || grip) return;
    if (hold === "bar" && (event.target as Element).closest("button")) return;
    if (phase === "raised" || phase === "entering") {
      flushSync(() => {
        pressed = true;
        open();
      });
    }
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
      // An edge has nothing to click, so its first pixel already counts.
      const strayed = Math.hypot(by.x, by.y);
      if (strayed === 0 || (grip.hold === "bar" && strayed < SLOP)) return;
      grip.start = view?.expanded ? loosened(layout, grip.from) : layout.card;
    }
    held = moved(grip.start, layout.area, grip.hold, by);
    frame ||= requestAnimationFrame(() => {
      frame = 0;
      place(false);
    });
  }

  function letGo() {
    grip = null;
    pressed = false;
    cancelAnimationFrame(frame);
    frame = 0;
  }

  function release(event: PointerEvent) {
    if (grip?.pointer !== event.pointerId) return;
    letGo();
    // The card stays in the hand's place until native tells of its own.
    place(true);
    if (!held) return;
    const mine = held;
    setTimeout(() => {
      if (held === mine && live) held = null;
    }, SETTLE_MS);
  }

  /** A control native does not take up says so instead of doing nothing. */
  function act(intent: PeekIntent) {
    if (!live) return;
    // The new size counts at once, so the card stands before it changes.
    if (intent === "resize" && (phase === "raised" || phase === "entering")) open();
    kept = intent === "open_as_tab" || intent === "open_in_split";
    void commands
      .peekAction(intent)
      .then((admission) => admission.accepted)
      .catch(() => false)
      .then((taken) => {
        if (taken || !live) return;
        kept = false;
        onfail();
      });
  }

  /** Nothing moves: unwanted, unseen, or over a page it was not opened on. */
  const still = () => reducedMotion() || document.hidden || !layout || front !== over;

  /** The next frame, or none in a hidden window, which may draw no more. */
  const painted = () =>
    new Promise<void>((done) => {
      if (document.hidden) return done();
      const end = () => {
        cancelAnimationFrame(next);
        document.removeEventListener("visibilitychange", end);
        done();
      };
      const next = requestAnimationFrame(end);
      document.addEventListener("visibilitychange", end);
    });

  /** The card's own animation has run out, or there is none. */
  async function rested() {
    await tick();
    await Promise.allSettled(card_?.getAnimations().map(({ finished }) => finished) ?? []);
  }

  /** The picture of the page beneath is loaded, which is not yet drawn: raised
   *  now, the chrome would lie over that page as a bare box. */
  async function pictured(image: HTMLImageElement) {
    const mine = opening;
    await image.decode().catch(() => {});
    // A frame is told of before it is drawn, so the second has the first shown.
    await painted();
    await painted();
    if (mine === opening) ready();
  }

  /** That picture is in sight, or will not come in time. */
  function ready() {
    if (phase === "waiting" && live) void raise();
  }

  async function raise() {
    clearTimeout(late);
    // Held already, it does not wait to be shown.
    if (grip) pressed = true;
    const mine = ++step;
    phase = "raised";
    await tick();
    await cutsDone();
    await painted();
    if (mine !== step) return;
    if (grip || still()) open();
    else void enter();
  }

  async function enter() {
    const mine = ++step;
    const start = link && card && layout && within(layout.area, link) ? seed(link) : null;
    phase = "entering";
    flown = start !== null;
    back ||= flown;
    await tick();
    if (mine !== step) return;
    if (start && card) fly([start, rest(card)], false);
    await rested();
    if (mine === step) open();
  }

  function open() {
    step += 1;
    endFlight();
    phase = "open";
  }

  async function leave() {
    const mine = ++step;
    look = seen();
    // Turned back on its way in, it goes from where it has got to.
    const start =
      flown && card && card_ ? posed(card, new DOMMatrix(getComputedStyle(card_).transform)) : null;
    // The way in ends as the way out begins, in one turn, so neither rests.
    if (start && link) fly([start, seed(link)], true);
    phase = "leaving";
    await rested();
    if (mine === step) void lower();
  }

  /** Lowers the chrome, and only then takes away what was drawn there: the
   *  other way round its bare ground would show. */
  async function lower() {
    const mine = ++step;
    look = seen();
    phase = "gone";
    await tick();
    await cutsDone();
    await painted();
    if (mine === step) forget();
  }

  function forget() {
    step += 1;
    opening += 1;
    clearTimeout(late);
    view = null;
    tab = null;
    held = null;
    backdrop = null;
    link = null;
    flown = back = false;
    endFlight();
    void commands.peekBackdrop(false).catch(() => {});
  }

  /** A preview opened, perhaps while the one before it is on its way out. */
  function begin(next: PeekView) {
    // The ground is up, or not known to be down yet: it stays, with its
    // picture, for the new card. Emptied now, it would show as a bare box.
    const stays = view !== null && phase !== "waiting" && front === over;
    if (stays) {
      const { dim, back } = seen();
      look = { ...UNSEEN, dim, back };
    } else look = UNSEEN;
    endFlight();
    flown = false;
    link = null;
    letGo();
    held = null;
    copied = false;
    kept = false;
    over = front;
    tab = tabOf(null, next);
    view = next;
    live = true;
    if (!stays) {
      step += 1;
      phase = "waiting";
      backdrop = null;
    } else if (still()) open();
    else if (phase === "raised" || phase === "gone") void raise();
    else void enter();
    picture();
  }

  /** One picture of the page beneath for as long as one preview is open. */
  function picture() {
    const mine = ++opening;
    // Asked at once: the pointer is still where it pressed.
    void commands
      .peekOrigin()
      .then((at) => {
        const [x, y] = at ?? [null, null];
        if (mine !== opening || x === null || y === null) return;
        link = { x: x / window.devicePixelRatio, y: y / window.devicePixelRatio };
      })
      .catch(() => {});
    clearTimeout(late);
    late = setTimeout(ready, BACKDROP_MS);
    void commands
      .peekBackdrop(true)
      .catch(() => null)
      .then((image) => {
        if (mine !== opening) return;
        if (image) backdrop = image;
        else ready();
      });
  }

  function end() {
    if (!live) return;
    letGo();
    live = false;
    if (phase === "waiting") forget();
    // Raised, there is no card to be seen going.
    else if (phase === "raised" || kept || still()) void lower();
    else void leave();
  }

  function show(next: PeekView | null) {
    // Native reads this back in the same turn before the page may appear.
    flushSync(() => {
      if (!next) end();
      else if (!live || view?.mini.window !== next.mini.window) begin(next);
      else {
        tab = tabOf(tab, next);
        view = next;
      }
    });
  }

  onMount(() => {
    const stops = [
      events.peek.listen(({ payload }) => show(payload)),
      events.miniPresentation.listen(({ payload }) => {
        if (live && acceptMiniTab(tab, payload.tab))
          flushSync(() => {
            tab = payload.tab;
          });
      }),
    ];
    return () => {
      for (const stop of stops) void stop.then((end) => end());
      letGo();
      if (view) forget();
    };
  });

  /** A motion that can no longer be seen, or should not be, ends at once. */
  function cutShort() {
    if (phase === "leaving") void lower();
    else if (phase === "entering") open();
  }
  $effect(() => {
    const left = front !== over;
    untrack(() => {
      if (phase === "leaving" && left) cutShort();
    });
  });

  // Not every phase has the chrome over the pages, nor any while they are
  // covered by something of the browser's own.
  let area = $derived(
    layout && phase !== "waiting" && phase !== "gone"
      ? JSON.stringify([{ ...layout.area, radius: 0 }])
      : "[]",
  );
  // Held, the page would trail the hand: a plain card moves instead.
  let cover = $derived(phase !== "open" || held || pressed ? area : "[]");
  const sent = { [GROUND]: "[]", [COVER]: "[]" };
  let sending: Promise<unknown>[] = [];
  const cutsDone = () => Promise.all(sending);

  function cut(key: typeof GROUND | typeof COVER, rects: string) {
    if (sent[key] === rects) return;
    sent[key] = rects;
    const done: Promise<unknown> = commands
      .airspaceCuts(key, JSON.parse(rects))
      .catch(() => {})
      .then(() => {
        sending = sending.filter((other) => other !== done);
      });
    sending.push(done);
  }
  $effect(() => {
    // The page is never bare in between: covered before the ground is there,
    // and until it has gone.
    if (area !== "[]") cut(COVER, cover);
    cut(GROUND, area);
    cut(COVER, cover);
  });
  $effect(() => () => {
    cut(GROUND, "[]");
    cut(COVER, "[]");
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
    if (!live || event.key !== "Escape" || event.isComposing) return;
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
<svelte:document
  onvisibilitychange={() => {
    if (document.hidden) cutShort();
  }}
/>

{#if view}
  <!-- Leaving, it is a drawing: nothing in it answers or names the page. -->
  <div
    class="peek"
    data-phase={phase}
    data-hidden={!layout || undefined}
    data-flown={flown || undefined}
    data-back={back || undefined}
    inert={!live}
    style:--seen-dim={look.dim}
    style:--seen-card={look.card}
    style:--seen-scale={look.scale}
    style:--seen-back={look.back}
  >
    {#if layout}
      <!-- Escape and the bar's own button close it for the keyboard. -->
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="ground" bind:this={ground_} style={at(layout.area)} onclick={() => act("close")}>
        {#if backdrop}<img
            src={backdrop}
            alt=""
            draggable="false"
            decoding="sync"
            onload={(event) => void pictured(event.currentTarget as HTMLImageElement)}
            onerror={() => {
              backdrop = null;
              ready();
            }}
          />{/if}
        <span class="dim"></span>
      </div>
      {#if card}<div class="card" bind:this={card_} style={at(card)}></div>{/if}
    {/if}
    <header
      class="bar"
      bind:this={bar_}
      role={live ? "dialog" : undefined}
      tabindex="-1"
      aria-label={live ? m.peek_title() : undefined}
      style={card
        ? `left: ${card.x}px; top: ${card.y}px; width: ${card.width}px; transform-origin: ${flown ? "0 0" : `50% ${card.height / 2}px`}`
        : undefined}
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
          data-zephium-mini-tab={live ? tab.id : undefined}
          data-zephium-tab-url={live ? (tab.url ?? "") : undefined}
          data-zephium-projection-revision={live ? tab.projection_revision : undefined}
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
            ><bdo dir="ltr" data-zephium-address={live ? "" : undefined}>{hostOf(tab.url)}</bdo
            ></span
          >
          <span class="title" data-zephium-tab-label={live ? "" : undefined}>{tab.title}</span>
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

  /* Less motion shortens every transition instead of ending it, and all
     properties have one by default: the card would trail the hand by a frame. */
  .ground,
  .dim,
  .card,
  .bar,
  .edge {
    transition: none;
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

  .peek:not([data-phase="entering"], [data-phase="open"]) .dim {
    opacity: var(--seen-dim);
  }

  .peek:not([data-phase="entering"], [data-phase="open"]) :is(.card, .bar) {
    opacity: var(--seen-card);
    scale: var(--seen-scale);
  }

  /* From a link, the page beneath steps back to let the card forward. */
  .peek[data-back] .ground img {
    border-radius: var(--content-radius-windows);
    scale: 0.97;
  }

  .peek[data-back]:not([data-phase="entering"], [data-phase="open"]) .ground img {
    scale: var(--seen-back);
  }

  .peek[data-back][data-phase="entering"] .ground img {
    animation: peek-back var(--motion-page) var(--ease-emphasized);
  }

  .peek[data-back][data-phase="leaving"] .ground img {
    animation: peek-forth var(--motion-slow) var(--ease-out) forwards;
  }

  .peek[data-flown] .card {
    transform-origin: 0 0;
  }

  /* The bar grows about the card's middle, so the two grow as one. A wrapper
     around them would, once scaled, become what they are fixed to. */
  .peek[data-phase="entering"] .dim {
    animation: peek-dim-in var(--motion-base) var(--ease-out);
  }

  .peek[data-phase="entering"]:not([data-flown]) :is(.card, .bar) {
    animation: peek-in var(--motion-base) var(--ease-emphasized);
  }

  .peek[data-phase="leaving"] .dim {
    animation: peek-dim-out var(--motion-fast) var(--ease-exit) forwards;
  }

  .peek[data-phase="leaving"]:not([data-flown]) :is(.card, .bar) {
    animation: peek-out var(--motion-fast) var(--ease-exit) forwards;
  }

  .peek[data-flown][data-phase="entering"] .dim {
    animation-duration: var(--motion-page);
  }

  .peek[data-flown][data-phase="leaving"] .dim {
    animation-duration: var(--motion-slow);
  }

  @keyframes peek-back {
    from {
      scale: var(--seen-back);
    }
  }

  @keyframes peek-forth {
    to {
      scale: 1;
    }
  }

  @keyframes peek-dim-in {
    from {
      opacity: var(--seen-dim);
    }
  }

  @keyframes peek-in {
    from {
      opacity: 0;
      scale: 0.96;
    }
  }

  @keyframes peek-dim-out {
    to {
      opacity: 0;
    }
  }

  @keyframes peek-out {
    to {
      opacity: 0;
      scale: 0.97;
    }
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
