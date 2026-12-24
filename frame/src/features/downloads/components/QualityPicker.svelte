<script lang="ts">
  import { Cancel01Icon, MusicNote01Icon, Video01Icon } from "@hugeicons/core-free-icons";
  import type {
    DownloadErrorHelp,
    MediaProbeView,
    MediaRefusal,
    PrismErrorCode,
    PrismFallbackRefusal,
    VideoPreset,
  } from "$shared/ipc/bindings";
  import { airspaceCut } from "$session/airspace.svelte";
  import Button from "$shared/ui/Button";
  import Checkbox from "$shared/ui/Checkbox";
  import Icon from "$shared/ui/Icon";
  import IconButton from "$shared/ui/IconButton";
  import SegmentedControl from "$shared/ui/SegmentedControl";
  import * as m from "$shared/i18n/messages";
  import { smoothScroll } from "$shared/lib/smooth-scroll";
  import { prism, siteName } from "../lib/prism.svelte";
  import {
    AUDIO_PRESETS,
    VIDEO_PRESETS,
    formatBytes,
    formatDuration,
    isAudioPreset,
    presetLabel,
    shortFolder,
  } from "../lib/prism-format";
  import { errorText } from "../lib/prism-errors";
  import DownloadTrouble from "./DownloadTrouble.svelte";
  import Thumbnail from "./Thumbnail.svelte";
  import ToolsBanner from "./ToolsBanner.svelte";
  import TrackChecklist from "./TrackChecklist.svelte";

  const KEY = "prism-picker";
  /** Past the native probe's own limit (40 s) and the cookie read, the
   *  picker stops waiting and says so instead of reading forever. */
  const PROBE_WAIT_MS = 50_000;
  const HEIGHTS: Partial<Record<VideoPreset, number>> = {
    best_mp4_2160p: 2160,
    best_mp4_1080p: 1080,
    mp4_720p: 720,
    mp4_480p: 480,
  };

  let target = $derived(prism.picker());
  let open = $derived(target !== null);
  /** Songs named by a page, found by name: no video, no page to read. */
  let lookup = $derived(target?.lookup ?? null);
  let many = $derived((lookup?.tracks.length ?? 0) > 1 || lookup?.collection != null);
  /** Places of the songs left out; each new list starts with all chosen. */
  let left = $state<ReadonlySet<number>>(new Set());
  let chosen = $derived(lookup?.tracks.filter((_, at) => !left.has(at)) ?? []);
  /** Several songs of a list go to a folder of its own, one song does not. */
  let own = $derived(chosen.length > 1 ? (lookup?.folder ?? null) : null);
  let folder = $derived.by(() => {
    const base = prism.folder() ?? "";
    return base && own ? `${base}${base.includes("\\") ? "\\" : "/"}${own}` : base;
  });
  let shownFolder = $derived(shortFolder(folder, own ? 2 : 1));
  let toolsReady = $derived(prism.tools()?.ready === true);

  let probe = $state<MediaProbeView | null>(null);
  let refusal = $state<MediaRefusal | null>(null);
  let { onsettings }: { onsettings?: () => void } = $props();
  let detail = $state<string | null>(null);
  let error = $state<PrismErrorCode | null>(null);
  let help = $state.raw<DownloadErrorHelp | null>(null);
  let fallbackAvailable = $state(false);
  let fallbackBusy = $state(false);
  let fallbackRefusal = $state<PrismFallbackRefusal | null>(null);
  let timedOut = $state(false);
  let attempt = $state(0);
  let probing = $state(false);
  let busy = $state(false);
  let mode = $state<"video" | "audio">("video");
  let preset = $state<VideoPreset>("best_mp4_1080p");
  let subtitles = $state(false);
  let useCookies = $state(true);
  let makeDefault = $state(false);
  let probedFor = "";

  /** Re-seeds from the Space's preferences each time a new video opens. */
  $effect(() => {
    const media = target?.media;
    if (!media) {
      probedFor = "";
      probe = null;
      refusal = null;
      detail = null;
      error = null;
      help = null;
      fallbackAvailable = false;
      fallbackRefusal = null;
      timedOut = false;
      return;
    }
    const settings = prism.settings();
    const preferred = settings?.default_video_quality ?? "best_mp4_1080p";
    left = new Set();
    // Not read back from `mode`: that would seed again on every switch.
    const audio = isAudioPreset(preferred);
    mode = target?.lookup || audio ? "audio" : "video";
    preset = target?.lookup && !audio ? "mp3_320k" : preferred;
    subtitles = settings?.subtitles ?? false;
    // YouTube reads public videos best signed out; other sites often need
    // the Space's sign-in for their posts.
    useCookies =
      media.site === "youtube"
        ? (settings?.youtube_space_cookies ?? false)
        : (settings?.use_space_cookies_for_media ?? true);
    makeDefault = false;
  });

  /** Reads qualities once the tools are there; installing continues here. */
  $effect(() => {
    const media = target?.media;
    if (!media || !toolsReady || target?.lookup) return;
    const key = `${media.url}|${useCookies}|${attempt}`;
    if (key === probedFor) return;
    probedFor = key;
    void read(media.url, target?.tabId ?? null, useCookies, key);
  });

  async function read(url: string, tabId: string | null, cookies: boolean, key: string) {
    probing = true;
    refusal = null;
    detail = null;
    error = null;
    help = null;
    fallbackAvailable = false;
    fallbackRefusal = null;
    timedOut = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<"late">((resolve) => {
      timer = setTimeout(() => resolve("late"), PROBE_WAIT_MS);
    });
    try {
      const result = await Promise.race([prism.probe(url, tabId, cookies), late]);
      if (key !== probedFor) return;
      if (result === "late") {
        refusal = "failed";
        timedOut = true;
      } else if ("probe" in result) probe = result.probe;
      else {
        refusal = result.reason;
        detail = result.detail;
        error = result.error;
        help = result.help;
        fallbackAvailable = result.fallbackAvailable;
      }
    } catch {
      if (key === probedFor) refusal = "failed";
    } finally {
      clearTimeout(timer);
      if (key === probedFor) probing = false;
    }
  }

  function retry() {
    attempt += 1;
  }

  async function viaFallback() {
    const current = target;
    if (!current || fallbackBusy) return;
    fallbackBusy = true;
    fallbackRefusal = null;
    try {
      const refused = await prism.tryFallback(current.media.url, current.media.title);
      if (refused === null) prism.closePicker();
      else fallbackRefusal = refused;
    } finally {
      fallbackBusy = false;
    }
  }

  const fallbackRefusals: Record<PrismFallbackRefusal, () => string> = {
    off: m.prism_fallback_refused_off,
    unsupported: m.prism_fallback_refused_unsupported,
    unauthorized: m.prism_fallback_refused_unauthorized,
    unreachable: m.prism_fallback_refused_unreachable,
    timeout: m.prism_fallback_refused_timeout,
    empty: m.prism_fallback_refused_empty,
  };

  let maxHeight = $derived(
    probe?.choices.reduce((top, choice) => Math.max(top, choice.height ?? 0), 0) ?? 0,
  );
  let presets = $derived(mode === "video" ? VIDEO_PRESETS : AUDIO_PRESETS);

  function sizeOf(option: VideoPreset): string | null {
    if (!probe) return null;
    const height = HEIGHTS[option];
    const choice = height
      ? probe.choices
          .filter((c) => !c.audio && (c.height ?? 0) <= height)
          .toSorted((a, b) => (b.height ?? 0) - (a.height ?? 0))[0]
      : probe.choices.find((c) => c.audio);
    return choice?.est_bytes ? `~${formatBytes(choice.est_bytes)}` : null;
  }

  /** A quality above the video's own is offered, but marked as the best there is. */
  const unavailable = (option: VideoPreset) =>
    maxHeight > 0 && (HEIGHTS[option] ?? 0) > maxHeight && option !== "best_mp4_1080p";

  function switchMode(next: string) {
    mode = next === "audio" ? "audio" : "video";
    if (mode === "audio" && !isAudioPreset(preset)) preset = "mp3_320k";
    if (mode === "video" && isAudioPreset(preset)) preset = "best_mp4_1080p";
  }

  async function download() {
    const current = target;
    if (!current || busy) return;
    busy = true;
    try {
      if (current.lookup) {
        if (chosen.length && (await prism.lookUpSongs(chosen, preset, current.lookup)))
          prism.closePicker();
        return;
      }
      const ok = await prism.downloadMedia({
        url: probe?.url ?? current.media.url,
        tabId: current.tabId,
        preset,
        title: probe?.title ?? current.media.title,
        thumbnail: probe?.thumbnail_url ?? current.media.thumbnail_url,
        subtitles: subtitles && (probe?.has_subtitles ?? false),
        useSpaceCookies: useCookies,
        makeDefault,
      });
      if (ok) prism.closePicker();
    } finally {
      busy = false;
    }
  }

  function onKeydown(event: KeyboardEvent) {
    if (!open || event.isComposing || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    prism.closePicker();
  }

  const refusals: Record<MediaRefusal, () => string> = {
    invalid_url: m.prism_refusal_invalid_url,
    tools_missing: m.prism_refusal_tools_missing,
    unsupported: m.prism_refusal_unsupported,
    drm: m.prism_refusal_drm,
    failed: m.prism_refusal_failed,
  };

  let title = $derived(probe?.title ?? target?.media.title ?? target?.media.url ?? "");
  let thumbnail = $derived(probe?.thumbnail_url ?? target?.media.thumbnail_url ?? null);
  let failure = $derived(
    refusal === null
      ? null
      : timedOut
        ? m.prism_probe_timeout()
        : // A reason the tool gave says more than that it stopped.
          ((error !== "tool_failed" ? errorText(error) : null) ?? refusals[refusal]()),
  );
  let duration = $derived(formatDuration(probe?.duration_secs));
  let site = $derived(siteName(probe?.site ?? target?.media.site));
</script>

<svelte:window onkeydowncapture={onKeydown} />

{#if open && target}
  <div
    class="quality-picker"
    role="dialog"
    aria-label={lookup ? m.prism_lookup_title() : m.prism_picker_title()}
    data-airspace-key={KEY}
    use:airspaceCut={{ key: KEY, active: open, radius: 18 }}
  >
    <header class="head">
      <span class="thumb" aria-hidden="true">
        <Thumbnail url={thumbnail}
          >{#snippet fallback()}{#if lookup}<span class="song"
                ><Icon icon={MusicNote01Icon} size={20} /></span
              >{/if}{/snippet}</Thumbnail
        >
      </span>
      <span class="what">
        <strong class="title" {title}>{title}</strong>
        <span class="meta">
          <span class="site">{site}</span>{#if duration}<span>{duration}</span
            >{/if}{#if many && lookup}<span
              >{m.prism_lookup_count({ count: String(lookup.tracks.length) })}</span
            >{/if}
        </span>
      </span>
      <IconButton
        icon={Cancel01Icon}
        label={m.prism_close()}
        size={14}
        buttonSize={26}
        onclick={() => prism.closePicker()}
      />
    </header>

    <div class="body" use:smoothScroll>
      {#if !toolsReady}
        <ToolsBanner />
      {/if}

      {#if lookup && many}
        <TrackChecklist
          tracks={lookup.tracks}
          total={lookup.total}
          {left}
          onchange={(next) => (left = next)}
        />
      {/if}

      {#if !lookup}
        <SegmentedControl
          label={m.prism_picker_quality()}
          size="compact"
          full
          value={mode}
          options={[
            { value: "video", label: m.prism_picker_video(), icon: Video01Icon },
            { value: "audio", label: m.prism_picker_audio(), icon: MusicNote01Icon },
          ]}
          onchange={switchMode}
        />
      {/if}

      <div
        class="choices"
        role="radiogroup"
        aria-label={m.prism_picker_quality()}
        aria-busy={probing}
      >
        {#each presets as option (option)}
          {@const size = sizeOf(option)}
          <label class="choice" data-dim={unavailable(option)}>
            <input type="radio" name="prism-quality" value={option} bind:group={preset} />
            <span class="choice-label">{presetLabel(option)}</span>
            {#if size}<span class="choice-size">{size}</span>{/if}
          </label>
        {/each}
      </div>

      {#if probing}<p class="status" role="status">{m.prism_picker_probing()}</p>{/if}
      {#if failure}
        <div class="failure" role="alert">
          <p class="status refused">{failure}</p>
          <DownloadTrouble
            {error}
            {detail}
            {help}
            site={target.media.site}
            onsettings={onsettings &&
              (() => {
                prism.closePicker();
                onsettings();
              })}
          />
          <div class="failure-actions">
            {#if refusal === "failed"}<Button size="compact" onclick={retry}
                >{m.prism_probe_retry()}</Button
              >{/if}
            {#if fallbackAvailable}<Button
                size="compact"
                variant="primary"
                pending={fallbackBusy}
                onclick={() => void viaFallback()}>{m.prism_fallback_try()}</Button
              >{/if}
          </div>
          {#if fallbackRefusal}<p class="status refused">
              {fallbackRefusals[fallbackRefusal]()}
            </p>{/if}
        </div>
      {/if}

      {#if lookup}
        <p class="status">{m.prism_lookup_note()}</p>
      {:else}<div class="options">
          {#if mode === "video"}<Checkbox
              label={m.prism_picker_subtitles()}
              checked={subtitles}
              disabled={probe !== null && !probe.has_subtitles}
              onchange={(value) => (subtitles = value)}
            />{/if}
          <Checkbox
            label={target.media.site === "youtube"
              ? m.prism_picker_youtube_cookies()
              : m.prism_picker_cookies()}
            checked={useCookies}
            onchange={(value) => (useCookies = value)}
          />
          <Checkbox
            label={m.prism_picker_default()}
            checked={makeDefault}
            onchange={(value) => (makeDefault = value)}
          />
        </div>{/if}
    </div>

    <footer class="foot">
      <span class="folder" title={folder}
        >{folder ? m.prism_picker_folder({ folder: shownFolder }) : ""}</span
      >
      <span class="go"
        ><Button
          variant="primary"
          pending={busy}
          disabled={refusal === "drm" ||
            refusal === "unsupported" ||
            refusal === "invalid_url" ||
            (lookup !== null && !chosen.length)}
          onclick={() => void download()}
          >{many
            ? m.prism_lookup_download({ count: String(chosen.length) })
            : m.prism_picker_download()}</Button
        ></span
      >
    </footer>
  </div>
{/if}

<style>
  .quality-picker {
    position: fixed;
    top: 52px;
    right: 16px;
    z-index: 41;
    display: grid;

    /* The header and the Download button stay; only the middle scrolls. A
       column may never grow past the card, whatever a path or a title needs. */
    grid-template-rows: auto minmax(0, 1fr) auto;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    box-sizing: border-box;
    width: min(360px, calc(100vw - 24px));
    max-height: calc(100vh - 68px);
    padding: 12px;
    overflow: hidden;
    border-radius: var(--radius-card);
    background: var(--color-surface);
    color: var(--color-text);
    box-shadow: var(--shadow-menu);
  }

  /* The refracted edge: Prism's one signature, shared with the connection strip. */
  .quality-picker::before {
    position: absolute;
    inset: 0 16px auto;
    height: 2px;
    border-radius: 0 0 2px 2px;
    background: linear-gradient(90deg, var(--color-lead-prism), var(--color-lead-prism-to));
    content: "";
  }

  /* The window is cut to the card and cannot blend it with the page: the card
     is there at once, and only what it holds arrives. */
  .quality-picker > * {
    animation: picker-content-in var(--motion-base) var(--ease-emphasized);
  }

  @keyframes picker-content-in {
    from {
      opacity: 0;
      translate: 0 6px;
    }
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-auto-rows: max-content;
    gap: 10px;
    min-height: 0;
    overflow: hidden auto;
  }

  .thumb {
    flex: none;
    width: 80px;
    height: 45px;
    overflow: hidden;
    border-radius: var(--radius-inset);
    background: var(--color-fill);
  }

  .song {
    display: grid;
    height: 100%;
    place-items: center;
    color: var(--color-muted);
  }

  .what {
    display: grid;
    flex: 1;
    gap: 3px;
    min-width: 0;
  }

  .title {
    display: -webkit-box;
    overflow: hidden;
    font-size: var(--text-label);
    font-weight: 600;
    line-height: 1.3;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .meta {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--color-muted);
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
  }

  .site {
    padding: 1px 6px;
    border-radius: var(--radius-capsule);
    background: var(--color-fill);
    color: var(--color-text);
    font-weight: 550;
  }

  .choices {
    display: grid;
    gap: 1px;
  }

  .choice {
    display: flex;
    align-items: center;
    gap: 9px;
    min-height: 32px;
    padding-inline: 8px;
    border-radius: var(--radius-row);
    font-size: var(--text-label);
  }

  .choice:hover {
    background: var(--row-hover);
  }

  .choice:has(input:checked) {
    background: var(--color-accent-soft);
  }

  .choice:has(input:focus-visible) {
    outline: 2px solid var(--color-ring);
    outline-offset: -2px;
  }

  .choice input {
    margin: 0;
    accent-color: var(--color-accent);
  }

  .choice-label {
    flex: 1;
  }

  .choice[data-dim="true"] .choice-label {
    color: var(--color-muted);
  }

  .choice-size {
    color: var(--color-muted);
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
  }

  .status {
    margin: 0;
    color: var(--color-muted);
    font-size: var(--text-caption);
  }

  .refused {
    color: var(--color-danger);
  }

  .failure {
    display: grid;
    gap: 6px;
    justify-items: start;
  }

  .failure-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .options {
    display: grid;
    gap: 6px;
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding-block-start: 2px;
  }

  .folder {
    display: -webkit-box;
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--color-muted);
    font-size: var(--text-caption);
    line-height: 1.35;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .go {
    flex: none;
  }
</style>
