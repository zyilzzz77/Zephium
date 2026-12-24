<script lang="ts">
  import { tick } from "svelte";
  import { ArrowRight01Icon, Cancel01Icon } from "@hugeicons/core-free-icons";
  import { commands } from "$shared/ipc/bindings";
  import { preferences } from "$domain/preferences";
  import { surface as browserPage } from "$domain/surface";
  import { tabs } from "$domain/tabs";
  import { airspaceCut } from "$session/airspace.svelte";
  import * as m from "$shared/i18n/messages";
  import { smoothScroll } from "$shared/lib/smooth-scroll";
  import Button from "$shared/ui/Button";
  import Icon from "$shared/ui/Icon";
  import IconButton from "$shared/ui/IconButton";
  import Toast from "$shared/ui/Toast";
  import * as panel from "../lib/panel.svelte";
  import ClipboardList from "./ClipboardList.svelte";

  /** The quick panel: Alt+V, choose, and it is in the page. It floats above
   *  page views through its own airspace cut and never blocks the page. */
  const KEY = "clipboard-panel";
  const NOTICE_MS = 4500;

  let open = $derived(panel.isOpen());
  let enabled = $derived(preferences.value("clipboard.enabled") === "true");
  let notice = $derived(panel.lastNotice());
  let search = $state<HTMLInputElement>();
  let box = $state<HTMLElement>();

  $effect(() => {
    if (!open) return;
    void tick().then(() => (search ?? box)?.focus({ preventScroll: true }));
  });

  // Another tab or page is another place to paste.
  let place = $derived(`${tabs.activeId() ?? ""}|${browserPage.currentPage() ?? ""}`);
  let opened = "";
  $effect(() => {
    if (!open) opened = "";
    else if (opened === "") opened = place;
    else if (opened !== place) panel.dismiss(false);
  });

  function onKeydown(event: KeyboardEvent) {
    if (!open || event.isComposing || event.key !== "Escape") return;
    // A dialog over the panel answers Escape itself.
    if (document.querySelector("dialog[open]")) return;
    event.preventDefault();
    event.stopPropagation();
    panel.dismiss();
  }

  function onPointerDown(event: PointerEvent) {
    if (!open || !(event.target instanceof Element)) return;
    if (event.target.closest(".clipboard-panel, .preview")) return;
    panel.dismiss(false);
  }

  function openHistory() {
    panel.dismiss(false);
    void commands.runCommand("settings.clipboard").catch(() => {});
  }

  type CutParams = Parameters<typeof airspaceCut>[1];
  /** The toast positions itself; its own box is what the cut must cover. */
  function toastCut(node: HTMLElement, params: CutParams) {
    return airspaceCut(node.querySelector<HTMLElement>(".ui-toast") ?? node, params);
  }
</script>

<svelte:window onkeydowncapture={onKeydown} onpointerdowncapture={onPointerDown} />

{#if open}
  <div
    bind:this={box}
    class="clipboard-panel"
    role="dialog"
    tabindex="-1"
    aria-label={m.clipboard_title()}
    data-airspace-key={KEY}
    use:airspaceCut={{ key: KEY, active: open, radius: 18 }}
  >
    <header>
      <h2>{m.clipboard_title()}</h2>
      <IconButton
        icon={Cancel01Icon}
        label={m.clipboard_close()}
        size={14}
        buttonSize={26}
        onclick={() => panel.dismiss()}
      />
    </header>
    <!-- One middle for both, so turning the history on does not enter again. -->
    <div class="body" use:smoothScroll>
      {#if enabled}
        <ClipboardList bind:search onpaste={(id) => void panel.paste(id)} />
      {:else}
        <div class="start">
          <p>{m.clipboard_off_help()}</p>
          <p>{m.clipboard_privacy()}</p>
          <Button
            variant="primary"
            disabled={preferences.saving()}
            onclick={() => void preferences.set("clipboard.enabled", "true")}
            >{m.clipboard_enable()}</Button
          >
        </div>
      {/if}
    </div>
    <footer>
      <button type="button" class="all" onclick={openHistory}>
        <span>{m.clipboard_open_settings()}</span>
        <Icon icon={ArrowRight01Icon} size={14} />
      </button>
    </footer>
  </div>
{/if}

{#if notice}{#key notice.seq}
    <div
      class="clipboard-toast"
      data-airspace-key="clipboard-toast"
      use:toastCut={{ key: "clipboard-toast", active: true, radius: 18 }}
    >
      <Toast
        message={notice.text === "ready" ? m.clipboard_ready() : m.clipboard_failed()}
        tone={notice.text === "ready" ? "neutral" : "danger"}
        duration={NOTICE_MS}
        closeLabel={m.clipboard_close()}
        onclose={panel.dismissNotice}
      />
    </div>
  {/key}{/if}

<style>
  .clipboard-panel {
    position: fixed;
    top: 52px;
    right: 16px;
    z-index: 41;
    display: grid;

    /* The heading and the way to Settings stay; only the middle scrolls. */
    grid-template-rows: auto minmax(0, 1fr) auto;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    box-sizing: border-box;
    width: min(400px, calc(100vw - 24px));
    max-height: min(640px, calc(100vh - 68px));
    padding: 12px;
    overflow: hidden;
    border-radius: var(--radius-card);
    background: var(--color-surface);
    color: var(--color-text);
    box-shadow: var(--shadow-menu);
    outline: none;
  }

  /* The window is cut to the panel and cannot blend it with the page: the panel
     is there at once, and only what it holds arrives. */
  .clipboard-panel > * {
    animation: panel-content-in var(--motion-base) var(--ease-emphasized);
  }

  @keyframes panel-content-in {
    from {
      opacity: 0;
      translate: 0 6px;
    }
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h2 {
    margin: 0;
    font-size: var(--text-label);
    font-weight: 600;
  }

  .body {
    min-height: 0;
    overflow: hidden auto;
    overscroll-behavior: contain;
  }

  /* Nothing here to scroll, and the button's focus ring would be cut off. */
  .body:has(> .start) {
    overflow: visible;
  }

  .start {
    display: grid;
    gap: 10px;
    justify-items: start;
  }

  p {
    margin: 0;
    color: var(--color-muted);
    font-size: var(--text-body);
    line-height: 1.5;
  }

  .start p:first-child {
    color: var(--color-text);
  }

  .all {
    display: flex;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    padding: 8px 10px;
    border: 0;
    border-radius: var(--radius-inset);
    background: none;
    color: var(--color-text);
    font: inherit;
    font-size: var(--text-body);
    cursor: default;
  }

  .all:hover,
  .all:focus-visible {
    background: var(--row-active);
  }

  .all:focus-visible {
    outline: 2px solid var(--color-ring);
    outline-offset: -2px;
  }

  /* The toast places itself; this wrapper only carries its airspace cut. */
  .clipboard-toast {
    position: absolute;
    width: 0;
    height: 0;
  }
</style>
