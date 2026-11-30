// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

/**
 * AI Agent Bridge — frontend half.
 *
 * The Rust bridge (`src-tauri/src/agent_bridge`) serves the MCP endpoint, but three of its
 * data sources live in the frontend's stores: the ArduPilot/PX4 editor mission, the fence
 * editor's working copy, and the downloaded parameter list. This controller keeps the
 * backend fed with snapshots of them (`bridge_sync_editor`) and applies the drafts the
 * backend forwards (`bridge-draft-*` events):
 *
 *   bridge-draft-mission  INAV: the backend MissionStore already holds the draft — just
 *                         re-read it so the map/panels show it. ArduPilot: the waypoints
 *                         ride in the event; set the editor store (one undo step).
 *   bridge-draft-survey   Generate with Tailwind's own survey generator and install the
 *                         result into the active editor (mirrors SurveyPatternPanel).
 *   bridge-draft-fence    Replace the fence editor's working copy.
 *
 * Every application ends with a sync whose `lastAppliedDraft` acknowledges the draft id —
 * that ack is what lets the bridge tell the agent "the draft is on the user's screen".
 * Drafts are ordinary editor state: nothing here talks to the FC.
 */

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { get, writable } from 'svelte/store';

import { hasAgentBridge } from '$lib/platform';
import { settings } from '$lib/stores/settings';
import { connection } from '$lib/stores/connection';
import { autopilotSystem } from '$lib/stores/autopilotContext';
import {
  arduMission, arduLoadedMissionId, arduRecordUndo, arduSelectedWpIndex, arduVehicleClass,
  MAV_CMD_DO_CHANGE_SPEED, MAV_CMD_NAV_WAYPOINT,
  type ArduWaypoint, type MavFrame,
} from '$lib/stores/missionArdupilot';
import {
  missionGet, missionAddWp, missionClear, beginUndoGroup, endUndoGroup,
  WpAction, fromDeg, altFromM, ALT_MODE_REL, ALT_MODE_AMSL, ALT_MODE_AGL,
} from '$lib/stores/mission';
import { fenceWorking, type FenceConfig } from '$lib/stores/fence';
import { fcParams, fcParamsComplete } from '$lib/stores/parameters';
import { describeParam } from '$lib/helpers/paramMeta';
import { generatePolygonZigzag, generateRectangleZigzag, type SurveyWaypoint } from '$lib/helpers/surveyPatterns';
import type { BasePatternParams, PolygonPatternParams, RectanglePatternParams } from '$lib/stores/surveyPattern.svelte';

// ── Status (settings row + status bar chip) ─────────────────────────────────

export interface BridgeClientInfo {
  name: string;
  version: string;
  connectedAtMs: number;
  lastSeenMs: number;
}

export interface BridgeStatus {
  running: boolean;
  endpoint: string | null;
  port: number;
  token: string | null;
  clients: BridgeClientInfo[];
  error: string | null;
}

export const bridgeStatus = writable<BridgeStatus | null>(null);

export async function refreshBridgeStatus(): Promise<void> {
  try {
    const s = get(settings);
    bridgeStatus.set(await invoke<BridgeStatus>('bridge_status', { port: s.agentBridge.port }));
  } catch {
    // Backend not up yet (or a browser preview) — the next poll retries.
  }
}

// ── Editor snapshot sync ────────────────────────────────────────────────────

interface SyncParam { name: string; value: number; paramType: number; readable: string | null }
interface SyncZone { kind: number; shape: number; radiusM: number | null; vertices: { lat: number; lon: number }[] }

let lastAppliedDraft = 0;
let syncTimer: ReturnType<typeof setTimeout> | null = null;

function buildSnapshot() {
  const s = get(settings);
  const conn = get(connection);
  const system = get(autopilotSystem);
  const fence = get(fenceWorking);
  const params = get(fcParams);
  const vehicleClass = get(arduVehicleClass);

  const fenceZones: SyncZone[] = (fence?.zones ?? []).map((z) => ({
    kind: z.kind,
    shape: z.shape,
    radiusM: z.radius_cm != null ? z.radius_cm / 100 : null,
    vertices: z.vertices.map((v) => ({ lat: v.lat / 1e7, lon: v.lon / 1e7 })),
  }));

  return {
    activeEditor: system === 'inav' ? 'inav' : 'ardupilot',
    arduWaypoints: get(arduMission),
    fenceZones,
    fenceReturnPoint: fence?.return_point
      ? { lat: fence.return_point.lat / 1e7, lon: fence.return_point.lon / 1e7 }
      : null,
    fencePresent: fence?.has_fence ?? false,
    params: params === null
      ? null
      : {
          complete: get(fcParamsComplete),
          params: params.map((p): SyncParam => ({
            name: p.name,
            value: p.value,
            paramType: p.paramType,
            readable: describeParam(p.name, p.value, vehicleClass),
          })),
        },
    flightlogDbPath: s.flightLogDbPath ?? '',
    link: {
      status: conn.status,
      fcVariant: conn.fcInfo?.fc_variant ?? null,
      fcVersion: conn.fcInfo?.fc_version ?? null,
      port: conn.port || null,
    },
    // Curated, non-sensitive summary only — never credentials (NTRIP passwords, tokens).
    settingsSummary: {
      locale: s.locale,
      speedUnit: s.interface.speedUnit,
      altitudeUnit: s.interface.altitudeUnit,
      distanceUnit: s.interface.distanceUnit,
      telemetryApiEnabled: s.telemetryApi.enabled,
      agentBridgeEnabled: s.agentBridge.enabled,
      agentBridgePort: s.agentBridge.port,
    },
    lastAppliedDraft,
  };
}

async function syncNow(): Promise<void> {
  try {
    await invoke('bridge_sync_editor', { snapshot: buildSnapshot() });
  } catch {
    // Backend without the bridge (older build / browser preview) — ignore.
  }
}

function scheduleSync(): void {
  if (syncTimer) clearTimeout(syncTimer);
  syncTimer = setTimeout(() => { void syncNow(); }, 250);
}

async function ackDraft(draftId: number): Promise<void> {
  lastAppliedDraft = Math.max(lastAppliedDraft, draftId);
  if (syncTimer) { clearTimeout(syncTimer); syncTimer = null; }
  await syncNow();
}

// ── Draft application ───────────────────────────────────────────────────────

interface DraftMissionPayload {
  draftId: number;
  editor: 'inav' | 'ardupilot';
  waypoints?: ArduWaypoint[];
}

interface DraftSurveyPayload {
  draftId: number;
  shape: 'polygon' | 'rectangle';
  points?: { lat: number; lng: number }[];
  center?: { lat: number; lng: number };
  lengthM?: number;
  widthM?: number;
  altitudeM: number;
  speedMps?: number | null;
  lineSpacingM: number;
  orientationDeg?: number | null;
  altReference?: 'relative' | 'amsl' | 'agl' | null;
}

interface DraftFenceZone {
  kind: 'inclusion' | 'exclusion';
  shape: 'polygon' | 'circle';
  radiusM?: number | null;
  center?: { lat: number; lon: number };
  vertices?: { lat: number; lon: number }[];
}

interface DraftFencePayload {
  draftId: number;
  zones: DraftFenceZone[];
  returnPoint?: { lat: number; lon: number } | null;
}

async function applyMissionDraft(p: DraftMissionPayload): Promise<void> {
  if (p.editor === 'inav') {
    // The backend store already holds the draft; pull it into the UI stores.
    await missionGet();
  } else if (p.waypoints) {
    arduRecordUndo();
    arduMission.set(p.waypoints);
    arduLoadedMissionId.set(null);
    arduSelectedWpIndex.set(-1);
  }
  await ackDraft(p.draftId);
}

async function applySurveyDraft(p: DraftSurveyPayload): Promise<void> {
  const altMode = p.altReference === 'amsl' ? 'amsl' : p.altReference === 'agl' ? 'ground' : 'relative';
  const base: BasePatternParams = {
    shapeOrientation: p.orientationDeg ?? 0,
    baseAltitude: p.altitudeM,
    baseSpeed: p.speedMps ?? 15,
    targetLineSpacing: p.lineSpacingM,
    actualLineSpacing: p.lineSpacingM,
    turnDistance: 0,
    reverse: false,
    clockwise: true,
    startCorner: 1,
    trackOrientationEnabled: false,
    trackOrientation: 0,
    altMode,
    userActionLineStartFlags: 0,
    userActionLineEndFlags: 0,
    userActionStartFlags: 0,
    userActionTrackFlags: 0,
    userActionEndFlags: 0,
  };
  const segments = p.shape === 'polygon'
    ? generatePolygonZigzag({ ...base, points: p.points ?? [], stayInsideArea: false } satisfies PolygonPatternParams)
    : generateRectangleZigzag({ ...base, center: p.center!, length: p.lengthM!, width: p.widthM! } satisfies RectanglePatternParams);

  // Coverage legs only (turn segments are connectors) — the SurveyPatternPanel rule.
  let wps: SurveyWaypoint[] = [];
  for (const seg of segments) {
    if (seg.kind === 'survey') wps.push(...seg.points);
  }
  if (wps.length > 120) {
    console.warn(`[agent-bridge] survey draft has ${wps.length} waypoints — placing the first 120`);
    wps = wps.slice(0, 120);
  }
  if (wps.length === 0) return;

  const system = get(autopilotSystem);
  if (system === 'ardupilot' || system === 'px4') {
    const frame: MavFrame = altMode === 'amsl' ? 0 : altMode === 'ground' ? 10 : 3;
    const items: ArduWaypoint[] = [];
    if (base.baseSpeed > 0) {
      items.push({ command: MAV_CMD_DO_CHANGE_SPEED, frame: 0, param1: 1, param2: base.baseSpeed, param3: -1, param4: 0, lat: 0, lon: 0, alt: 0, autocontinue: true });
    }
    for (const pt of wps) {
      items.push({
        command: MAV_CMD_NAV_WAYPOINT, frame, param1: 0, param2: 0, param3: 0, param4: 0,
        lat: Math.round(pt.lat * 1e7), lon: Math.round(pt.lng * 1e7), alt: pt.alt, autocontinue: true,
      });
    }
    arduRecordUndo();
    arduMission.set(items);
    arduLoadedMissionId.set(null);
    arduSelectedWpIndex.set(-1);
  } else {
    await missionClear();
    beginUndoGroup();
    try {
      for (const swp of wps) {
        const altModeNum = swp.altMode === 'amsl' ? ALT_MODE_AMSL : swp.altMode === 'ground' ? ALT_MODE_AGL : ALT_MODE_REL;
        const p3 = altModeNum === ALT_MODE_AMSL ? 1 : 0;
        await missionAddWp(WpAction.Waypoint, fromDeg(swp.lat), fromDeg(swp.lng), altFromM(swp.alt), swp.speed ? Math.round(swp.speed * 100) : 0, 0, p3, altModeNum);
      }
    } finally {
      endUndoGroup();
    }
  }
  await ackDraft(p.draftId);
}

async function applyFenceDraft(p: DraftFencePayload): Promise<void> {
  const e7 = (deg: number) => Math.round(deg * 1e7);
  const existing = get(fenceWorking);
  const cfg: FenceConfig = {
    zones: p.zones.map((z) => ({
      kind: z.kind === 'exclusion' ? 1 : 0,
      shape: z.shape === 'circle' ? 1 : 0,
      radius_cm: z.shape === 'circle' ? Math.round((z.radiusM ?? 0) * 100) : null,
      vertices: z.shape === 'circle'
        ? [{ lat: e7(z.center!.lat), lon: e7(z.center!.lon) }]
        : (z.vertices ?? []).map((v) => ({ lat: e7(v.lat), lon: e7(v.lon) })),
    })),
    return_point: p.returnPoint
      ? { lat: e7(p.returnPoint.lat), lon: e7(p.returnPoint.lon) }
      : (existing?.return_point ?? null),
    params: existing?.params ?? [],
    has_fence: existing?.has_fence ?? true,
  };
  fenceWorking.set(cfg);
  await ackDraft(p.draftId);
}

// ── Wiring ──────────────────────────────────────────────────────────────────

let initialized = false;
let statusPoll: ReturnType<typeof setInterval> | null = null;

/** Start the controller once (desktop only). Draft listeners + store sync + status poll. */
export function initAgentBridge(): void {
  if (initialized || !hasAgentBridge) return;
  initialized = true;

  void listen<DraftMissionPayload>('bridge-draft-mission', (e) => { void applyMissionDraft(e.payload); });
  void listen<DraftSurveyPayload>('bridge-draft-survey', (e) => { void applySurveyDraft(e.payload); });
  void listen<DraftFencePayload>('bridge-draft-fence', (e) => { void applyFenceDraft(e.payload); });

  for (const store of [arduMission, fenceWorking, fcParams, fcParamsComplete, connection, autopilotSystem, settings]) {
    store.subscribe(scheduleSync);
  }
  void syncNow();
  void refreshBridgeStatus();

  // The connected-agent indicator: poll while the bridge is enabled (cheap local invoke).
  statusPoll = setInterval(() => {
    if (get(settings).agentBridge.enabled) void refreshBridgeStatus();
  }, 3000);
  void statusPoll;
}
