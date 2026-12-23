// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

// Pure helpers for the Setup pages (.23): derive the radio / servo tables from the downloaded
// parameter snapshot, and compute the change set that the verified writer applies. The scope
// guard is deliberate defence-in-depth for Rick's boundary: the Setup pages may only ever write
// RC_* and SERVO_* setup parameters — anything else is dropped here before it can reach the FC,
// so the pages can never grow into a general parameter editor by accident.

import type { FcParam } from '../stores/parameters';

export interface ParamChange {
  name: string;
  /** Value in the downloaded snapshot (`null` = the FC did not report this parameter). */
  oldValue: number | null;
  newValue: number;
}

export function toParamMap(params: FcParam[] | null): Map<string, number> {
  const map = new Map<string, number>();
  for (const p of params ?? []) map.set(p.name, p.value);
  return map;
}

/** Highest N for which `${prefix}${N}_${field}` exists in the snapshot (0 when none). */
function highestIndex(map: Map<string, number>, prefix: string, field: string, cap: number): number {
  let hi = 0;
  for (let n = 1; n <= cap; n++) {
    if (map.has(`${prefix}${n}_${field}`)) hi = n;
  }
  return hi;
}

/** RC channels the FC exposes setup parameters for (RC1..RC16 in ArduPilot). */
export function rcChannelCount(map: Map<string, number>): number {
  return highestIndex(map, 'RC', 'MIN', 16);
}

/** Servo outputs the FC exposes (SERVO1.. up to SERVO32 on large boards). */
export function servoOutputCount(map: Map<string, number>): number {
  return highestIndex(map, 'SERVO', 'FUNCTION', 32);
}

export interface RcMapEntry {
  /** Full parameter name, e.g. RC_MAP_ROLL. */
  param: string;
  /** Short axis label, e.g. ROLL. */
  label: string;
  /** Currently assigned RC channel number. */
  value: number;
}

const RC_MAP_ORDER = ['ROLL', 'PITCH', 'YAW', 'THROTTLE', 'FLTMODE'];

/** The RC_MAP_* channel-mapping assignments present in the snapshot, primary axes first. */
export function rcMapEntries(map: Map<string, number>): RcMapEntry[] {
  const entries: RcMapEntry[] = [];
  for (const [name, value] of map) {
    const m = /^RC_MAP_([A-Z0-9]+)$/.exec(name);
    if (m) entries.push({ param: name, label: m[1], value: Math.round(value) });
  }
  entries.sort((a, b) => {
    const ia = RC_MAP_ORDER.indexOf(a.label);
    const ib = RC_MAP_ORDER.indexOf(b.label);
    if (ia !== -1 || ib !== -1) return (ia === -1 ? 99 : ia) - (ib === -1 ? 99 : ib);
    return a.label.localeCompare(b.label);
  });
  return entries;
}

const SETUP_SCOPE = /^(RC\d+_(MIN|MAX|TRIM|REVERSED)|RC_MAP_[A-Z0-9]+|SERVO\d+_(FUNCTION|MIN|MAX|TRIM|REVERSED))$/;

/** True when a parameter name is inside the Setup pages' RC / SERVO setup scope. */
export function inSetupScope(name: string): boolean {
  return SETUP_SCOPE.test(name);
}

function sameValue(a: number, b: number): boolean {
  return Math.abs(a - b) <= 0.001 + Math.abs(a) * 0.0001;
}

/**
 * The change set for a batch apply: every edited value that differs from the snapshot,
 * restricted to the Setup scope, sorted by parameter name for a stable review list.
 * Edits for parameters the FC never reported are dropped — never write blind.
 */
export function computeChanges(
  current: Map<string, number>,
  edits: Map<string, number>,
): ParamChange[] {
  const changes: ParamChange[] = [];
  for (const [name, newValue] of edits) {
    if (!inSetupScope(name)) continue;
    const oldValue = current.get(name);
    if (oldValue === undefined) continue;
    if (!sameValue(oldValue, newValue)) changes.push({ name, oldValue, newValue });
  }
  changes.sort((a, b) => a.name.localeCompare(b.name));
  return changes;
}
