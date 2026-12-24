import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "$styles/global.css";
import "$shared/ui/Menu/surface.css";
import { airspaceCut, installAirspaceCuts } from "../airspace.svelte";

type Cut = { x: number; y: number; width: number; height: number; radius: number };
const native = vi.hoisted(() => ({ cuts: vi.fn(async () => true) }));
vi.mock("$shared/ipc/bindings", () => ({ commands: { airspaceCuts: native.cuts } }));

const calls = () => native.cuts.mock.calls as unknown as [string, Cut[]][];
const last = (key: string) => calls().findLast(([name]) => name === key)?.[1];
const drawn = async (frames = 2) => {
  for (let i = 0; i < frames; i += 1) await new Promise(requestAnimationFrame);
};

function panel(style = "") {
  const node = document.createElement("div");
  node.style.cssText = `position: fixed; left: 100px; top: 80px; width: 200px; height: 100px; ${style}`;
  document.body.append(node);
  return node;
}

const open: { destroy(): void }[] = [];
function cut(node: HTMLElement, key: string) {
  const action = airspaceCut(node, { key, active: true, radius: 18 });
  open.push(action);
  return action;
}

beforeEach(() => native.cuts.mockClear());
afterEach(() => {
  for (const action of open.splice(0)) action.destroy();
  document.body.replaceChildren();
});

const RESTING = [{ x: 100, y: 80, width: 200, height: 100, radius: 18 }];

describe("a popover's cut", () => {
  it.each([
    ["center", { scale: "0.9", translate: "0 -6px" }],
    ["top right", { scale: "0.96", translate: "4px 6px" }],
    ["0 0", { scale: "0.5 0.8", translate: "none" }],
  ])("has its final size from the first frame, grown from %s", async (origin, from) => {
    const node = panel(`transform-origin: ${origin}`);
    const motion = node.animate([from, { scale: "1", translate: "0 0" }], 60_000);
    cut(node, "grow");
    await drawn();
    const [first] = last("grow") ?? [];
    expect(first?.x).toBeCloseTo(100, 1);
    expect(first?.y).toBeCloseTo(80, 1);
    expect(first?.width).toBeCloseTo(200, 1);
    expect(first?.height).toBeCloseTo(100, 1);
    motion.cancel();
  });

  it("is measured again when motion of another kind ends", async () => {
    const sheet = document.createElement("style");
    sheet.textContent = "@keyframes slide { from { transform: translateY(40px) } }";
    document.head.append(sheet);
    const node = panel("animation: slide 80ms linear");
    cut(node, "slide");
    await drawn();
    expect(last("slide")?.[0]?.y).toBeGreaterThan(80);
    await vi.waitFor(() => expect(last("slide")).toEqual(RESTING));
    sheet.remove();
  });

  it("outlives an older one that shared its key and leaves later", async () => {
    const older = cut(panel(), "toast");
    await drawn();
    expect(last("toast")).toEqual(RESTING);
    const newer = cut(panel("height: 60px"), "toast");
    await drawn();
    const next = [{ ...RESTING[0], height: 60 }];
    expect(last("toast")).toEqual(next);
    const sent = calls().length;
    older.destroy();
    await drawn();
    expect(calls().length).toBe(sent);
    newer.destroy();
    expect(last("toast")).toEqual([]);
  });

  it("goes back to the older one when the newer leaves first", async () => {
    const older = cut(panel(), "toast");
    await drawn();
    const newer = cut(panel("height: 60px"), "toast");
    await drawn();
    newer.destroy();
    expect(last("toast")).toEqual(RESTING);
    older.destroy();
    expect(last("toast")).toEqual([]);
  });

  it("ends at once when told to, and not twice", async () => {
    const node = panel();
    const action = cut(node, "told");
    await drawn();
    action.update({ key: "told", active: false });
    expect(last("told")).toEqual([]);
    const sent = calls().length;
    action.destroy();
    expect(calls().length).toBe(sent);
  });

  it("moves with its key", async () => {
    const node = panel();
    const action = cut(node, "one");
    await drawn();
    action.update({ key: "two", active: true, radius: 18 });
    await drawn();
    expect(last("one")).toEqual([]);
    expect(last("two")).toEqual(RESTING);
  });
});

describe("the shared cuts", () => {
  it("take an opening panel at its final size and drop a closing one at once", async () => {
    const dispose = installAirspaceCuts();
    const node = panel("min-width: 0; max-width: none");
    node.className = "ui-disclosure-panel";
    node.dataset.open = "false";
    await drawn();
    expect(last("popovers")).toBeUndefined();
    node.dataset.open = "true";
    await drawn(3);
    expect(node.getAnimations().length).toBeGreaterThan(0);
    const [first] = last("popovers") ?? [];
    expect(first?.width).toBeCloseTo(200, 1);
    expect(first?.y).toBeCloseTo(80, 1);
    node.dataset.open = "false";
    await drawn(3);
    expect(last("popovers")).toEqual([]);
    dispose();
  });
});
