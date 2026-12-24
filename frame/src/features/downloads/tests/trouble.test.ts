import { describe, expect, it } from "vitest";
import type { DownloadErrorHelp, SignInUse } from "$shared/ipc/bindings";
import { troubleTips } from "../lib/trouble";

const help = (more: Partial<DownloadErrorHelp> = {}): DownloadErrorHelp => ({
  vpn: null,
  proxy: false,
  sign_in: null,
  ...more,
});

describe("what to try once a site turned a download away", () => {
  it("names the VPN it saw, else the proxy, else both as a guess", () => {
    const main = (seen: DownloadErrorHelp | null) => troubleTips("sign_in_check", "youtube", seen);
    expect(main(help({ vpn: "WireGuard", proxy: true }))).toMatchObject({ seen: true });
    expect(main(help({ vpn: "WireGuard", proxy: true }))?.main).toMatch(/^WireGuard is on/);
    expect(main(help({ proxy: true }))?.main).toMatch(/^A proxy is on/);
    // After a restart nothing is known any more, and the tip still stands.
    for (const none of [help(), null]) {
      expect(main(none)?.seen).toBe(false);
      expect(main(none)?.main).toContain("Cloudflare WARP, a VPN");
    }
  });

  it("speaks of the sign-in as it was used, and only on YouTube", () => {
    const more = (sign_in: SignInUse | null) =>
      troubleTips("rate_limited", "youtube", help({ sign_in }))?.more;
    const all = ([null, "unread", "sent", "rejected"] as const).map(more);
    expect(new Set(all).size).toBe(4);
    expect(more("off")).toBe(more(null));
    for (const site of ["spotify", "instagram", null]) {
      const tips = troubleTips("sign_in_check", site, help());
      expect(tips?.settings).toBe(false);
      expect(tips?.more).not.toContain("turn on");
    }
  });

  it("leaves other failures alone", () => {
    for (const error of ["tool_failed", "network", "drm", null])
      expect(troubleTips(error, "youtube", help())).toBeNull();
    expect(troubleTips("forbidden", "youtube", help())).not.toBeNull();
    // A plain file's own server refused it.
    expect(troubleTips("forbidden", null, null)).toBeNull();
    expect(troubleTips("authentication", "youtube", null)?.settings).toBe(true);
    expect(troubleTips("authentication", "instagram", null)).toBeNull();
  });
});
