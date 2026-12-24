import * as m from "$shared/i18n/messages";
import type { DownloadErrorHelp } from "$shared/ipc/bindings";

export type TroubleTips = {
  /** What helps most often. */
  main: string;
  /** A VPN or proxy was seen on, so `main` is about that one. */
  seen: boolean;
  more: string | null;
  /** The download settings hold what `more` speaks of. */
  settings: boolean;
};

function network(help: DownloadErrorHelp | null | undefined): [string, boolean] {
  if (help?.vpn) return [m.prism_tip_vpn_seen({ name: help.vpn }), true];
  if (help?.proxy) return [m.prism_tip_proxy_seen(), true];
  return [m.prism_tip_network(), false];
}

function signIn(help: DownloadErrorHelp | null | undefined): string {
  switch (help?.sign_in) {
    case "unread":
      return m.prism_tip_sign_in_unread();
    case "rejected":
      return m.prism_tip_sign_in_rejected();
    case "sent":
      return m.prism_tip_sign_in_sent();
    default:
      return m.prism_tip_sign_in();
  }
}

/** What to try once `site` turned a download away; null for other failures. */
export function troubleTips(
  error: string | null | undefined,
  site: string | null | undefined,
  help: DownloadErrorHelp | null | undefined,
): TroubleTips | null {
  const youtube = site === "youtube";
  // Only the sign-in opens a video kept for some.
  if (error === "authentication" && youtube)
    return { main: m.prism_tip_restricted(), seen: false, more: null, settings: true };
  const asked = error === "sign_in_check" || error === "rate_limited";
  // A plain file's 403 is seldom about the network; a video's was looked into.
  if (!asked && !(error === "forbidden" && help)) return null;
  const [main, seen] = network(help);
  const more = youtube
    ? signIn(help)
    : site === "spotify"
      ? m.prism_tip_songs()
      : m.prism_tip_wait();
  return { main, seen, more, settings: youtube };
}
