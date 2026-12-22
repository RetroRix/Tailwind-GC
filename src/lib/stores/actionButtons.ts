// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

// Action Buttons (Tailwind .22) — conflict detection.
//
// A DO_SET_SERVO on an output the autopilot is actively driving (a motor, a control
// surface, …) fights the flight controller: the FC overwrites the value on its next
// output cycle, and on a motor output the command is meaningless at best. Whether an
// output is autopilot-driven is knowable from the FC's own parameters — SERVOx_FUNCTION
// for servo outputs, RELAYx_FUNCTION for relays — so before the pilot presses a button
// the panel reads those two parameter families (single reads via `mav_read_param`, the
// same path the Guided loiter-radius read uses) and warns per button.
//
// Honest states only: a parameter that cannot be read (not connected, INAV, a firmware
// without the parameter) yields NO warning and NO all-clear — the button just carries
// no badge. The warning appears only on positive knowledge.

import { writable, get } from 'svelte/store';
import { invoke } from '@tauri-apps/api/core';
import { connection } from '$lib/stores/connection';
import type { ActionButtonDef } from '$lib/stores/settings';

/** Per-button conflict warning text, keyed by button id. Absent = no known conflict. */
export const actionConflicts = writable<Record<string, string>>({});

/** ArduPilot SERVOx_FUNCTION values that leave the output to the pilot / nobody:
 *  0 = Disabled, 1 = R/C Passthrough, 51–66 = RCIN1–RCIN16 passthrough.
 *  Anything else is an autopilot function (motor, surface, gimbal, …) driving the pin. */
export function servoFunctionDriven(fn: number): boolean {
  if (fn === 0 || fn === 1) return false;
  if (fn >= 51 && fn <= 66) return false;
  return true;
}

/** Short labels for the SERVOx_FUNCTION values a pilot is most likely to meet. */
const SERVO_FUNCTION_LABELS: Record<number, string> = {
  2: 'Flap', 3: 'Flap (auto)', 4: 'Aileron', 5: 'Flaperon', 7: 'Elevator', 8: 'Rudder',
  9: 'Flap (manual)', 10: 'Steering', 21: 'Elevon (left)', 22: 'Elevon (right)',
  70: 'Throttle', 71: 'Throttle (left)', 72: 'Throttle (right)',
  74: 'Camera trigger', 94: 'Gripper', 101: 'Landing gear',
};

export function servoFunctionLabel(fn: number): string {
  if (fn >= 33 && fn <= 46) return `Motor ${fn - 32}`;
  if (fn >= 51 && fn <= 66) return `RCIN${fn - 50}`;
  return SERVO_FUNCTION_LABELS[fn] ?? `function ${fn}`;
}

let refreshSeq = 0;

/** Re-read the driving-function parameters for every configured servo/relay button and
 *  rebuild the warning map. Cheap: one PARAM_REQUEST_READ per distinct output, and only
 *  outputs the user actually built buttons for. Safe to call on panel mount, on button
 *  edits, and on (re)connect. */
export async function refreshActionConflicts(buttons: ActionButtonDef[]): Promise<void> {
  const seq = ++refreshSeq;
  if (get(connection).status !== 'connected') {
    actionConflicts.set({});
    return;
  }
  const next: Record<string, string> = {};
  const reads = new Map<string, Promise<number | null>>();
  const read = (name: string): Promise<number | null> => {
    let p = reads.get(name);
    if (!p) {
      p = invoke<number | null>('mav_read_param', { name }).catch(() => null);
      reads.set(name, p);
    }
    return p;
  };

  await Promise.all(
    buttons.map(async (b) => {
      if (b.kind === 'servo') {
        const fn = await read(`SERVO${b.channel}_FUNCTION`);
        if (fn != null && servoFunctionDriven(Math.round(fn))) {
          next[b.id] = `SERVO${b.channel} is driven by the autopilot (${servoFunctionLabel(Math.round(fn))}) — the FC will overwrite this output.`;
        }
      } else if (b.kind === 'relay') {
        // ArduPilot RELAYx_FUNCTION: 0 = Disabled, 1 = Relay. Any other value means the
        // pin belongs to another function (camera, gripper, …) and DO_SET_RELAY won't move it.
        const fn = await read(`RELAY${b.channel + 1}_FUNCTION`);
        if (fn != null && Math.round(fn) !== 0 && Math.round(fn) !== 1) {
          next[b.id] = `Relay pin ${b.channel} is assigned to another function (RELAY${b.channel + 1}_FUNCTION = ${Math.round(fn)}), not to a relay.`;
        }
      }
    }),
  );
  if (seq === refreshSeq) actionConflicts.set(next);
}
