// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

// Extra video feeds 2–4 (multi-feed layouts, Tailwind .22) — runtime state.
//
// Feed 1 is the primary video source (stores/video). Feeds 2–4 are independent RTSP
// sources, each decoded by its own backend MJPEG server (commands/video.rs
// ExtraMjpegFeeds) and shown through the plain <img> multipart sink — the same
// fallback sink the primary feed uses where the off-thread reader is unavailable.
// Config (name / URL / enabled) lives in settings (`videoFeeds.extra`); this store
// is only the live runtime: status + the local MJPEG URL per slot.

import { writable, get } from 'svelte/store';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { settings } from '$lib/stores/settings';

export type ExtraFeedStatus = 'off' | 'starting' | 'live' | 'error';

export interface ExtraFeedRuntime {
  status: ExtraFeedStatus;
  mjpegUrl: string | null;
  transcode: string | null;
  error: string | null;
}

const OFF: ExtraFeedRuntime = { status: 'off', mjpegUrl: null, transcode: null, error: null };

export const extraFeedRuntime = writable<ExtraFeedRuntime[]>([{ ...OFF }, { ...OFF }, { ...OFF }]);

/** Whether the multi-feed window is open. Session state (the layout + feed config persist). */
export const multiFeedOpen = writable(false);

function patch(slot: number, p: Partial<ExtraFeedRuntime>): void {
  extraFeedRuntime.update((arr) => {
    const next = [...arr];
    next[slot] = { ...next[slot], ...p };
    return next;
  });
}

/** Start extra feed `slot` (0 = feed 2 … 2 = feed 4) from its saved config. */
export async function startExtraFeed(slot: number): Promise<void> {
  const def = get(settings).videoFeeds.extra[slot];
  if (!def || !def.url.trim()) {
    patch(slot, { status: 'error', error: 'No RTSP URL configured for this feed.', mjpegUrl: null });
    return;
  }
  patch(slot, { status: 'starting', error: null });
  try {
    const res = await invoke<{ url: string; transcode: string }>('video_extra_feed_start', {
      slot,
      url: def.url.trim(),
    });
    patch(slot, { status: 'live', mjpegUrl: res.url, transcode: res.transcode, error: null });
  } catch (e) {
    patch(slot, { status: 'error', error: String(e), mjpegUrl: null });
  }
}

/** Stop extra feed `slot`. */
export async function stopExtraFeed(slot: number): Promise<void> {
  try {
    await invoke('video_extra_feed_stop', { slot });
  } catch {
    // Already stopped / backend gone — the runtime state still resets.
  }
  patch(slot, { ...OFF });
}

/** Start every enabled + configured extra feed (the multi-feed window opening). */
export function startEnabledExtraFeeds(): void {
  get(settings).videoFeeds.extra.forEach((def, slot) => {
    if (def.enabled && def.url.trim() && get(extraFeedRuntime)[slot].status === 'off') {
      void startExtraFeed(slot);
    }
  });
}

/** Stop all extra feeds (the multi-feed window closing for good / layout back to single). */
export function stopAllExtraFeeds(): void {
  get(extraFeedRuntime).forEach((rt, slot) => {
    if (rt.status !== 'off') void stopExtraFeed(slot);
  });
}

let listenerStarted = false;

/** Backend "an extra feed's source died" events → that slot shows its error state with
 *  one automatic restart attempt (the source may just have hiccuped); a second death
 *  stays an error for the user to see. Call once from the app root. */
export function initExtraFeedListener(): Promise<UnlistenFn | null> {
  if (listenerStarted) return Promise.resolve(null);
  listenerStarted = true;
  const retried = new Set<number>();
  return listen<number>('video-extra-feed-ended', (e) => {
    const slot = e.payload;
    if (typeof slot !== 'number' || slot < 0 || slot > 2) return;
    const def = get(settings).videoFeeds.extra[slot];
    patch(slot, { status: 'error', error: 'The feed source stopped.', mjpegUrl: null });
    if (def?.enabled && !retried.has(slot)) {
      retried.add(slot);
      setTimeout(() => {
        if (get(settings).videoFeeds.extra[slot]?.enabled) void startExtraFeed(slot);
      }, 3000);
    }
  }).catch(() => null);
}
