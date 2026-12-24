import { afterEach, expect, test, vi } from "vitest";
import { page } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import { flushSync } from "svelte";
import "$styles/global.css";
import type { SidebarNodeView, TabView } from "$shared/ipc/bindings";
import { emitNativeEvent } from "$shared/testing/native-events";
import { revision, tabFixture } from "$shared/testing/fixtures";
import { preferences } from "$domain/preferences";
import { surface } from "$domain/surface";
import { tabs } from "$domain/tabs";
import { uiCommands } from "$domain/ui-commands";
import * as tabDrag from "$session/tab-drag.svelte";
import Shell from "../Shell.svelte";

vi.mock("$shared/platform", () => ({ IS_MAC: false, IS_WINDOWS: true }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    captionReplay: async () => {},
    downloadIndicatorRects: async () => false,
    prismPickerTab: async () => true,
    airspaceCuts: async () => false,
    pagePermissionCardHost: async () => {},
    settingGet: async () => null,
    searchShortcutDefaults: async () => [],
    tabDragOver: async () => {},
    tabsBootstrap: async () => {},
    sidebarSetHidden: async () => {},
  });
});

afterEach(() => {
  tabDrag.end();
  flushSync();
  Reflect.deleteProperty(document, "hidden");
  delete document.documentElement.dataset.reduceMotion;
  document.documentElement.dir = "ltr";
  uiCommands.dispose();
  preferences.dispose();
  surface.dispose();
  tabs.dispose();
});

let projection = 5_000;
const open = (count: number, prefix = "t"): TabView[] =>
  Array.from({ length: count }, (_, index) =>
    tabFixture({ id: `${prefix}${index}`, title: `Tab number ${index}` }),
  );

function show(active: string, list: TabView[], space = "home", pinned: TabView[] = []) {
  const node = (tab: TabView, section: "pinned" | "today"): SidebarNodeView => ({
    id: tab.id,
    parent_id: null,
    section,
    kind: { type: "tab", tab_id: tab.id },
  });
  emitNativeEvent("itemsChanged", {
    projection_revision: revision((projection += 1)),
    profile: null,
    spaces: [],
    active_space_id: space,
    nodes: [...pinned.map((tab) => node(tab, "pinned")), ...list.map((tab) => node(tab, "today"))],
    tabs: [...pinned, ...list],
    active,
    split_group: null,
  });
  flushSync();
}

const strip = () => document.querySelector<HTMLElement>(".top-tabs-scroll")!;
const row = (id: string) =>
  document.querySelector<HTMLElement>(`.browse-tab[data-zephium-tab-id="${id}"]`)!;
const plates = () => [...document.querySelectorAll<HTMLElement>(".selection-glide")];
const gliding = () => document.querySelectorAll("[data-gliding]");
const frame = () => new Promise(requestAnimationFrame);

async function showTopBar(active: string, list: TabView[], pinned: TabView[] = []) {
  await page.viewport(1000, 700);
  await preferences.init();
  await surface.init();
  await tabs.init();
  show(active, list, "home", pinned);
  await render(Shell);
  emitNativeEvent("uiCommand", "preference.ui.tab-layout=horizontal");
  await expect.poll(strip).not.toBeNull();
  flushSync();
}

/** Holds the one flight still, part of the way or where it will land. */
function hold(at: "start" | "middle" | "end"): HTMLElement {
  expect(plates()).toHaveLength(1);
  const plate = plates()[0]!;
  for (const animation of plate.getAnimations({ subtree: true })) {
    animation.pause();
    const time = Number(animation.effect!.getComputedTiming().duration);
    animation.currentTime = { start: 0, middle: time * 0.3, end: time * 0.9999 }[at];
  }
  return plate;
}

function expectOver(plate: HTMLElement, tab: DOMRect | HTMLElement, within = 0.6) {
  const box = tab instanceof HTMLElement ? tab.getBoundingClientRect() : tab;
  const drawn = plate.getBoundingClientRect();
  for (const side of ["left", "right", "top", "bottom"] as const)
    expect(Math.abs(drawn[side] - box[side]), side).toBeLessThan(within);
}

test("the plate glides along the strip, from one tab onto the other", async () => {
  await showTopBar("t0", open(5));
  show("t3", open(5));

  const plate = hold("start");
  expect(plate.parentElement).toBe(strip());
  expectOver(plate, row("t0"));
  expect(row("t3").hasAttribute("data-gliding")).toBe(true);
  expect(getComputedStyle(row("t3")).backgroundColor).toBe("rgba(0, 0, 0, 0)");
  // Three tabs away is a flight, so the plate is drawn out along x.
  expect(plate.firstElementChild!.getAnimations()).toHaveLength(1);
  // The tab it left lets go at once: one plate on screen, not one and a half.
  expect(getComputedStyle(row("t0")).backgroundColor).toBe("rgba(0, 0, 0, 0)");
  hold("end");
  expectOver(plate, row("t3"));

  for (const animation of plate.getAnimations()) animation.finish();
  await expect.poll(() => plate.isConnected).toBe(false);
  expect(gliding()).toHaveLength(0);
  expect(getComputedStyle(row("t3")).backgroundColor).not.toBe("rgba(0, 0, 0, 0)");
});

test("the next tab along is a step, without the stretch of a flight", async () => {
  await showTopBar("t0", open(5));
  show("t1", open(5));
  expect(hold("start").firstElementChild!.getAnimations()).toHaveLength(0);
});

for (const dir of ["ltr", "rtl"] as const) {
  test(`a scrolled strip carries the plate with its tabs, ${dir}`, async () => {
    document.documentElement.dir = dir;
    await showTopBar("t10", open(30));
    const sign = dir === "rtl" ? -1 : 1;
    strip().scrollLeft = sign * 700;
    expect(strip().scrollLeft).toBe(sign * 700);
    show("t12", open(30));

    const plate = hold("start");
    expectOver(plate, row("t10"));
    // Zero drift: whatever the wheel does, plate and tab move as one.
    hold("middle");
    const apart = () =>
      plate.getBoundingClientRect().left - row("t12").getBoundingClientRect().left;
    const before = apart();
    strip().dispatchEvent(
      new WheelEvent("wheel", { deltaY: sign * 90, bubbles: true, cancelable: true }),
    );
    expect(strip().scrollLeft).toBe(sign * 790);
    expect(Math.abs(apart() - before)).toBeLessThan(0.1);
    row("t12").scrollIntoView({ inline: "center" });
    expect(strip().scrollLeft).not.toBe(sign * 790);
    expect(Math.abs(apart() - before)).toBeLessThan(0.1);
    hold("end");
    expectOver(plate, row("t12"));
  });
}

test("nothing flies to a tab scrolled out of the strip, but one cut by its edge counts", async () => {
  await showTopBar("t0", open(30));
  show("t25", open(30));
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);

  show("t1", open(30));
  expect(plates()).toHaveLength(0);
  const edge = strip().getBoundingClientRect().right;
  const cut = open(30).find(({ id }) => {
    const box = row(id).getBoundingClientRect();
    return box.left < edge - 4 && box.right > edge + 4;
  })!;
  expect(cut).toBeDefined();
  show(cut.id, open(30));
  hold("end");
  expectOver(plates()[0]!, row(cut.id));
});

test("a tab opened in the foreground is reached although every tab gives it room", async () => {
  await showTopBar("t0", open(8));
  const from = row("t0").getBoundingClientRect();
  show("t8", open(9).with(8, tabFixture({ id: "t8", title: "A far longer title than the rest" })));
  const plate = hold("start");
  expect(Math.abs(row("t8").offsetWidth - from.width)).toBeGreaterThan(2);
  expectOver(plate, from);
  // The new tab is still rising into place, and its plate does not wait.
  await frame();
  await frame();
  for (const animation of row("t8").getAnimations()) animation.finish();
  hold("end");
  expectOver(plate, row("t8"));
});

test("a tab opened or closed mid-flight lands the plate at once", async () => {
  await showTopBar("t0", open(5));
  show("t3", open(5));
  expect(plates()).toHaveLength(1);
  show("t3", open(6));
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);

  show("t1", open(6));
  expect(plates()).toHaveLength(1);
  show("t1", open(6).slice(1));
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);
});

test("a title that resizes the tabs mid-flight moves the landing with them", async () => {
  await showTopBar("t0", open(5));
  show("t3", open(5));
  const plate = hold("end");
  const before = row("t3").getBoundingClientRect();
  const title = "A title much longer than it was";
  show("t3", open(5).with(1, tabFixture({ id: "t1", title, projection_revision: revision(2) })));
  expect(Math.abs(row("t3").getBoundingClientRect().left - before.left)).toBeGreaterThan(2);
  await frame();
  await frame();
  expect(plate.isConnected).toBe(true);
  expectOver(plate, row("t3"));
});

test("resizing the window mid-flight lands the plate at once", async () => {
  await showTopBar("t0", open(12));
  show("t3", open(12));
  hold("middle");
  await page.viewport(700, 700);
  await expect.poll(() => plates().length).toBe(0);
  expect(gliding()).toHaveLength(0);
});

test("a plate never crosses to another Space's strip", async () => {
  await showTopBar("t0", open(5));
  show("t3", open(5));
  expect(plates()).toHaveLength(1);
  show("s1", open(5, "s"), "studio");
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);
  expect(row("s1").dataset.selected).toBe("true");
});

test("dragging a tab lands the plate and keeps the next from leaving", async () => {
  await showTopBar("t0", open(5));
  show("t3", open(5));
  expect(plates()).toHaveLength(1);
  tabDrag.begin("t1");
  flushSync();
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);

  show("t0", open(5));
  expect(plates()).toHaveLength(0);
  tabDrag.end();
  flushSync();
  show("t4", open(5));
  expect(plates()).toHaveLength(1);
});

test("a drag begun mid-flight still slides every tab, both ends of the flight included", async () => {
  await showTopBar("t0", open(5));
  show("t3", open(5));
  expect(plates()).toHaveLength(1);
  const handle = row("t3").querySelector<HTMLElement>(".tab-open")!;
  const box = handle.getBoundingClientRect();
  const at = { x: box.left + 20, y: box.top + box.height / 2 };
  const point = (type: string, clientX: number) =>
    handle.dispatchEvent(
      new PointerEvent(type, { bubbles: true, pointerId: 1, clientX, clientY: at.y }),
    );
  point("pointerdown", at.x);
  point("pointermove", at.x - 8);
  flushSync();
  expect(plates()).toHaveLength(0);
  await frame();
  await frame();
  for (const { id } of open(5)) expect(row(id).style.transitionProperty, id).toContain("transform");
  // Lit without its fade replaying under the plate that just landed.
  expect(
    row("t3")
      .getAnimations()
      .filter((one) => one instanceof CSSTransition)
      .map((one) => (one as CSSTransition).transitionProperty),
  ).not.toContain("background-color");
});

test("reduced motion and a hidden window light the tab in place", async () => {
  await showTopBar("t0", open(5));
  document.documentElement.dataset.reduceMotion = "true";
  show("t3", open(5));
  expect(plates()).toHaveLength(0);
  delete document.documentElement.dataset.reduceMotion;

  show("t1", open(5));
  hold("middle");
  // Hidden mid-flight: no frame may come to finish on, so it lands now.
  Object.defineProperty(document, "hidden", { configurable: true, value: true });
  document.dispatchEvent(new Event("visibilitychange"));
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);

  show("t3", open(5));
  expect(plates()).toHaveLength(0);
  expect(gliding()).toHaveLength(0);
});

test("a pinned tab is its own group: the light fades there, and nothing flies", async () => {
  const pin = tabFixture({ id: "pin", title: "Pinned" });
  await showTopBar("t2", open(4), [pin]);
  await frame();
  show("pin", open(4), "home", [pin]);
  expect(plates()).toHaveLength(0);
  const button = document.querySelector<HTMLElement>(".top-pin.active")!;
  const fades = (element: HTMLElement) =>
    element
      .getAnimations()
      .some(
        (animation) =>
          animation instanceof CSSTransition && animation.transitionProperty === "background-color",
      );
  await frame();
  expect(fades(button)).toBe(true);
  expect(fades(row("t2"))).toBe(true);

  show("t1", open(4), "home", [pin]);
  expect(plates()).toHaveLength(0);
  expect(row("t1").dataset.selected).toBe("true");
});
