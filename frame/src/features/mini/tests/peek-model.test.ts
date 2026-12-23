import { describe, expect, it } from "vitest";
import { secure, surroundings } from "../lib/peek-model";

const layout = {
  area: { x: 240, y: 8, width: 1000, height: 800 },
  card: { x: 330, y: 72, width: 820, height: 672 },
  page: { x: 336, y: 116, width: 808, height: 622 },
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
