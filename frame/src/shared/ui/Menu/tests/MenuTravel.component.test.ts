import "$styles/global.css";
import { afterEach, expect, test } from "vitest";
import { page, userEvent } from "vitest/browser";
import { render } from "vitest-browser-svelte";
import Select from "$shared/ui/Select";
import type { MenuEntry } from "../Menu.svelte";
import Host from "./MenuTravelHost.svelte";

const panels = () => [...document.querySelectorAll<HTMLElement>('.ui-menu[data-state="open"]')];

afterEach(async () => {
  for (let i = panels().length; i > 0; i -= 1) await userEvent.keyboard("{Escape}");
  await expect.poll(() => document.querySelector(".ui-menu")).toBeNull();
});

/** Holds an opening panel on its first frame. */
function first(panel: HTMLElement) {
  for (const motion of panel.getAnimations()) {
    motion.pause();
    motion.currentTime = 0;
  }
  const from = panel.getBoundingClientRect();
  const { scale, translate, transform } = getComputedStyle(panel);
  for (const motion of panel.getAnimations()) motion.finish();
  return { from, scale, translate, transform, rest: panel.getBoundingClientRect() };
}

const middle = (box: DOMRect) => ({ x: box.x + box.width / 2, y: box.y + box.height / 2 });

test.each([
  ["bottom", "0px -6px"],
  ["top", "0px 6px"],
  ["left", "6px"],
  ["right", "-6px"],
] as const)("a menu placed on the %s sets out from its trigger", async (side, travel) => {
  await page.viewport(800, 600);
  await render(Host, { side });
  await page.getByRole("button", { name: "Actions" }).click();
  await expect.poll(() => panels()[0]?.dataset.side).toBe(side);
  const opening = first(panels()[0]!);
  expect(opening.scale).toBe("0.96");
  expect(opening.translate).toBe(travel);
  // airspaceCut reads the two above; a transform would hide the resting box.
  expect(opening.transform).toBe("none");
  const trigger = middle(
    page.getByRole("button", { name: "Actions" }).element().getBoundingClientRect(),
  );
  const [from, rest] = [middle(opening.from), middle(opening.rest)];
  const axis = side === "left" || side === "right" ? "x" : "y";
  expect(Math.abs(from[axis] - trigger[axis])).toBeLessThan(Math.abs(rest[axis] - trigger[axis]));
});

test("a menu with no room on its side comes from the one it was flipped to", async () => {
  await page.viewport(800, 600);
  await render(Host, { side: "bottom", low: true });
  await page.getByRole("button", { name: "Actions" }).click();
  await expect.poll(() => panels()[0]?.dataset.side).toBe("top");
  expect(first(panels()[0]!).translate).toBe("0px 6px");
});

test("a submenu comes from the row beside it", async () => {
  await page.viewport(800, 600);
  const entries: MenuEntry[] = [
    { kind: "submenu", label: "More", entries: [{ kind: "item", id: "one", label: "One" }] },
  ];
  await render(Host, { side: "bottom", entries });
  await page.getByRole("button", { name: "Actions" }).click();
  await userEvent.keyboard("{ArrowDown}{ArrowRight}");
  await expect.poll(() => panels()[1]?.dataset.side).toBe("right");
  expect(first(panels()[1]!).translate).toBe("-6px");
});

test("a select grows from the row it opens on, without travel", async () => {
  await page.viewport(800, 600);
  await render(Select, { label: "Size", value: "a", options: [{ value: "a", label: "A" }] });
  await page.getByRole("button", { name: "Size" }).click();
  const opening = first(panels()[0]!);
  expect(opening.scale).toBe("0.97");
  expect(opening.translate).toBe("none");
  expect(opening.transform).toBe("none");
});
