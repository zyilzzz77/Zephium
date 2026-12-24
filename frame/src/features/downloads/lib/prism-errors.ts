import * as m from "$shared/i18n/messages";
import type { PrismErrorCode } from "$shared/ipc/bindings";

// Apart from the rest of the list's wording: the floating list needs only
// these, and what it shares with the window's first load is loaded at start.
const ERRORS: Record<PrismErrorCode, () => string> = {
  network: m.prism_error_network,
  server: m.prism_error_server,
  forbidden: m.prism_error_forbidden,
  authentication: m.prism_error_authentication,
  sign_in_check: m.prism_error_sign_in_check,
  rate_limited: m.prism_error_rate_limited,
  link_expired: m.prism_error_link_expired,
  not_a_file: m.prism_error_not_a_file,
  integrity: m.prism_error_integrity,
  disk_full: m.prism_error_disk_full,
  storage: m.prism_error_storage,
  tools_missing: m.prism_error_tools_missing,
  tool_failed: m.prism_error_tool_failed,
  unsupported: m.prism_error_unsupported,
  drm: m.prism_error_drm,
  internal: m.prism_error_internal,
};

export const errorLabel = (code: PrismErrorCode) => ERRORS[code]();
/** A failure as the floating list has it: by name, which may be a newer one. */
export const errorText = (code: string | null | undefined): string | null =>
  code && Object.hasOwn(ERRORS, code) ? errorLabel(code as PrismErrorCode) : null;
