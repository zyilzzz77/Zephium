<script lang="ts">
  import type { ClipboardFrom, ClipboardItem, ClipboardKind } from "$shared/ipc/bindings";
  import * as m from "$shared/i18n/messages";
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
  let previewed = $state<ClipboardItem | null>(null);
  let now = $state(Date.now());
  let list = $state<HTMLElement>();

  $effect(() => {
    // Read again with each new list, and as the minutes pass.
    void history.items();
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(timer);
  });

  function walk(event: KeyboardEvent) {
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step === 0 || event.isComposing) return;
    const entries = [...(list?.querySelectorAll<HTMLElement>("[data-entry]") ?? [])];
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
        <ClipboardRow {item} {now} {onpaste} onpreview={(chosen) => (previewed = chosen)} />
      {/each}
    </ul>
    {#if history.more()}<div class="more">
        <Button variant="ghost" size="compact" onclick={() => history.showMore()}
          >{m.clipboard_show_more()}</Button
        >
      </div>{/if}
  {/if}
</div>
{#if previewed}<ClipboardPreview item={previewed} onclose={() => (previewed = null)} />{/if}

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
