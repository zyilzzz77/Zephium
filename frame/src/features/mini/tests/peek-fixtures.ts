import { vi } from "vitest";
import type { PeekView, TabView } from "$shared/ipc/bindings";

const revision = (n: number) => n.toString(16).padStart(32, "0");
export const tab = (n: number, more: Partial<TabView> = {}) =>
  ({
    id: "page",
    title: "A page",
    url: "https://news.example/story",
    projection_revision: revision(n),
    can_go_back: false,
    can_go_forward: false,
    loading: false,
    ...more,
  }) as TabView;
export const view = (n: number, more: Partial<TabView> = {}): PeekView => ({
  mini: { window: 7, tab: tab(n, more), spaces: [], space: null, pinned: false },
  expanded: false,
  layout: {
    area: { x: 100, y: 10, width: 800, height: 600 },
    card: { x: 172, y: 58, width: 656, height: 504 },
    page: { x: 178, y: 102, width: 644, height: 454 },
    floating: { x: 172, y: 58, width: 656, height: 504 },
  },
});
/** The whole pages' area, as it is cut. */
export const AREA = [{ x: 100, y: 10, width: 800, height: 600, radius: 0 }];

export const send = (name: string, detail: unknown) =>
  window.dispatchEvent(new CustomEvent(name, { detail }));

export const bar = () => document.querySelector(".bar") as HTMLElement;
export const phase = () => document.querySelector<HTMLElement>(".peek")?.dataset.phase;
/** Waits for a phase, or for the preview to be gone. Told by the document and
 *  not asked by a timer, which on a busy machine misses one of a frame. */
export const reached = (wanted: string | undefined) =>
  new Promise<void>((done, fail) => {
    if (phase() === wanted) return done();
    const watch = new MutationObserver(() => {
      if (phase() === wanted) end(done);
    });
    const late = setTimeout(
      () => end(() => fail(new Error(`${wanted} was not reached, but ${phase()}`))),
      3000,
    );
    const end = (then: () => void) => {
      watch.disconnect();
      clearTimeout(late);
      then();
    };
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["data-phase"],
    });
  });
export const opened = () => reached("open");

export function press(on: Element, type: string, [clientX, clientY]: [number, number]) {
  Element.prototype.setPointerCapture = vi.fn();
  on.dispatchEvent(
    new PointerEvent(type, {
      bubbles: true,
      button: 0,
      buttons: type === "pointerup" ? 0 : 1,
      pointerId: 1,
      clientX,
      clientY,
    }),
  );
}

/** A drag as the pointer makes it, in steps from one point to another. */
export async function drag(on: Element, from: [number, number], to: [number, number]) {
  press(on, "pointerdown", from);
  press(on, "pointermove", [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2]);
  press(on, "pointermove", to);
  await new Promise(requestAnimationFrame);
  const held = document.querySelector(".bar")?.getBoundingClientRect();
  press(on, "pointerup", to);
  return { held };
}
