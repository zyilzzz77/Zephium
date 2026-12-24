import "$styles/global.css";
import { beforeEach, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import { page, userEvent } from "vitest/browser";
import type { WorkServerRowV1 } from "$shared/ipc/bindings";
import { ConnectionsSession } from "$domain/connections";
import { ModelsSession } from "$domain/ai";
import { PROFILE, models } from "$shared/testing/work-models";
import AiProviderRow from "../components/AiProviderRow.svelte";
import AccountServer from "../components/account/AccountServer.svelte";
import ServerRow from "../components/connections/ServerRow.svelte";

vi.mock("$shared/ipc/bindings", async () => {
  const { mockBindings } = await import("$shared/testing/bindings");
  return mockBindings({});
});

beforeEach(() => page.viewport(1100, 1100));

const frame = () => new Promise((done) => requestAnimationFrame(done));

/** Presses Escape in the open form and holds it half way through folding up. The
 *  key is sent from the page: the driver's round trip outlasts the whole exit. */
async function escape(container: Element) {
  const moving = () => container.querySelector(".ui-fold")!.getAnimations();
  while (moving().length) await frame();
  document.activeElement!.dispatchEvent(
    new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
  );
  let leaving: Animation | undefined;
  while (!leaving) {
    await frame();
    leaving = moving().find((run) => run.effect?.getTiming().duration === 120);
  }
  leaving.pause();
  leaving.currentTime = 60;
}

test("a provider's key form folds up, and does not bring a cancelled key back", async () => {
  const session = new ModelsSession(PROFILE);
  session.models = models({ keys: { open_ai: "missing" } });
  const screen = await render(AiProviderRow, { session, provider: "open_ai" });
  const secret = () => screen.container.querySelector<HTMLInputElement>('input[type="password"]');
  const add = screen.getByRole("button", { name: "Add key" });

  await add.click();
  await expect.poll(() => document.activeElement === secret()).toBe(true);
  // One motion opens it: the form plays none of its own inside the fold.
  expect(screen.container.querySelector("form")!.getAnimations()).toEqual([]);
  await userEvent.keyboard("sk-cancelled");
  await escape(screen.container);
  expect(secret()?.closest("[inert]")).not.toBeNull();

  await add.click();
  await expect.poll(() => document.activeElement === secret()).toBe(true);
  expect(secret()?.value).toBe("");
  expect(secret()?.closest("[inert]")).toBeNull();
  await userEvent.keyboard("{Escape}");
  await expect.poll(secret).toBeNull();
  session.dispose();
});

test("a server opened again as it folds up starts from what is saved", async () => {
  const session = new ConnectionsSession(PROFILE);
  const row: WorkServerRowV1 = {
    server: {
      id: "notes",
      name: "Notes",
      enabled: true,
      transport: { kind: "http", url: "https://example.com/mcp", auth: "bearer" },
    },
    secrets: [],
    signed_in: false,
  };
  const screen = await render(ServerRow, { session, row, taken: [] });
  const edit = async () => {
    await screen.getByRole("button", { name: /Notes/u }).click();
    await page.getByRole("menuitem", { name: "Edit" }).click();
  };
  const name = screen.getByLabelText("Name", { exact: true });
  const token = () => screen.container.querySelector<HTMLInputElement>('input[type="password"]')!;

  await edit();
  await expect.element(name).toHaveFocus();
  await userEvent.fill(token(), "cancelled-token");
  await userEvent.fill(name, "Changed");
  await escape(screen.container);

  await edit();
  await expect.element(name).toHaveValue("Notes");
  expect(token().value).toBe("");
  await expect.poll(() => screen.container.querySelectorAll("form").length).toBe(1);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await expect.poll(() => screen.container.querySelector("form")).toBeNull();
  session.dispose();
});

test("the account's advanced block opens through the heights between", async () => {
  const screen = await render(AccountServer);
  const details = screen.container.querySelector("details")!;
  const height = () => details.getBoundingClientRect().height;
  // Drawn closed once, as it is before anyone can press it.
  await frame();
  await frame();
  const heights = [height()];
  details.querySelector("summary")!.click();
  while (new Set(heights.slice(-5)).size > 1 || heights.at(-1) === heights[0]) {
    await frame();
    heights.push(height());
  }
  const [closed, open] = [heights[0]!, height()];
  expect(heights.filter((h) => h > closed + 1 && h < open - 1).length).toBeGreaterThan(1);
  await expect.element(screen.getByRole("button", { name: "Change…" })).toBeVisible();
});
