import { afterEach, describe, expect, it, vi } from "vitest";
import "$styles/global.css";
import { curve, duration, leave } from "../motion";

const node = document.createElement("div");
afterEach(() => {
  delete document.documentElement.dataset.reduceMotion;
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

describe("leaving", () => {
  it("fades and drops for as long as the fast token says, on the exit curve", () => {
    const { duration: ms, easing, css } = leave(node);
    expect(ms).toBe(120);
    expect(ms).toBe(duration("fast"));
    expect(easing).toBe(curve("exit"));
    expect(css?.(1, 0)).toBe("opacity: 1; translate: 0 0px");
    expect(css?.(0.25, 0.75)).toBe("opacity: 0.25; translate: 0 3px");
    expect(leave(node, { y: 0 }).css?.(0, 1)).toBe("opacity: 0; translate: 0 0px");
  });

  it("is over at once with less motion or in a hidden window", () => {
    document.documentElement.dataset.reduceMotion = "true";
    expect(leave(node)).toEqual({ duration: 0 });
    delete document.documentElement.dataset.reduceMotion;
    vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    expect(leave(node)).toEqual({ duration: 0 });
  });

  it("reads the curve the stylesheet has", () => {
    // cubic-bezier(0.4, 0, 1, 1): slow to start, so what leaves is seen going.
    expect(curve("exit")(0)).toBe(0);
    expect(curve("exit")(1)).toBe(1);
    expect(curve("exit")(0.5)).toBeLessThan(0.4);
    expect(curve("emphasized")(0.3)).toBeGreaterThan(0.8);
  });
});

describe("less motion", () => {
  it("does not hold back a row that would have waited its turn", () => {
    document.documentElement.dataset.reduceMotion = "true";
    const row = document.createElement("div");
    row.style.cssText = "animation: none 200ms 900ms; transition: opacity 200ms 300ms";
    document.body.append(row);
    const style = getComputedStyle(row);
    expect(style.animationDelay).toBe("0s");
    expect(Number.parseFloat(style.animationDuration)).toBeLessThan(0.001);
    // Hover intent waits on a transition's delay.
    expect(style.transitionDelay).toBe("0.3s");
  });
});
