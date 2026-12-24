<script lang="ts">
  import {
    AppWindowIcon,
    ArrowExpand01Icon,
    Copy01Icon,
    Delete02Icon,
    Globe02Icon,
    HelpCircleIcon,
    PinIcon,
    PinOffIcon,
  } from "@hugeicons/core-free-icons";
  import { commands, type ClipboardItem } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
  import Icon from "$shared/ui/Icon";
  import IconButton from "$shared/ui/IconButton";
  import { exactTime, measure, pictureUrl, relativeTime } from "../lib/format";

  /** One copied text or picture: what it is, where it came from and when. */
  let {
    item,
    now,
    onpaste,
    onpreview,
  }: {
    item: ClipboardItem;
    now: number;
    /** Given in the quick panel, where choosing an entry pastes it. */
    onpaste?: (id: string) => void;
    onpreview: (item: ClipboardItem, from: HTMLElement | undefined) => void;
  } = $props();

  let whole = $state<string | null>(null);
  let copied = $state(false);
  let thumbnail = $state<HTMLElement>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => () => clearTimeout(timer));

  let picture = $derived(pictureUrl(item.thumbnail));
  let preview = $derived(item.text ?? m.clipboard_unreadable());
  // The preview is cut at 400 characters and shows four lines at rest.
  let long = $derived((item.chars ?? 0) > 200 || (item.lines ?? 1) > 4);
  let name = $derived(
    item.image === null
      ? preview.trim().slice(0, 80)
      : m.clipboard_picture({ size: measure(item) }),
  );
  let source = $derived.by(() => {
    if (item.source === "zephium")
      return {
        icon: Globe02Icon,
        name: item.site_host ?? item.site_title ?? "Zephium",
        kind: item.site_host || item.site_title ? "Zephium" : null,
      };
    if (item.source === "windows")
      return {
        icon: AppWindowIcon,
        name: item.app ?? m.clipboard_source_unknown(),
        kind: "Windows",
      };
    if (item.source === "unknown")
      return { icon: HelpCircleIcon, name: m.clipboard_source_unknown(), kind: null };
    return null;
  });

  async function toggleWhole() {
    whole = whole === null ? await commands.clipboardText(item.id).catch(() => null) : null;
  }

  async function copy() {
    const outcome = await commands.clipboardUse(item.id, false).catch(() => "failed" as const);
    copied = outcome !== "failed";
    clearTimeout(timer);
    timer = setTimeout(() => (copied = false), 1600);
  }

  function choose() {
    if (onpaste) onpaste(item.id);
    else if (item.image !== null) onpreview(item, thumbnail);
    else if (long) void toggleWhole();
    else void copy();
  }
</script>

<li class="entry" class:quick={onpaste !== undefined} data-motion-key={item.id}>
  <button
    type="button"
    class="content"
    aria-label={onpaste ? m.clipboard_paste_label({ name }) : name}
    aria-expanded={!onpaste && long ? whole !== null : undefined}
    data-entry
    onclick={choose}
  >
    {#if item.image !== null}
      {#if picture}<img
          bind:this={thumbnail}
          class="picture"
          src={picture}
          alt=""
          loading="lazy"
          decoding="async"
        />{/if}
    {:else}
      <span class="text" class:whole={whole !== null}>{whole ?? preview}</span>
    {/if}
  </button>
  <div class="about">
    {#if source}
      <span class="source" title={item.site_title ?? source.name}>
        <Icon icon={source.icon} size={13} />
        <strong>{source.name}</strong>
        {#if source.kind}<span class="kind">{source.kind}</span>{/if}
      </span>
      {#if item.site_host && item.site_title}<span class="page">{item.site_title}</span>{/if}
    {/if}
    <span class="when">
      <time datetime={new Date(item.copied_at * 1000).toISOString()}
        >{relativeTime(item.copied_at, now)}</time
      >
      <span>{exactTime(item.copied_at)}</span>
      {#if item.used_at !== null}<span
          >{m.clipboard_last_used({ when: relativeTime(item.used_at, now) })}</span
        >{/if}
    </span>
    <span class="size">{measure(item)}</span>
  </div>
  <div class="actions">
    {#if copied}<span class="done" role="status">{m.clipboard_copied()}</span>{/if}
    {#if item.image !== null}<IconButton
        icon={ArrowExpand01Icon}
        label={m.clipboard_preview()}
        size={14}
        buttonSize={26}
        onclick={() => onpreview(item, thumbnail)}
      />{/if}
    <IconButton
      icon={Copy01Icon}
      label={m.clipboard_copy()}
      size={14}
      buttonSize={26}
      onclick={() => void copy()}
    />
    <IconButton
      icon={item.pinned ? PinOffIcon : PinIcon}
      label={item.pinned ? m.clipboard_unpin() : m.clipboard_pin()}
      size={14}
      buttonSize={26}
      onclick={() => void commands.clipboardPin(item.id, !item.pinned).catch(() => {})}
    />
    <IconButton
      icon={Delete02Icon}
      label={m.clipboard_delete()}
      size={14}
      buttonSize={26}
      onclick={() => void commands.clipboardDelete(item.id).catch(() => {})}
    />
  </div>
</li>

<style>
  .entry {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 6px 12px;
    padding: 12px;
    border-radius: var(--radius-inset);
  }

  .entry:hover,
  .entry:focus-within {
    background: var(--row-active);
  }

  .entry + :global(.entry) {
    margin-top: 2px;
  }

  .quick {
    padding: 10px;
  }

  .content {
    grid-column: 1 / -1;
    min-width: 0;
    padding: 0;
    border: 0;
    border-radius: var(--radius-control-compact);
    background: none;
    color: var(--color-text);
    font: inherit;
    text-align: start;
    cursor: default;
  }

  .content:focus-visible {
    outline: 2px solid var(--color-ring);
    outline-offset: 2px;
  }

  .text {
    display: -webkit-box;
    overflow: hidden;
    font-size: var(--text-body);
    line-height: 1.45;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 4;
    line-clamp: 4;
  }

  .quick .text {
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .text.whole {
    display: block;
    max-height: 360px;
    overflow: auto;
    user-select: text;
  }

  .picture {
    display: block;
    max-width: 100%;
    max-height: 140px;
    border-radius: var(--radius-control-compact);
    background: var(--color-fill);
    object-fit: contain;
  }

  .quick .picture {
    max-height: 96px;
  }

  .about {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 10px;
    min-width: 0;
    color: var(--color-muted);
    font-size: var(--text-caption);
    line-height: 18px;
  }

  .source {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    color: var(--color-text);
  }

  .source strong {
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .kind,
  .when,
  .size,
  .page {
    color: var(--color-muted);
  }

  .page {
    overflow: hidden;
    max-width: 24ch;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .when {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 0 8px;
  }

  .actions {
    display: flex;
    align-items: center;
    align-self: end;
    gap: 2px;
  }

  .done {
    color: var(--color-muted);
    font-size: var(--text-caption);
  }
</style>
