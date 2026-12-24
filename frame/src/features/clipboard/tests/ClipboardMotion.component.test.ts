import "$styles/global.css";
import "$styles/browser.css";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import type { ClipboardItem } from "$shared/ipc/bindings";
import { fromApp, fromSite, history, picture, unknown } from "$shared/testing/clipboard";

type Listener = (event: { payload: unknown }) => void;
const native = vi.hoisted(() => ({
  listeners: new Set<Listener>(),
  list: vi.fn(),
  cuts: vi.fn(async (_key: string, _cuts: unknown) => true),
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
    airspaceCuts: native.cuts,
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

const store = history([]);
/** The history after a change, in native's order: the last used first. */
function keep(items: ClipboardItem[]) {
  store.set(items);
  for (const listener of native.listeners) listener({ payload: {} });
}

beforeEach(async () => {
  store.set([picture, fromSite, fromApp, unknown]);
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
  vi.clearAllMocks();
});

const box = (element: Element) => element.getBoundingClientRect();
const rowOf = (id: string) => document.querySelector(`[data-motion-key="${id}"]`)!;
const rows = () => [...document.querySelectorAll("[data-motion-key]")];
const ids = () => rows().map((row) => row.getAttribute("data-motion-key"));
const press = (id: string, name: string) =>
  page.elementLocator(rowOf(id)).getByRole("button", { name, exact: true }).click();

/** What a script sets moving from now on; the list's own motion is all of it. */
function moves() {
  const seen: Element[] = [];
  const animate = Element.prototype.animate;
  const spy = vi.spyOn(Element.prototype, "animate").mockImplementation(function (
    this: Element,
    ...args
  ) {
    seen.push(this);
    return animate.apply(this, args);
  });
  onTestFinished(() => spy.mockRestore());
  return seen;
}

test("deleting an entry closes the gap, and pinning one moves nothing", async () => {
  await render(ClipboardList);
  await expect.poll(ids).toEqual(["picture", "site", "app", "unknown"]);
  const [, gone, ...below] = rows();
  const seen = moves();
  await press("site", "Delete");
  await expect.poll(ids).toEqual(["picture", "app", "unknown"]);
  expect(new Set(seen)).toEqual(new Set([gone, ...below]));
  expect(gone!.matches("[inert][aria-hidden='true']")).toBe(true);
  await expect.poll(() => gone!.isConnected).toBe(false);

  seen.length = 0;
  await press("unknown", "Pin");
  await expect
    .element(page.elementLocator(rowOf("unknown")).getByRole("button", { name: "Unpin" }))
    .toBeVisible();
  expect(ids()).toEqual(["picture", "app", "unknown"]);
  expect(seen).toEqual([]);
});

test("unpinning among the pinned ones, or deleting the first, closes the gap too", async () => {
  store.set([picture, fromSite, fromApp, unknown].map((item) => ({ ...item, pinned: true })));
  await render(ClipboardList);
  await page.getByRole("radio", { name: "Pinned", exact: true }).click();
  await expect.poll(() => native.list.mock.lastCall?.[0]).toBe("pinned");
  await expect.poll(ids).toEqual(["picture", "site", "app", "unknown"]);
  const [first, gone, ...below] = rows();
  const seen = moves();
  await press("site", "Unpin");
  await expect.poll(ids).toEqual(["picture", "app", "unknown"]);
  expect(new Set(seen)).toEqual(new Set([gone, ...below]));

  seen.length = 0;
  await press("picture", "Delete");
  await expect.poll(ids).toEqual(["app", "unknown"]);
  expect(new Set(seen)).toEqual(new Set([first, ...below]));
});

test("in a full history a new copy, or one copied again, moves nothing", async () => {
  await render(ClipboardList);
  await expect.poll(ids).toEqual(["picture", "site", "app", "unknown"]);
  const seen = moves();
  // The oldest makes room for it, so there are as many as before.
  keep([{ ...unknown, id: "new" }, picture, fromSite, fromApp]);
  await expect.poll(ids).toEqual(["new", "picture", "site", "app"]);
  keep([fromSite, { ...unknown, id: "new" }, picture, fromApp]);
  await expect.poll(ids).toEqual(["site", "new", "picture", "app"]);
  expect(seen).toEqual([]);
});

test("loading, a search, a filter, more entries and a new copy move nothing", async () => {
  const many = Array.from({ length: 45 }, (_, at) => ({ ...unknown, id: `many-${at}` }));
  store.set([picture, fromSite, fromApp, ...many]);
  const seen = moves();
  await render(ClipboardList);
  await expect.poll(() => rows().length).toBe(40);
  await page.getByRole("button", { name: "Show more" }).click();
  await expect.poll(() => rows().length).toBe(48);
  const search = page.getByRole("searchbox", { name: "Search text, websites or apps" });
  await search.fill("notepad");
  await expect.poll(ids).toEqual(["app"]);
  await search.fill("");
  await expect.poll(() => rows().length).toBe(40);
  await page.getByRole("radio", { name: "Windows", exact: true }).click();
  await expect.poll(ids).toEqual(["picture", "app"]);
  await page.getByRole("radio", { name: "All sources", exact: true }).click();
  await expect.poll(() => rows().length).toBe(40);
  // One comes in at the top and one leaves at the page's end.
  keep([{ ...unknown, id: "new" }, ...store.items()]);
  await expect.poll(ids).toContain("new");
  expect(rows()).toHaveLength(40);
  expect(seen).toEqual([]);
});

test("an entry deleted in the quick panel fades inside it, and the panel stands still", async () => {
  await render(ClipboardPanel);
  panel.show();
  await expect.poll(ids).toEqual(["picture", "site", "app", "unknown"]);
  const plate = document.querySelector(".clipboard-panel")!;
  const gone = rowOf("unknown");
  const seen = moves();
  native.cuts.mockClear();
  const tall = box(plate).height;
  await press("unknown", "Delete");
  await expect.poll(ids).toEqual(["picture", "site", "app"]);
  expect(gone.isConnected).toBe(true);
  expect(seen).toEqual([gone]);
  // It holds neither the panel nor what the panel scrolls open.
  const body = plate.querySelector(".body")!;
  expect(body.scrollHeight).toBe(body.clientHeight);
  expect(box(plate).height).toBeLessThan(tall);
  expect(getComputedStyle(gone.parentElement!).overflowY).toBe("clip");
  const { x, y, width, height } = box(plate);
  await expect
    .poll(() => native.cuts.mock.calls.filter(([key]) => key === "clipboard-panel"))
    .toEqual([["clipboard-panel", [{ x, y, width, height, radius: 18 }]]]);
  await expect.poll(() => gone.isConnected).toBe(false);
});

const preview = () => document.querySelector("dialog.preview") as HTMLDialogElement | null;
const running = (element: Element) =>
  element.getAnimations().map((animation) => (animation as CSSAnimation).animationName);

/** Opens the picture from its row and gives the button that did. */
async function openPreview() {
  await expect.poll(ids).toContain("picture");
  const opener = page.elementLocator(rowOf("picture")).getByRole("button", { name: "View larger" });
  await opener.click();
  await expect.poll(() => preview()?.open).toBe(true);
  return opener;
}

test("in Settings the picture grows from its thumbnail, at its size before it loads", async () => {
  await render(ClipboardList);
  await openPreview();
  const dialog = preview()!;
  expect(running(dialog)).toEqual(["settings-dialog-in"]);
  const thumbnail = box(rowOf("picture").querySelector("img")!);
  const [x, y] = getComputedStyle(dialog).transformOrigin.split(" ").map(Number.parseFloat);
  expect(dialog.offsetLeft + x!).toBeCloseTo(thumbnail.x + thumbnail.width / 2, 0);
  expect(dialog.offsetTop + y!).toBeCloseTo(thumbnail.y + thumbnail.height / 2, 0);
  // The dimming comes in with it.
  expect(getComputedStyle(dialog, "::backdrop").animationName).toBe("interface-fade");
  // No picture is served here: this is the room kept for it.
  const image = dialog.querySelector("img")!;
  expect(image.naturalWidth).toBe(0);
  expect(image.offsetWidth).toBe(1000 - 72);
  expect(image.offsetWidth / image.offsetHeight).toBeCloseTo(1920 / 1080, 1);
});

/** Reads a real picture of that size in, as native would serve it. */
async function load(image: HTMLImageElement, width: number, height: number) {
  const canvas = document.createElement("canvas");
  Object.assign(canvas, { width, height });
  image.src = canvas.toDataURL();
  await image.decode();
  expect(image.naturalWidth).toBe(width);
}

test("the room for a picture follows the window's height, and a small one stays small", async () => {
  await page.viewport(1000, 400);
  store.set([{ ...picture, width: 300, height: 900 }]);
  await render(ClipboardList);
  await openPreview();
  const image = preview()!.querySelector("img")!;
  const room = [Math.round((400 - 124) / 3), 400 - 124];
  expect([image.offsetWidth, image.offsetHeight]).toEqual(room);
  await load(image, 300, 900);
  expect([image.offsetWidth, image.offsetHeight]).toEqual(room);
  keep([]);
  await userEvent.keyboard("{Escape}");
  await expect.poll(preview).toBeNull();

  keep([{ ...picture, id: "small", width: 40, height: 30 }]);
  await expect.poll(ids).toEqual(["small"]);
  await page.getByRole("button", { name: "View larger" }).click();
  await expect.poll(() => preview()?.open).toBe(true);
  const small = preview()!.querySelector("img")!;
  await load(small, 40, 30);
  expect([small.offsetWidth, small.offsetHeight]).toEqual([40, 30]);
});

test.each<[string, () => Promise<void> | void]>([
  ["Escape", () => userEvent.keyboard("{Escape}")],
  ["its button", () => page.getByRole("button", { name: "Close" }).click()],
  ["a click outside", () => preview()!.click()],
])("closed by %s in Settings it fades, then gives the focus back", async (_way, dismiss) => {
  await render(ClipboardList);
  const opener = await openPreview();
  const dialog = preview()!;
  let left = 0;
  let openAtEnd = false;
  dialog.addEventListener("outrostart", () => {
    // Held open while it fades, with the dimming on its way out too.
    left += 1;
    expect(dialog.open).toBe(true);
    expect(getComputedStyle(dialog, "::backdrop").animationName).toBe("none");
  });
  dialog.addEventListener("outroend", () => (openAtEnd = dialog.isConnected), { once: true });
  const seen = moves();
  await dismiss();
  await expect.poll(preview).toBeNull();
  expect(left).toBe(1);
  expect(openAtEnd).toBe(true);
  expect(seen).toContain(dialog);
  await expect.element(opener).toHaveFocus();
});

test("a second Escape during the fade does no harm, and it can open again", async () => {
  await render(ClipboardList);
  const opener = await openPreview();
  const dialog = preview()!;
  const again = new Promise<void>((resolve) => {
    dialog.addEventListener(
      "outrostart",
      () => {
        // As the platform does with a second Escape: closed without asking.
        dialog.close();
        (opener.element() as HTMLElement).click();
        resolve();
      },
      { once: true },
    );
  });
  await userEvent.keyboard("{Escape}");
  await again;
  await expect.poll(() => preview()?.open).toBe(true);
  expect(preview()!.inert).toBe(false);
  await expect.element(page.getByRole("button", { name: "Close" })).toBeVisible();

  await userEvent.keyboard("{Escape}{Escape}{Escape}");
  await expect.poll(preview).toBeNull();
  await expect.element(opener).toHaveFocus();
  await openPreview();
});

test("reduced motion closes the preview at once and still gives the focus back", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  onTestFinished(() => void delete document.documentElement.dataset.reduceMotion);
  await render(ClipboardList);
  const opener = await openPreview();
  const seen = moves();
  await userEvent.keyboard("{Escape}");
  await expect.poll(preview).toBeNull();
  expect(seen).toEqual([]);
  await expect.element(opener).toHaveFocus();
});

test("over a page the preview is there and gone at once, inside its cut", async () => {
  await render(ClipboardPanel);
  panel.show();
  const opener = await openPreview();
  const dialog = preview()!;
  const style = getComputedStyle(dialog);
  expect(dialog.getAnimations({ subtree: true })).toEqual([]);
  expect([style.animationName, style.opacity, style.scale, style.translate]).toEqual([
    "none",
    "1",
    "none",
    "none",
  ]);
  const backdrop = getComputedStyle(dialog, "::backdrop");
  expect([backdrop.backgroundColor, backdrop.animationName]).toEqual(["rgba(0, 0, 0, 0)", "none"]);
  const { x, y, width, height } = box(dialog);
  const cuts = () => native.cuts.mock.calls.filter(([key]) => key === "clipboard-preview");
  await expect.poll(cuts).toEqual([["clipboard-preview", [{ x, y, width, height, radius: 18 }]]]);

  const seen = moves();
  await userEvent.keyboard("{Escape}");
  await expect.poll(preview).toBeNull();
  expect(seen).toEqual([]);
  expect(cuts().at(-1)).toEqual(["clipboard-preview", []]);
  await expect.element(opener).toHaveFocus();
  expect(document.querySelector(".clipboard-panel")).not.toBeNull();
});
