<script lang="ts">
  import { FolderOpenIcon, Settings02Icon } from "@hugeicons/core-free-icons";
  import Button from "$shared/ui/Button";
  import Icon from "$shared/ui/Icon";
  import * as m from "$shared/i18n/messages";
  import { prism } from "../lib/prism.svelte";

  /** What the Downloads page's header holds beside its title: whether the
   *  media tools are there, the Space's folder and the settings. The page
   *  itself loads the Space these follow. */
  let { openSettings }: { openSettings: () => void } = $props();

  let tools = $derived(prism.tools());
  let installing = $derived(prism.toolsInstalling());
  let phase = $derived(
    installing
      ? "installing"
      : tools?.ready
        ? "ready"
        : prism.toolsFailed()
          ? "failed"
          : tools
            ? "missing"
            : null,
  );
  let status = $derived.by(() => {
    if (phase === "ready") return m.prism_tools_ready();
    if (phase === "failed") return m.prism_tools_failed();
    if (phase === "missing") return m.prism_tools_missing();
    return m.prism_tools_installing({ tool: prism.toolsProgress()?.tool ?? "yt-dlp" });
  });
</script>

<div class="downloads-toolbar">
  <span class="status" role="status">
    {#if phase}<span class="pill" data-state={phase} title={status}><span>{status}</span></span
      >{/if}
  </span>
  {#if phase === "missing" || phase === "failed"}<Button
      variant="primary"
      onclick={() => void prism.installTools()}>{m.prism_tools_install()}</Button
    >{/if}
  <span class="spacer"></span>
  {#if prism.folder() && !prism.failed()}<Button onclick={() => void prism.openFolder()}
      ><Icon icon={FolderOpenIcon} size={14} />{m.prism_open_folder()}</Button
    >{/if}
  <Button aria-label={m.prism_download_settings()} onclick={openSettings}
    ><Icon icon={Settings02Icon} size={14} />{m.settings_title()}</Button
  >
</div>

<style>
  .downloads-toolbar {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .downloads-toolbar :global(.ui-button) {
    flex: none;
  }

  .status {
    display: flex;
    min-width: 0;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 2px 9px 2px 8px;
    border-radius: var(--radius-capsule);
    background: var(--color-fill);
    color: var(--color-muted);
    font-size: var(--text-caption);
    line-height: 16px;
    white-space: nowrap;
  }

  .pill > span {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pill::before {
    content: "";
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentcolor;
  }

  .pill[data-state="ready"] {
    background: var(--color-soft-mint-wash);
    color: var(--color-soft-mint-ink);
  }

  .pill[data-state="installing"] {
    background: var(--color-soft-sky-wash);
    color: var(--color-soft-sky-ink);
  }

  .pill[data-state="failed"] {
    background: var(--color-soft-rose-wash);
    color: var(--color-soft-rose-ink);
  }

  .spacer {
    flex: 1;
  }
</style>
