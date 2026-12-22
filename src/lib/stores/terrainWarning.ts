// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

// Terrain path warning (Tailwind .22) — "can this path clear the terrain ahead?"
//
// Compares a path's planned/flown altitude (MSL) against terrain elevation sampled
// along the path through Tailwind's existing terrain data path (the backend
// `terrain_profile` / `terrain_elevations` Copernicus GLO-30 commands — the same
// source the Terrain Analysis panel and the 3D mission overlay use).
//
// What is checked, in priority order:
//  - LIVE: while armed with a nav target (Guided target or the active mission
//    waypoint), the segment from the aircraft to that target at the aircraft's
//    current MSL altitude.
//  - MISSION: otherwise, the loaded mission route (INAV via buildWaypointProfile,
//    ArduPilot/PX4 via frame-resolved vertices), launch → last waypoint.
//
// Honest no-data: if terrain elevation is unavailable for the whole path (no
// coverage / offline before the tiles are cached), the status is `nodata` and the
// banner says so plainly — a missing warning must never look like a clear path.
// Partial coverage is computed over the known samples and says so.

import { writable, get } from 'svelte/store';
import { invoke } from '@tauri-apps/api/core';
import { telemetry } from '$lib/stores/telemetry';
import { homePosition } from '$lib/stores/home';
import { mission, geoWaypoints, launchPoint } from '$lib/stores/mission';
import { arduMission } from '$lib/stores/missionArdupilot';
import { autopilotSystem } from '$lib/stores/autopilotContext';
import { activeWpNumber } from '$lib/stores/navStatus';
import { guidedTarget } from '$lib/controllers/vehicleControl';
import { buildWaypointProfile } from '$lib/helpers/terrainProfile';
import { cmdHasLocation } from '$lib/helpers/arduCommandCatalog';
import { haversineDistance } from '$lib/utils/geo';

export type TerrainWarningStatus = 'idle' | 'ok' | 'caution' | 'danger' | 'nodata';

export interface TerrainWarningPoint {
  lat: number;
  lon: number;
  altMsl: number;
}

export interface TerrainWarning {
  status: TerrainWarningStatus;
  source: 'mission' | 'live' | null;
  /** Lowest path-over-terrain clearance found (m); null when nothing could be sampled. */
  minClearanceM: number | null;
  /** Where the lowest clearance occurs (path point + terrain height there). */
  worst: (TerrainWarningPoint & { terrainM: number }) | null;
  /** Path polyline around the worst point, for the 3D highlight. */
  highlight: TerrainWarningPoint[];
  /** Samples with no terrain data / total samples — drives the partial-coverage note. */
  unknownSamples: number;
  totalSamples: number;
  checkedAt: number;
}

const IDLE: TerrainWarning = {
  status: 'idle', source: null, minClearanceM: null, worst: null,
  highlight: [], unknownSamples: 0, totalSamples: 0, checkedAt: 0,
};

export const terrainWarning = writable<TerrainWarning>({ ...IDLE });

/** Below this clearance (m) the path is uncomfortably close to the ground: caution.
 *  Below zero the terrain is above the path: danger. */
export const TERRAIN_CAUTION_M = 25;

interface RawSample { dist_m: number; lat: number; lon: number; elev_m: number | null }

interface CheckOutcome {
  minClearanceM: number | null;
  worst: (TerrainWarningPoint & { terrainM: number }) | null;
  highlight: TerrainWarningPoint[];
  unknownSamples: number;
  totalSamples: number;
}

function statusFor(minClearanceM: number | null, known: number): TerrainWarningStatus {
  if (known === 0 || minClearanceM == null) return 'nodata';
  if (minClearanceM < 0) return 'danger';
  if (minClearanceM < TERRAIN_CAUTION_M) return 'caution';
  return 'ok';
}

/** Dense-check a polyline of MSL vertices: sample terrain every ~30 m along each leg
 *  (one backend call per leg) and interpolate the path altitude linearly between
 *  vertices — the same model the mission profile uses. */
async function checkVertices(vertices: TerrainWarningPoint[]): Promise<CheckOutcome> {
  const out: CheckOutcome = { minClearanceM: null, worst: null, highlight: [], unknownSamples: 0, totalSamples: 0 };
  let worstLeg = -1;
  let worstLegT = 0;
  for (let i = 0; i + 1 < vertices.length; i++) {
    const a = vertices[i];
    const b = vertices[i + 1];
    const legLen = haversineDistance(a.lat, a.lon, b.lat, b.lon);
    if (legLen < 1) continue;
    let raw: RawSample[];
    try {
      raw = await invoke<RawSample[]>('terrain_profile', {
        points: [[a.lat, a.lon], [b.lat, b.lon]],
        spacingM: 30,
      });
    } catch {
      continue; // a failed leg counts as unknown coverage, never as clear
    }
    for (const s of raw) {
      out.totalSamples++;
      if (s.elev_m == null) { out.unknownSamples++; continue; }
      const t = Math.min(1, Math.max(0, s.dist_m / legLen));
      const pathAlt = a.altMsl + (b.altMsl - a.altMsl) * t;
      const clearance = pathAlt - s.elev_m;
      if (out.minClearanceM == null || clearance < out.minClearanceM) {
        out.minClearanceM = clearance;
        out.worst = { lat: s.lat, lon: s.lon, altMsl: pathAlt, terrainM: s.elev_m };
        worstLeg = i;
        worstLegT = t;
      }
    }
  }
  if (worstLeg >= 0) {
    // Highlight ≈150 m of path centred on the worst point.
    const a = vertices[worstLeg];
    const b = vertices[worstLeg + 1];
    const span = 75 / Math.max(1, haversineDistance(a.lat, a.lon, b.lat, b.lon));
    const t0 = Math.max(0, worstLegT - span);
    const t1 = Math.min(1, worstLegT + span);
    const at = (t: number): TerrainWarningPoint => ({
      lat: a.lat + (b.lat - a.lat) * t,
      lon: a.lon + (b.lon - a.lon) * t,
      altMsl: a.altMsl + (b.altMsl - a.altMsl) * t,
    });
    out.highlight = [at(t0), at(worstLegT), at(t1)];
  }
  return out;
}

/** ArduPilot/PX4 mission → MSL vertices. Frames: 0 = AMSL as-is, 3 = relative to home
 *  (FC home MSL when authoritative, else the terrain under the first point — the same
 *  fallback the 3D mission overlay uses), 10 = terrain-relative (terrain + value). */
async function arduVertices(): Promise<TerrainWarningPoint[]> {
  const wps = get(arduMission);
  const located = wps.filter(
    (w) => cmdHasLocation(w.command) && !(w.lat === 0 && w.lon === 0),
  );
  if (located.length < 2) return [];
  const home = get(homePosition);
  let homeRefMsl: number | null = home.set && home.source === 'fc' ? home.alt : null;
  if (homeRefMsl == null) {
    homeRefMsl = await invoke<number | null>('terrain_elevation', {
      lat: located[0].lat / 1e7,
      lon: located[0].lon / 1e7,
    }).catch(() => null);
  }
  const terrainPts = located
    .map((w, i) => (w.frame === 10 ? i : -1))
    .filter((i) => i >= 0);
  const grounds = terrainPts.length
    ? await invoke<(number | null)[]>('terrain_elevations', {
        points: terrainPts.map((i) => [located[i].lat / 1e7, located[i].lon / 1e7]),
      }).catch(() => [] as (number | null)[])
    : [];
  const groundByIdx = new Map(terrainPts.map((idx, k) => [idx, grounds[k] ?? null]));

  return located.map((w, i) => {
    let altMsl: number;
    if (w.frame === 0) altMsl = w.alt;
    else if (w.frame === 10) altMsl = (groundByIdx.get(i) ?? homeRefMsl ?? 0) + w.alt;
    else altMsl = (homeRefMsl ?? 0) + w.alt; // frame 3 (and anything else position-like): home-relative
    return { lat: w.lat / 1e7, lon: w.lon / 1e7, altMsl };
  });
}

/** The current nav target for the live check: the Guided target if one is set, else the
 *  active mission waypoint's position (either mission stack). */
function liveTarget(): { lat: number; lon: number } | null {
  const g = get(guidedTarget);
  if (g) return g;
  const n = get(activeWpNumber);
  if (n <= 0) return null;
  if (get(autopilotSystem) === 'inav') {
    const geo = get(geoWaypoints);
    const wp = geo[n - 1];
    return wp ? { lat: wp.lat / 1e7, lon: wp.lon / 1e7 } : null;
  }
  const located = get(arduMission).filter(
    (w) => cmdHasLocation(w.command) && !(w.lat === 0 && w.lon === 0),
  );
  const wp = located[n - 1];
  return wp ? { lat: wp.lat / 1e7, lon: wp.lon / 1e7 } : null;
}

let refreshing = false;
let lastSignature = '';

/** Recompute the warning. Signature-guarded: an unchanged path + position costs one
 *  string compare, so callers may invoke this on every telemetry tick. */
export async function refreshTerrainWarning(): Promise<void> {
  if (refreshing) return;
  const tel = get(telemetry);
  const armed = (tel.armingFlags & 0x04) !== 0;
  const target = armed ? liveTarget() : null;

  let source: 'mission' | 'live' | null = null;
  let signature = '';
  if (armed && target && tel.fixType >= 2 && (tel.lat !== 0 || tel.lon !== 0)) {
    source = 'live';
    signature = `live|${tel.lat.toFixed(5)},${tel.lon.toFixed(5)}|${Math.round(tel.altMsl)}|${target.lat.toFixed(5)},${target.lon.toFixed(5)}`;
  } else if (get(autopilotSystem) === 'inav') {
    const wps = get(mission).waypoints;
    if (get(geoWaypoints).length >= 2) {
      source = 'mission';
      signature = `inav|${wps.map((w) => `${w.action},${w.lat},${w.lon},${w.altitude},${w.alt_mode ?? ''}`).join(';')}`;
    }
  } else {
    const wps = get(arduMission);
    if (wps.some((w) => cmdHasLocation(w.command) && !(w.lat === 0 && w.lon === 0))) {
      source = 'mission';
      signature = `ardu|${wps.map((w) => `${w.command},${w.frame},${w.lat},${w.lon},${w.alt}`).join(';')}`;
    }
  }

  if (!source) {
    if (get(terrainWarning).status !== 'idle') terrainWarning.set({ ...IDLE });
    lastSignature = '';
    return;
  }
  if (signature === lastSignature) return;
  lastSignature = signature;

  refreshing = true;
  try {
    let outcome: CheckOutcome;
    if (source === 'live' && target) {
      outcome = await checkVertices([
        { lat: tel.lat, lon: tel.lon, altMsl: tel.altMsl },
        { lat: target.lat, lon: target.lon, altMsl: tel.altMsl },
      ]);
    } else if (get(autopilotSystem) === 'inav') {
      const lp = get(launchPoint);
      const profile = await buildWaypointProfile(
        get(mission).waypoints,
        lp ? { lat: lp.lat, lng: lp.lng } : null,
      );
      if (!profile) {
        terrainWarning.set({ ...IDLE });
        return;
      }
      outcome = { minClearanceM: profile.minClearance, worst: null, highlight: [], unknownSamples: 0, totalSamples: 0 };
      profile.terrain.forEach((s, i) => {
        outcome.totalSamples++;
        if (s.elev == null) { outcome.unknownSamples++; return; }
        const c = profile.clearance[i];
        const p = profile.pathAtTerrain[i];
        if (c != null && p != null && profile.minClearance != null && c === profile.minClearance && !outcome.worst) {
          outcome.worst = { lat: s.lat, lon: s.lon, altMsl: p, terrainM: s.elev };
        }
      });
      // Highlight ≈150 m of path around the worst sample.
      const wi = profile.clearance.findIndex((c) => c != null && c === profile.minClearance);
      if (wi >= 0) {
        const pts: TerrainWarningPoint[] = [];
        for (let i = Math.max(0, wi - 2); i <= Math.min(profile.terrain.length - 1, wi + 2); i++) {
          const p = profile.pathAtTerrain[i];
          if (p != null) pts.push({ lat: profile.terrain[i].lat, lon: profile.terrain[i].lon, altMsl: p });
        }
        outcome.highlight = pts;
      }
    } else {
      const vertices = await arduVertices();
      if (vertices.length < 2) {
        terrainWarning.set({ ...IDLE });
        return;
      }
      outcome = await checkVertices(vertices);
    }

    const known = outcome.totalSamples - outcome.unknownSamples;
    terrainWarning.set({
      status: statusFor(outcome.minClearanceM, known),
      source,
      minClearanceM: outcome.minClearanceM,
      worst: outcome.worst,
      highlight: outcome.highlight,
      unknownSamples: outcome.unknownSamples,
      totalSamples: outcome.totalSamples,
      checkedAt: Date.now(),
    });
  } catch {
    // A failed check is no data, never a silent "clear".
    terrainWarning.set({
      status: 'nodata', source, minClearanceM: null, worst: null, highlight: [],
      unknownSamples: 0, totalSamples: 0, checkedAt: Date.now(),
    });
  } finally {
    refreshing = false;
  }
}
