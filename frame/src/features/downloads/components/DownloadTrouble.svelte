<script lang="ts">
  import type { DownloadErrorHelp } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
  import { troubleTips } from "../lib/trouble";

  /** Why a site turned a download away and what the person can do about it.
   *  The video tool's own words wait behind "Detail". */
  let {
    error,
    detail = null,
    help = null,
    site = null,
    onsettings,
    fold = false,
  }: {
    error: string | null;
    detail?: string | null;
    help?: DownloadErrorHelp | null;
    site?: string | null;
    /** Opens the download settings, where the sign-in and yt-dlp are. */
    onsettings?: () => void;
    /** "Detail" opens smoothly. Not for a panel over a web page: the window is
     *  cut to that panel, and a height on the move would cut it every frame. */
    fold?: boolean;
  } = $props();
  let tips = $derived(troubleTips(error, site, help));
</script>

{#if tips || detail}
  <div class="trouble">
    {#if tips}
      <p class="main" data-seen={tips.seen || undefined}>{tips.main}</p>
      {#if tips.more}<p>{tips.more}</p>{/if}
      {#if tips.settings && onsettings}<button type="button" class="settings" onclick={onsettings}
          >{m.prism_tip_settings()}</button
        >{/if}
    {/if}
    {#if detail}<details class:fold>
        <summary>{m.prism_tip_detail()}</summary>
        <p class="detail">{detail}</p>
      </details>{/if}
  </div>
{/if}

<style>
  .trouble {
    display: grid;
    gap: 6px;
    justify-items: start;
    min-width: 0;
    padding: 8px 10px;
    border-radius: var(--radius-inset);
    background: var(--color-fill);
    color: var(--color-muted);
    font-size: 11.5px;
    line-height: 1.45;
    white-space: normal;
    overflow-wrap: anywhere;
    cursor: default;
    user-select: text;
    animation: trouble-in var(--motion-base) var(--ease-emphasized);
  }

  @keyframes trouble-in {
    from {
      opacity: 0;
    }
  }

  p {
    margin: 0;
  }

  .main {
    color: var(--color-text);
  }

  .main[data-seen] {
    font-weight: 550;
  }

  .settings {
    min-height: 24px;
    padding: 0 10px;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-capsule);
    background: transparent;
    color: var(--color-text);
    font: inherit;
    font-weight: 550;
    cursor: pointer;
  }

  .settings:hover {
    background: var(--color-fill);
  }

  details {
    width: 100%;
  }

  summary {
    width: fit-content;
    border-radius: var(--radius-inset);
    cursor: pointer;
  }

  .settings:focus-visible,
  summary:focus-visible {
    outline: 2px solid var(--color-ring);
    outline-offset: 2px;
  }

  /* The pace sits on the element, which takes nothing from it itself: the
     reduced-motion switch reaches elements, not ::details-content. */
  .fold {
    transition: none var(--motion-fast) var(--ease-exit);
  }

  .fold[open] {
    transition: none var(--motion-base) var(--ease-emphasized);
  }

  /* Its content stays painted until the row has closed, then is skipped, out of
     reach of the keyboard and a screen reader, as in any closed <details>. */
  .fold::details-content {
    display: grid;
    grid-template: 0fr / minmax(0, 1fr);
    transition: inherit;
    transition-property: grid-template-rows, content-visibility;
    transition-behavior: allow-discrete;
  }

  .fold[open]::details-content {
    grid-template-rows: 1fr;
  }

  .detail {
    font-family: var(--font-mono);
    font-size: 11px;
  }

  /* Space that folds away with the text; padding would keep its height. */
  .detail::before {
    display: block;
    block-size: 4px;
    content: "";
  }

  .fold .detail {
    overflow-y: clip;
    min-block-size: 0;
  }
</style>
