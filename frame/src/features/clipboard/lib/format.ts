import type { ClipboardItem } from "$shared/ipc/bindings";
import * as m from "$shared/i18n/messages";
import { formatLocale } from "$shared/lib/format-locale";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** How long before `now` (milliseconds) a moment in Unix seconds was, in
 *  words: "2 minutes ago". */
export function relativeTime(at: number, now: number): string {
  const ago = Math.max(0, now - at * 1000);
  if (ago < MINUTE) return m.clipboard_just_now();
  const words = new Intl.RelativeTimeFormat(formatLocale(), { numeric: "auto" });
  if (ago < HOUR) return words.format(-Math.floor(ago / MINUTE), "minute");
  if (ago < DAY) return words.format(-Math.floor(ago / HOUR), "hour");
  return words.format(-Math.floor(ago / DAY), "day");
}

/** The local date and time of a moment in Unix seconds: "23 Dec 2026, 13:35". */
export function exactTime(at: number): string {
  return new Intl.DateTimeFormat(formatLocale(), {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(at * 1000);
}

function bytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1023.5) return `${Math.round(size / 1024)} KB`;
  return `${(size / 1024 / 1024).toFixed(1)} MB`;
}

/** Characters and lines of a text; pixels and file size of a picture. */
export function measure(item: ClipboardItem): string {
  if (item.image !== null) return `${item.width ?? 0}×${item.height ?? 0}, ${bytes(item.bytes)}`;
  const number = new Intl.NumberFormat(formatLocale());
  const chars = m.clipboard_characters({ count: number.format(item.chars ?? 0) });
  const lines = item.lines ?? 1;
  return lines > 1 ? `${chars}, ${m.clipboard_lines({ count: number.format(lines) })}` : chars;
}

// Sealed on disk; `.png` only until a start has sealed what was there before.
const FILE = /^[0-9a-f]{64}(?:\.thumb)?\.(?:sealed|png)$/u;

/** Where chrome reads a stored picture; Rust opens it in memory and serves it
 *  to the main window only. The feature exists on Windows alone, so this is
 *  its form there. */
export function pictureUrl(file: string | null): string | null {
  return file !== null && FILE.test(file)
    ? `http://zephium-media.localhost/clipboard/${file}`
    : null;
}
