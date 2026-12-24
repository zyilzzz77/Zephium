import { IS_WINDOWS } from "$shared/platform";

/**
 * Eases mouse-wheel notches over one scroller of the interface, on the same
 * curve page views use (`smooth_scroll.js` in the engine). It is put on chosen
 * scrollers, never on the window: Work's canvas and the Space swipe read the
 * wheel themselves. Trackpads and anything uncertain stay native.
 */

export type SmoothScrollSettings = {
  enabled: boolean;
  reduceMotion: boolean;
  /** 0 to 100. */
  intensity: number;
};

const WHEEL_SPEED = 0.55;
const NOTCH = 120;
const GESTURE_MS = 200;
const MAX_FRAME_MS = 33;
const STOP_PX = 0.4;
/** Halfway at the same moment as easing with the setting's time constant; at the
 *  default this is Zen's spring, a constant of 600. */
const SPRING = 2.4;
const DEFAULT_INTENSITY = 85;

let settings: SmoothScrollSettings = {
  enabled: true,
  reduceMotion: false,
  intensity: DEFAULT_INTENSITY,
};
const running = new Set<() => void>();
const systemReduces = window.matchMedia("(prefers-reduced-motion: reduce)");

/** The easing time constant, in milliseconds, of an intensity. */
export function easeMs(intensity: number): number {
  const known = intensity >= 0 && intensity <= 100 ? intensity : DEFAULT_INTENSITY;
  return 30 + 80 * (known / 100);
}

type Spring = { at: number; speed: number };

/**
 * Moves `spring` on towards `target` by `elapsed` milliseconds, in place: a
 * critically damped spring, exact at any frame rate. It sets off gently, keeps
 * the speed a new notch finds it at, and never passes the target.
 */
export function advanceScroll(spring: Spring, target: number, elapsed: number, ease: number) {
  const omega = SPRING / ease;
  const decay = Math.exp(-omega * elapsed);
  const away = spring.at - target;
  const most = omega * Math.abs(away);
  const pull = Math.min(most, Math.max(-most, spring.speed)) + omega * away;
  spring.at = target + (away + pull * elapsed) * decay;
  spring.speed = (pull - omega * (away + pull * elapsed)) * decay;
}

/** The settings every smooth scroller of this window follows from now on. */
export function configureSmoothScroll(next: SmoothScrollSettings) {
  settings = next;
  if (!eases()) for (const stop of running) stop();
}

const eases = () => settings.enabled && !settings.reduceMotion && !systemReduces.matches;

const limit = (element: Element) => Math.max(0, element.scrollHeight - element.clientHeight);

/** The scrollers from `start` out to `host`, innermost first, ending where
 *  scrolling is asked not to pass. */
function scrollers(start: Element | null, host: HTMLElement): Element[] {
  const chain: Element[] = [];
  for (let element = start; element; element = element.parentElement) {
    const { overflowY, overscrollBehaviorY } = getComputedStyle(element);
    const scrolls = overflowY === "auto" || overflowY === "scroll";
    if (scrolls && limit(element) > 1) chain.push(element);
    if (element === host) break;
    if ((scrolls || overflowY === "hidden") && overscrollBehaviorY !== "auto") break;
  }
  return chain;
}

/** Whether a legacy wheel delta is whole detents of a mouse wheel: each is 120
 *  divided by the display scale, rounded; some versions leave it unscaled. */
export function wholeNotches(legacy: number, scale: number): boolean {
  const size = Math.abs(legacy);
  if (size === 0) return false;
  if (size % NOTCH === 0) return true;
  const unit = NOTCH / scale;
  const count = Math.round(size / unit);
  return count >= 1 && Math.abs(size - count * unit) <= 1;
}

/** Svelte action: `use:smoothScroll` on the element that scrolls. */
export function smoothScroll(host: HTMLElement) {
  if (!IS_WINDOWS) return {};
  const moves = new Map<Element, Spring & { target: number; last: number }>();
  let frame = 0;
  let lastTime = 0;
  let frameMs = 1000 / 60;
  let lastWheel = -Infinity;
  let gestureNative = false;

  function stop() {
    moves.clear();
    cancelAnimationFrame(frame);
    frame = 0;
    running.delete(stop);
  }

  function tick(time: number) {
    frame = 0;
    if (!eases()) return stop();
    if (lastTime && time > lastTime) frameMs = Math.min(MAX_FRAME_MS, time - lastTime);
    lastTime = time;
    for (const [element, move] of moves) {
      // The scrollbar, the keyboard or the app moved it: hand control back.
      if (!element.isConnected || Math.abs(element.scrollTop - move.last) > 2) {
        moves.delete(element);
        continue;
      }
      move.target = Math.min(limit(element), Math.max(0, move.target));
      advanceScroll(move, move.target, frameMs, easeMs(settings.intensity));
      const done = Math.abs(move.target - move.at) <= STOP_PX;
      if (done) move.at = move.target;
      element.scrollTo({ top: move.at, behavior: "instant" });
      move.last = element.scrollTop;
      if (done || Math.abs(move.last - move.at) > 2) moves.delete(element);
    }
    if (moves.size) frame = requestAnimationFrame(tick);
    else running.delete(stop);
  }

  function isNotch(event: WheelEvent) {
    const continued = event.timeStamp - lastWheel < GESTURE_MS;
    lastWheel = event.timeStamp;
    const legacy = (event as WheelEvent & { wheelDeltaY?: number }).wheelDeltaY ?? 0;
    const whole = event.deltaX === 0 && wholeNotches(legacy, window.devicePixelRatio);
    gestureNative = !whole || (continued && gestureNative);
    return !gestureNative;
  }

  function onwheel(event: WheelEvent) {
    const notch = isNotch(event);
    if (!eases() || event.defaultPrevented) return;
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    if (!notch) return stop();
    let remaining = event.deltaY * WHEEL_SPEED;
    if (event.deltaMode === WheelEvent.DOM_DELTA_LINE) remaining *= 16;
    else if (event.deltaMode === WheelEvent.DOM_DELTA_PAGE) remaining *= host.clientHeight * 0.85;
    const start = event.target instanceof Element ? event.target : host;
    let consumed = false;
    for (const element of scrollers(start, host)) {
      if (Math.abs(remaining) <= 0.01) break;
      const move = moves.get(element);
      const from = move ? move.target : element.scrollTop;
      const room = remaining > 0 ? limit(element) - from : from;
      if (room <= 0.5) continue;
      const step = Math.sign(remaining) * Math.min(Math.abs(remaining), room);
      if (move) move.target = from + step;
      else moves.set(element, { target: from + step, at: from, last: from, speed: 0 });
      remaining -= step;
      consumed = true;
    }
    if (!consumed) return;
    event.preventDefault();
    if (frame) return;
    lastTime = 0;
    running.add(stop);
    frame = requestAnimationFrame(tick);
  }

  host.addEventListener("wheel", onwheel, { passive: false });
  host.addEventListener("pointerdown", stop, { capture: true, passive: true });
  host.addEventListener("keydown", stop, { capture: true, passive: true });
  return {
    destroy() {
      stop();
      host.removeEventListener("wheel", onwheel);
      host.removeEventListener("pointerdown", stop, { capture: true });
      host.removeEventListener("keydown", stop, { capture: true });
    },
  };
}
