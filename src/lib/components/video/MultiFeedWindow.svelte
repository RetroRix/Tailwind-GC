<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<script lang="ts">
  // Multi-feed video window (Tailwind .22) — up to four feeds in one window:
  // feed 1 is the primary video source (the same stream every other surface shows),
  // feeds 2–4 are extra RTSP sources decoded through the MJPEG path (one backend
  // ffmpeg per feed — see stores/extraFeeds.ts). Layouts: single / side-by-side /
  // quad / picture-in-picture. Extra feeds default off + unconfigured; they are
  // configured in the Video panel and started when this window opens.
  //
  // Honest limit: a primary feed running on the native hole-punch sink renders into
  // a hardware layer owned by the main video surfaces — it cannot be composited
  // into this grid, so cell 1 says so instead of showing a black box.
  import { t } from 'svelte-i18n';
  import { settings, type VideoLayout } from '$lib/stores/settings';
  import { videoState, videoStream, bindVideoEl } from '$lib/stores/video';
  import { canvasSink, mjpegSink } from '$lib/controllers/mjpegSink';
  import {
    extraFeedRuntime, multiFeedOpen, startExtraFeed, stopExtraFeed,
    startEnabledExtraFeeds, stopAllExtraFeeds,
  } from '$lib/stores/extraFeeds';

  const layout = $derived($settings.videoFeeds.layout);
  const extras = $derived($settings.videoFeeds.extra);
  const cells = $derived(
    layout === 'single' ? [1] : layout === 'quad' ? [1, 2, 3, 4] : [1, 2],
  );

  let primaryVideoEl = $state<HTMLVideoElement | null>(null);
  $effect(() => { bindVideoEl(primaryVideoEl, $videoStream); });

  // Opening the window starts the enabled extra feeds; closing stops them (each is
  // a live ffmpeg — don't leave decoders running behind a closed window).
  let wasOpen = false;
  $effect(() => {
    const open = $multiFeedOpen;
    if (open && !wasOpen) startEnabledExtraFeeds();
    if (!open && wasOpen) stopAllExtraFeeds();
    wasOpen = open;
  });

  function setLayout(l: VideoLayout): void {
    settings.patch({ videoFeeds: { ...$settings.videoFeeds, layout: l } });
    if (l === 'single') stopAllExtraFeeds();
    else startEnabledExtraFeeds();
  }

  function feedName(n: number): string {
    if (n === 1) return $t('video.feedPrimary');
    const def = extras[n - 2];
    return def?.name.trim() || `${$t('video.feed')} ${n}`;
  }
</script>

{#if $multiFeedOpen}
  <div class="mf-win" role="dialog" aria-label={$t('video.multiFeed')}>
    <div class="mf-head">
      <span class="mf-title">{$t('video.multiFeed')}</span>
      <div class="mf-layouts" role="group" aria-label="Layout">
        {#each [['single', '▢'], ['dual', '▦'], ['quad', '▩'], ['pip', '◱']] as [l, glyph]}
          <button class="mf-lbtn" class:active={layout === l} title={l} onclick={() => setLayout(l as VideoLayout)}>{glyph}</button>
        {/each}
      </div>
      <button class="mf-close" onclick={() => multiFeedOpen.set(false)} title={$t('window.close')} aria-label={$t('window.close')}>×</button>
    </div>

    <div class="mf-grid" class:layout-single={layout === 'single'} class:layout-dual={layout === 'dual'} class:layout-quad={layout === 'quad'} class:layout-pip={layout === 'pip'}>
      {#each cells as n (n)}
        <div class="mf-cell" class:pip-small={layout === 'pip' && n === 2}>
          <span class="mf-tag">{feedName(n)}</span>
          {#if n === 1}
            {#if $videoState.nativeSink}
              <div class="mf-note">{$t('video.multiNativeNote')}</div>
            {:else if $videoState.enabled && $videoState.mjpegUrl}
              {#if $canvasSink}
                <canvas use:mjpegSink></canvas>
              {:else}
                <!-- svelte-ignore a11y_missing_attribute -->
                <img src={$videoState.mjpegUrl} alt="" />
              {/if}
            {:else if $videoState.enabled && $videoStream}
              <!-- svelte-ignore a11y_media_has_caption -->
              <video bind:this={primaryVideoEl} autoplay muted playsinline></video>
            {:else}
              <div class="mf-note">{$t('video.multiPrimaryOff')}</div>
            {/if}
          {:else}
            {@const rt = $extraFeedRuntime[n - 2]}
            {@const def = extras[n - 2]}
            {#if rt.status === 'live' && rt.mjpegUrl}
              <!-- svelte-ignore a11y_missing_attribute -->
              <img src={rt.mjpegUrl} alt="" />
            {:else if rt.status === 'starting'}
              <div class="mf-note">{$t('video.starting')}</div>
            {:else if rt.status === 'error'}
              <div class="mf-note mf-err">⚠ {rt.error}<br />
                <button class="mf-retry" onclick={() => void startExtraFeed(n - 2)}>{$t('video.multiRetry')}</button>
              </div>
            {:else if def?.enabled && def?.url.trim()}
              <div class="mf-note">
                <button class="mf-retry" onclick={() => void startExtraFeed(n - 2)}>{$t('video.multiStart')}</button>
              </div>
            {:else}
              <div class="mf-note">{$t('video.multiNotConfigured')}</div>
            {/if}
            {#if rt.status === 'live'}
              <button class="mf-stop" onclick={() => void stopExtraFeed(n - 2)} title={$t('video.stop')}>■</button>
            {/if}
          {/if}
        </div>
      {/each}
    </div>
  </div>
{/if}

<style>
  .mf-win {
    position: absolute;
    top: 64px;
    right: 12px;
    width: min(680px, 92vw);
    height: min(480px, 70vh);
    z-index: 60;
    display: flex;
    flex-direction: column;
    background: rgba(16, 20, 26, 0.96);
    border: 1px solid rgba(255, 255, 255, 0.22);
    border-radius: 10px;
    box-shadow: 0 8px 30px rgba(0, 0, 0, 0.55);
    overflow: hidden;
  }
  .mf-head {
    display: flex; align-items: center; gap: 10px;
    padding: 6px 10px; border-bottom: 1px solid rgba(255, 255, 255, 0.14);
    color: #e8eef4;
  }
  .mf-title { font-size: 12.5px; font-weight: 600; flex: 1; }
  .mf-layouts { display: flex; gap: 4px; }
  .mf-lbtn {
    width: 26px; height: 22px; border-radius: 4px; cursor: pointer; font-size: 13px;
    border: 1px solid rgba(255, 255, 255, 0.25); background: transparent; color: #cfd8e0;
  }
  .mf-lbtn.active { background: rgba(55, 168, 219, 0.35); border-color: #37a8db; color: #fff; }
  .mf-close {
    width: 24px; height: 22px; border: none; background: transparent; color: #cfd8e0;
    font-size: 16px; cursor: pointer; line-height: 1;
  }
  .mf-grid { position: relative; flex: 1; display: grid; gap: 3px; background: #000; padding: 3px; }
  .mf-grid.layout-single { grid-template-columns: 1fr; }
  .mf-grid.layout-dual { grid-template-columns: 1fr 1fr; }
  .mf-grid.layout-quad { grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; }
  .mf-grid.layout-pip { display: block; }
  .mf-cell { position: relative; background: #05070a; overflow: hidden; min-height: 0; }
  .mf-grid.layout-pip .mf-cell { position: absolute; inset: 3px; }
  .mf-grid.layout-pip .mf-cell.pip-small {
    inset: auto; right: 12px; bottom: 12px; width: 32%; height: 32%;
    border: 1px solid rgba(255, 255, 255, 0.4); border-radius: 6px; z-index: 2;
  }
  .mf-cell img, .mf-cell video, .mf-cell canvas {
    width: 100%; height: 100%; object-fit: contain; display: block;
  }
  .mf-tag {
    position: absolute; top: 5px; left: 7px; z-index: 3;
    font-size: 10.5px; font-weight: 600; color: #fff;
    background: rgba(0, 0, 0, 0.55); padding: 1px 6px; border-radius: 4px;
    pointer-events: none;
  }
  .mf-note {
    position: absolute; inset: 0; display: flex; flex-direction: column; gap: 8px;
    align-items: center; justify-content: center; text-align: center;
    color: #9fb0bf; font-size: 12px; padding: 10px;
  }
  .mf-err { color: #e8a0a0; }
  .mf-retry {
    padding: 4px 12px; border-radius: 5px; cursor: pointer; color: #e8eef4;
    border: 1px solid rgba(55, 168, 219, 0.6); background: rgba(55, 168, 219, 0.2);
  }
  .mf-stop {
    position: absolute; top: 5px; right: 7px; z-index: 3; width: 20px; height: 20px;
    border-radius: 4px; border: 1px solid rgba(255, 255, 255, 0.3);
    background: rgba(0, 0, 0, 0.55); color: #fff; font-size: 9px; cursor: pointer;
  }
</style>
