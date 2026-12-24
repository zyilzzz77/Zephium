import type { PeekLayoutView, PeekRect, PeekView, TabView } from "$shared/ipc/bindings";
import { acceptMiniTab } from "./mini-model";

export type Rect = { x: number; y: number; width: number; height: number };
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

/** The tab to show for a view: the newer of it and the one already shown. */
export function tabOf(current: TabView | null, next: PeekView): TabView | null {
  const tab = next.mini.tab;
  if (!tab || !current || current.id !== tab.id) return tab;
  return acceptMiniTab(current, tab) ? tab : current;
}

export const secure = (url: string | null) => url?.startsWith("https://") ?? false;

/** Where a flying card is: its middle, and its size against the one it rests at. */
export type Pose = { x: number; y: number; scale: number };
/** A frame of its flight, for a box drawn from its own corner. */
export type FlightFrame = { transform: string; opacity: number };

/** A card no bigger than the link it comes from. */
const SEED = 0.08;
const FRAMES = 48;
/** How far its way bends, and no further than this. */
const BEND = 0.4;
const MOST_BEND = 30;

export const seed = (from: Point): Pose => ({ ...from, scale: SEED });
export const rest = (card: Rect): Pose => ({
  x: card.x + card.width / 2,
  y: card.y + card.height / 2,
  scale: 1,
});
/** Where a box drawn at `card` is seen while `matrix` moves it. */
export const posed = (card: Rect, matrix: { a: number; e: number; f: number }): Pose => ({
  x: card.x + matrix.e + (matrix.a * card.width) / 2,
  y: card.y + matrix.f + (matrix.a * card.height) / 2,
  scale: matrix.a,
});

export const within = (area: Rect, { x, y }: Point) =>
  x >= area.x && x <= area.x + area.width && y >= area.y && y <= area.y + area.height;

/** A spring let go at rest: quick off the mark, past its place by a hundredth
 *  part, and still at 1. */
export function sprung(t: number): number {
  if (t <= 0) return 0;
  if (t >= 1) return 1;
  const [damping, speed] = [0.8, 9];
  const turn = speed * Math.sqrt(1 - damping * damping);
  const swing = Math.cos(turn * t) + ((damping * speed) / turn) * Math.sin(turn * t);
  return 1 - Math.exp(-damping * speed * t) * swing;
}

/** The way out: gone from its place at once, and slowing as it closes. */
export const drawnIn = (t: number) => 1 - (1 - Math.max(0, Math.min(1, t))) ** 4;

/**
 * The card's way between two poses, a little bent towards where `area` has
 * more room, as something thrown goes. `seen` says how solid it is on the way.
 */
export function flight(
  card: Rect,
  area: Rect,
  [from, to]: [Pose, Pose],
  pace: (t: number) => number,
  seen: (gone: number) => number,
): FlightFrame[] {
  const above = Math.min(from.y, to.y) - area.y;
  const below = area.y + area.height - Math.max(from.y, to.y);
  const room = Math.max(0, above, below);
  const far = Math.hypot(to.x - from.x, to.y - from.y);
  const bend = Math.min(far * BEND, MOST_BEND, room * 0.6) * (below > above ? 1 : -1);
  return Array.from({ length: FRAMES + 1 }, (_, index) => {
    const gone = pace(index / FRAMES);
    const scale = from.scale + (to.scale - from.scale) * gone;
    const x = from.x + (to.x - from.x) * gone;
    const y = from.y + (to.y - from.y) * gone + bend * (1 - (2 * gone - 1) ** 2);
    const left = x - (scale * card.width) / 2 - card.x;
    const top = y - (scale * card.height) / 2 - card.y;
    return {
      transform: `translate(${left.toFixed(2)}px, ${top.toFixed(2)}px) scale(${scale.toFixed(4)})`,
      opacity: Math.max(0, Math.min(1, seen(gone))),
    };
  });
}
