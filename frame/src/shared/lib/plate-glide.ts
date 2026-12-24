import { duration, easing, reducedMotion } from "./motion";

/**
 * A selection's plate travels to the next selection instead of vanishing
 * from one item and appearing on another — the current tab, the current
 * settings page, any list where one thing is the current one. One element
 * moves, on its own layer, inside the list's `data-glide-host` so labels and
 * marks stay drawn above it; the items involved simply stop painting their
 * own plate while it is in flight.
 *
 * Items name the element that paints their plate with `data-plate`, and a
 * scrolling list names itself `data-glide-scroller`, so a plate never flies
 * out of, or into, an item scrolled out of sight.
 *
 * A strip whose items lie along x says "x" for both, on the one element that
 * scrolls. Its plate then travels inside the scrolled content, carried and
 * clipped with the items, and lands early when the strip changes under it.
 */

export type Origin = {
  rect: DOMRect;
  style: Pick<CSSStyleDeclaration, "backgroundColor" | "boxShadow" | "borderRadius">;
  /** The strip item left behind, which fades by itself if nothing takes over. */
  left?: HTMLElement;
};

type Flight = {
  plate: HTMLElement;
  target: HTMLElement;
  across: boolean;
  /** Lets go of everything that watches this flight. */
  watch: AbortController;
};

let flight: Flight | null = null;

/** Unwanted motion, or a hidden window, which may draw no frame to finish on. */
const still = () => reducedMotion() || document.hidden;

/** Whether an item belongs to a strip that lies along x. */
export const inStrip = (element: Element | null): boolean =>
  !!element?.closest('[data-glide-host="x"]');

/** The element's resting box: an in-flight list move is a transform that is
 *  about to be undone, and the plate has to land where the row will be. So is
 *  the press that chose it, which is still letting go. */
function restingRect(element: HTMLElement): DOMRect {
  const rect = element.getBoundingClientRect();
  const row = element.closest<HTMLElement>("[data-motion-key]") ?? element;
  const { m41 = 0, m42 = 0 } = new DOMMatrixReadOnly(getComputedStyle(row).transform);
  const [across = 1, down = across] = getComputedStyle(element).scale.split(" ").map(Number);
  const width = across > 0 ? rect.width / across : rect.width;
  const height = down > 0 ? rect.height / down : rect.height;
  return new DOMRect(
    rect.x - m41 - (width - rect.width) / 2,
    rect.y - m42 - (height - rect.height) / 2,
    width,
    height,
  );
}

/** Inside the scroller that shows it: a plate never flies out of, or into, a
 *  row the column has scrolled out of sight. */
function inView(element: HTMLElement, rect: DOMRect): boolean {
  const scroller = element.closest<HTMLElement>("[data-glide-scroller]");
  if (!scroller) return true;
  const bounds = scroller.getBoundingClientRect();
  // A strip clips its own plate, so an item cut by its edge still counts.
  if (scroller.dataset.glideScroller === "x")
    return rect.right > bounds.left + 1 && rect.left < bounds.right - 1;
  return rect.top >= bounds.top - 1 && rect.bottom <= bounds.bottom + 1;
}

/** Whether a drag moves the item by an inline transition of its own by now.
 *  That one is the drag's to end, and it fades no plate. */
function dragged(element: HTMLElement): boolean {
  const { transitionProperty } = element.style;
  return !["", "none", "scale"].includes(transitionProperty);
}

/** Stops an item from fading its own plate, and lets a press go on letting go. */
function holdPlate(element: HTMLElement) {
  element.style.transitionProperty = "scale";
}

function land() {
  if (!flight) return;
  const { plate, target, watch } = flight;
  flight = null;
  watch.abort();
  // Hand the plate back without the row's own fade replaying underneath it.
  const held = dragged(target);
  if (!held) holdPlate(target);
  delete target.dataset.gliding;
  void target.offsetWidth;
  if (!held) target.style.transition = "";
  plate.remove();
}

/** Lands a plate travelling along a strip whose items are about to move. */
export function landInStrip() {
  if (flight?.across) land();
}

/** Lays a plate over a box, in the coordinates of the host's own content.
 *  `scrollLeft` runs negative from right to left, which is what `left` needs. */
function place(rect: DOMRect, element: HTMLElement, host: HTMLElement) {
  const bounds = host.getBoundingClientRect();
  Object.assign(element.style, {
    left: `${rect.x - bounds.x + host.scrollLeft}px`,
    top: `${rect.y - bounds.y + host.scrollTop}px`,
    width: `${rect.width}px`,
    height: `${rect.height}px`,
  });
}

/** The item being left must not fade its own plate out under the one leaving. */
function holdFade(element: HTMLElement) {
  holdPlate(element);
  requestAnimationFrame(() => {
    if (!dragged(element)) element.style.transition = "";
  });
}

/** Before the change: where the current plate is drawn right now. */
export function captureFrom(element: HTMLElement | null): Origin | null {
  if (still()) {
    land();
    return null;
  }
  if (flight) {
    // A plate already travelling is the one on screen; the next leg starts
    // from wherever it has got to.
    const { plate } = flight;
    const style = getComputedStyle(plate.firstElementChild ?? plate);
    const origin = {
      rect: plate.getBoundingClientRect(),
      style: {
        backgroundColor: style.backgroundColor,
        boxShadow: style.boxShadow,
        borderRadius: style.borderRadius,
      },
    };
    land();
    return origin;
  }
  if (!element) return null;
  const rect = restingRect(element);
  if (!inView(element, rect)) return null;
  const style = getComputedStyle(element);
  // A strip also leads to pinned tabs, which no plate reaches: whether one
  // leaves is only known once the next tab is.
  const across = inStrip(element);
  if (!across) holdFade(element);
  return {
    rect,
    ...(across && { left: element }),
    style: {
      backgroundColor: style.backgroundColor,
      boxShadow: style.boxShadow,
      borderRadius: style.borderRadius,
    },
  };
}

/** After the change: carry the plate from where it was to the new current. */
export function playTo(origin: Origin | null, target: HTMLElement | null) {
  const host = target?.closest<HTMLElement>("[data-glide-host]");
  if (!origin || !target || !host || still()) return;
  const to = restingRect(target);
  if (!inView(target, to)) return;
  const dx = origin.rect.x - to.x;
  const dy = origin.rect.y - to.y;
  const distance = Math.hypot(dx, dy);
  if (distance < 1) return;
  if (origin.left) holdFade(origin.left);

  // Only a plate can become a plate of the same shape. Between a row and a
  // tile the old one lets go where it is and the new one lights in place:
  // stretching one into the other would read as a distortion, not a move.
  // Tabs in a strip share its room, so one opening or closing resizes them all
  // a little: the plate grows into that, too slightly to bend its corners.
  const across = inStrip(host);
  const widen = across ? origin.rect.width / to.width : 1;
  const sameWidth = across
    ? Math.abs(widen - 1) <= 0.25
    : Math.abs(origin.rect.width - to.width) < 2;
  const sameShape = sameWidth && Math.abs(origin.rect.height - to.height) < 2;
  if (!sameShape) {
    const fading = document.createElement("div");
    fading.className = "selection-glide";
    fading.setAttribute("aria-hidden", "true");
    place(origin.rect, fading, host);
    Object.assign(fading.style, origin.style);
    host.prepend(fading);
    const out = fading.animate([{ opacity: 1 }, { opacity: 0 }], {
      duration: duration("fast"),
      easing: easing("exit"),
      fill: "forwards",
    });
    void out.finished.catch(() => undefined).then(() => fading.remove());
    return;
  }

  // The plate's resting look, not the first frame of the row's own fade
  // towards it; the transition is handed back when the plate lands.
  holdPlate(target);
  const final = getComputedStyle(target);
  const plate = document.createElement("div");
  plate.className = "selection-glide";
  plate.setAttribute("aria-hidden", "true");
  place(to, plate, host);
  const fill = document.createElement("span");
  fill.className = "selection-glide-fill";
  Object.assign(fill.style, {
    backgroundColor: final.backgroundColor,
    boxShadow: final.boxShadow,
    borderRadius: final.borderRadius,
  });
  plate.append(fill);
  host.prepend(plate);
  target.dataset.gliding = "";
  const watch = new AbortController();
  flight = { plate, target, across, watch };
  document.addEventListener("visibilitychange", land, { signal: watch.signal });
  if (across) {
    window.addEventListener("resize", land, { signal: watch.signal });
    // A title arriving or the pointer moving off resizes the tabs mid-flight:
    // the plate keeps travelling, to where its tab now is.
    let width = to.width;
    const resized = new ResizeObserver(([entry]) => {
      const next = entry?.borderBoxSize[0]?.inlineSize ?? width;
      if (Math.abs(next - width) < 0.1) return;
      width = next;
      place(restingRect(target), plate, host);
    });
    resized.observe(target, { box: "border-box" });
    watch.signal.addEventListener("abort", () => resized.disconnect());
  }

  // It answers the click at once and is there in about a quarter of a
  // second; a longer journey adds a little, never enough to lag the page.
  const time = duration("base") + 40 + Math.min(distance, 400) * 0.1;
  const start = `translate(${dx}px, ${dy}px)`;
  if (across) plate.style.transformOrigin = "0 0";
  const travel = plate.animate(
    [{ transform: across ? `${start} scaleX(${widen})` : start }, { transform: "none" }],
    { duration: time, easing: easing("snap") },
  );
  // Drawn out along its path while it moves and whole again as it lands,
  // the way something with a little give is. Only a journey of more than a
  // row earns it; a neighbour is a step, not a flight.
  if (distance > (across ? to.width : to.height) * 1.5) {
    const give = Math.min(0.14, distance / 1600);
    const vertical = Math.abs(dy) >= Math.abs(dx);
    const drawn = vertical
      ? `scale(${1 - give / 3}, ${1 + give})`
      : `scale(${1 + give}, ${1 - give / 3})`;
    fill.animate(
      [{ transform: "none" }, { transform: drawn, offset: 0.35 }, { transform: "none" }],
      { duration: time * 0.85, easing: easing("in-out") },
    );
  }
  void travel.finished
    .catch(() => undefined)
    .then(() => {
      if (flight?.plate === plate) land();
    });
}
