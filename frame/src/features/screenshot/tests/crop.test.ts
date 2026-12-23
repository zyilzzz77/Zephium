import { describe, expect, it } from "vitest";
import {
  draw,
  HANDLES,
  MIN_SIDE,
  move,
  RATIOS,
  resize,
  reshaped,
  sized,
  type Box,
} from "../lib/crop";

const bounds = { width: 1600, height: 900 };
const box: Box = { x: 400, y: 200, width: 640, height: 360 };

function inside(result: Box) {
  expect(result.x).toBeGreaterThanOrEqual(0);
  expect(result.y).toBeGreaterThanOrEqual(0);
  expect(result.x + result.width).toBeLessThanOrEqual(bounds.width);
  expect(result.y + result.height).toBeLessThanOrEqual(bounds.height);
  for (const value of Object.values(result)) expect(Number.isInteger(value)).toBe(true);
}

describe("the crop box", () => {
  it("is drawn either way and stops at the picture's edge", () => {
    expect(draw({ x: 100, y: 100 }, { x: 300, y: 250 }, bounds, null)).toEqual({
      x: 100,
      y: 100,
      width: 200,
      height: 150,
    });
    expect(draw({ x: 300, y: 250 }, { x: 100, y: 100 }, bounds, null)).toEqual({
      x: 100,
      y: 100,
      width: 200,
      height: 150,
    });
    expect(draw({ x: 1500, y: 800 }, { x: 9000, y: 9000 }, bounds, null)).toEqual({
      x: 1500,
      y: 800,
      width: 100,
      height: 100,
    });
  });

  it("moves without changing size and never leaves the picture", () => {
    expect(move(box, 10, -20, bounds)).toEqual({ ...box, x: 410, y: 180 });
    expect(move(box, -5000, 5000, bounds)).toEqual({ ...box, x: 0, y: 540 });
  });

  it("moves only the edges of the handle that is pulled", () => {
    expect(resize(box, "e", 100, 999, bounds, null)).toEqual({ ...box, width: 740 });
    expect(resize(box, "nw", 40, 60, bounds, null)).toEqual({
      x: 440,
      y: 260,
      width: 600,
      height: 300,
    });
    // Pulled past the other edge it stops there instead of turning over.
    expect(resize(box, "w", 5000, 0, bounds, null)).toEqual({
      ...box,
      x: 1040 - MIN_SIDE,
      width: MIN_SIDE,
    });
  });

  it("keeps its shape and stays inside from every handle", () => {
    for (const ratio of [RATIOS["16:9"], RATIOS["4:3"], RATIOS["1:1"]]) {
      const start = reshaped(box, ratio, bounds);
      for (const handle of HANDLES)
        for (const [dx, dy] of [
          [90, 40],
          [-300, -300],
          [5000, 5000],
          [-5000, -5000],
        ] as const) {
          const result = resize(start, handle, dx, dy, bounds, ratio);
          inside(result);
          if (result.width > 60 && result.height > 60)
            expect(Math.abs(result.width / result.height / (ratio ?? 1) - 1)).toBeLessThan(0.03);
        }
    }
  });

  it("takes an exact size, as far as the picture allows it", () => {
    expect(sized(box, "width", 1280, bounds, null)).toEqual({ ...box, x: 320, width: 1280 });
    expect(sized(box, "width", 99_999, bounds, null)).toMatchObject({ x: 0, width: 1600 });
    expect(sized(box, "height", 1, bounds, null)).toMatchObject({ height: MIN_SIDE });
    expect(sized(box, "width", Number.NaN, bounds, null)).toEqual(box);
    expect(sized(box, "width", 1280, bounds, RATIOS["16:9"])).toMatchObject({
      width: 1280,
      height: 720,
    });
    // The side that cannot follow holds the other back.
    const square = sized(box, "width", 1600, bounds, 1);
    expect(square).toMatchObject({ width: 900, height: 900 });
    inside(square);
  });

  it("changes shape around its own middle", () => {
    const square = reshaped(box, 1, bounds);
    expect(square).toEqual({ x: 540, y: 200, width: 360, height: 360 });
    expect(reshaped(box, null, bounds)).toEqual(box);
  });
});
