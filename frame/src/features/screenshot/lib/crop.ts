/** The part of a picture to keep, in the picture's own whole pixels. */
export type Box = { x: number; y: number; width: number; height: number };
export type Size = { width: number; height: number };
/** Which edges a handle moves: any of n, s, e and w. */
export type Handle = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
export type RatioName = "free" | "16:9" | "4:3" | "1:1";

export const HANDLES: readonly Handle[] = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
export const RATIOS: Record<RatioName, number | null> = {
  free: null,
  "16:9": 16 / 9,
  "4:3": 4 / 3,
  "1:1": 1,
};
/** The least a side can be. */
export const MIN_SIDE = 8;

const clamp = (value: number, low: number, high: number) =>
  Math.min(Math.max(value, low), Math.max(low, high));

/** Whole pixels inside the picture, at least the smallest box. */
function settle(box: Box, bounds: Size): Box {
  const least = {
    width: Math.min(MIN_SIDE, bounds.width),
    height: Math.min(MIN_SIDE, bounds.height),
  };
  const width = Math.round(clamp(box.width, least.width, bounds.width));
  const height = Math.round(clamp(box.height, least.height, bounds.height));
  return {
    x: Math.round(clamp(box.x, 0, bounds.width - width)),
    y: Math.round(clamp(box.y, 0, bounds.height - height)),
    width,
    height,
  };
}

/** The largest size of this ratio no wider or taller than `size`. */
function within(size: Size, ratio: number): Size {
  return size.width / size.height > ratio
    ? { width: size.height * ratio, height: size.height }
    : { width: size.width, height: size.width / ratio };
}

/** The box between where a drag began and where it is now. */
export function draw(
  from: { x: number; y: number },
  to: { x: number; y: number },
  bounds: Size,
  ratio: number | null,
): Box {
  const start = { x: clamp(from.x, 0, bounds.width), y: clamp(from.y, 0, bounds.height) };
  const end = { x: clamp(to.x, 0, bounds.width), y: clamp(to.y, 0, bounds.height) };
  const [left, up] = [end.x < start.x, end.y < start.y];
  let size = { width: Math.abs(end.x - start.x), height: Math.abs(end.y - start.y) };
  if (ratio !== null) {
    // The longer way leads, as far as the picture goes in that direction.
    const wanted =
      size.width / ratio > size.height
        ? { width: size.width, height: size.width / ratio }
        : { width: size.height * ratio, height: size.height };
    const room = {
      width: left ? start.x : bounds.width - start.x,
      height: up ? start.y : bounds.height - start.y,
    };
    size = within(
      {
        width: Math.max(1, Math.min(wanted.width, room.width)),
        height: Math.max(1, Math.min(wanted.height, room.height)),
      },
      ratio,
    );
  }
  return settle(
    {
      x: left ? start.x - size.width : start.x,
      y: up ? start.y - size.height : start.y,
      ...size,
    },
    bounds,
  );
}

export const move = (box: Box, dx: number, dy: number, bounds: Size): Box =>
  settle({ ...box, x: box.x + dx, y: box.y + dy }, bounds);

/** Moves the handle's edges; the ones across from them stay where they are. */
export function resize(
  box: Box,
  handle: Handle,
  dx: number,
  dy: number,
  bounds: Size,
  ratio: number | null,
): Box {
  const has = (edge: string) => handle.includes(edge);
  let left = box.x;
  let top = box.y;
  let right = box.x + box.width;
  let bottom = box.y + box.height;
  if (has("w")) left = clamp(left + dx, 0, right - MIN_SIDE);
  if (has("e")) right = clamp(right + dx, left + MIN_SIDE, bounds.width);
  if (has("n")) top = clamp(top + dy, 0, bottom - MIN_SIDE);
  if (has("s")) bottom = clamp(bottom + dy, top + MIN_SIDE, bounds.height);
  if (ratio === null)
    return settle({ x: left, y: top, width: right - left, height: bottom - top }, bounds);

  // The edge pulled leads; at a corner, the one pulled further.
  const sideways = has("e") || has("w");
  const upright = has("n") || has("s");
  const width = right - left;
  const height = bottom - top;
  const byWidth = sideways && (!upright || width / ratio >= height);
  const wanted = byWidth ? { width, height: width / ratio } : { width: height * ratio, height };
  // Room from the edge that stays; a side pulled alone grows both ways.
  const anchorX = has("w") ? right : box.x;
  const anchorY = has("n") ? bottom : box.y;
  const room = {
    width: has("w") ? anchorX : bounds.width - anchorX,
    height: has("n") ? anchorY : bounds.height - anchorY,
  };
  const size = within(
    { width: Math.min(wanted.width, room.width), height: Math.min(wanted.height, room.height) },
    ratio,
  );
  return settle(
    {
      x: has("w") ? anchorX - size.width : anchorX,
      y: has("n") ? anchorY - size.height : anchorY,
      ...size,
    },
    bounds,
  );
}

/** A box of exactly the size typed, as far as the picture allows it. With a
 *  ratio the side typed leads and the other follows. */
export function sized(
  box: Box,
  side: "width" | "height",
  value: number,
  bounds: Size,
  ratio: number | null,
): Box {
  if (!Number.isFinite(value)) return box;
  let size: Size = { width: box.width, height: box.height, [side]: Math.max(MIN_SIDE, value) };
  if (ratio !== null) {
    size =
      side === "width"
        ? { width: size.width, height: size.width / ratio }
        : { width: size.height * ratio, height: size.height };
    size = within(
      { width: Math.min(size.width, bounds.width), height: Math.min(size.height, bounds.height) },
      ratio,
    );
  }
  return settle({ x: box.x, y: box.y, ...size }, bounds);
}

/** The box brought to a ratio around its own middle. */
export function reshaped(box: Box, ratio: number | null, bounds: Size): Box {
  if (ratio === null) return box;
  const size = within({ width: box.width, height: box.height }, ratio);
  return settle(
    {
      x: box.x + (box.width - size.width) / 2,
      y: box.y + (box.height - size.height) / 2,
      ...size,
    },
    bounds,
  );
}
