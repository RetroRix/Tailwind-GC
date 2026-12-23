// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

// Live RC input / servo output values for the Setup pages (.23). The MAVLink handler already
// emits `telemetry-rc-channels` for every RC_CHANNELS frame; `telemetry-servo-outputs` carries
// SERVO_OUTPUT_RAW port 0. Both stream at the app's standard rates until the Setup pages ask
// the backend to hold them at 10 Hz while open (`mav_setup_streams`).

import { writable } from 'svelte/store';
import { listen } from '@tauri-apps/api/event';

/** Last RC_CHANNELS values (µs), index 0 = CH1. Empty until the FC streams them. */
export const liveRcChannels = writable<number[]>([]);

/** Last SERVO_OUTPUT_RAW values (µs), index 0 = output 1. Empty until the FC streams them. */
export const liveServoOutputs = writable<number[]>([]);

void listen<number[]>('telemetry-rc-channels', (e) => {
  liveRcChannels.set(e.payload);
});

void listen<number[]>('telemetry-servo-outputs', (e) => {
  liveServoOutputs.set(e.payload);
});
