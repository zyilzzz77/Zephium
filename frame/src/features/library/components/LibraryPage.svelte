<script lang="ts">
  import * as m from "$shared/i18n/messages";
  import { surface as browser } from "$domain/surface";
  import { tabs } from "$domain/tabs";
  import { loadDownloadsList, loadDownloadsToolbar, loadPrismDownloads } from "$features/downloads";
  import { handleNativeSection } from "$features/settings";
  import LazyView from "$shared/ui/LazyView";
  import IconButton from "$shared/ui/IconButton";
  import { smoothScroll } from "$shared/lib/smooth-scroll";
  import { ArrowLeft02Icon } from "@hugeicons/core-free-icons";
  let { kind }: { kind: "downloads" } = $props();
  function openSettings(section: string) {
    handleNativeSection(section);
    void browser.open("settings");
  }
</script>

<section class="library-shell" data-library={kind}>
  <header class="internal-toolbar">
    <IconButton
      icon={ArrowLeft02Icon}
      label={m.settings_back()}
      onclick={() => void browser.close()}
    /><span class="toolbar-current">{m.browser_downloads_title()}</span>
    {#if tabs.profile()?.id}{#await loadDownloadsToolbar() then { default: DownloadsToolbar }}<DownloadsToolbar
          openSettings={() => openSettings("settings.section.downloads")}
        />{/await}{/if}
  </header>
  <div class="library-content" use:smoothScroll>
    <header class="settings-page-heading">
      <h1>{m.browser_downloads_title()}</h1>
      <p>{m.browser_downloads_description()}</p>
    </header>
    {#if tabs.profile()?.id}{#key tabs.profile()?.id}<LazyView
          loader={loadPrismDownloads}
          loadingLabel={m.download_loading()}
          failureLabel={m.surface_render_failed()}
          retryLabel={m.surface_retry()}
          >{#snippet children(PrismDownloads)}<PrismDownloads
              profile={tabs.profile()!.id}
              openLimit={() => openSettings("settings.section.downloads.speed")}
              openSettings={() => openSettings("settings.section.downloads")}
            />{/snippet}</LazyView
        ><LazyView
          loader={loadDownloadsList}
          loadingLabel={m.download_loading()}
          failureLabel={m.surface_render_failed()}
          retryLabel={m.surface_retry()}
          >{#snippet children(DownloadsList)}<DownloadsList
              profile={tabs.profile()!.id}
              beneath
            />{/snippet}</LazyView
        >{/key}{/if}
  </div>
</section>

<style>
  /* A list to scan rather than a page to read: wider than the other pages,
     and its heading sits close to what it names. */
  .library-content {
    padding-block: 12px 32px;
    padding-inline: calc(max(0px, (100% - 1120px) / 2) + clamp(16px, 4vw, 40px));
  }

  .settings-page-heading {
    margin-block-end: 16px;
  }

  .settings-page-heading h1 {
    font-size: var(--text-title);
  }

  .settings-page-heading > p {
    margin-block-start: 2px;
  }
</style>
