import { afterEach, beforeAll, expect, test, vi } from "vitest";
import { flushSync } from "svelte";
import { render } from "vitest-browser-svelte";
import "$styles/global.css";
// SpaceBar brings this one to every window that draws these popovers.
import "$shared/ui/Menu/surface.css";
import type { BookmarkCall, BookmarkView } from "$shared/ipc/bindings";
import { bookmarksChrome } from "../lib/chrome.svelte";
import { bookmarksMenu } from "../lib/menu.svelte";
import { bookmarkSave } from "../lib/save.svelte";
import BookmarkSavePopover from "../components/BookmarkSavePopover.svelte";
import BookmarksBar from "../components/BookmarksBar.svelte";
import BookmarksMenuPanel from "../components/BookmarksMenuPanel.svelte";

type Cut = { x: number; y: number; width: number; height: number; radius: number };
const native = vi.hoisted(() => ({ call: vi.fn(), cuts: vi.fn(async () => true) }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({ bookmarkCall: native.call, airspaceCuts: native.cuts });
});

const view = (id: string, title: string, url: string | null, parent: string | null = null) =>
  ({ id, title, url, parent, icon: null, children: 0 }) satisfies BookmarkView;
const items = [
  view("1", "Reading", null),
  view("2", "Zephium", "https://zephium.app/"),
  ...Array.from({ length: 20 }, (_, i) => view(`r${i}`, `Essay ${i}`, `https://e.test/${i}`, "1")),
];

const sheets = () =>
  [...document.styleSheets].filter((sheet) =>
    [...sheet.cssRules].some(
      (rule) => rule instanceof CSSKeyframesRule && rule.name === "ui-menu-in",
    ),
  );
/** The menus' own stylesheet, which a window only gets with its first menu. */
const menuStyles = (loaded: boolean) => {
  for (const sheet of sheets()) sheet.disabled = !loaded;
};
let foundEarly = 0;

beforeAll(async () => {
  foundEarly = sheets().length;
  await import("$shared/ui/Menu/popover.css");
});

afterEach(() => {
  menuStyles(true);
  bookmarkSave.close();
  bookmarksMenu.close();
  native.cuts.mockClear();
});

const anchor = () => new DOMRect(300, 40, 24, 24);
const popovers = [
  {
    key: "bookmarks-save",
    content: ".save-form",
    open: async () => {
      const screen = await render(BookmarkSavePopover);
      bookmarkSave.openItem(anchor(), items[1]!);
      return screen;
    },
  },
  {
    key: "bookmarks-menu",
    content: ".menu-content",
    open: async () => {
      const screen = await render(BookmarksMenuPanel);
      const star = document.createElement("div");
      star.style.cssText = "position: fixed; left: 500px; top: 40px; width: 24px; height: 24px";
      screen.container.append(star);
      bookmarksMenu.toggle(star);
      return screen;
    },
  },
  {
    key: "bookmarks-folder",
    content: ".folder-content",
    open: async () => {
      const screen = await render(BookmarksBar);
      screen.container.querySelector<HTMLElement>(".bookmark-bar-folder")!.click();
      return screen;
    },
  },
];

/** Opens one on a profile whose bookmarks are read already, as a window has them. */
async function show(popover: (typeof popovers)[number]) {
  native.call.mockImplementation(async (_profile: string, call: BookmarkCall) =>
    call.kind === "all" ? { kind: "results", items } : { kind: "saved", id: null },
  );
  bookmarksChrome.setProfile("p");
  await bookmarksChrome.refresh();
  const screen = await popover.open();
  flushSync();
  const plate = document.querySelector<HTMLElement>(`[data-airspace-key="${popover.key}"]`)!;
  return { screen, plate, content: plate.querySelector<HTMLElement>(popover.content)! };
}

/** Everything drawn: each element's box and computed style. Nothing here turns
 *  or grows, so the point it would turn about says nothing. */
function drawn(plate: HTMLElement) {
  return [plate, ...plate.querySelectorAll("*")].map((element) => {
    const { x, y, width, height } = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    const rules = [...style]
      .filter((name) => !name.startsWith("--") && !/^(?:transform|perspective)-origin/u.test(name))
      .map((name) => `${name}: ${style.getPropertyValue(name)}`);
    return [`${element.tagName}.${element.className} ${x} ${y} ${width} ${height}`, ...rules];
  });
}

test("none of the popovers brings the menus' stylesheet to startup", () => {
  expect(foundEarly).toBe(0);
  expect(sheets().length).toBeGreaterThan(0);
});

test.each(popovers)("$key looks the same with and without a menu loaded", async (popover) => {
  const looks = [];
  for (const loaded of [false, true]) {
    menuStyles(loaded);
    const { screen, plate } = await show(popover);
    for (const motion of plate.getAnimations({ subtree: true })) motion.finish();
    looks.push(drawn(plate));
    bookmarkSave.close();
    bookmarksMenu.close();
    await screen.unmount();
  }
  expect(looks[1]).toEqual(looks[0]);
});

for (const loaded of [false, true])
  test.each(popovers)(
    `$key stands solid and still while its content comes in, menus ${loaded ? "" : "not "}loaded`,
    async (popover) => {
      menuStyles(loaded);
      const { screen, plate, content } = await show(popover);
      expect(plate.getAnimations()).toEqual([]);
      const style = getComputedStyle(plate);
      expect(style.opacity).toBe("1");
      expect([style.transform, style.scale, style.translate]).toEqual(["none", "none", "none"]);
      expect(style.backdropFilter).toBe("none");
      const probe = document.createElement("i");
      probe.style.background = "var(--color-float)";
      document.body.append(probe);
      expect(style.backgroundColor).toBe(getComputedStyle(probe).backgroundColor);
      probe.remove();

      const [motion, ...rest] = content.getAnimations();
      expect(rest).toEqual([]);
      motion!.pause();
      motion!.currentTime = 0;
      expect(getComputedStyle(content).opacity).toBe("0");
      expect(getComputedStyle(content).translate).toBe("0px 6px");
      expect(motion!.effect!.getComputedTiming().duration).toBe(200);
      motion!.finish();
      expect(content.getAnimations()).toEqual([]);
      expect(getComputedStyle(content).translate).toBe("none");

      const box = plate.getBoundingClientRect();
      await vi.waitFor(() => expect(native.cuts).toHaveBeenCalled());
      const [key, cuts] = native.cuts.mock.lastCall as unknown as [string, Cut[]];
      expect(key).toBe(popover.key);
      expect(cuts).toHaveLength(1);
      expect(cuts[0]!.width).toBeCloseTo(box.width, 1);
      expect(cuts[0]!.height).toBeCloseTo(box.height, 1);
      expect(`${cuts[0]!.radius}px`).toBe(style.borderTopLeftRadius);
      await screen.unmount();
    },
  );

test("the list still scrolls inside a menu too tall for its window", async () => {
  const { screen, plate } = await show(popovers[1]!);
  const list = plate.querySelector<HTMLElement>(".menu-list")!;
  const foot = plate.querySelector<HTMLElement>(".menu-foot")!;
  for (const motion of plate.getAnimations({ subtree: true })) motion.finish();
  expect(list.scrollHeight).toBeGreaterThan(list.clientHeight);
  expect(foot.getBoundingClientRect().bottom).toBeLessThanOrEqual(
    plate.getBoundingClientRect().bottom,
  );
  await screen.unmount();
});

test("typing in the menu's search does not bring its content in again", async () => {
  const { screen, plate, content } = await show(popovers[1]!);
  for (const motion of plate.getAnimations({ subtree: true })) motion.finish();
  const search = plate.querySelector("input")!;
  await vi.waitFor(() => expect(document.activeElement).toBe(search));
  search.value = "Essay 1";
  search.dispatchEvent(new InputEvent("input", { bubbles: true }));
  flushSync();
  expect(plate.querySelectorAll(".fav-row")).toHaveLength(11);
  expect(content.getAnimations()).toEqual([]);
  await screen.unmount();
});

test("Escape takes the popover away at once", async () => {
  const { screen, plate } = await show(popovers[0]!);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
  flushSync();
  expect(plate.isConnected).toBe(false);
  expect(native.cuts).not.toHaveBeenLastCalledWith("bookmarks-save", [expect.anything()]);
  await screen.unmount();
});
