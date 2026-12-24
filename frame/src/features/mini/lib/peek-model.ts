import type { PeekLayoutView, PeekRect, PeekView, TabView } from "$shared/ipc/bindings";
import { acceptMiniTab } from "./mini-model";

export type Rect = { x: number; y: number; width: number; height: number };
export type Cut = Rect & { radius: number };
export type Layout = { area: Rect; card: Rect; page: Rect; floating: Rect };

/** Native numbers arrive as possibly missing; a missing one is no size. */
const rect = (from: PeekRect): Rect => ({
  x: from.x ?? 0,
  y: from.y ?? 0,
  width: from.width ?? 0,
  height: from.height ?? 0,
});
export const layoutOf = (from: PeekLayoutView | null | undefined): Layout | null =>
  from
    ? {
        area: rect(from.area),
        card: rect(from.card),
        page: rect(from.page),
        floating: rect(from.floating),
      }
    : null;

/** The least a card can be made. `PEEK_MIN` in zephium-core holds it too. */
export const LEAST = { width: 360, height: 280 };
/** What the person holds: the bar, or the edges named by compass letters. */
export const EDGES = ["n", "s", "e", "w", "ne", "nw", "se", "sw"] as const;
export type Hold = "bar" | (typeof EDGES)[number];
type Point = { x: number; y: number };

const between = (value: number, least: number, most: number) =>
  Math.max(least, Math.min(value, Math.max(least, most)));

/** One side of the card: where it starts and how long it is. */
function side(
  start: number,
  length: number,
  by: number,
  hold: "both" | "start" | "end" | null,
  from: number,
  room: number,
  smallest: number,
): [number, number] {
  const least = Math.min(smallest, room);
  const end = start + length;
  if (hold === "both") return [between(start + by, from, from + room - length), length];
  if (hold === "start") {
    const next = between(start + by, from, end - least);
    return [next, end - next];
  }
  if (hold === "end") return [start, between(length + by, least, from + room - start)];
  return [start, length];
}

/** The card once what is held of it moved `by`, whole inside `area`. */
export function moved(card: Rect, area: Rect, hold: Hold, by: Point): Rect {
  const along = (first: string, last: string) =>
    hold === "bar" ? "both" : hold.includes(first) ? "start" : hold.includes(last) ? "end" : null;
  const [x, width] = side(
    card.x,
    card.width,
    by.x,
    along("w", "e"),
    area.x,
    area.width,
    LEAST.width,
  );
  const [y, height] = side(
    card.y,
    card.height,
    by.y,
    along("n", "s"),
    area.y,
    area.height,
    LEAST.height,
  );
  return { x, y, width, height };
}

/** The floating card under a pointer that took hold of the filled one's bar:
 *  as far along the bar as it was. */
export function loosened({ card, floating }: Layout, at: Point): Rect {
  const along = card.width > 0 ? (at.x - card.x) / card.width : 0;
  return { ...floating, x: at.x - along * floating.width, y: card.y };
}

/** A card as native takes it: whole pixels from the corner of the area. */
export const placed = (card: Rect, area: Rect): [number, number, number, number] => [
  Math.max(0, Math.round(card.x - area.x)),
  Math.max(0, Math.round(card.y - area.y)),
  Math.round(card.width),
  Math.round(card.height),
];

/** The parts of the page area around the previewed page: what the chrome
 *  shows of itself there. They never reach over the page. */
export function surroundings({ area, page }: Layout): Cut[] {
  const right = page.x + page.width;
  const bottom = page.y + page.height;
  const areaRight = area.x + area.width;
  const areaBottom = area.y + area.height;
  return [
    { x: area.x, y: area.y, width: area.width, height: page.y - area.y, radius: 0 },
    { x: area.x, y: bottom, width: area.width, height: areaBottom - bottom, radius: 0 },
    { x: area.x, y: page.y, width: page.x - area.x, height: page.height, radius: 0 },
    { x: right, y: page.y, width: areaRight - right, height: page.height, radius: 0 },
  ].filter((cut) => cut.width > 0 && cut.height > 0);
}

/** The tab to show for a view: the newer of it and the one already shown. */
export function tabOf(current: TabView | null, next: PeekView): TabView | null {
  const tab = next.mini.tab;
  if (!tab || !current || current.id !== tab.id) return tab;
  return acceptMiniTab(current, tab) ? tab : current;
}

export const secure = (url: string | null) => url?.startsWith("https://") ?? false;
