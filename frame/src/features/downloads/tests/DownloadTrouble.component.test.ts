import "$styles/global.css";
import { afterEach, expect, test } from "vitest";
import { render } from "vitest-browser-svelte";
import DownloadTrouble from "../components/DownloadTrouble.svelte";

afterEach(() => {
  delete document.documentElement.dataset.reduceMotion;
});

const frame = () => new Promise((done) => requestAnimationFrame(done));
const blocked = {
  error: "sign_in_check",
  site: "youtube",
  help: { vpn: "WARP", proxy: false, sign_in: "sent" as const },
};

async function setup(props: { fold?: boolean }) {
  const screen = await render(DownloadTrouble, { ...blocked, detail: "HTTP Error 429", ...props });
  const details = screen.container.querySelector("details")!;
  const summary = details.querySelector("summary")!;
  const text = details.querySelector<HTMLElement>(".detail")!;
  const height = () => details.getBoundingClientRect().height;
  /** Presses "Detail" and gives the height at each frame until it is at rest:
   *  moved, and the same five frames running. Chromium neither lists what runs on
   *  ::details-content in getAnimations() nor sends its transitionend out. */
  const press = async () => {
    const heights = [height()];
    summary.click();
    while (new Set(heights.slice(-5)).size > 1 || heights.at(-1) === heights[0]) {
      await frame();
      heights.push(height());
    }
    return heights;
  };
  // Drawn closed once, as it is before anyone can press it.
  await frame();
  await frame();
  return { screen, details, summary, text, height, press };
}

test("on the full page the detail opens and closes through the heights between", async () => {
  const { details, summary, height, press } = await setup({ fold: true });
  const closed = height();
  // Closed, it takes no more than its own label.
  expect(closed).toBe(summary.getBoundingClientRect().height);
  const opening = await press();
  const open = height();
  expect(details.open).toBe(true);
  expect(open).toBeGreaterThan(closed + 15);
  const between = (heights: number[]) =>
    heights.filter((h) => h > closed + 0.5 && h < open - 0.5).length;
  expect(between(opening)).toBeGreaterThan(1);

  const closing = await press();
  expect(details.open).toBe(false);
  expect(between(closing)).toBeGreaterThan(1);
  expect(height()).toBe(closed);
});

test("a closed detail is out of reach, before and after", async () => {
  const { text, press } = await setup({ fold: true });
  text.tabIndex = 0;
  const reachable = () => {
    text.focus();
    return document.activeElement === text;
  };
  expect(text.checkVisibility()).toBe(false);
  expect(reachable()).toBe(false);
  await press();
  expect(text.checkVisibility()).toBe(true);
  expect(reachable()).toBe(true);
  await press();
  expect(text.checkVisibility()).toBe(false);
  expect(reachable()).toBe(false);
});

test("over a web page the detail opens at once", async () => {
  const { summary, height } = await setup({});
  const closed = height();
  summary.click();
  const open = height();
  expect(open).toBeGreaterThan(closed + 15);
  await frame();
  expect(height()).toBe(open);
});

test("less motion opens the folding detail at once too", async () => {
  document.documentElement.dataset.reduceMotion = "true";
  const { height, press } = await setup({ fold: true });
  const closed = height();
  const heights = await press();
  const open = height();
  expect(open).toBeGreaterThan(closed + 15);
  expect(heights.filter((h) => h > closed + 0.5 && h < open - 0.5)).toEqual([]);
});

test("the tips fade in once, and an update does not play it again", async () => {
  const { screen } = await setup({ fold: true });
  const card = screen.container.querySelector<HTMLElement>(".trouble")!;
  const [fade] = card.getAnimations();
  expect(fade?.effect?.getTiming().duration).toBe(200);
  const frames = (fade?.effect as KeyframeEffect).getKeyframes();
  expect(frames[0]?.opacity).toBe("0");
  expect(frames[0]).not.toHaveProperty("translate");
  await fade?.finished;

  await screen.rerender({ detail: "HTTP Error 403", help: { ...blocked.help, vpn: null } });
  await expect.element(screen.getByText("HTTP Error 403")).toBeInTheDocument();
  expect(screen.container.querySelector(".trouble")).toBe(card);
  expect(card.getAnimations()).toEqual([]);
});
