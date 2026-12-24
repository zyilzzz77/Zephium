import "$styles/global.css";
import "$styles/browser.css";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { ClipboardItem } from "$shared/ipc/bindings";
import { fromApp, fromSite, history, unknown } from "$shared/testing/clipboard";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  listeners: new Set<Listener>(),
  list: vi.fn(),
  pin: vi.fn(),
  remove: vi.fn(),
}));

vi.mock("$shared/platform", async (original) => ({
  ...(await original<typeof import("$shared/platform")>()),
  IS_WINDOWS: true,
  IS_MAC: false,
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    airspaceCuts: () => Promise.resolve(true),
    settingGet: async (key: string) => (key === "clipboard.enabled" ? "true" : null),
    clipboardList: native.list,
    clipboardPin: native.pin,
    clipboardDelete: native.remove,
    clipboardPanel: () => Promise.resolve(true),
  });
});
vi.mock("$shared/ipc/native-events", async (original) => {
  const real = await original<typeof import("$shared/ipc/native-events")>();
  return {
    ...real,
    events: {
      ...real.events,
      clipboardChanged: {
        listen: (listener: Listener) => {
          native.listeners.add(listener);
          return Promise.resolve(() => native.listeners.delete(listener));
        },
      },
    },
  };
});

import { preferences } from "$domain/preferences";
import ClipboardList from "../components/ClipboardList.svelte";
import ClipboardPanel from "../components/ClipboardPanel.svelte";
import * as panel from "../lib/panel.svelte";

const copies = (count: number): ClipboardItem[] =>
  Array.from({ length: count }, (_, at) => ({ ...unknown, id: `copy-${at}` }));
const store = history([]);
function keep(items: ClipboardItem[]) {
  store.set(items);
  for (const listener of native.listeners) listener({ payload: {} });
}

beforeEach(async () => {
  store.set([fromSite, fromApp, ...copies(10)]);
  native.list.mockImplementation(store.list);
  native.pin.mockImplementation(async (id: string, pinned: boolean) => {
    keep(store.items().map((item) => (item.id === id ? { ...item, pinned } : item)));
    return true;
  });
  native.remove.mockImplementation(async (id: string) => {
    keep(store.items().filter((item) => item.id !== id));
    return true;
  });
  await page.viewport(1000, 900);
  await preferences.init();
});

afterEach(() => {
  panel.dismiss(false);
  preferences.dispose();
  document.documentElement.removeAttribute("style");
  vi.clearAllMocks();
});

const rows = () => [...document.querySelectorAll<HTMLElement>("[data-motion-key]")];
const ids = () => rows().map((row) => row.dataset.motionKey);
const marked = () => document.querySelectorAll("[data-arriving]").length;
const styled = (row: Element) =>
  row.getAnimations().filter((animation) => animation instanceof CSSAnimation);
const arriving = () => rows().filter((row) => styled(row).length > 0);
const press = (id: string, name: string) =>
  page
    .elementLocator(document.querySelector(`[data-motion-key="${id}"]`)!)
    .getByRole("button", { name, exact: true })
    .click();

/** Holds what arrives on its way, however slow the machine. */
const hold = () => document.documentElement.style.setProperty("--motion-base", "60s");

/** Every row CSS sets arriving from now on, with how long it takes. */
function arrivals() {
  const seen: unknown[] = [];
  const read = (event: AnimationEvent) => {
    const row = event.target as HTMLElement;
    if (row.matches("li")) seen.push(styled(row)[0]?.effect?.getTiming().duration);
  };
  document.addEventListener("animationstart", read);
  onTestFinished(() => document.removeEventListener("animationstart", read));
  return seen;
}

/** What CSS sets a row doing at the moment it becomes a fading picture. */
function asItGoes(row: HTMLElement) {
  const seen: number[] = [];
  const observer = new MutationObserver(() => seen.push(styled(row).length));
  observer.observe(row, { attributeFilter: ["inert"] });
  onTestFinished(() => observer.disconnect());
  return seen;
}

test("the first eight entries arrive one after the other, the rest are there", async () => {
  hold();
  await render(ClipboardList);
  await expect.poll(() => rows().length).toBe(12);
  expect(arriving()).toEqual(rows().slice(0, 8));
  const timings = arriving().map((row) => styled(row)[0]!.effect!.getTiming());
  expect(timings.map(({ delay }) => delay)).toEqual([0, 20, 40, 60, 80, 100, 120, 140]);
  expect(new Set(timings.map(({ fill }) => fill))).toEqual(new Set(["backwards"]));
  const [from, to] = (styled(rows()[0]!)[0]!.effect as KeyframeEffect).getKeyframes();
  expect([from!.opacity, from!.translate, to!.opacity, to!.translate]).toEqual([
    "0",
    "0px 4px",
    "1",
    "none",
  ]);
  expect(from!.easing).toBe("cubic-bezier(0.16, 1, 0.3, 1)");
  expect(getComputedStyle(rows()[8]!).opacity).toBe("1");
  // The keyboard need not wait for it.
  await page.getByRole("searchbox").click();
  await userEvent.keyboard("{ArrowDown}{ArrowDown}");
  expect(rows()[1]!.contains(document.activeElement)).toBe(true);
  expect(arriving()).toHaveLength(8);
});

test("it is short, and once it is over nothing makes an entry arrive again", async () => {
  store.set([fromSite, fromApp, ...copies(45)]);
  const seen = arrivals();
  await render(ClipboardList);
  await expect.poll(() => seen.length).toBe(8);
  expect(seen).toEqual(Array.from({ length: 8 }, () => 200));
  await expect.poll(marked).toBe(0);
  seen.length = 0;

  await page.getByRole("button", { name: "Show more" }).click();
  await expect.poll(() => rows().length).toBe(47);
  const search = page.getByRole("searchbox");
  await search.fill("notepad");
  await expect.poll(ids).toEqual(["app"]);
  await search.fill("");
  await expect.poll(() => rows().length).toBe(40);
  await page.getByRole("radio", { name: "Windows", exact: true }).click();
  await expect.poll(ids).toEqual(["app"]);
  await page.getByRole("radio", { name: "All sources", exact: true }).click();
  await expect.poll(() => rows().length).toBe(40);
  await press("app", "Pin");
  await expect.element(page.getByRole("button", { name: "Unpin", exact: true })).toBeVisible();
  await press("app", "Delete");
  await expect.poll(ids).not.toContain("app");
  keep([{ ...unknown, id: "new" }, ...store.items()]);
  await expect.poll(ids).toContain("new");
  keep([fromSite, ...store.items().filter((item) => item.id !== "site")]);
  await expect.poll(() => ids()[0]).toBe("site");
  await new Promise(requestAnimationFrame);
  expect(arriving()).toEqual([]);
  await new Promise(requestAnimationFrame);
  expect(seen).toEqual([]);
  expect(marked()).toBe(0);
});

test("the first copy into an empty history is simply there", async () => {
  hold();
  store.set([]);
  await render(ClipboardList);
  await expect.element(page.getByText("Nothing copied yet", { exact: false })).toBeVisible();
  keep([fromSite]);
  await expect.poll(ids).toEqual(["site"]);
  expect(arriving()).toEqual([]);
});

test("an entry deleted while it arrives fades where it was, and the others go on", async () => {
  hold();
  await render(ClipboardList);
  await expect.poll(() => rows().length).toBe(12);
  const [first, gone, ...below] = rows();
  const before = [first!, ...below].flatMap(styled);
  const going = asItGoes(gone!);
  keep(store.items().filter((item) => item.id !== "app"));
  await expect.poll(() => rows().length).toBe(11);
  expect(gone!.inert).toBe(true);
  // One fade out, and no second arrival.
  expect(going).toEqual([0]);
  expect(styled(gone!)).toEqual([]);
  expect(getComputedStyle(gone!).translate).toBe("none");
  expect(gone!.getAnimations()).toHaveLength(1);
  expect(rows().flatMap(styled)).toEqual(before);
  // The ninth took the eighth's place, not its arrival.
  expect(arriving()).toHaveLength(7);
  for (const animation of before) animation.finish();
  await expect.poll(marked).toBe(0);
});

test("a copy made while they arrive ends it: the entry it moves does not start over", async () => {
  hold();
  await render(ClipboardList);
  await expect.poll(() => arriving().length).toBe(8);
  keep([fromApp, fromSite, ...copies(10)]);
  await expect.poll(() => ids()[0]).toBe("app");
  expect(arriving()).toEqual([]);
  expect(marked()).toBe(0);
});

test("over a page nothing arrives", async () => {
  hold();
  await render(ClipboardPanel);
  panel.show();
  await expect.poll(() => rows().length).toBe(12);
  expect(marked()).toBe(0);
  expect(arriving()).toEqual([]);
});

test("reduced motion shows every entry at once", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  onTestFinished(() => void delete document.documentElement.dataset.reduceMotion);
  hold();
  const seen = arrivals();
  await render(ClipboardList);
  await expect.poll(() => rows().length).toBe(12);
  expect(marked()).toBe(0);
  expect(arriving()).toEqual([]);
  expect(rows().map((row) => getComputedStyle(row).opacity)).toEqual(rows().map(() => "1"));
  await new Promise(requestAnimationFrame);
  await new Promise(requestAnimationFrame);
  expect(seen).toEqual([]);
});
