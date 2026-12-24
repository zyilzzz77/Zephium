<script module lang="ts">
  /** The open pages whose first list has arrived. A Space switch mounts the
   *  list anew within the same page, and must not have it arrive again. */
  const arrived = new WeakSet<Element>();
</script>

<script lang="ts">
  import {
    Cancel01Icon,
    Copy01Icon,
    DashboardSpeed01Icon,
    Delete02Icon,
    Download04Icon,
    FolderOpenIcon,
    Link01Icon,
    LinkSquare02Icon,
    MusicNote01Icon,
    PauseIcon,
    PlayIcon,
    Refresh01Icon,
    Video01Icon,
  } from "@hugeicons/core-free-icons";
  import { untrack } from "svelte";
  import type {
    HandoffFile,
    HandoffOutcome,
    PrismJobAction,
    PrismJobView,
    VideoPreset,
  } from "$shared/ipc/bindings";
  import Button from "$shared/ui/Button";
  import EmptyState from "$shared/ui/EmptyState";
  import Field from "$shared/ui/Field";
  import Icon from "$shared/ui/Icon";
  import IconButton from "$shared/ui/IconButton";
  import SearchField from "$shared/ui/SearchField";
  import SegmentedControl from "$shared/ui/SegmentedControl";
  import * as m from "$shared/i18n/messages";
  import { ListMotion } from "$shared/lib/list-motion";
  import { reducedMotion } from "$shared/lib/motion";
  import { everyWhileVisible } from "$shared/lib/visible-interval";
  import { copyFile, fileDrag } from "$session/file-handoff";
  import * as notices from "$session/notice.svelte";
  import DownloadTrouble from "./DownloadTrouble.svelte";
  import FileGlyph from "./FileGlyph.svelte";
  import SegmentStrip from "./SegmentStrip.svelte";
  import Thumbnail from "./Thumbnail.svelte";
  import { prism, siteName } from "../lib/prism.svelte";
  import {
    PRISM_FILTERS,
    filterCounts,
    formatBytes,
    groupJobs,
    isAudioPreset,
    isRunning,
    jobLine,
    matchesFilter,
    matchesSearch,
    type PrismFilter,
    type PrismGroup,
  } from "../lib/prism-format";

  /** The Space whose downloads show; changing it reloads the list.
   *  `openLimit` opens Settings at the speed limit, `openSettings` at the
   *  downloads. */
  let {
    profile,
    openLimit,
    openSettings,
  }: { profile: string; openLimit?: () => void; openSettings?: () => void } = $props();

  $effect(() => {
    void profile;
    prism.init();
    void prism.load();
  });

  let filter = $state<PrismFilter>("all");
  let query = $state("");
  let link = $state("");
  let linkBusy = $state(false);

  let all = $derived(prism.jobs());
  let counts = $derived(filterCounts(all));
  let shown = $derived(
    all.filter((job) => matchesFilter(job, filter) && matchesSearch(job, query)),
  );
  /** The day the groups are written against; a page left open past midnight regroups. */
  let today = $state(new Date());
  $effect(() =>
    everyWhileVisible(60_000, () => {
      const now = new Date();
      if (now.toDateString() !== today.toDateString()) today = now;
    }),
  );
  let groups = $derived(groupJobs(shown, today));

  // What lies below a job that goes or changes group closes up, across groups.
  // Judged by all the jobs, so a search or a filter moves nothing, and by their
  // state alone, so progress is not even measured. A list that grew was loaded
  // or added to, and another Space's is another list: they are simply there.
  let queue = $state<HTMLElement>();
  const motion = new ListMotion({ deep: true });
  let count = 0;
  let space: string | null = null;
  let shape = $derived(all.map((job) => job.id + job.status).join());
  $effect.pre(() => {
    void shape;
    untrack(() => {
      if (all.length <= count && space === prism.spaceId()) motion.capture(queue);
      count = all.length;
      space = prism.spaceId();
    });
  });
  $effect(() => {
    void shape;
    untrack(() => motion.play(queue));
  });

  // The first list to load, or to be found empty, is the only one to arrive.
  // The rows are marked by hand, so none that is drawn later can be.
  let waiting = true;
  $effect(() => {
    if (!waiting || !queue || (!all.length && prism.loading())) return;
    waiting = false;
    const page = queue.closest("[data-library]") ?? queue;
    if (arrived.has(page)) return;
    arrived.add(page);
    if (reducedMotion()) return;
    const rows = [...queue.querySelectorAll<HTMLElement>("li[data-status]")].slice(0, 8);
    for (const [at, row] of rows.entries()) {
      row.style.setProperty("--at", `${at}`);
      row.dataset.arriving = "";
      const over = () => void delete row.dataset.arriving;
      void Promise.all(row.getAnimations().map((arrival) => arrival.finished)).then(over, over);
    }
  });

  let anyRunning = $derived(all.some(isRunning));
  let anyPaused = $derived(all.some((job) => job.status === "paused"));
  let anyFinished = $derived(
    all.some((job) => ["completed", "failed", "cancelled"].includes(job.status)),
  );

  // ── Live speed: the Space's running jobs together ─────────────────────
  const SAMPLES = 48;
  const SAMPLE_MS = 1000;
  let running = $derived(all.filter(isRunning));
  let speed = $derived(running.reduce((sum, job) => sum + (job.speed_bps || 0), 0));
  let limit = $derived(prism.settings()?.speed_limit_kib ?? 0);
  let samples = $state<number[]>([]);
  let lastSample = 0;
  $effect(() => {
    const current = speed;
    untrack(() => {
      const now = Date.now();
      if (now - lastSample < SAMPLE_MS && samples.length) return;
      lastSample = now;
      samples = [...samples.slice(-(SAMPLES - 1)), current];
    });
  });
  /** A smooth line through the samples, and its filled area, in a 100×32 box. */
  let spark = $derived.by(() => {
    if (samples.length < 2) return null;
    const top = Math.max(...samples, 1);
    // The newest sample at the right edge; the line fills the width.
    const xs = samples.map((_, i) => (i / (samples.length - 1)) * 100);
    const ys = samples.map((value) => 30 - (value / top) * 24);
    const at = (list: number[], i: number) => (list[i] ?? 0).toFixed(2);
    let line = `M${at(xs, 0)} ${at(ys, 0)}`;
    for (let i = 1; i < samples.length; i += 1) {
      const mid = (((xs[i - 1] ?? 0) + (xs[i] ?? 0)) / 2).toFixed(2);
      line += ` C${mid} ${at(ys, i - 1)} ${mid} ${at(ys, i)} ${at(xs, i)} ${at(ys, i)}`;
    }
    const area = `${line} L${at(xs, samples.length - 1)} 32 L${at(xs, 0)} 32 Z`;
    return { line, area };
  });
  const rate = (bps: number) => `${formatBytes(bps)}/s`;
  /** "68.2" and "MB/s": the number set large, its unit small beside it. */
  function rateParts(bps: number) {
    const text = formatBytes(bps);
    const cut = text.lastIndexOf(" ");
    return cut < 0
      ? { value: text, unit: "/s" }
      : { value: text.slice(0, cut), unit: `${text.slice(cut + 1)}/s` };
  }
  let peak = $derived(Math.max(0, ...samples));

  const filterLabels: Record<PrismFilter, () => string> = {
    all: m.prism_filter_all,
    active: m.prism_filter_active,
    media: m.prism_filter_media,
    files: m.prism_filter_files,
    paused: m.prism_filter_paused,
  };
  const groupTitles: Record<PrismGroup["key"], (count: string) => string> = {
    active: (count) => m.prism_group_active({ count }),
    paused: (count) => m.prism_group_paused({ count }),
    today: () => m.prism_group_today(),
    earlier: () => m.prism_group_earlier(),
  };

  const MEDIA_HOSTS =
    /(^|\.)(youtube\.com|youtu\.be|tiktok\.com|instagram\.com|facebook\.com|fb\.watch|x\.com|twitter\.com|reddit\.com)$/i;
  function isMediaLink(raw: string) {
    try {
      return MEDIA_HOSTS.test(new URL(raw).hostname);
    } catch {
      return false;
    }
  }

  async function submitLink(event?: SubmitEvent) {
    event?.preventDefault();
    const url = link.trim();
    if (!url || linkBusy) return;
    linkBusy = true;
    try {
      const ok = isMediaLink(url) ? await prism.quickMedia(url, null) : await prism.startFile(url);
      if (ok) link = "";
    } finally {
      linkBusy = false;
    }
  }

  function chooseQuality() {
    const url = link.trim();
    if (!url) return;
    prism.openPicker({ url, site: "video", title: null, thumbnail_url: null }, null);
  }

  function act(job: PrismJobView, action: PrismJobAction) {
    void prism.act(job.id, action);
  }

  const fileOf = (job: PrismJobView): HandoffFile | null =>
    job.status === "completed" ? { kind: "prism", space_id: prism.spaceId(), id: job.id } : null;
  function handedOver(outcome: HandoffOutcome) {
    if (outcome === "copied") notices.show(m.file_copied(), "download");
    else if (outcome === "missing") notices.show(m.file_missing(), "download");
    else if (outcome === "failed") notices.show(m.file_handoff_failed(), "download");
  }
  function copy(job: PrismJobView) {
    const file = fileOf(job);
    if (file) void copyFile(file).then(handedOver);
  }

  const nameOf = (job: PrismJobView) => job.page_title || job.file_name;
  const uid = $props.id();
</script>

{#snippet row(job: PrismJobView)}
  {@const name = nameOf(job)}
  {@const unfinished = isRunning(job) || job.status === "paused"}
  <li
    data-motion-key={job.id}
    data-status={job.status}
    title={job.status === "completed" ? m.file_drag_hint() : undefined}
    use:fileDrag={{ file: fileOf(job), onend: handedOver }}
  >
    <span class="tile" aria-hidden="true">
      {#snippet glyph()}{#if job.kind === "media"}<Icon
            icon={isAudioPreset(job.format_preset as VideoPreset) ? MusicNote01Icon : Video01Icon}
            size={18}
          />{:else}<FileGlyph
            filename={job.file_name}
            alert={job.status === "failed"}
          />{/if}{/snippet}
      {#if job.thumbnail_url}<Thumbnail
          url={job.thumbnail_url}
          fallback={glyph}
        />{:else}{@render glyph()}{/if}
    </span>
    <span class="copy">
      <span class="name" title={name}>{name}</span>
      {#if unfinished}<SegmentStrip {job} />{/if}
      <span class="line">
        {#if job.media_site}<span class="site" data-site={job.media_site}
            >{siteName(job.media_site)}</span
          >{/if}{#if job.via_fallback}<span class="site" data-site="fallback"
            >{m.prism_fallback_badge()}</span
          >{/if}<span class="facts">{jobLine(job)}</span>
      </span>
      {#if unfinished && job.sign_in === "unread"}<span class="note"
          >{m.prism_notice_sign_in_unread()}</span
        >{/if}
      {#if job.status === "failed"}<DownloadTrouble
          fold
          error={job.error}
          detail={job.error_detail}
          help={job.error_help}
          site={job.media_site}
          onsettings={openSettings}
        />{/if}
    </span>
    <span class="actions">
      {#if isRunning(job)}<IconButton
          icon={PauseIcon}
          label={m.prism_action_pause({ name })}
          size={15}
          onclick={() => act(job, "pause")}
        />{/if}
      {#if job.status === "paused"}<IconButton
          icon={PlayIcon}
          label={m.prism_action_resume({ name })}
          size={15}
          onclick={() => act(job, "resume")}
        />{/if}
      {#if job.status === "failed"}<IconButton
          icon={Refresh01Icon}
          label={m.prism_action_retry({ name })}
          size={15}
          onclick={() => act(job, "resume")}
        />{/if}
      {#if unfinished}<IconButton
          icon={Cancel01Icon}
          label={m.prism_action_cancel({ name })}
          size={15}
          onclick={() => act(job, "cancel")}
        />{/if}
      {#if job.status === "completed"}<IconButton
          icon={Copy01Icon}
          label={m.file_copy_named({ name })}
          size={15}
          onclick={() => copy(job)}
        /><IconButton
          icon={LinkSquare02Icon}
          label={m.prism_action_open({ name })}
          size={15}
          onclick={() => act(job, "open_file")}
        /><IconButton
          icon={FolderOpenIcon}
          label={m.prism_action_reveal({ name })}
          size={15}
          onclick={() => act(job, "show_in_folder")}
        />{/if}
      {#if !isRunning(job)}<IconButton
          icon={Delete02Icon}
          label={m.prism_action_remove({ name })}
          size={15}
          onclick={() => act(job, "remove")}
        />{/if}
    </span>
  </li>
{/snippet}

<section class="prism" aria-label={m.prism_manager_title()} aria-busy={prism.loading()}>
  {#if prism.failed() && !prism.loading()}
    <p class="notice" role="status">{m.prism_manager_unavailable()}</p>
  {:else}
    <div class="strip">
      <section class="card grab" aria-label={m.prism_grab_title()}>
        <header>
          <h2>{m.prism_grab_title()}</h2>
          {#if prism.spaceName()}<span class="aside"
              >{m.prism_manager_space({ space: prism.spaceName() })}</span
            >{/if}
        </header>
        <form class="paste" onsubmit={(event) => void submitLink(event)}>
          <span class="link">
            <Icon icon={Link01Icon} size={15} />
            <Field
              label={m.prism_paste_label()}
              labelHidden
              size="large"
              type="url"
              placeholder={m.prism_paste_placeholder()}
              spellcheck={false}
              autocomplete="off"
              bind:value={link}
            />
          </span>
          <Button size="large" disabled={!link.trim()} onclick={chooseQuality}
            >{m.prism_paste_quality()}</Button
          >
          <Button
            type="submit"
            size="large"
            variant="primary"
            pending={linkBusy}
            disabled={!link.trim()}>{m.prism_paste_download()}</Button
          >
        </form>
        {#if prism.folder()}<p class="aside saves" title={prism.folder()}>
            {m.prism_picker_folder({ folder: prism.folder() ?? "" })}
          </p>{/if}
      </section>

      <section class="card speed" aria-label={m.prism_speed_title()}>
        <h2 class="caps">{m.prism_speed_title()}</h2>
        <div class="reading">
          <p class="rate">
            <span class="rate-value">{rateParts(speed).value}</span>
            <span class="rate-unit">{rateParts(speed).unit}</span>
          </p>
          <svg class="spark" viewBox="0 0 100 32" preserveAspectRatio="none" aria-hidden="true">
            <defs>
              <linearGradient id="prism-spark-fill" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0" class="spark-stop-top" />
                <stop offset="1" class="spark-stop-bottom" />
              </linearGradient>
            </defs>
            {#if spark}<path class="spark-area" d={spark.area} /><path
                class="spark-line"
                d={spark.line}
              />{:else}<path class="spark-line idle" d="M0 31 L100 31" />{/if}
          </svg>
        </div>
        <footer>
          <button type="button" class="limit" onclick={() => openLimit?.()}
            ><Icon icon={DashboardSpeed01Icon} size={13} />{m.prism_speed_limit({
              limit: limit ? rate(limit * 1024) : m.prism_speed_off(),
            })}</button
          >
          <span class="aside">{m.prism_speed_peak()} <strong>{rate(peak)}</strong></span>
        </footer>
      </section>
    </div>

    <section class="card queue" bind:this={queue} aria-label={m.prism_queue_title()}>
      <h2 class="sr-only">{m.prism_queue_title()}</h2>
      <div class="toolbar">
        <span class="tabs"
          ><SegmentedControl
            label={m.prism_filter_label()}
            size="compact"
            value={filter}
            options={PRISM_FILTERS.map((value) => ({
              value,
              label: `${filterLabels[value]()} ${counts[value]}`,
            }))}
            onchange={(value) => (filter = value as PrismFilter)}
          /></span
        >
        <div class="tools">
          <span class="search"
            ><SearchField
              label={m.prism_search()}
              placeholder={m.prism_search_placeholder()}
              bind:value={query}
            /></span
          >
          {#if anyRunning || anyPaused || anyFinished}<span class="bulk">
              {#if anyRunning}<Button variant="ghost" onclick={() => void prism.bulk("pause_all")}
                  >{m.prism_pause_all()}</Button
                >{/if}
              {#if anyPaused}<Button variant="ghost" onclick={() => void prism.bulk("resume_all")}
                  >{m.prism_resume_all()}</Button
                >{/if}
              {#if anyFinished}<Button
                  variant="ghost"
                  onclick={() => void prism.bulk("clear_finished")}
                  >{m.prism_clear_finished()}</Button
                >{/if}
            </span>{/if}
        </div>
      </div>

      {#each groups as group (group.key)}
        <section class="group" data-group={group.key} aria-labelledby={`${uid}-${group.key}`}>
          <h3 class="caps" data-motion-key={group.key} id={`${uid}-${group.key}`}>
            {groupTitles[group.key](String(group.jobs.length))}
          </h3>
          <ul>
            {#each group.jobs as job (job.id)}{@render row(job)}{/each}
          </ul>
        </section>
      {:else}
        {#if all.length}<p class="notice" role="status">{m.prism_empty_filtered()}</p>
        {:else if !prism.loading()}<EmptyState
            title={m.prism_empty_title()}
            description={m.prism_empty()}
          >
            {#snippet icon()}<Icon icon={Download04Icon} size={22} />{/snippet}
          </EmptyState>{/if}
      {/each}
    </section>
  {/if}
</section>

<style>
  /* The page sits beside a sidebar of any width, so what it has room for is
     read from its own width, never the window's. */
  .prism {
    display: grid;
    align-content: start;
    gap: 12px;
    min-width: 0;
    margin-block-end: 12px;
    container: downloads / inline-size;
  }

  .strip {
    display: grid;
    grid-template-columns: minmax(0, 65fr) minmax(0, 35fr);
    gap: 12px;
  }

  .card {
    display: grid;
    align-content: space-between;
    gap: 10px;
    min-width: 0;
    padding: 14px;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-card);
    background: var(--color-card);
  }

  h2,
  h3,
  p {
    margin: 0;
  }

  h2 {
    color: var(--color-text);
    font-size: var(--text-label);
    font-weight: 600;
    line-height: 16px;
  }

  .caps {
    color: var(--color-muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    line-height: 16px;
    text-transform: uppercase;
  }

  header,
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-width: 0;
  }

  .aside {
    overflow: hidden;
    color: var(--color-muted);
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
    line-height: 16px;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .aside strong {
    color: var(--color-text);
    font-weight: 550;
  }

  .paste {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .paste :global(.ui-button) {
    flex: none;
  }

  .link {
    position: relative;
    flex: 1;
    min-width: 0;
    color: var(--color-muted);
  }

  .link > :global(svg) {
    position: absolute;
    inset-block-start: 50%;
    inset-inline-start: 12px;
    translate: 0 -50%;
    pointer-events: none;
  }

  .link :global(.ui-input) {
    padding-inline-start: 34px;
    text-overflow: ellipsis;
  }

  .reading {
    display: flex;
    align-items: center;
    gap: 16px;
    min-width: 0;
  }

  /* The page's one live number, set large; its unit small beside it. */
  .rate {
    display: flex;
    flex: none;
    align-items: baseline;
    gap: 5px;
    font-variant-numeric: tabular-nums;
  }

  .rate-value {
    color: var(--color-text);
    font-size: 28px;
    font-weight: 650;
    letter-spacing: -0.02em;
    line-height: 34px;
  }

  .rate-unit {
    color: var(--color-muted);
    font-size: var(--text-label);
    font-weight: 550;
  }

  .spark {
    flex: 1;
    width: 0;
    min-width: 0;
    height: 34px;
  }

  .spark-stop-top {
    stop-color: var(--color-info);
    stop-opacity: 0.32;
  }

  .spark-stop-bottom {
    stop-color: var(--color-info);
    stop-opacity: 0;
  }

  .spark-area {
    fill: url("#prism-spark-fill");
  }

  .spark-line {
    fill: none;
    stroke: var(--color-info);
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .spark-line.idle {
    stroke: var(--color-border-strong);
  }

  .limit {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 5px;
    margin-block: -2px;
    padding: 2px 8px;
    border: 0;
    border-radius: var(--radius-capsule);
    background: var(--color-fill);
    color: var(--color-text);
    font: inherit;
    font-size: var(--text-caption);
    font-variant-numeric: tabular-nums;
    line-height: 16px;
    cursor: default;
    transition: background-color var(--motion-instant) var(--ease-smooth);
  }

  .limit:hover {
    background: var(--color-fill-hover);
  }

  .limit:focus-visible {
    outline: 2px solid var(--color-ring);
    outline-offset: 2px;
  }

  .queue {
    gap: 14px;
    padding-block-end: 8px;
  }

  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .tabs {
    display: flex;
    min-width: 0;
    max-width: 100%;
  }

  /* The search and the buttons share a row, and move to the next together. */
  .tools {
    display: flex;
    flex: 1 1 auto;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    min-width: 0;
  }

  .search {
    --search-height: var(--control-height);

    flex: 1 1 130px;
    width: 130px;
    max-width: 240px;
  }

  .bulk {
    display: flex;
    flex: none;
    gap: 2px;
  }

  .group {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  /* Also where it fades alone, its group gone. */
  h3 {
    padding-inline-start: 8px;
  }

  ul {
    display: grid;
    gap: 1px;
    min-width: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    padding: 8px;
    border-radius: var(--radius-row);
    transition: background-color var(--motion-instant) var(--ease-smooth);
  }

  li:global([data-file-drag]) {
    cursor: grab;
  }

  li:global([data-dragging]) {
    cursor: grabbing;
    opacity: 0.6;
  }

  li:hover,
  li:focus-within {
    background: var(--row-hover);
  }

  /* Not its fading picture, put back in the document: that would start over. */
  li:global([data-arriving]:not([inert])) {
    animation: arrive var(--motion-base) var(--ease-emphasized) calc(var(--at) * 20ms) backwards;
  }

  @keyframes arrive {
    from {
      opacity: 0;
    }
  }

  .tile {
    display: grid;
    flex: none;
    place-items: center;
    width: 64px;
    height: 36px;
    overflow: hidden;
    border-radius: var(--radius-inset);
    background: var(--color-fill);
    color: var(--color-muted);
  }

  /* The tile is the plate; the glyph inside it needs none of its own. */
  .tile :global(.glyph) {
    background: none;
    box-shadow: none;
  }

  .copy {
    display: grid;
    flex: 1;
    gap: 5px;
    min-width: 0;
  }

  .name {
    overflow: hidden;
    color: var(--color-text);
    font-size: var(--text-body);
    font-weight: 500;
    line-height: 18px;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  li:is([data-status="failed"], [data-status="cancelled"]) .name {
    color: var(--color-muted);
  }

  .line {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    color: var(--color-muted);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    line-height: 16px;
    white-space: nowrap;
  }

  .facts {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  li[data-status="failed"] .facts {
    color: var(--color-danger);
  }

  .site {
    flex: none;
    padding-inline: 6px;
    border-radius: var(--radius-capsule);
    background: var(--color-fill);
    color: var(--color-label-secondary);
    font-size: 10.5px;
    font-weight: 550;
  }

  .site[data-site="youtube"] {
    background: var(--color-soft-rose-wash);
    color: var(--color-soft-rose-ink);
  }

  .site[data-site="spotify"] {
    background: var(--color-soft-mint-wash);
    color: var(--color-soft-mint-ink);
  }

  .site[data-site="instagram"] {
    background: var(--color-soft-lilac-wash);
    color: var(--color-soft-lilac-ink);
  }

  .site:is([data-site="tiktok"], [data-site="facebook"]) {
    background: var(--color-soft-sky-wash);
    color: var(--color-soft-sky-ink);
  }

  .site:is([data-site="x"], [data-site="threads"]) {
    background: var(--color-soft-lilac-wash);
    color: var(--color-soft-lilac-ink);
  }

  .site[data-site="reddit"] {
    background: var(--color-soft-rose-wash);
    color: var(--color-soft-rose-ink);
  }

  .site[data-site="fallback"] {
    background: var(--color-soft-lemon-wash);
    color: var(--color-soft-lemon-ink);
  }

  .note {
    color: var(--color-muted);
    font-size: 11.5px;
    line-height: 1.45;
  }

  .actions {
    display: flex;
    flex: none;
    gap: 2px;
  }

  .notice {
    padding: 10px 8px;
    color: var(--color-muted);
    font-size: var(--text-label);
  }

  /* A 760px window, less the page's own margins. */
  @container downloads (max-width: 700px) {
    .strip {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @container downloads (max-width: 560px) {
    .paste {
      flex-wrap: wrap;
    }

    .link {
      flex-basis: 100%;
    }

    .paste :global(.ui-button) {
      flex: 1;
    }

    .tools {
      flex-wrap: wrap;
    }

    .tabs,
    .tools,
    .search {
      flex: 1 1 100%;
      max-width: none;
    }

    .tabs :global(.segmented) {
      display: grid;
      width: 100%;
    }

    .tabs :global(.segment) {
      padding-inline: 4px;
    }

    .tile {
      width: 44px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    li,
    .limit {
      transition: none;
    }
  }
</style>
