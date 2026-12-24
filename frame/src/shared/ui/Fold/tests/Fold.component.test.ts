import "$styles/global.css";
import { afterEach, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import FoldHost from "./FoldHost.svelte";

/** The block and the 20px it keeps above and below. */
const FULL = 200;

afterEach(() => {
  delete document.documentElement.dataset.reduceMotion;
  vi.restoreAllMocks();
});

const frame = () => new Promise((done) => requestAnimationFrame(done));

async function setup(bottom = false) {
  const screen = await render(FoldHost, { bottom });
  const press = (name: string) =>
    (screen.getByRole("button", { name }).element() as HTMLButtonElement).click();
  const fold = () => screen.container.querySelector<HTMLElement>(".ui-fold");
  const height = () => fold()?.getBoundingClientRect().height ?? 0;
  /** The height at each frame until it is at rest, open or gone. */
  const travel = async () => {
    const heights: number[] = [];
    do {
      await frame();
      heights.push(height());
    } while (fold()?.getAnimations().length);
    return heights;
  };
  return { screen, press, fold, height, travel };
}

const between = (heights: number[]) => heights.filter((h) => h > 0.5 && h < FULL - 0.5);

test("unfolds and folds up through the heights between, then is gone", async () => {
  const { screen, press, fold, height, travel } = await setup();
  const after = screen.getByTestId("after").element();
  const closedAt = after.getBoundingClientRect().top;

  press("Open");
  const opening = between(await travel());
  expect(opening.length).toBeGreaterThan(1);
  expect(opening).toEqual(opening.toSorted((a, b) => a - b));
  expect(height()).toBe(FULL);
  // Nothing is cut once it is still, so a focus ring or a menu may reach out.
  expect(getComputedStyle(fold()!).overflowY).toBe("visible");

  press("Close");
  await expect.poll(() => fold()?.inert).toBe(true);
  const closing = between(await travel());
  expect(closing.length).toBeGreaterThan(1);
  expect(closing).toEqual(closing.toSorted((a, b) => b - a));
  await expect.poll(fold).toBeNull();
  // The space around the content went with it, so nothing jumps at the end.
  expect(after.getBoundingClientRect().top).toBe(closedAt);
});

test("a field takes the focus at once, and is in view when the block is open", async () => {
  const { screen, press, height, travel } = await setup(true);
  press("Open");
  await expect.poll(() => document.activeElement?.tagName).toBe("INPUT");
  expect(height()).toBeLessThan(FULL);
  await travel();
  const field = screen.getByLabelText("Token").element();
  const view = screen.container.querySelector(".scroller")!.getBoundingClientRect();
  await expect
    .poll(() => field.getBoundingClientRect().bottom)
    .toBeLessThanOrEqual(view.bottom + 0.5);
});

test("opened again while it closes, it turns back from where it is", async () => {
  const { screen, press, fold, height, travel } = await setup();
  press("Open");
  await travel();
  const first = fold();
  press("Close");
  const leaving = () =>
    fold()
      ?.getAnimations()
      .find((run) => run.effect?.getTiming().duration === 120);
  while (!leaving()) await frame();
  // Held half way, so a slow machine sees the same thing.
  leaving()!.pause();
  leaving()!.currentTime = 60;
  const from = height();
  expect(from).toBeGreaterThan(0);
  expect(from).toBeLessThan(FULL);

  press("Open");
  await expect.element(screen.getByLabelText("Token")).toHaveFocus();
  const back = await travel();
  expect(Math.min(...back)).toBeGreaterThanOrEqual(from - 0.5);
  expect(height()).toBe(FULL);
  expect(fold()).toBe(first);
  expect(first?.inert).toBe(false);
});

test.each(["less motion", "a hidden window"])("%s opens and closes at once", async (why) => {
  if (why === "less motion") document.documentElement.dataset.reduceMotion = "true";
  else vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  const animate = vi.spyOn(Element.prototype, "animate");
  const { press, fold, height } = await setup();
  press("Open");
  await expect.poll(fold).not.toBeNull();
  expect(height()).toBe(FULL);
  press("Close");
  await expect.poll(fold).toBeNull();
  expect(animate).not.toHaveBeenCalled();
});
