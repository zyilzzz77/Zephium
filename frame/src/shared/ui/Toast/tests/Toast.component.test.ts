import "$styles/global.css";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import Toast from "../Toast.svelte";

describe("Toast", () => {
  it("announces errors as alerts and everything else as status", async () => {
    const danger = await render(Toast, { message: "Nope", tone: "danger", closeLabel: "Dismiss" });
    await expect.element(danger.getByRole("alert")).toHaveTextContent("Nope");
    await danger.unmount();

    const ok = await render(Toast, { message: "Saved", tone: "success", closeLabel: "Dismiss" });
    await expect.element(ok.getByRole("status")).toHaveTextContent("Saved");
  });

  it("runs its action and dismisses on request", async () => {
    const onaction = vi.fn();
    const onclose = vi.fn();
    const screen = await render(Toast, {
      message: "Restart to apply",
      actionLabel: "Restart now",
      closeLabel: "Dismiss",
      onaction,
      onclose,
    });
    await screen.getByRole("button", { name: "Restart now" }).click();
    expect(onaction).toHaveBeenCalledTimes(1);
    await screen.getByRole("button", { name: "Dismiss" }).click();
    expect(onclose).toHaveBeenCalledTimes(1);
  });

  it("auto-dismisses only when given a duration", async () => {
    const onclose = vi.fn();
    await render(Toast, { message: "Quick", duration: 60, closeLabel: "Dismiss", onclose });
    await vi.waitFor(() => expect(onclose).toHaveBeenCalledTimes(1));

    const sticky = vi.fn();
    await render(Toast, { message: "Stays", closeLabel: "Dismiss", onclose: sticky });
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(sticky).not.toHaveBeenCalled();
  });

  it("stands still from its first frame while what it says arrives, once", async () => {
    const seen: Element[] = [];
    const note = (event: Event) => seen.push(event.target as Element);
    document.addEventListener("animationstart", note);
    onTestFinished(() => document.removeEventListener("animationstart", note));
    const screen = await render(Toast, {
      message: "Saved",
      actionLabel: "Open",
      closeLabel: "Dismiss",
      onaction: () => {},
      onclose: () => {},
    });
    const box = screen.getByRole("status").element();
    const style = getComputedStyle(box);
    expect(box.getAnimations()).toEqual([]);
    expect(style.animationName).toBe("none");
    expect(style.opacity).toBe("1");
    const { left, right } = box.getBoundingClientRect();
    expect((left + right) / 2).toBeCloseTo(window.innerWidth / 2, 0);

    const parts = [...box.children];
    expect(parts).toHaveLength(3);
    await vi.waitFor(() => expect(seen).toEqual(parts));
    await screen.rerender({ message: "Saved again" });
    await expect.element(screen.getByRole("status")).toHaveTextContent("Saved again");
    await Promise.all(parts.flatMap((part) => part.getAnimations().map((run) => run.finished)));
    expect(seen).toEqual(parts);
    // Nothing stays behind that would hold a fixed child to the box.
    for (const part of parts) expect(getComputedStyle(part).translate).toBe("none");
  });
});
