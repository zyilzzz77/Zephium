import { afterEach, expect, inject, test } from "vitest";
import { userEvent } from "vitest/browser";

declare module "vitest" {
  export interface ProvidedContext {
    scrollRestoreRuntime: string;
    discardSafetyRuntime: string;
  }
}

type Page = Window & typeof globalThis;
type Safety = { top: (allowBootstrap: boolean) => number | string };

/** A page of its own, `height` pixels tall, as a reloaded tab is. */
async function open(height: number): Promise<Page> {
  const frame = document.createElement("iframe");
  frame.style.cssText = "width:400px;height:300px";
  frame.srcdoc = `<!doctype html><style>body{margin:0}</style><div id="page" style="height:${height}px"></div>`;
  const loaded = new Promise((done) => frame.addEventListener("load", done, { once: true }));
  document.body.append(frame);
  await loaded;
  return frame.contentWindow as Page;
}

function restore(target: Page, left: number, top: number) {
  target.eval(
    inject("scrollRestoreRuntime")
      .replace("/*__ZEPHIUM_SCROLL_X__*/ null", String(left))
      .replace("/*__ZEPHIUM_SCROLL_Y__*/ null", String(top)),
  );
}

const grow = (target: Page, height: number) => {
  target.document.getElementById("page")!.style.height = `${height}px`;
};
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const at = (target: Page) => target.document.scrollingElement!.scrollTop;

afterEach(() => {
  for (const frame of document.querySelectorAll("iframe")) frame.remove();
});

test("a page tall enough returns to its position at once", async () => {
  const target = await open(5000);
  restore(target, 0, 1200);
  expect(at(target)).toBe(1200);
});

test("a page that grows late is waited for", async () => {
  const target = await open(400);
  restore(target, 0, 1200);
  await wait(250);
  expect(at(target)).toBe(0);
  grow(target, 5000);
  await expect.poll(() => at(target)).toBe(1200);
});

test("scrolling meanwhile ends it for good", async () => {
  const target = await open(700);
  restore(target, 0, 1200);
  target.scrollTo(0, 60);
  await wait(250);
  grow(target, 5000);
  target.scrollTo(0, 0);
  await wait(400);
  expect(at(target)).toBe(0);
});

test("a key pressed meanwhile ends it for good", async () => {
  const target = await open(400);
  restore(target, 0, 1200);
  target.focus();
  await userEvent.keyboard("a");
  grow(target, 5000);
  await wait(400);
  expect(at(target)).toBe(0);
});

test("a page already scrolled is left alone", async () => {
  const target = await open(5000);
  target.scrollTo(0, 300);
  restore(target, 0, 1200);
  await wait(200);
  expect(at(target)).toBe(300);
});

test("a page that stays short gets as close as it can, once", async () => {
  const target = await open(800);
  restore(target, 0, 1200);
  await expect.poll(() => at(target), { timeout: 5000 }).toBe(500);
  grow(target, 5000);
  target.scrollTo(0, 0);
  await wait(400);
  expect(at(target)).toBe(0);
});

/** The production monitor in a page whose history and clock the test sets. */
async function monitored(entries: number, height = 5000) {
  const target = await open(height);
  let clock = 0;
  Object.defineProperty(target.History.prototype, "length", { get: () => entries });
  target.Performance.prototype.now = () => clock;
  target.eval(inject("discardSafetyRuntime"));
  clock = 600_000;
  const safety = (target as unknown as Record<string, Safety>)["__zephium_discard_safety_v1__"]!;
  return {
    target,
    ask: (bootstrap = false) => safety.top(bootstrap),
    /** The scroll's own event has passed and its activity has settled. */
    later: async () => {
      await wait(80);
      clock += 600_000;
    },
  };
}

test("a scrolled page reports the exact position beside its verdict", async () => {
  const { target, ask, later } = await monitored(1);
  expect(ask()).toBe(1);
  target.scrollTo(0, 1234);
  await later();
  expect(ask()).toMatch(/^1:0:1234$/);
});

test("Back or Forward refuses at any position", async () => {
  const { target, ask, later } = await monitored(2);
  expect(ask()).toBe(1 | 4096);
  // The one entry a warm view starts with is not the person's.
  expect(ask(true)).toBe(1);
  target.scrollTo(0, 900);
  await later();
  expect(typeof ask()).toBe("number");
});

test("a position that cannot be read refuses", async () => {
  const target = await open(5000);
  Object.defineProperty(target.History.prototype, "length", { get: () => 1 });
  Object.defineProperty(target.Element.prototype, "scrollTop", { get: () => Number.NaN });
  let clock = 0;
  target.Performance.prototype.now = () => clock;
  target.eval(inject("discardSafetyRuntime"));
  clock = 600_000;
  const safety = (target as unknown as Record<string, Safety>)["__zephium_discard_safety_v1__"]!;
  expect(safety.top(false)).toBe(1 | 8192);
});
