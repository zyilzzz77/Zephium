import { describe, expect, it } from "vitest";
import {
  drawnIn,
  EDGES,
  flight,
  LEAST,
  loosened,
  moved,
  placed,
  posed,
  rest,
  secure,
  seed,
  sprung,
  within,
} from "../lib/peek-model";

const layout = {
  area: { x: 240, y: 8, width: 1000, height: 800 },
  card: { x: 330, y: 72, width: 820, height: 672 },
  page: { x: 336, y: 116, width: 808, height: 622 },
  floating: { x: 330, y: 72, width: 820, height: 672 },
};

describe("the lock in a link preview's bar", () => {
  it("calls only https secure", () => {
    expect(secure("https://a.test/")).toBe(true);
    for (const url of ["http://a.test/", "", null]) expect(secure(url)).toBe(false);
  });
});

describe("holding a link preview", () => {
  const { area } = layout;
  const card = { x: 340, y: 108, width: 500, height: 400 };
  const far = 5000;
  const inside = (rect: typeof card) =>
    rect.x >= area.x &&
    rect.y >= area.y &&
    rect.x + rect.width <= area.x + area.width &&
    rect.y + rect.height <= area.y + area.height;

  it("moves by its bar and never leaves the area", () => {
    expect(moved(card, area, "bar", { x: 30, y: -20 })).toEqual({ ...card, x: 370, y: 88 });
    for (const [x, y] of [
      [far, far],
      [-far, -far],
      [far, -far],
    ] as const) {
      const at = moved(card, area, "bar", { x, y });
      expect(inside(at)).toBe(true);
      expect([at.width, at.height]).toEqual([500, 400]);
    }
  });

  it("resizes from every edge, the opposite one staying where it is", () => {
    for (const edge of EDGES) {
      for (const by of [
        { x: 40, y: 40 },
        { x: -40, y: -40 },
        { x: far, y: far },
        { x: -far, y: -far },
      ]) {
        const at = moved(card, area, edge, by);
        expect(inside(at), edge).toBe(true);
        expect(at.width).toBeGreaterThanOrEqual(LEAST.width);
        expect(at.height).toBeGreaterThanOrEqual(LEAST.height);
        if (edge.includes("w")) expect(at.x + at.width).toBe(card.x + card.width);
        else expect(at.x).toBe(card.x);
        if (edge.includes("n")) expect(at.y + at.height).toBe(card.y + card.height);
        else expect(at.y).toBe(card.y);
        if (!/[ew]/.test(edge)) expect(at.width).toBe(card.width);
        if (!/[ns]/.test(edge)) expect(at.height).toBe(card.height);
      }
    }
    expect(moved(card, area, "se", { x: 10, y: 20 })).toEqual({
      ...card,
      width: 510,
      height: 420,
    });
  });

  it("floats under the pointer when taken from the filled bar", () => {
    const full = { ...layout, card: area, floating: card };
    const at = loosened(full, { x: area.x + area.width / 2, y: 20 });
    expect(at).toEqual({ x: area.x + area.width / 2 - 250, y: area.y, width: 500, height: 400 });
  });

  it("is told to native from the corner of the area in whole pixels", () => {
    expect(placed({ x: 250.4, y: 8, width: 500.6, height: 400 }, area)).toEqual([10, 0, 501, 400]);
  });
});

describe("the card's flight", () => {
  const { area, card } = layout;
  const read = (transform: string) => {
    const [x = 0, y = 0, scale = 0] = (transform.match(/-?[\d.]+/gu) ?? []).map(Number);
    return posed(card, { a: scale, e: x, f: y });
  };

  it("starts small on the link and rests exactly in its place", () => {
    const link = { x: 400, y: 700 };
    const frames = flight(card, area, [seed(link), rest(card)], sprung, (gone) => gone * 5);
    const start = read(frames[0]!.transform);
    expect(start.x).toBeCloseTo(link.x, 0);
    expect(start.y).toBeCloseTo(link.y, 0);
    expect(start.scale).toBeLessThan(0.1);
    expect(frames[0]!.opacity).toBe(0);
    expect(frames.at(-1)).toEqual({
      transform: "translate(0.00px, 0.00px) scale(1.0000)",
      opacity: 1,
    });
  });

  it("bends towards the roomier side, and never by much", () => {
    for (const [y, side] of [
      [100, 1],
      [760, -1],
    ] as const) {
      const from = seed({ x: 300, y });
      const to = rest(card);
      const bent = flight(
        card,
        area,
        [from, to],
        (t) => t,
        () => 1,
      ).map((frame, index) => {
        const straight = from.y + ((to.y - from.y) * index) / 48;
        return (read(frame.transform).y - straight) * side;
      });
      expect(Math.max(...bent)).toBeGreaterThan(5);
      expect(Math.max(...bent)).toBeLessThanOrEqual(31);
      expect(Math.min(...bent)).toBeGreaterThan(-1);
    }
  });

  it("springs past its place by next to nothing, and goes out without turning back", () => {
    const share = Array.from({ length: 101 }, (_, index) => index / 100);
    expect(sprung(0)).toBe(0);
    expect(sprung(1)).toBe(1);
    expect(Math.max(...share.map(sprung))).toBeLessThan(1.02);
    expect(Math.abs(sprung(0.99) - 1)).toBeLessThan(0.003);
    const out = share.map(drawnIn);
    expect(out).toEqual([...out].sort((a, b) => a - b));
    expect([drawnIn(0), drawnIn(1)]).toEqual([0, 1]);
  });

  it("only takes a link that lies on the pages", () => {
    expect(within(area, { x: 240, y: 8 })).toBe(true);
    expect(within(area, { x: 239, y: 400 })).toBe(false);
    expect(within(area, { x: 600, y: 809 })).toBe(false);
  });
});
