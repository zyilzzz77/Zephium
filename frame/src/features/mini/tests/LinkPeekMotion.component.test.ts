import "$styles/global.css";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import { tabs } from "$domain/tabs";
import { duration } from "$shared/lib/motion";
import { emitNativeEvent } from "$shared/testing/native-events";
import { revision, tabFixture } from "$shared/testing/fixtures";
import { AREA, bar, drag, opened, phase, press, reached, send, view } from "./peek-fixtures";

const native = vi.hoisted(() => ({
  act: vi.fn(),
  backdrop: vi.fn(),
  cuts: vi.fn(),
  origin: vi.fn(),
  place: vi.fn(),
}));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    peekAction: native.act,
    peekBackdrop: native.backdrop,
    peekOrigin: native.origin,
    airspaceCuts: native.cuts,
    peekPlace: native.place,
    tabsBootstrap: async () => {},
  });
});

import LinkPeekStage from "./LinkPeekStage.svelte";

/** Every cut sent, with the phase the frame drew as it was. */
let sent: string[] = [];
const PICTURE = (color: string) =>
  `data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"><rect width="8" height="6" fill="${color}"/></svg>`;
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const card = () => document.querySelector(".card") as HTMLElement;
const dim = () => document.querySelector(".dim") as HTMLElement;
const look = (on: Element) => Number(getComputedStyle(on).opacity);
const overlays = () => document.querySelectorAll(".peek").length;
const sentinels = () => [...document.querySelectorAll<HTMLElement>("[data-zephium-mini-tab]")];
/** What moves of the preview itself, by the name of its motion. */
const moving = () =>
  document
    .getAnimations()
    .map(
      (motion) => (motion as CSSAnimation).animationName?.replace(/^svelte-\w+-/, "") ?? "other",
    );
/** Stops the card's own motion where it is, for a look at the middle of it. */
function hold() {
  const motions = [bar(), card(), dim()].flatMap((part) => part.getAnimations());
  expect(motions.length).toBeGreaterThan(0);
  for (const motion of motions) motion.pause();
  return () => {
    for (const motion of motions) motion.finish();
  };
}
/** Another page of the same preview window's kind, as native opens the next. */
const other = (n: number) => {
  const next = view(n, { id: "other", url: "https://other.example/", title: "Other" });
  next.mini.window = 8;
  return next;
};
let front = 0;
function show(active: string) {
  emitNativeEvent("itemsChanged", {
    projection_revision: revision(Date.now() + ++front),
    profile: null,
    spaces: [],
    active_space_id: null,
    nodes: [],
    tabs: ["a", "b"].map((id) => tabFixture({ id })),
    active,
    split_group: null,
  });
}

beforeEach(async () => {
  sent = [];
  native.act.mockResolvedValue({ accepted: true, operation_id: null });
  native.backdrop.mockResolvedValue(null);
  native.origin.mockResolvedValue(null);
  native.place.mockResolvedValue(true);
  native.cuts.mockImplementation((key: string, rects: unknown[]) => {
    if (rects.length) expect(rects).toEqual(AREA);
    sent.push(`${key} ${rects.length ? "up" : "down"} ${phase()}`);
    return Promise.resolve(true);
  });
  await page.viewport(1000, 720);
  await tabs.init();
  show("a");
});
afterEach(() => {
  send("zephium:peek", null);
  tabs.dispose();
  delete document.documentElement.dataset.reduceMotion;
  vi.clearAllMocks();
});

test("the page is uncovered once the card stands, and the chrome lowered before it goes", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  // Read back by native at once, and not to be seen before the ground is up.
  expect([phase(), sentinels().length, look(bar()), look(card()), look(dim())]).toEqual([
    "waiting",
    1,
    0,
    0,
    0,
  ]);
  expect(sent).toEqual([]);
  await reached("entering");
  expect(sent).toEqual(["peek-cover up raised", "peek up raised"]);
  expect(moving().sort()).toEqual(["peek-dim-in", "peek-in", "peek-in"]);
  const finish = hold();
  // The two grow about one middle.
  const middle = (on: Element) => {
    const { x, width } = on.getBoundingClientRect();
    return x + width / 2;
  };
  expect(middle(bar())).toBeCloseTo(500, 1);
  expect(middle(card())).toBeCloseTo(500, 1);
  const [head, body] = [bar(), card()].map((on) => on.getBoundingClientRect());
  expect(head!.top).toBeCloseTo(body!.top, 1);
  // However long it takes: no timer uncovers the page.
  await wait(duration("base") + 100);
  expect([phase(), sent.length]).toEqual(["entering", 2]);
  finish();
  await opened();
  expect(sent.slice(2)).toEqual(["peek-cover down open"]);
  expect([look(bar()), look(card()), look(dim())]).toEqual([1, 1, 1]);

  let lowered = () => {};
  native.cuts.mockImplementation((key: string, rects: unknown[]) => {
    sent.push(`${key} ${rects.length ? "up" : "down"} ${phase()}`);
    return new Promise((done) => {
      const before = lowered;
      lowered = () => {
        before();
        done(true);
      };
    });
  });
  send("zephium:peek", null);
  expect(phase()).toBe("leaving");
  expect(sent.slice(3)).toEqual(["peek-cover up leaving"]);
  // It is drawn on, and is nothing any more.
  expect(document.querySelector(".title")?.textContent).toBe("A page");
  expect(sentinels()).toEqual([]);
  expect(
    document.querySelector("[data-zephium-address], [data-zephium-tab-label], [role='dialog']"),
  ).toBeNull();
  document.querySelector<HTMLElement>(".ground")?.click();
  document.querySelector<HTMLElement>(".bar button:not(:disabled)")?.click();
  await userEvent.keyboard("{Escape}");
  expect(native.act).not.toHaveBeenCalled();
  await reached("gone");
  expect(sent.slice(4)).toEqual(["peek down gone", "peek-cover down gone"]);
  // Gone from sight, and in the document until native has lowered the chrome.
  await wait(60);
  expect([overlays(), look(bar()), look(card()), look(dim())]).toEqual([1, 0, 0, 0]);
  lowered();
  await vi.waitFor(() => expect(overlays()).toBe(0));
  expect(native.backdrop).toHaveBeenLastCalledWith(false);
});

test("the card starts only once native has raised the chrome", async () => {
  const done: (() => void)[] = [];
  native.cuts.mockImplementation(() => new Promise((end) => done.push(() => end(true))));
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("raised");
  done[0]?.();
  await wait(60);
  expect([phase(), look(card()), look(dim())]).toEqual(["raised", 0, 0]);
  done[1]?.();
  await reached("entering");
});

test("a picture that comes late does not hold it up, and one in time is waited for", async () => {
  let taken = (_: string | null) => {};
  native.backdrop.mockImplementation((open: boolean) =>
    open ? new Promise((done) => (taken = done)) : Promise.resolve(null),
  );
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await wait(150);
  expect([phase(), sent]).toEqual(["waiting", []]);
  taken(PICTURE("red"));
  await reached("raised");
  expect(document.querySelector<HTMLImageElement>(".ground img")?.complete).toBe(true);
  send("zephium:peek", null);
  await reached(undefined);

  sent = [];
  send("zephium:peek", view(2));
  await vi.waitFor(() => expect(sent).toContain("peek up raised"), { timeout: 1500 });
  expect(document.querySelector(".ground img")).toBeNull();
  await opened();
  const before = sent.length;
  taken(PICTURE("blue"));
  await vi.waitFor(() => expect(document.querySelector(".ground img")).not.toBeNull());
  await wait(60);
  expect([phase(), sent.length]).toEqual(["open", before]);
});

test("closed before it was ever drawn, it is simply gone", async () => {
  native.backdrop.mockImplementation((open: boolean) =>
    open ? new Promise(() => {}) : Promise.resolve(null),
  );
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  send("zephium:peek", null);
  expect(overlays()).toBe(0);
  await wait(550);
  expect([overlays(), sent]).toEqual([0, []]);
});

test("a press while it comes puts it in the hand, whole and with nothing left moving", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  hold();
  expect(bar().getBoundingClientRect().width).toBeLessThan(656);
  press(bar(), "pointerdown", [400, 80]);
  expect(phase()).toBe("open");
  expect(moving()).toEqual([]);
  expect(bar().getBoundingClientRect().width).toBe(656);
  // The page stays hidden rather than come and go before the first move.
  expect(sent).toEqual(["peek-cover up raised", "peek up raised"]);
  press(bar(), "pointermove", [430, 60]);
  await vi.waitFor(() => expect(bar().getBoundingClientRect().x).toBe(202));
  expect(moving()).toEqual([]);
  press(bar(), "pointermove", [410, 90]);
  await vi.waitFor(() => expect(bar().getBoundingClientRect().x).toBe(182));
  expect(moving()).toEqual([]);
  press(bar(), "pointerup", [410, 90]);
  expect(native.place).toHaveBeenLastCalledWith([82, 58, 656, 504], true);
  expect(sent).toHaveLength(2);
  await vi.waitFor(() => expect(sent.at(-1)).toBe("peek-cover down open"));
});

test("a press that goes nowhere uncovers the page as it is let go", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  press(bar(), "pointerdown", [400, 80]);
  press(bar(), "pointerup", [400, 80]);
  await vi.waitFor(() => expect(sent.at(-1)).toBe("peek-cover down open"));
  expect(native.place).not.toHaveBeenCalled();
});

test("an edge follows from its first pixel, the bar only once it is dragged", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  await drag(bar(), [400, 80], [402, 80]);
  expect(native.place).not.toHaveBeenCalled();
  await drag(document.querySelector('[data-edge="e"]')!, [828, 300], [829, 300]);
  expect(native.place).toHaveBeenLastCalledWith([72, 48, 657, 504], true);
});

test("filling the area is at once, also while the card still comes", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  hold();
  document.querySelector<HTMLElement>('[aria-label="Fill the page area"]')?.click();
  await vi.waitFor(() => expect(phase()).toBe("open"));
  const area = { x: 100, y: 10, width: 800, height: 600 };
  const full = view(2);
  send("zephium:peek", {
    ...full,
    expanded: true,
    layout: { ...full.layout, area, card: area, page: { ...area, y: 54, height: 556 } },
  });
  const { x, y, width } = bar().getBoundingClientRect();
  expect([x, y, width, card().getBoundingClientRect().height]).toEqual([100, 10, 800, 600]);
  expect(moving()).toEqual([]);
  expect(native.act).toHaveBeenCalledExactlyOnceWith("resize");
});

test("with less motion it stands and goes at once", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  send("zephium:peek", null);
  expect([phase(), look(card())]).toEqual(["gone", 1]);
  await reached(undefined);
  expect(sent).toEqual([
    "peek-cover up raised",
    "peek up raised",
    "peek-cover down open",
    "peek down gone",
  ]);
});

test("kept as a tab it does not go away as a card, unless native refused", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  document.querySelector<HTMLElement>('[aria-label="Open as tab"]')?.click();
  send("zephium:peek", null);
  // The dimmed look stays until the chrome is lowered.
  expect([phase(), look(card()), look(dim())]).toEqual(["gone", 1, 1]);
  await reached(undefined);

  native.act.mockResolvedValue({ accepted: false, operation_id: null });
  const onfail = vi.fn();
  await render(LinkPeekStage, { onfail });
  send("zephium:peek", view(2));
  await vi.waitFor(() => expect(document.querySelectorAll('[data-phase="open"]').length).toBe(2));
  for (const button of document.querySelectorAll<HTMLElement>('[aria-label="Open as tab"]'))
    button.click();
  await vi.waitFor(() => expect(onfail).toHaveBeenCalled());
  send("zephium:peek", null);
  expect(phase()).toBe("leaving");
});

test("the next preview takes the ground over from the one that goes", async () => {
  native.backdrop.mockImplementation((open: boolean) =>
    Promise.resolve(open ? PICTURE("red") : null),
  );
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  let taken = (_: string | null) => {};
  native.backdrop.mockClear();
  native.backdrop.mockImplementation((open: boolean) =>
    open ? new Promise((done) => (taken = done)) : Promise.resolve(null),
  );
  sent = [];
  send("zephium:peek", null);
  send("zephium:peek", other(1));
  // In the same turn native finds the new page, and no other before it.
  expect(sentinels().map((on) => on.dataset.zephiumMiniTab)).toEqual(["other"]);
  expect([overlays(), phase()]).toEqual([1, "entering"]);
  // The page beneath does not light up in between.
  expect(look(dim())).toBe(1);
  expect(look(card())).toBeLessThan(1);
  await opened();
  expect(sent).toEqual(["peek-cover up leaving", "peek-cover down open"]);
  const picture = () => document.querySelector<HTMLImageElement>(".ground img")?.src;
  expect(picture()).toContain("red");
  taken(PICTURE("blue"));
  await vi.waitFor(() => expect(picture()).toContain("blue"));
  // Nothing of the first one's end comes after it.
  await wait(duration("fast") + 100);
  expect([overlays(), phase(), sentinels().length]).toEqual([1, "open", 1]);
  expect(native.backdrop).not.toHaveBeenCalledWith(false);
});

test("opened again with the chrome on its way down, it never stands bare", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  native.backdrop.mockImplementation((open: boolean) =>
    Promise.resolve(open ? PICTURE("red") : null),
  );
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  native.backdrop.mockImplementation(() => new Promise(() => {}));
  // Asked down, and native has not told that it is.
  native.cuts.mockImplementation((key: string, rects: unknown[]) => {
    sent.push(`${key} ${rects.length ? "up" : "down"} ${phase()}`);
    return rects.length ? Promise.resolve(true) : new Promise(() => {});
  });
  sent = [];
  send("zephium:peek", null);
  expect(phase()).toBe("gone");
  send("zephium:peek", other(1));
  const drawn = () => [
    overlays(),
    phase(),
    sentinels().map((on) => on.dataset.zephiumMiniTab),
    document.querySelector<HTMLImageElement>(".ground img")?.src.includes("red"),
    look(dim()),
  ];
  expect(drawn()).toEqual([1, "open", ["other"], true, 1]);
  await wait(60);
  // Nothing of the first one's end comes after it.
  expect(drawn()).toEqual([1, "open", ["other"], true, 1]);
  expect(sent).toEqual(["peek down gone", "peek up open"]);
});

test("replaced before its card came, the next has the same picture", async () => {
  native.backdrop.mockImplementation((open: boolean) =>
    Promise.resolve(open ? PICTURE("red") : null),
  );
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("raised");
  native.backdrop.mockImplementation(() => new Promise(() => {}));
  sent = [];
  send("zephium:peek", null);
  expect(phase()).toBe("gone");
  send("zephium:peek", other(1));
  expect([phase(), sentinels().length]).toEqual(["raised", 1]);
  expect(document.querySelector(".ground img")).not.toBeNull();
  await opened();
  expect(sent).toEqual([
    "peek down gone",
    "peek-cover down gone",
    "peek-cover up raised",
    "peek up raised",
    "peek-cover down open",
  ]);
});

test("the chrome is raised only once its picture has been in a frame", async () => {
  native.backdrop.mockImplementation((open: boolean) =>
    Promise.resolve(open ? PICTURE("red") : null),
  );
  let frames = -1;
  const loaded = () => {
    frames = 0;
    const count = () => {
      frames += 1;
      if (frames < 10) requestAnimationFrame(count);
    };
    requestAnimationFrame(count);
  };
  // Before the preview hears of it, so each frame is counted first.
  document.addEventListener("load", loaded, { capture: true, once: true });
  let raised = -1;
  native.cuts.mockImplementation(() => {
    if (raised < 0) raised = frames;
    return Promise.resolve(true);
  });
  try {
    await render(LinkPeekStage, { onfail: vi.fn() });
    send("zephium:peek", view(1));
    await reached("raised");
    await opened();
  } finally {
    document.removeEventListener("load", loaded, { capture: true });
  }
  // The first is told of before it is drawn.
  expect(raised).toBeGreaterThanOrEqual(2);
});

test("Escape in the middle of a drag leaves nothing over the page", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  press(bar(), "pointerdown", [400, 80]);
  press(bar(), "pointermove", [430, 60]);
  await vi.waitFor(() => expect(sent.at(-1)).toBe("peek-cover up open"));
  await userEvent.keyboard("{Escape}");
  expect(native.act).toHaveBeenCalledExactlyOnceWith("close");
  native.place.mockClear();
  press(bar(), "pointermove", [440, 60]);
  send("zephium:peek", null);
  press(bar(), "pointermove", [500, 60]);
  press(bar(), "pointerup", [500, 60]);
  await reached(undefined);
  await wait(300);
  expect(sent.slice(-2)).toEqual(["peek down gone", "peek-cover down gone"]);
  expect(native.place).not.toHaveBeenCalled();
});

test("another tab in front ends the leaving at once, and so does a hidden window", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  send("zephium:peek", null);
  hold();
  show("b");
  await reached(undefined);

  send("zephium:peek", view(2));
  await opened();
  // In front already as the preview ends: nothing leaves.
  show("a");
  send("zephium:peek", null);
  expect(phase()).toBe("gone");
  await reached(undefined);

  send("zephium:peek", view(3));
  await opened();
  send("zephium:peek", null);
  hold();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  try {
    document.dispatchEvent(new Event("visibilitychange"));
    await reached(undefined);
  } finally {
    hidden.mockRestore();
  }
});

test("covered by something of the browser's own, it holds no part of the window", async () => {
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await opened();
  sent = [];
  send("zephium:peek", { ...view(2), layout: null });
  expect(sent).toEqual(["peek down open"]);
  send("zephium:peek", view(3));
  expect(sent.slice(1)).toEqual(["peek up open"]);
});

/** The pointer over a link near the area's lower left, as native tells it. */
const LINK = { x: 180, y: 560 };
const pressedLink = () => {
  native.origin.mockResolvedValue([
    LINK.x * window.devicePixelRatio,
    LINK.y * window.devicePixelRatio,
  ]);
  native.backdrop.mockImplementation((open: boolean) =>
    Promise.resolve(open ? PICTURE("red") : null),
  );
};
const middleOf = (on: Element) => {
  const { x, y, width, height } = on.getBoundingClientRect();
  return { x: x + width / 2, y: y + height / 2, width };
};
/** The card's own flight, put at a share of its way. */
const at = (share: number) => {
  for (const part of [card(), bar()])
    for (const motion of part.getAnimations()) {
      motion.pause();
      motion.currentTime = Number(motion.effect?.getComputedTiming().duration) * share;
    }
};

test("the card comes out of the link pressed, and the page beneath steps back", async () => {
  pressedLink();
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  await vi.waitFor(() => expect(card().getAnimations()).toHaveLength(1));
  at(0);
  const start = middleOf(card());
  expect([start.x, start.y]).toEqual([expect.closeTo(LINK.x, 0), expect.closeTo(LINK.y, 0)]);
  expect(start.width).toBeLessThan(80);
  at(0.25);
  const half = middleOf(card());
  expect(half.width).toBeGreaterThan(start.width);
  expect(half.width).toBeLessThan(656);
  // The bar is the card's own top, wherever the two have got to.
  const [head, body] = [bar(), card()].map((on) => on.getBoundingClientRect());
  expect([head!.x, head!.y, head!.width]).toEqual([
    expect.closeTo(body!.x, 0),
    expect.closeTo(body!.y, 0),
    expect.closeTo(body!.width, 0),
  ]);
  for (const part of [card(), bar()]) for (const motion of part.getAnimations()) motion.finish();
  await opened();
  expect(card().getBoundingClientRect().width).toBe(656);
  expect(sent).toEqual(["peek-cover up raised", "peek up raised", "peek-cover down open"]);
  const picture = document.querySelector(".ground img")!;
  expect(getComputedStyle(picture).scale).toBe("0.97");

  // Closed, it goes back in, and the page comes forward to where it lies.
  send("zephium:peek", null);
  expect(phase()).toBe("leaving");
  at(1);
  const end = middleOf(card());
  expect([end.x, end.y]).toEqual([expect.closeTo(LINK.x, 0), expect.closeTo(LINK.y, 0)]);
  expect(look(card())).toBe(0);
  for (const part of [card(), bar()]) for (const motion of part.getAnimations()) motion.finish();
  await reached("gone");
  expect([look(card()), look(bar())]).toEqual([0, 0]);
  await reached(undefined);
});

test("closed on its way in, the card turns back from where it is", async () => {
  pressedLink();
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  await vi.waitFor(() => expect(card().getAnimations()).toHaveLength(1));
  at(0.2);
  const reachedAt = middleOf(card());
  const solid = look(bar());
  send("zephium:peek", null);
  at(0);
  const turned = middleOf(card());
  expect(turned.x).toBeCloseTo(reachedAt.x, 0);
  expect(turned.width).toBeCloseTo(reachedAt.width, 0);
  expect(look(bar())).toBeCloseTo(solid, 1);
});

test("a press while it flies puts the card in the hand, whole", async () => {
  pressedLink();
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  press(bar(), "pointerdown", [400, 80]);
  expect(phase()).toBe("open");
  expect(moving()).toEqual([]);
  expect(card().getBoundingClientRect().width).toBe(656);
});

test("a pointer outside the pages says nothing of a link: it grows in place", async () => {
  native.origin.mockResolvedValue([20 * window.devicePixelRatio, 300 * window.devicePixelRatio]);
  await render(LinkPeekStage, { onfail: vi.fn() });
  send("zephium:peek", view(1));
  await reached("entering");
  expect(moving().sort()).toEqual(["peek-dim-in", "peek-in", "peek-in"]);
  await opened();
});
