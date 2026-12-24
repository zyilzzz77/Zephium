import { commands } from "$shared/ipc/bindings";

/**
 * Keeps the chrome WebView above native page views wherever a DOM popover
 * (Space picker, profile menu, utility tray, tab menu) is open. Cuts are
 * reported under one key so they merge with — never replace — the download
 * indicator's own keyed cut.
 */
const KEY = "popovers";
let refreshShared = () => {};

/** Re-measures the shared popover cuts after a panel moves without resizing. */
export function refreshAirspaceCuts() {
  refreshShared();
}
/**
 * Only open panels: one that closes loses its cut at once and is gone from over
 * the page, though its last 70 ms still play over the chrome. Kept until they
 * end, the cut would show the panel fading to a flat box, never to the page.
 */
const SELECTOR = [
  '.ui-disclosure-panel[data-open="true"]:not([data-airspace-key])',
  '.space-panel[data-open="true"]:not([data-airspace-key])',
  '.ui-popover[data-open="true"]:not([data-airspace-key])',
  '.capture[data-open="true"]:not([data-airspace-key])',
].join(", ");

type Cut = { x: number; y: number; width: number; height: number; radius: number };

/**
 * Where an element comes to rest. Its own `scale` and `translate`, while one of
 * them is under way, are taken back out, so a panel is cut at its final size
 * from the first frame and not clipped as it grows. Those two rest at none; a
 * `transform` is part of where the element sits and is left as it is.
 */
function restingRect(element: Element) {
  const rect = element.getBoundingClientRect();
  let { left, top, width, height } = rect;
  const moving = element
    .getAnimations()
    .some(({ playState }) => playState === "running" || playState === "paused");
  if (moving) {
    const style = getComputedStyle(element);
    const pair = (value: string, rest: number, both: boolean): [number, number] => {
      const [x = rest, y = both ? x : rest] = value
        .split(" ")
        .map((part) => Number.parseFloat(part))
        .map((part) => (Number.isFinite(part) ? part : rest));
      return [x, y];
    };
    const [scaleX, scaleY] = pair(style.scale, 1, true);
    const [moveX, moveY] = pair(style.translate, 0, false);
    const [originX, originY] = pair(style.transformOrigin, 0, false);
    if (scaleX > 0 && scaleY > 0) {
      left -= moveX + originX * (1 - scaleX);
      top -= moveY + originY * (1 - scaleY);
      width /= scaleX;
      height /= scaleY;
    }
  }
  return { left, top, right: left + width, bottom: top + height, width, height };
}

/** Clamps an element's rect to the window, as a native airspace cut wants. */
function cutOf(element: Element, radius: number): Cut | null {
  const rect = restingRect(element);
  if (rect.width < 1 || rect.height < 1) return null;
  const left = Math.max(0, rect.left);
  const top = Math.max(0, rect.top);
  const right = Math.min(window.innerWidth, rect.right);
  const bottom = Math.min(window.innerHeight, rect.bottom);
  if (right - left < 1 || bottom - top < 1) return null;
  return { x: left, y: top, width: right - left, height: bottom - top, radius };
}

/**
 * What popovers want cut, the newest last, and what was last sent for each
 * key. Two can share a key for a moment, a toast leaving as the next arrives: the
 * newest has the cut, and the one that goes takes only its own away.
 */
let claims: readonly { key: string; cuts: Cut[] }[] = [];
const sent: Record<string, string> = {};

function publish(key: string) {
  const cuts = claims.findLast((claim) => claim.key === key)?.cuts ?? [];
  const encoded = JSON.stringify(cuts);
  if (encoded === (sent[key] ?? "[]")) return;
  sent[key] = encoded;
  void commands.airspaceCuts(key, cuts).catch(() => {});
}

/** Ends of motion after which an element may sit elsewhere. */
const SETTLED = [
  "animationend",
  "animationcancel",
  "transitionend",
  "transitioncancel",
  "introend",
] as const;

/**
 * Svelte action reporting one popover under its own airspace key, so chrome
 * popovers (bookmarks save, favorites menu, folder list) stack above native
 * page views without touching the shared `popovers`, `download`, `space-menu`
 * or `account-menu` cuts. Usage: `use:airspaceCut={{ key, active }}`.
 */
export function airspaceCut(
  node: HTMLElement,
  params: { key: string; active: boolean; radius?: number },
) {
  let current = params;
  let frame = 0;
  let disposed = false;
  const claim = { key: params.key, cuts: [] as Cut[] };
  const clear = (key: string) => {
    claims = claims.filter((other) => other !== claim);
    publish(key);
  };
  const send = (key: string, cut: Cut | null) => {
    if (!cut) return clear(key);
    claim.key = key;
    claim.cuts = [cut];
    if (!claims.includes(claim)) claims = [...claims, claim];
    publish(key);
  };
  const measure = () => {
    frame = 0;
    if (disposed) return;
    if (!current.active || !node.isConnected) {
      clear(current.key);
      return;
    }
    send(current.key, cutOf(node, current.radius ?? 14));
  };
  const schedule = () => {
    if (!frame && !disposed) frame = requestAnimationFrame(measure);
  };
  const resize = new ResizeObserver(schedule);
  resize.observe(node);
  const mutation = new MutationObserver(schedule);
  mutation.observe(node, { subtree: true, childList: true, characterData: true, attributes: true });
  window.addEventListener("resize", schedule);
  for (const type of SETTLED) node.addEventListener(type, schedule);
  if (current.active) schedule();
  return {
    update(next: { key: string; active: boolean; radius?: number }) {
      if (next.key !== current.key) clear(current.key);
      current = next;
      if (current.active) schedule();
      else {
        if (frame) cancelAnimationFrame(frame);
        frame = 0;
        clear(current.key);
      }
    },
    destroy() {
      disposed = true;
      resize.disconnect();
      mutation.disconnect();
      window.removeEventListener("resize", schedule);
      for (const type of SETTLED) node.removeEventListener(type, schedule);
      if (frame) cancelAnimationFrame(frame);
      clear(current.key);
    },
  };
}

export function installAirspaceCuts(): () => void {
  let frame = 0;
  let disposed = false;
  // An empty cut is the native default; skipping the matching call keeps
  // mount and idle quiet until a popover actually opens.
  let last = "[]";
  const send = (rects: Cut[]) => {
    const key = JSON.stringify(rects);
    if (key === last) return;
    last = key;
    void commands.airspaceCuts(KEY, rects).catch(() => {});
  };
  let watched: Element[] = [];
  function watch() {
    const open = [...document.querySelectorAll(SELECTOR)];
    for (const element of open) {
      if (watched.includes(element)) continue;
      watched.push(element);
      resize.observe(element);
    }
    for (const element of watched) {
      if (element.isConnected && element.matches(SELECTOR)) continue;
      resize.unobserve(element);
    }
    watched = watched.filter((element) => element.isConnected && element.matches(SELECTOR));
  }
  function measure() {
    frame = 0;
    if (disposed) return;
    watch();
    const rects: Cut[] = [];
    for (const element of document.querySelectorAll<HTMLElement>(SELECTOR)) {
      const cut = cutOf(element, 18);
      if (!cut) continue;
      rects.push(cut);
      if (rects.length >= 8) break;
    }
    send(rects);
  }
  function schedule() {
    if (!frame && !disposed) frame = requestAnimationFrame(measure);
  }
  refreshShared = schedule;
  const observer = new MutationObserver(schedule);
  observer.observe(document.body, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["data-open", "class", "hidden"],
    characterData: true,
  });
  const resize = new ResizeObserver(schedule);
  resize.observe(document.documentElement);
  window.addEventListener("resize", schedule);
  // Panels open with a scale/translate transition; its end is the final rect.
  document.addEventListener("transitionend", schedule, true);
  schedule();
  return () => {
    disposed = true;
    if (refreshShared === schedule) refreshShared = () => {};
    observer.disconnect();
    resize.disconnect();
    watched = [];
    window.removeEventListener("resize", schedule);
    document.removeEventListener("transitionend", schedule, true);
    if (frame) cancelAnimationFrame(frame);
    if (last !== "[]") {
      last = "[]";
      void commands.airspaceCuts(KEY, []).catch(() => {});
    }
  };
}
