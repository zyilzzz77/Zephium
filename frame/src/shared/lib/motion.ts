/**
 * The motion tokens, for motion that CSS cannot express on its own: a layout
 * change measured before and after, an element that has already left the
 * document. Durations and curves are read from tokens.css so a scripted
 * animation and a declared one can never drift apart.
 */
import type { TransitionConfig } from "svelte/transition";

export type Duration =
  | "instant"
  | "fast"
  | "base"
  | "slow"
  | "page"
  | "sidebar-open"
  | "sidebar-close"
  | "sidebar-reduced";
export type Easing =
  "out" | "smooth" | "in-out" | "exit" | "emphasized" | "spring" | "snap" | "sidebar";

const durations = new Map<Duration, number>();
const easings = new Map<Easing, string>();
const curves = new Map<Easing, (t: number) => number>();

function token(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

/** Milliseconds for a named duration. */
export function duration(name: Duration): number {
  let value = durations.get(name);
  if (value === undefined) {
    const raw = token(`--motion-${name}`);
    value = raw.endsWith("ms") ? Number.parseFloat(raw) : Number.parseFloat(raw) * 1000;
    if (!Number.isFinite(value)) value = 0;
    durations.set(name, value);
  }
  return value;
}

/** A timing function the Web Animations API accepts, for a named curve. */
export function easing(name: Easing): string {
  let value = easings.get(name);
  if (value === undefined) {
    value = token(`--ease-${name}`).replace(/\s+/gu, " ") || "ease-out";
    easings.set(name, value);
  }
  return value;
}

/** Evaluates a CSS `cubic-bezier(x1, y1, x2, y2)` the way a browser does. */
export function parseCubicBezier(definition: string): (t: number) => number {
  const match = /cubic-bezier\(\s*([^)]+)\)/u.exec(definition);
  if (!match) return (t) => t;
  const body = match[1];
  if (!body) return (t) => t;
  const points = body.split(",").map((part) => Number.parseFloat(part.trim()));
  if (points.length !== 4 || points.some((value) => !Number.isFinite(value))) return (t) => t;
  const [x1 = 0, y1 = 0, x2 = 0, y2 = 0] = points;
  const component = (s: number, a: number, b: number) => {
    const inverse = 1 - s;
    return 3 * inverse * inverse * s * a + 3 * inverse * s * s * b + s * s * s;
  };
  const slope = (s: number, a: number, b: number) => {
    const inverse = 1 - s;
    return 3 * inverse * inverse * a + 6 * inverse * s * (b - a) + 3 * s * s * (1 - b);
  };
  return (t: number) => {
    if (!Number.isFinite(t) || t <= 0) return 0;
    if (t >= 1) return 1;
    let s = t;
    for (let i = 0; i < 8; i++) {
      const error = component(s, x1, x2) - t;
      if (Math.abs(error) < 1e-6) return component(s, y1, y2);
      const derivative = slope(s, x1, x2);
      if (Math.abs(derivative) < 1e-6) break;
      s -= error / derivative;
    }
    let low = 0;
    let high = 1;
    s = t;
    for (let i = 0; i < 32; i++) {
      const x = component(s, x1, x2);
      if (Math.abs(x - t) < 1e-6) break;
      if (x < t) low = s;
      else high = s;
      s = (low + high) / 2;
    }
    return component(s, y1, y2);
  };
}

/** A named cubic-bezier curve as a function, for a Svelte transition. */
export function curve(name: Easing): (t: number) => number {
  let value = curves.get(name);
  if (!value) curves.set(name, (value = parseCubicBezier(easing(name))));
  return value;
}

/** The operating system's preference or the in-app one, whichever asks for less. */
export function reducedMotion(): boolean {
  return (
    window.matchMedia("(prefers-reduced-motion: reduce)").matches ||
    document.documentElement.dataset.reduceMotion === "true"
  );
}

/**
 * What leaves the document fades and drops a little: `out:leave`. It goes at
 * once where motion is unwanted, and in a hidden window, which may draw no
 * frame to finish on.
 *
 * Not for the outside of a panel over a native page. The window is cut to that
 * panel and does not blend with the page, so it would fade to the chrome's own
 * ground: such a panel goes at once.
 */
export function leave(_node: Element, { y = 4 }: { y?: number } = {}): TransitionConfig {
  if (reducedMotion() || document.hidden) return { duration: 0 };
  return {
    duration: duration("fast"),
    easing: curve("exit"),
    css: (t, u) => `opacity: ${t}; translate: 0 ${u * y}px`,
  };
}
