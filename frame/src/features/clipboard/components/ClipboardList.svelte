<script lang="ts">
  import { untrack } from "svelte";
  import type { ClipboardFrom, ClipboardItem, ClipboardKind } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
  import { ListMotion } from "$shared/lib/list-motion";
  import { reducedMotion } from "$shared/lib/motion";
  import Button from "$shared/ui/Button";
  import SearchField from "$shared/ui/SearchField";
  import SegmentedControl from "$shared/ui/SegmentedControl";
  import { createHistory } from "../lib/history.svelte";
  import ClipboardPreview from "./ClipboardPreview.svelte";
  import ClipboardRow from "./ClipboardRow.svelte";

  /** The history with its search and filters: the same list in Settings and in
   *  the quick panel, where `onpaste` makes choosing an entry paste it. */
  let {
    onpaste,
    search = $bindable(),
  }: { onpaste?: (id: string) => void; search?: HTMLInputElement } = $props();

  const history = createHistory();
  let previewed = $state.raw<{ item: ClipboardItem; from: HTMLElement | undefined } | null>(null);
  let now = $state(Date.now());
  let list = $state<HTMLElement>();

  $effect(() => {
    // Read again with each new list, and as the minutes pass.
    void history.items();
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(timer);
  });

  // An entry that goes lets the others close up. A search, a filter, a longer
  // list and a new copy only change what is there.
  const motion = new ListMotion();
  let shape = $derived(
    history
      .items()
      .map((item) => item.id)
      .join(),
  );
  $effect.pre(() => {
    void shape;
    untrack(() => {
      if (history.edited()) return motion.capture(list);
      // An entry copied again is put elsewhere in the document, where it would
      // arrive a second time.
      for (const row of list?.children ?? []) row.removeAttribute("data-arriving");
    });
  });
  $effect(() => {
    void shape;
    untrack(() => motion.play(list));
  });

  // The first list to load, or to be found empty, is the only one to arrive,
  // and not over a page. The rows are marked by hand, so none that is drawn
  // later can be.
  let waiting = true;
  $effect(() => {
    if (!waiting || !history.loaded() || history.failed()) return;
    waiting = false;
    if (onpaste || !list || reducedMotion()) return;
    const rows = [...list.querySelectorAll<HTMLElement>("[data-motion-key]")].slice(0, 8);
    for (const [at, row] of rows.entries()) {
      row.style.setProperty("--at", `${at}`);
      row.dataset.arriving = "";
      const over = () => void delete row.dataset.arriving;
      void Promise.all(row.getAnimations().map((arrival) => arrival.finished)).then(over, over);
    }
  });

  function walk(event: KeyboardEvent) {
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step === 0 || event.isComposing) return;
    // An entry still fading after it was deleted has no key.
    const entries = [
      ...(list?.querySelectorAll<HTMLElement>("[data-motion-key] > [data-entry]") ?? []),
    ];
    if (entries.length === 0) return;
    const at = entries.indexOf(document.activeElement as HTMLElement);
    // Only from the search field or an entry: elsewhere the arrows are the
    // focused control's own.
    if (at === -1 && document.activeElement !== search) return;
    event.preventDefault();
    if (at + step < 0) search?.focus();
    else entries[Math.min(entries.length - 1, at + step)]?.focus();
  }

  function first(event: KeyboardEvent) {
    const top = history.items()[0];
    if (event.key !== "Enter" || event.isComposing || !onpaste || !top) return;
    event.preventDefault();
    onpaste(top.id);
  }
</script>

<!-- The arrows only move focus between the controls inside. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="history" class:quick={onpaste !== undefined} onkeydown={walk}>
  <div class="filters">
    <div class="search">
      <SearchField
        label={m.clipboard_search()}
        placeholder={m.clipboard_search()}
        bind:ref={search}
        value={history.query}
        oninput={(value) => (history.query = value)}
        inputProps={{ onkeydown: first, maxlength: 200, spellcheck: false }}
      />
    </div>
    <SegmentedControl
      label={m.clipboard_filter_kind()}
      size="compact"
      value={history.kind}
      options={[
        { value: "all", label: m.clipboard_all() },
        { value: "text", label: m.clipboard_text() },
        { value: "image", label: m.clipboard_images() },
        { value: "pinned", label: m.clipboard_pinned() },
      ]}
      onchange={(value) => (history.kind = value as ClipboardKind)}
    />
    <SegmentedControl
      label={m.clipboard_filter_source()}
      size="compact"
      value={history.from}
      options={[
        { value: "all", label: m.clipboard_all_sources() },
        { value: "zephium", label: "Zephium" },
        { value: "windows", label: "Windows" },
      ]}
      onchange={(value) => (history.from = value as ClipboardFrom)}
    />
  </div>
  {#if history.failed()}
    <p class="note" role="alert">{m.clipboard_unavailable()}</p>
  {:else if history.locked()}
    <p class="note" role="alert">{m.clipboard_locked()}</p>
  {:else if history.loaded() && history.items().length === 0}
    <p class="note">
      {history.narrowed() ? m.clipboard_no_matches() : m.clipboard_empty()}
    </p>
  {:else}
    <ul bind:this={list} aria-label={m.clipboard_title()}>
      {#each history.items() as item (item.id)}
        <ClipboardRow
          {item}
          {now}
          {onpaste}
          onpreview={(item, from) => (previewed = { item, from })}
        />
      {/each}
    </ul>
    {#if history.more()}<div class="more">
        <Button variant="ghost" size="compact" onclick={() => history.showMore()}
          >{m.clipboard_show_more()}</Button
        >
      </div>{/if}
  {/if}
</div>
{#if previewed}<ClipboardPreview
    {...previewed}
    still={onpaste !== undefined}
    onclose={() => (previewed = null)}
  />{/if}

<style>
  .history {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .search {
    flex: 1 1 220px;
    min-width: 0;
  }

  .quick .search {
    flex-basis: 100%;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /* Not its fading picture, put back in the document: that would start over. */
  ul > :global([data-arriving]:not([inert])) {
    animation: arrive var(--motion-base) var(--ease-emphasized) calc(var(--at) * 20ms) backwards;
  }

  @keyframes arrive {
    from {
      opacity: 0;
      translate: 0 4px;
    }
  }

  /* In the panel a fading entry must not hold the scroll range open. */
  .quick ul {
    overflow: clip;
  }

  .note {
    margin: 0;
    padding: 24px 12px;
    color: var(--color-muted);
    font-size: var(--text-body);
    text-align: center;
  }

  .more {
    display: grid;
    justify-items: center;
  }
</style>
