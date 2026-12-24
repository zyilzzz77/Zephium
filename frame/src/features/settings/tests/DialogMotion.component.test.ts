import "$styles/global.css";
import { afterEach, expect, test, vi } from "vitest";
import { tick } from "svelte";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import ClearBrowsingData from "../components/ClearBrowsingData.svelte";
import FeatureSwitch from "../components/FeatureSwitch.svelte";
import DialogHost from "./DialogHost.svelte";

const native = vi.hoisted(() => ({ clear: vi.fn() }));
vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({
    browsingDataCall: native.clear as never,
    workRunning: (async () => false) as never,
  });
});
vi.mock("$domain/tabs", () => ({ tabs: { profile: () => ({ id: "profile" }) } }));
vi.mock("$domain/surface", () => ({ holdChromeModal: () => () => {} }));

afterEach(() => {
  delete document.documentElement.dataset.reduceMotion;
  native.clear.mockReset();
});

const named = (element: Element, pseudo?: string) =>
  element
    .getAnimations({ subtree: pseudo !== undefined })
    .filter((motion): motion is CSSAnimation => motion instanceof CSSAnimation)
    .filter(({ effect }) => (effect as KeyframeEffect).pseudoElement === (pseudo ?? null));
const hold = (motion: Animation, at = 0) => {
  motion.pause();
  motion.currentTime = at;
};
const middle = (element: Element) => {
  const box = element.getBoundingClientRect();
  return [box.x + box.width / 2, box.y + box.height / 2] as const;
};
const overlay = () => document.querySelector<HTMLElement>(".settings-dialog-overlay")!;

async function openSheet() {
  await render(ClearBrowsingData);
  const opener = page.getByRole("button", { name: "Clear…" });
  await opener.click();
  const dialog = page.getByRole("dialog").element() as HTMLElement;
  return { dialog, opener: opener.element() };
}

test("a settings dialog grows in place and its centring is left alone", async () => {
  await page.viewport(900, 700);
  const { dialog } = await openSheet();
  const [motion] = named(dialog);
  expect(motion?.animationName).toBe("settings-dialog-in");
  hold(motion!);
  const start = getComputedStyle(dialog);
  expect([start.opacity, start.scale]).toEqual(["0", "0.96"]);
  const { transform } = start;
  const small = dialog.getBoundingClientRect().width;
  for (const at of [0, 60, 199]) {
    motion!.currentTime = at;
    const [x, y] = middle(dialog);
    expect(x).toBeCloseTo(450, 0);
    expect(y).toBeCloseTo(350, 0);
    expect(getComputedStyle(dialog).transform).toBe(transform);
  }
  motion!.finish();
  expect(named(dialog)).toEqual([]);
  expect(getComputedStyle(dialog).scale).toBe("none");
  expect(getComputedStyle(dialog).transform).toBe(transform);
  expect(small).toBeCloseTo(dialog.getBoundingClientRect().width * 0.96, 0);
  await userEvent.keyboard("{Escape}");
  await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
});

test("closing gives focus back at once, plays out, then leaves the document", async () => {
  const { dialog, opener } = await openSheet();
  for (const element of [dialog, overlay()]) for (const motion of named(element)) motion.finish();
  const shade = overlay();
  const { transform } = getComputedStyle(dialog);
  const cancel = page.getByRole("button", { name: "Cancel" }).element() as HTMLElement;
  cancel.click();
  await tick();
  expect(dialog.dataset.state).toBe("closed");
  await vi.waitFor(() => expect(document.activeElement).toBe(opener));

  // Held, so the frames between here and the last one do not count.
  const leaving = [...named(dialog), ...named(shade)];
  expect(leaving.map((motion) => motion.animationName)).toEqual([
    "settings-dialog-out",
    "interface-fade-out",
  ]);
  for (const motion of leaving) hold(motion, 119);
  expect(leaving[0]!.effect!.getComputedTiming().duration).toBe(120);
  expect(Number(getComputedStyle(dialog).opacity)).toBeLessThan(0.1);
  expect(Number(getComputedStyle(shade).opacity)).toBeLessThan(0.1);
  expect(Number(getComputedStyle(dialog).scale)).toBeCloseTo(0.97, 2);
  expect(getComputedStyle(dialog).transform).toBe(transform);
  expect(getComputedStyle(dialog).pointerEvents).toBe("none");
  expect(dialog.isConnected).toBe(true);

  for (const motion of leaving) motion.finish();
  await expect.poll(() => dialog.isConnected || shade.isConnected).toBe(false);
  expect(document.activeElement).toBe(opener);
  expect(getComputedStyle(document.body).pointerEvents).not.toBe("none");
});

test("with less motion a settings dialog still closes and leaves", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  const { dialog, opener } = await openSheet();
  await userEvent.keyboard("{Escape}");
  await expect.poll(() => dialog.isConnected).toBe(false);
  expect(document.activeElement).toBe(opener);
});

const nativeDialogs = [
  {
    name: "Clear site data",
    open: async () => {
      const screen = await render(DialogHost);
      return screen.getByRole("dialog", { name: "Clear site data" }).element();
    },
    settle: () => page.getByRole("button", { name: "Finish with failure" }).click(),
  },
  {
    name: "a feature's question",
    open: async () => {
      const screen = await render(FeatureSwitch, { feature: "work" });
      await screen.getByRole("switch").click();
      return screen.getByRole("dialog").element();
    },
    settle: async () => {},
  },
];

test.each(nativeDialogs)("$name opens smoothly over a fading ground", async ({ open, settle }) => {
  await page.viewport(900, 700);
  const dialog = await open();
  const [motion] = named(dialog);
  const [ground] = named(dialog, "::backdrop");
  expect([motion?.animationName, ground?.animationName]).toEqual([
    "settings-dialog-in",
    "interface-fade",
  ]);
  hold(motion!);
  hold(ground!);
  expect(getComputedStyle(dialog).scale).toBe("0.96");
  expect(getComputedStyle(dialog).transform).toBe("none");
  expect(getComputedStyle(dialog, "::backdrop").opacity).toBe("0");
  expect(middle(dialog)[0]).toBeCloseTo(450, 0);
  expect(middle(dialog)[1]).toBeCloseTo(350, 0);
  motion!.finish();
  ground!.finish();

  // It closes as it always has: on the spot.
  await settle();
  await userEvent.keyboard("{Escape}");
  await expect.element(dialog).not.toHaveAttribute("open");
  expect(getComputedStyle(dialog).display).toBe("none");
});

test("the in-app switch stills the ground behind a native dialog too", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  const dialog = await nativeDialogs[0]!.open();
  expect(named(dialog, "::backdrop")).toEqual([]);
  expect(getComputedStyle(dialog, "::backdrop").opacity).toBe("1");
});
