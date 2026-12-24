import { afterEach, expect, inject, test, vi } from "vitest";
import { cdp } from "vitest/browser";

vi.mock("$shared/platform", async (original) => ({
  ...(await original<typeof import("$shared/platform")>()),
  IS_WINDOWS: true,
}));
import {
  advanceScroll,
  configureSmoothScroll,
  easeMs,
  smoothScroll,
  wholeNotches,
} from "$shared/lib/smooth-scroll";

declare module "vitest" {
  export interface ProvidedContext {
    smoothScrollRuntime: string;
  }
}

type Settings = { enabled: boolean; reduceMotion: boolean; intensity: number };
type Page = Window & typeof globalThis;
type Script = Page & {
  __zephium_smooth_scroll_v1__: { configure: (next: Settings) => void };
};
const ON: Settings = { enabled: true, reduceMotion: false, intensity: 85 };
const PLAIN = `<div id="page" style="height:5000px"></div>`;

/** A page of its own with the engine's script, as a tab has it. */
async function open(body: string, settings: Settings | null = ON): Promise<Script> {
  const frame = document.createElement("iframe");
  frame.style.cssText = "position:fixed;left:0;top:0;width:400px;height:300px;border:0";
  frame.srcdoc = `<!doctype html><style>body{margin:0}</style>${body}`;
  const loaded = new Promise((done) => frame.addEventListener("load", done, { once: true }));
  document.body.append(frame);
  await loaded;
  const page = frame.contentWindow as Script;
  page.eval(
    inject("smoothScrollRuntime").replace(
      "/*__ZEPHIUM_SMOOTH_SCROLL__*/ null",
      JSON.stringify(settings),
    ),
  );
  return page;
}

/** One wheel event; true when the script took it instead of the browser. */
function wheel(page: Page, target: Element, init: WheelEventInit & { wheelDeltaY?: number } = {}) {
  const event = new page.WheelEvent("wheel", {
    deltaY: 100,
    wheelDeltaY: -120,
    bubbles: true,
    cancelable: true,
    composed: true,
    ...init,
  } as WheelEventInit);
  target.dispatchEvent(event);
  return event.defaultPrevented;
}
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const at = (page: Page) => page.document.scrollingElement!.scrollTop;
const find = (page: Page, id: string) => page.document.getElementById(id)!;

afterEach(() => {
  for (const node of document.querySelectorAll("iframe, [data-fixture]")) node.remove();
  configureSmoothScroll(ON);
});

test("85% is a 98 ms time constant, and the interface shares the page's curve", () => {
  expect(easeMs(85)).toBeCloseTo(98);
  expect(easeMs(0)).toBe(30);
  expect(easeMs(100)).toBe(110);
  expect(easeMs(Number.NaN)).toBeCloseTo(98);
  const script = inject("smoothScrollRuntime");
  expect(script).toContain("easeMs = 30 + 80 * (intensity / 100)");
  expect(script).toContain("var WHEEL_SPEED = 0.55;");
});

/** How far each frame moves, for notches of 55 px landing at `notches` ms. */
function speeds(notches: number[], frame: number, ease = easeMs(85)): number[] {
  const spring = { at: 0, speed: 0 };
  const moved: number[] = [];
  for (let time = 0; time < 1500; time += frame) {
    const target = 55 * notches.filter((notch) => notch <= time).length;
    const from = spring.at;
    advanceScroll(spring, target, frame, ease);
    expect(spring.at).toBeLessThanOrEqual(target);
    moved.push(spring.at - from);
  }
  expect(spring.at).toBeCloseTo(55 * notches.length, 1);
  return moved;
}

test("a notch sets off gently and the next one keeps the speed it finds", () => {
  expect(inject("smoothScrollRuntime")).toContain("var SPRING = 2.4;");
  const alone = speeds([0], 7);
  const peak = Math.max(...alone);
  expect(alone[0]).toBeLessThan(peak / 3);
  // Three notches in a row never jolt: easing alone leapt by a whole peak.
  const turning = speeds([0, 60, 120], 7);
  const jolts = turning.slice(1).map((moved, index) => Math.abs(moved - turning[index]!));
  expect(Math.max(...jolts)).toBeLessThan(peak / 2);
  expect(Math.min(...turning.slice(2, 20))).toBeGreaterThan(peak / 2);
});

test("the spring lands at the same place at any frame rate, and turns back cleanly", () => {
  const after = (frame: number) => {
    const spring = { at: 0, speed: 0 };
    for (let left = 84; left > 0; left -= frame) advanceScroll(spring, 55, frame, 98);
    return spring.at;
  };
  expect(after(7)).toBeCloseTo(after(21), 6);
  expect(after(7)).toBeCloseTo(after(42), 6);
  const spring = { at: 0, speed: 0 };
  for (let step = 0; step < 6; step += 1) advanceScroll(spring, 55, 7, 98);
  let lowest = spring.at;
  for (let step = 0; step < 200; step += 1) {
    advanceScroll(spring, 0, 7, 98);
    lowest = Math.min(lowest, spring.at);
  }
  expect(lowest).toBeGreaterThanOrEqual(0);
  expect(spring.at).toBeCloseTo(0, 3);
});

test("a notch eases to 55% of its step without passing it", async () => {
  const page = await open(PLAIN);
  const seen: number[] = [];
  let sampling = true;
  const sample = () => {
    seen.push(at(page));
    if (sampling) page.requestAnimationFrame(sample);
  };
  page.requestAnimationFrame(sample);
  expect(wheel(page, find(page, "page"))).toBe(true);
  await expect.poll(() => at(page)).toBe(55);
  sampling = false;
  expect(Math.max(...seen)).toBeLessThanOrEqual(55);
  expect(seen).toEqual([...seen].sort((a, b) => a - b));
  expect(new Set(seen).size).toBeGreaterThan(4);
});

test("a real mouse wheel is recognised as notches", async () => {
  const page = await open(PLAIN);
  const events: { trusted: boolean; taken: boolean }[] = [];
  page.addEventListener("wheel", (event) =>
    setTimeout(() => events.push({ trusted: event.isTrusted, taken: event.defaultPrevented })),
  );
  const session = cdp() as unknown as {
    send(method: string, params: Record<string, unknown>): Promise<unknown>;
  };
  const host = window.frameElement?.getBoundingClientRect();
  await session.send("Input.dispatchMouseEvent", {
    type: "mouseWheel",
    x: (host?.left ?? 0) + 100,
    y: (host?.top ?? 0) + 100,
    deltaX: 0,
    deltaY: 120,
  });
  await expect.poll(() => events.length).toBeGreaterThan(0);
  expect(events[0]).toEqual({ trusted: true, taken: true });
});

test("a notch is known at every display scale and zoom, a trackpad step is not", () => {
  for (const scale of [1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3]) {
    for (const notches of [1, 2, 3]) {
      expect(wholeNotches(-Math.round((120 * notches) / scale), scale)).toBe(true);
      expect(wholeNotches(120 * notches, scale)).toBe(true);
    }
    for (const step of [0, 3, -7, 17]) expect(wholeNotches(step, scale)).toBe(false);
  }
  expect(wholeNotches(-88, 1)).toBe(false);
});

test("trackpads keep native scrolling, even on a step that looks like a notch", async () => {
  const page = await open(PLAIN);
  const target = find(page, "page");
  expect(wheel(page, target, { deltaY: 23.5, wheelDeltaY: -28 })).toBe(false);
  expect(wheel(page, target, { deltaY: 100, wheelDeltaY: -120 })).toBe(false);
  await wait(250);
  expect(wheel(page, target, { deltaY: 100, wheelDeltaY: -120 })).toBe(true);
});

test("sideways, zoom and small wheel steps stay native", async () => {
  const page = await open(PLAIN);
  const target = find(page, "page");
  for (const init of [
    { deltaX: 4 },
    { ctrlKey: true },
    { shiftKey: true },
    { deltaY: 25, wheelDeltaY: -30 },
  ]) {
    expect(wheel(page, target, init)).toBe(false);
    await wait(220);
  }
  expect(at(page)).toBe(0);
});

test("Reduce motion wins over smooth scrolling and a switch off is immediate", async () => {
  const page = await open(PLAIN, { ...ON, reduceMotion: true });
  const target = find(page, "page");
  expect(wheel(page, target)).toBe(false);
  page.__zephium_smooth_scroll_v1__.configure(ON);
  expect(wheel(page, target)).toBe(true);
  page.__zephium_smooth_scroll_v1__.configure({ ...ON, enabled: false });
  const stopped = at(page);
  await wait(120);
  expect(at(page)).toBe(stopped);
  expect(wheel(page, target)).toBe(false);
});

test("the system's own reduced motion is honoured", async () => {
  const session = cdp() as unknown as {
    send(method: string, params: Record<string, unknown>): Promise<unknown>;
  };
  const reduce = (value: string) =>
    session.send("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-reduced-motion", value }],
    });
  const page = await open(PLAIN);
  await reduce("reduce");
  try {
    await expect.poll(() => page.matchMedia("(prefers-reduced-motion: reduce)").matches).toBe(true);
    expect(wheel(page, find(page, "page"))).toBe(false);
  } finally {
    await reduce("no-preference");
  }
  await expect.poll(() => page.matchMedia("(prefers-reduced-motion: reduce)").matches).toBe(false);
  expect(wheel(page, find(page, "page"))).toBe(true);
});

test("a change reaches frames of the same site", async () => {
  const page = await open(`${PLAIN}<iframe id="inner"></iframe>`);
  const inner = (find(page, "inner") as HTMLIFrameElement).contentWindow as Script;
  inner.eval(inject("smoothScrollRuntime"));
  const box = inner.document.createElement("div");
  box.style.height = "3000px";
  inner.document.body.append(box);
  expect(wheel(inner, box)).toBe(true);
  page.__zephium_smooth_scroll_v1__.configure({ ...ON, enabled: false });
  expect(wheel(inner, box)).toBe(false);
});

for (const [where, lock] of [
  ["html", "html{overflow:hidden}"],
  ["body", "body{overflow:hidden}"],
  ["html, clipped", "html{overflow:clip}"],
]) {
  test(`a page locked behind a dialog stays still (${where})`, async () => {
    const page = await open(
      `<style>${lock}</style>${PLAIN}<dialog open id="dialog" style="position:fixed;top:0">Hi</dialog>`,
    );
    expect(wheel(page, find(page, "dialog"))).toBe(false);
    await wait(80);
    expect(at(page)).toBe(0);
  });
}

const PANEL = (style: string) =>
  `${PLAIN}<div id="panel" style="position:fixed;top:0;width:200px;height:100px;overflow:auto;${style}"><div id="row" style="height:130px"></div></div>`;

test("what a panel cannot take passes to the page", async () => {
  const page = await open(PANEL(""));
  wheel(page, find(page, "row"));
  await expect.poll(() => at(page)).toBe(25);
  await expect.poll(() => find(page, "panel").scrollTop).toBe(30);
});

for (const behavior of ["contain", "none"]) {
  test(`overscroll-behavior: ${behavior} keeps scrolling inside the panel`, async () => {
    const page = await open(PANEL(`overscroll-behavior-y:${behavior}`));
    const row = find(page, "row");
    wheel(page, row);
    await expect.poll(() => find(page, "panel").scrollTop).toBe(30);
    expect(wheel(page, row)).toBe(false);
    await wait(80);
    expect(at(page)).toBe(0);
  });
}

test("a key, a press or a move of the page's own ends the easing", async () => {
  const page = await open(PLAIN);
  const target = find(page, "page");
  wheel(page, target);
  await wait(50);
  page.dispatchEvent(new page.KeyboardEvent("keydown", { key: "a" }));
  const stopped = at(page);
  expect(stopped).toBeLessThan(55);
  await wait(120);
  expect(at(page)).toBe(stopped);
  // Restoring a discarded page's position is such a move.
  wheel(page, target);
  page.scrollTo(0, 1200);
  await wait(200);
  expect(at(page)).toBe(1200);
});

test("a page that handles the wheel itself is left alone", async () => {
  const page = await open(PLAIN);
  const target = find(page, "page");
  target.addEventListener("wheel", (event) => event.preventDefault());
  wheel(page, target);
  await wait(80);
  expect(at(page)).toBe(0);
});

function scroller() {
  const host = document.createElement("div");
  host.dataset.fixture = "";
  host.style.cssText = "height:100px;overflow:auto;overscroll-behavior:contain";
  const row = document.createElement("div");
  row.style.height = "2000px";
  host.append(row);
  document.body.append(host);
  return { host, row, action: smoothScroll(host) as { destroy: () => void } };
}

test("interface scrollers ease the same way and follow the settings live", async () => {
  const { host, row, action } = scroller();
  expect(wheel(window, row)).toBe(true);
  await expect.poll(() => host.scrollTop).toBe(55);
  configureSmoothScroll({ ...ON, reduceMotion: true });
  expect(wheel(window, row)).toBe(false);
  configureSmoothScroll({ ...ON, enabled: false });
  expect(wheel(window, row)).toBe(false);
  configureSmoothScroll(ON);
  expect(wheel(window, row, { deltaY: 40, wheelDeltaY: -48 })).toBe(false);
  await wait(220);
  expect(wheel(window, row)).toBe(true);
  action.destroy();
  expect(wheel(window, row)).toBe(false);
});
