import { describe, expect, it } from "vitest";
import { EDGES, LEAST, loosened, moved, placed, secure, surroundings } from "../lib/peek-model";

const layout = {
  area: { x: 240, y: 8, width: 1000, height: 800 },
  card: { x: 330, y: 72, width: 820, height: 672 },
  page: { x: 336, y: 116, width: 808, height: 622 },
  floating: { x: 330, y: 72, width: 820, height: 672 },
};

describe("the ground around a link preview", () => {
  it("covers the page area but never the previewed page", () => {
    const cuts = surroundings(layout);
    const size = (rect: { width: number; height: number }) => rect.width * rect.height;
    expect(cuts.reduce((sum, cut) => sum + size(cut), 0)).toBe(
      size(layout.area) - size(layout.page),
    );
    const { page } = layout;
    for (const cut of cuts)
      expect(
        cut.x < page.x + page.width &&
          page.x < cut.x + cut.width &&
          cut.y < page.y + page.height &&
          page.y < cut.y + cut.height,
      ).toBe(false);
  });

  it("leaves out sides with nothing to show", () => {
    expect(surroundings({ ...layout, page: layout.area })).toEqual([]);
  });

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
