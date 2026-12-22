// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marc Hoffmann (b14ckyy)

// Persistent application settings
// Stores user preferences in localStorage, survives between sessions

import { writable } from 'svelte/store';
import { currentProviderId } from '$lib/config/mapProviders';
import type { RelayConfig } from '$lib/stores/relay';
import { isMobile } from '$lib/platform';
import type { LogbookSortMode } from '$lib/stores/flightlogTypes';
import type { WidgetSize } from '$lib/config/widgetRegistry';
import { normalizeTileSize, type UserMapSpec } from '$lib/config/mapProviders';
import { validateTileTemplate } from '$lib/helpers/tileTemplate';
import { DEFAULT_PHONE_WIDGETS, type PhoneWidgetsConfig } from '$lib/controllers/phoneWidgetController';

export interface MapState {
  center: [number, number];
  zoom: number;
}

export interface PanelConfig {
  bottom: string[]; // widget IDs in display order
  right: string[];  // widget IDs in display order
  /** Remembers last panel assignment per widget so toggle off/on restores position */
  positions?: Record<string, 'bottom' | 'right'>;
  /** Per-widget size state (edit-mode resize button); a missing entry = the widget's default size.
   *  See config/widgetRegistry.ts. */
  sizes?: Record<string, WidgetSize>;
}

export type SpeedUnit = 'kmh' | 'mph' | 'ms' | 'fts' | 'kt';
export type AltitudeUnit = 'm' | 'ft';
export type DistanceUnit = 'metric' | 'imperial';
export type VerticalSpeedUnit = 'ms' | 'fts';
export type TemperatureUnit = 'c' | 'f';
export type NightMode = 'off' | 'auto' | 'on';
/** GCS marker behaviour: hidden / placed once + draggable / live OS tracking. */
export type GcsMode = 'off' | 'manual' | 'continuous';

export interface InterfaceSettings {
  speedUnit: SpeedUnit;
  altitudeUnit: AltitudeUnit;
  distanceUnit: DistanceUnit;
  verticalSpeedUnit: VerticalSpeedUnit;
  temperatureUnit: TemperatureUnit;
}

/** One online ADS-B provider. `url` is a template with `{lat}`/`{lon}`/`{dist}` placeholders
 *  (`dist` filled in NM by the backend). */
export interface AdsbOnlineProvider {
  name: string;
  url: string;
  apiKey?: string;
  enabled: boolean;
}

/** How a local radar source is reached: a serial port, a TCP connection Kite opens, or a UDP port Kite
 *  listens on. */
export type RadarLinkTransport = 'serial' | 'tcp' | 'udp';

/** The link fields shared by every local radar source (ADS-B receivers, the FormationFlight module).
 *  Only the fields of the selected transport are used; the others are kept for switching back. */
export interface RadarLinkFields {
  transport: RadarLinkTransport;
  /** serial */
  port: string;
  baud: number;
  /** tcp / udp — an empty host or port 0 leaves the source stopped. */
  host: string;
  netPort: number;
}

/** A local hardware ADS-B receiver (MAVLink ADSB_VEHICLE over serial, TCP or UDP). */
export interface AdsbLocalSource extends RadarLinkFields {
  name: string;
  enabled: boolean;
}

/** Fill the link fields a stored source may lack (saved before TCP / UDP existed): no or an unknown
 *  transport is serial, no host is empty, no port is 0. */
function normalizeRadarLink<T extends Partial<RadarLinkFields>>(src: T): T & Pick<RadarLinkFields, 'transport' | 'host' | 'netPort'> {
  const transport: RadarLinkTransport = src.transport === 'tcp' || src.transport === 'udp' ? src.transport : 'serial';
  return {
    ...src,
    transport,
    host: typeof src.host === 'string' ? src.host : '',
    netPort: typeof src.netPort === 'number' && Number.isFinite(src.netPort) ? src.netPort : 0,
  };
}

/** Fixed, always-present ADS-B providers (URL defined in code, not editable/deletable). Only their
 *  on/off state is persisted (in `radar.adsb.builtins`). */
export const BUILTIN_ADSB_PROVIDERS: { name: string; url: string }[] = [
  // adsb.fi open data (v3 point endpoint). OFF by default — see DEFAULT_RADAR. The Rust poller
  // clamps the poll interval to ≥ 10 s whenever this provider is active (adsb.fi rate guidance).
  // adsb.lol is no longer a built-in (upstream #362): users can still add it as a custom provider.
  { name: 'adsb.fi', url: 'https://opendata.adsb.fi/api/v3/lat/{lat}/lon/{lon}/dist/{dist}' },
];

/** Radar (foreign-vehicle tracking) settings: master switch + per-system enables + per-system
 *  source config (ADS-B online from Phase 1; more added per phase). */
export interface RadarSettings {
  /** Master switch — off hides the whole Radar panel/feature. */
  enabled: boolean;
  adsb: {
    enabled: boolean;
    /** On/off state for the fixed built-in providers, keyed by name (URL lives in code). */
    builtins: Record<string, boolean>;
    /** User-editable custom providers. Merged with the built-ins by ICAO. */
    online: AdsbOnlineProvider[];
    /** Local hardware receivers (MAVLink over serial / TCP / UDP). */
    local: AdsbLocalSource[];
    /** Pull the ADS-B list from the connected UAV via MSP (INAV 8.0+). Bandwidth-heavy → opt-in. */
    mspFromFc: boolean;
    /** Query radius in km — dropdown 10/25/50/75/100, capped at 100. */
    radiusKm: number;
    /** Poll interval in seconds (provider limit ≈ 1 req/s, so ≥2 s). */
    pollSec: number;
  };
  formationFlight: RadarFormationFlightSettings;
  radio: { enabled: boolean };
  /** Map rendering of foreign contacts (2D + 3D). */
  map: RadarMapSettings;
  /** Conflict-alert stage switches (see RADAR_ALERTS.md). Numeric thresholds live in code for now. */
  alerts: RadarAlertSettings;
  /** Dev-only synthetic source (ignored by release backend). */
  sim: boolean;
}

/** FormationFlight (INAV-Radar / ESP32): one module Kite speaks MSP to as an emulated FC, over serial
 *  (`port`, `baud` — default 115200) or TCP / UDP (`host`, `netPort`).
 *  See docs/active/RADAR_FORMATION_FLIGHT.md. */
export interface RadarFormationFlightSettings extends RadarLinkFields {
  enabled: boolean;
  /** Name we advertise via MSP_NAME (our node's broadcast name). Empty ⇒ a default is used. */
  nodeName: string;
}

/** Conflict-alert toggles. Only the two stage switches are user-facing for now; the numeric parameters
 *  stay in `ALERT_CONFIG` (controllers/radarAlerts.ts) until per-user tuning is added (RADAR_ALERTS §5). */
export interface RadarAlertSettings {
  /** Stage 1 — proximity warn-zone (caution). */
  stage1Enabled: boolean;
  /** Stage 2 — predicted closest-approach (warning). */
  stage2Enabled: boolean;
  /** Synthesised tone cue on alert. */
  soundEnabled: boolean;
  /** Spoken callout ("Traffic" / "Collision") on alert. */
  voiceEnabled: boolean;
  // ── C3 tuning (feed AlertConfig overrides) ──
  /** Stage 1 horizontal proximity warn radius (m). */
  proximityRadiusM: number;
  /** Vertical separation band (m) — Stage 1 band + the global vertical relevance cutoff. */
  verticalSepM: number;
  /** Stage 2 CPA horizontal miss radius (m). */
  cpaRadiusM: number;
  /** Stage 2 CPA vertical miss height (m). */
  cpaHeightM: number;
  /** Stage 2 look-ahead window (s). */
  cpaLookAheadS: number;
}

/** Map-rendering controls for radar contacts (panel "Map" tab). See RADAR_TRACKING_PANEL_AND_MAP §4. */
export interface RadarMapSettings {
  /** Soft-dim radius (km): contacts beyond render dimmed + smaller, never hidden. */
  radiusKm: number;
  /** Absolute altitude ceiling (m): ADS-B contacts above are hidden from the map (always kept in the
   *  panel list). Overridden for any contact within +2000 m relative to the reference. */
  maxAltM: number;
  /** Show everything — disables the radius dim + the absolute altitude cutoff. */
  showAll: boolean;
  /** Per-system map visibility, independent of the data-enable in Settings. */
  visible: { adsb: boolean; formationFlight: boolean; radio: boolean };
}

/** Default radar settings — adsb.fi OFF by default (opt-in via Settings → "Internet traffic
 *  (adsb.fi)" or the Radar panel's Online sources); no other built-in online provider. */
export const DEFAULT_RADAR: RadarSettings = {
  enabled: true,
  adsb: {
    enabled: true,
    builtins: { 'adsb.fi': false },
    online: [],
    local: [],
    mspFromFc: false,
    radiusKm: 25,
    pollSec: 5,
  },
  formationFlight: { enabled: false, transport: 'serial', port: '', baud: 115200, host: '', netPort: 0, nodeName: '' },
  radio: { enabled: false },
  map: {
    radiusKm: 50,
    maxAltM: 10000,
    showAll: false,
    visible: { adsb: true, formationFlight: true, radio: true },
  },
  alerts: {
    stage1Enabled: true,
    stage2Enabled: true,
    soundEnabled: true,
    voiceEnabled: true,
    proximityRadiusM: 5000,
    verticalSepM: 2000,
    cpaRadiusM: 1000,
    cpaHeightM: 250,
    cpaLookAheadS: 45,
  },
  sim: false,
};

/** Airspace Manager — aeronautical-data provider (one active at a time). See docs/active/AIRSPACE_MANAGER.md. */
export type AirspaceProvider = 'none' | 'openaip';
/** Per-layer 2D / 3D visibility for the four aero layers (panel-controlled, persisted). */
export interface AeroLayerVis { d2: boolean; d3: boolean }
export type AeroLayers = Record<'airspaces' | 'geozones' | 'fence' | 'rally' | 'obstacles' | 'airports' | 'rc', AeroLayerVis>;
/** Selectable render / list ranges (km) for the dense point layers. */
export const AERO_DISTANCE_OPTIONS = [1, 2, 5, 10, 15, 25] as const;

/** Airspace Manager global settings (Data tab) + the panel's persisted view state. */
export interface AirspaceSettings {
  /** Global feature toggle — enables the subsystem + shows the panel in the nav rail. */
  enabled: boolean;
  /** Active aeronautical-data provider. */
  provider: AirspaceProvider;
  /** Provider API key (user-supplied; persisted). */
  apiKey: string;
  /** Per-layer 2D/3D visibility (panel toggles). */
  layers: AeroLayers;
  /** Obstacle render (3D) + list range in km (horizontal, from the camera/reference). */
  obstacleDistanceKm: number;
  /** Airport + RC-airfield render + list range in km (shared). */
  airfieldDistanceKm: number;
  /** Panel collapsed to the compact (list-only) view. */
  compact: boolean;
}

export const DEFAULT_AIRSPACE: AirspaceSettings = {
  enabled: true,
  provider: 'none',
  apiKey: '',
  layers: {
    airspaces: { d2: false, d3: false },
    geozones: { d2: true, d3: true },
    fence: { d2: true, d3: true },
    rally: { d2: true, d3: true },
    obstacles: { d2: true, d3: true },
    airports: { d2: true, d3: true },
    rc: { d2: true, d3: true },
  },
  obstacleDistanceKm: 5,
  airfieldDistanceKm: 15,
  compact: false,
};

// ── RC Control (INAV RC over MSP — see docs/archive/MSP_RC_CONTROL.md) ──────────────────────────────────
// Only lightweight UI state lives in settings. The actual channel mappings live in shareable profile
// FILES in the HID-Profiles folder (see stores/rcProfiles.ts) — not in localStorage.

export interface RcControlSettings {
  /** Master switch — shows the RC nav-rail tab. Off by default (opt-in feature). */
  enabled: boolean;
  /** UUID of the device last worked with (re-selected on next open). */
  selectedUuid: string | null;
  /** Name of the active profile (re-selected on next open), or null. */
  activeProfile: string | null;
  /** RAW_RC stream rate in Hz (10/15/20/25). Default 10 — conservative for slow OTA links. */
  rawRateHz: number;
  /** Offline platform selection for the config editor (see docs/active/MAVLINK_RC_CONTROL.md §2). When a
   *  FC is connected the detected platform wins and locks; this is the choice used while disconnected. */
  platform: RcPlatform;
  /** FrSky radios remembered as Bluetooth trainer inputs; absent in older settings. */
  trainerRadios?: TrainerRadio[];
}

/** A remembered trainer radio: BLE id, name, and whether its module needs the PIN pairing. */
export interface TrainerRadio {
  id: string;
  name: string;
  pairing?: boolean;
}

/** Flight-stack the RC-control config targets — drives the channel split + the send adapter. */
export type RcPlatform = 'inav' | 'ardupilot' | 'px4';

export const DEFAULT_RC_CONTROL: RcControlSettings = {
  enabled: false,
  selectedUuid: null,
  activeProfile: null,
  rawRateHz: 10,
  platform: 'inav',
};

// ── Telemetry API (read-only live telemetry for external programs — see Dev-Docs active/TELEMETRY_API.md) ──
/** `settings.telemetryApi`: pushed to the backend on every change (`telemetry_api_configure`). Ports are
 *  fixed (TCP + UDP 27300, HTTP 27301) so a consumer never has to guess. */
export interface TelemetryApiSettings {
  enabled: boolean;
  /** NDJSON stream server on TCP 27300. */
  tcp: boolean;
  /** GET snapshot / health on TCP 27301. */
  http: boolean;
  /** Subscription server on UDP 27300: a client sends any datagram and is fed while it keeps sending. */
  udp: boolean;
  /** Bind on all interfaces (reachable on the network) instead of loopback only. */
  lan: boolean;
  /** Frames per second, 1–10. */
  rateHz: number;
}

export const DEFAULT_TELEMETRY_API: TelemetryApiSettings = {
  enabled: false,
  tcp: true,
  http: true,
  udp: false,
  lan: false,
  rateHz: 5,
};

// ── AI Agent Bridge (local MCP server for AI assistants — see the user guide) ──
/** `settings.agentBridge`: pushed to the backend on every change (`bridge_configure`).
 *  Loopback only, ever — there is deliberately no LAN switch. Desktop only. */
export interface AgentBridgeSettings {
  enabled: boolean;
  /** TCP port on 127.0.0.1 for the MCP endpoint (the Telemetry API owns 27300/27301). */
  port: number;
}

export const DEFAULT_AGENT_BRIDGE: AgentBridgeSettings = {
  enabled: false,
  port: 27302,
};

// ── NTRIP / RTK corrections ────────────────────────────────────────────────────
/** `settings.ntrip`: pushed to the backend on every change (`ntrip_configure`). The client streams
 *  RTCM3 from the caster and forwards it to a connected MAVLink vehicle as GPS_RTCM_DATA.
 *  NOTE: `password` is a plain settings field in localStorage — the app has no secret-storage
 *  mechanism (the OpenAIP API key is stored the same way). */
export interface NtripSettings {
  enabled: boolean;
  host: string;
  /** Caster port (NTRIP default 2101). */
  port: number;
  mountpoint: string;
  username: string;
  password: string;
}

export const DEFAULT_NTRIP: NtripSettings = {
  enabled: false,
  host: '',
  port: 2101,
  mountpoint: '',
  username: '',
  password: '',
};

// ── Map lines (Mission-Planner-style bearing lines on the 2D map — Tailwind .22) ──
/** `settings.mapLines`: each line individually toggleable. Defaults keep the map close to
 *  today's look: heading + track + target on (they refine the existing direction-lines
 *  idea), trail on (the existing flight trail), home off (extra clutter until wanted). */
export interface MapLinesSettings {
  /** Line from the aircraft along its heading (nose direction). */
  heading: boolean;
  /** Line from the aircraft along its course over ground (actual track). */
  track: boolean;
  /** Line from the aircraft to the current nav target (guided target / active waypoint),
   *  labelled with nav bearing + ETA. */
  target: boolean;
  /** The flown position trail behind the aircraft. */
  trail: boolean;
  /** Line from the aircraft back to home. */
  home: boolean;
}

export const DEFAULT_MAP_LINES: MapLinesSettings = {
  heading: true,
  track: true,
  target: true,
  trail: true,
  home: false,
};

// ── Action buttons (user-built quick actions — Tailwind .22) ─────────────────
/** What one action button fires when pressed:
 *  - `servo`: MAV_CMD_DO_SET_SERVO (channel + PWM µs)
 *  - `relay`: MAV_CMD_DO_SET_RELAY (relay index + 0/1)
 *  - `mode`:  a flight-mode switch by mode name (resolved against the FC's mode list)
 *  - `rc`:    an RC_CHANNELS_OVERRIDE burst on one channel (momentary — the FC's
 *             RC_OVERRIDE_TIME applies, ≈3 s on ArduPilot defaults) */
export type ActionButtonKind = 'servo' | 'relay' | 'mode' | 'rc';

export interface ActionButtonDef {
  id: string;
  label: string;
  kind: ActionButtonKind;
  /** servo: output channel 1–16 · relay: relay index 0–5 · rc: RC channel 1–18. */
  channel: number;
  /** servo/rc: PWM µs (800–2200) · relay: 0 or 1. Unused for mode. */
  value: number;
  /** mode: the flight-mode name (as shown in the FC mode list). */
  modeName: string;
}

// ── Multi-feed video (Tailwind .22) ──────────────────────────────────────────
/** Layout of the multi-feed video window. Feed 1 is always the primary video source;
 *  feeds 2–4 are extra RTSP sources decoded through the MJPEG path. */
export type VideoLayout = 'single' | 'dual' | 'quad' | 'pip';

export interface ExtraFeedDef {
  enabled: boolean;
  name: string;
  /** RTSP URL of the extra source. Empty = unconfigured. */
  url: string;
}

export interface VideoFeedsSettings {
  layout: VideoLayout;
  /** Feeds 2, 3, 4 (index 0 = feed 2). All default off + unconfigured. */
  extra: ExtraFeedDef[];
}

export const DEFAULT_VIDEO_FEEDS: VideoFeedsSettings = {
  layout: 'single',
  extra: [
    { enabled: false, name: '', url: '' },
    { enabled: false, name: '', url: '' },
    { enabled: false, name: '', url: '' },
  ],
};

// ── Connection ─────────────────────────────────────────────────────────────────────────────────────
/** Which protocol the connection bar starts on. `last` restores the last-used one, which is the
 *  historic behaviour and stays the default; a fixed value overrides that stored choice on every
 *  launch, for a pilot who always flies the same link and does not want a stray session to decide. */
export type DefaultProtocol = 'last' | 'msp' | 'mavlink' | 'telemetry';

// ── Update check (GitHub releases — see controllers/updateCheck.ts) ─────────────────────────────────
/** Update-check channel: off, stable releases, patch releases of the running minor only, or include
 *  pre-releases. Default `release`. */
export type UpdateCheckMode = 'disabled' | 'release' | 'patch' | 'prerelease';

export interface UpdateCheckSettings {
  /** Which releases to check against on startup. */
  mode: UpdateCheckMode;
  /** A version the user chose to skip — suppressed until a *higher* version appears. Null = none. */
  skippedVersion: string | null;
}

export const DEFAULT_UPDATE_CHECK: UpdateCheckSettings = {
  // Tailwind rebrand: default OFF — the upstream check points at the original
  // Kite-GC repo; Tailwind must not update back into stock Kite.
  mode: 'disabled',
  skippedVersion: null,
};

/** FC system-message (STATUSTEXT) toast verbosity: off, errors only, warnings+errors, or everything. */
export type SystemMessagesLevel = 'off' | 'error' | 'warning' | 'all' | 'debug';

/** Backend diagnostic file-log verbosity. "debug" also captures info-level connection milestones.
 *  Written to `<AppData>/kite-gc/kite-gc.log` (portable: `data/`). See src-tauri/src/logging. */
export type LogLevel = 'off' | 'error' | 'warning' | 'debug';

export interface AppSettings {
  /** USB auto-connect (Tailwind): when a known flight-controller USB device is plugged in
   *  while disconnected, connect to it automatically with the last-used protocol/baud. */
  usbAutoConnect: boolean;
  lastPort: string;
  lastBaud: number;
  lastProtocol: string;
  /** Startup protocol preference (Settings → Interface → UI). `last` = restore `lastProtocol`. */
  defaultProtocol: DefaultProtocol;
  // Full last-used connection path (restored on startup so nothing has to be re-entered)
  lastTransport: string;
  lastHost: string;
  lastTcpPort: number;
  /** Was `lastTcpPort` filled in by Kite (so the protocol / transport selectors may move it), or
   *  typed by the pilot? Optional on purpose: absent means a profile written before this existed,
   *  and startup infers it from the stored port instead of assuming. */
  lastPortIsAuto?: boolean;
  lastBleDevice: string;
  /** User-assigned names for Bluetooth SPP COM ports, keyed by COM path (e.g. "COM7" → "Goggles").
   *  Only outgoing BT SPP ports are renameable; physical ports keep their device descriptors. */
  btPortNames: Record<string, string>;
  map: MapState;
  mapProvider: string;
  mapCacheMaxMB: number;
  /** Folder holding the custom (local tile) maps, one subfolder per map; '' = the default
   *  `<app data>/custom_maps`. Desktop only. */
  customMapsPath: string;
  /** User online maps (tile URL templates, may hold an API key — never log them). Selected as
   *  `user:<id>`; see `stores/userMaps.ts`. */
  userMapProviders: UserMapSpec[];
  /** The swapped-in mini map (video frame / widget tile) follows the aircraft heading-up (true) or
   *  north-up (false); a tap on it toggles (Map.svelte). Remembered across swaps and restarts. */
  miniMapHeadingUp: boolean;
  navPanelOpen: boolean;
  activeTab: string;
  // Telemetry poll rates
  attitudeRateHz: number;
  positionRateHz: number;
  airspeedEnabled: boolean;
  /** Poll the live wind estimate (extra message): ArduPilot WIND / INAV MSP2_INAV_WIND (10.0+). */
  windEnabled: boolean;
  /** Show the heading / course-over-ground / predicted-turn direction lines at the aircraft on the 2D map. */
  directionLines: boolean;
  /** Show INAV safehome markers + radius rings (+ autoland approaches) on the map. Default on; toggled
   *  in the Safe Home Manager (≥7.1). See docs/active/AUTOLAND_SAFEHOME.md. */
  showSafehomes: boolean;
  /** Terrain Radar widget — persisted clearance colour scale (m). */
  terrainRadarScaleM: number;
  /** Terrain Radar widget — colour reference: predictive (sink-angle) vs flat current altitude. */
  terrainRadarPredictive: boolean;
  // MAVLink only: stream everything the FC sends (per its SRn_* params) instead of requesting our
  // reduced rate set — ignores the two rate knobs. For high-bandwidth links + full .tlog capture.
  mavlinkFullTelemetry: boolean;
  // Flight logging
  flightLoggingEnabled: boolean;
  flightRecordingEnabled: boolean;
  flightLogDbPath: string;
  flightLogRawPath: string;
  flightLogRawEnabled: boolean;
  flightLogRawAlways: boolean;
  /** Weather requests without a weather widget on screen: during a recording and for a stored flight. */
  flightWeatherRecording: boolean;
  /** Look up the place name of a flight's start point. */
  flightAutoLocation: boolean;
  /** Grouping order of the logbook tree. */
  logbookSortMode: LogbookSortMode;
  // Mission Control
  defaultWpAltitudeM: number;
  defaultPhTimeSec: number;
  lastAutopilotSystem: string;
  /** Last ArduPilot vehicle class chosen for offline mission planning (VehicleClass string). */
  lastArduVehicleClass: string;
  // Alerts
  warnAltitudeM: number;
  /** Battery low-charge alert threshold (%). The battery widget enters its alert state below this, and
   *  in AUTO mode switches to show the lowest battery once any pack drops under it. 0 = disabled. */
  batteryAlertPct: number;
  /** Per-widget battery selection: 'auto' or an instance id (as a string). Keyed by widget id
   *  ('battery' / 'battery2'). Lets each battery widget pin a specific pack. See MULTI_BATTERY.md. */
  batterySelect: Record<string, string>;
  /** GPS widget with two receivers: 'ekf' = fused position, 'cycle' = alternate between the receivers. */
  gpsWidgetMode: 'ekf' | 'cycle';
  /** Which FC system messages (MAVLink STATUSTEXT) surface as on-screen toasts. */
  systemMessages: SystemMessagesLevel;
  /** Backend diagnostic file-log verbosity (applied to the Rust logger on startup + on change). */
  logLevel: LogLevel;
  // Global UI options (display-only conversions)
  interface: InterfaceSettings;
  // Widget panel layout
  panels: PanelConfig;
  /** Flight-mode keys pinned to the status bar for one-tap switching (Tailwind, Titan-style).
   *  Intersected with the connected vehicle's available non-stick modes at render time. */
  pinnedModes: string[];
  /** Phone widget grid (order / size / column / active) — separate from the desktop docks
   *  (Dev-Docs active/PHONE_UI.md D13). */
  phoneWidgets: PhoneWidgetsConfig;
  // Locale / language
  locale: string;
  /** Global UI scale factor (1 = 100%, up to 2 = 200%); zooms the chrome, not the map. */
  uiScale: number;
  /** Phone / tablet: keep the display awake all the time, also without a connection. Off = only
   *  while the vehicle is armed (the backend holds the rule, link_presence.rs). */
  stayAwake: boolean;
  // 3D Map
  cesiumIonToken: string;
  /** User chose "don't remind me" on the missing-Cesium-key prompt → never auto-show it again. */
  cesiumKeyPromptDismissed: boolean;
  /** Answers to the backup prompt, by backup file path, for the backup with this modification time:
   *  `remindAt` 0 = keep and do not ask again, else the time (ms) from which the prompt comes back. */
  dbBackupAck: Record<string, { modifiedMs: number; remindAt: number }>;
  /** Low-power 3D render cap: off = uncapped · on = always 20fps · auto = 20fps only while on battery. */
  lowPower3D: 'off' | 'on' | 'auto';
  /** 3D globe at native pixel density (on) or half of it (off). Default: on for desktop, off for mobile. */
  highRes3D: boolean;
  /** Show the vertical altitude curtain (wall down to ground) under the 3D track. */
  altitudeCurtain3D: boolean;
  /** Light the 3D globe with the real sun position (day/night terminator + shading). */
  realLighting3D: boolean;
  /** Show OpenStreetMap building extrusions on the 3D map. Needs a Cesium Ion token. */
  buildings3D: boolean;
  /** During replay, drive the 3D sun clock from the log's recorded timestamp (not wall-clock now). */
  logReplayTime: boolean;
  /** Dim the 2D Leaflet imagery for night: off / auto (sun below horizon) / on. */
  nightMode2D: NightMode;
  /** GCS marker mode: off / manual (drag) / continuous (live OS location). */
  gcsMode: GcsMode;
  /** Last known physical user location (for Night-Mode auto sunset timing); persisted across sessions. */
  userLocation: { lat: number; lon: number } | null;
  /** Radar (foreign-vehicle tracking) subsystem settings. */
  radar: RadarSettings;
  /** Airspace Manager (aeronautical data) global settings. */
  airspace: AirspaceSettings;
  /** Telemetry Relay (forwarding/conversion) configs — persisted, auto-connected on primary connect. */
  relays: RelayConfig[];
  /** RC Control (INAV RC over MSP) — HID device + channel mappings. */
  rcControl: RcControlSettings;
  /** Startup update check (GitHub releases) — channel + skipped version. */
  updateCheck: UpdateCheckSettings;
  telemetryApi: TelemetryApiSettings;
  /** AI Agent Bridge (local MCP server) — off by default, desktop only. */
  agentBridge: AgentBridgeSettings;
  /** NTRIP / RTK corrections client (caster connection + credentials). */
  ntrip: NtripSettings;
  /** Mission-Planner-style bearing lines on the 2D map (Tailwind .22). */
  mapLines: MapLinesSettings;
  /** User-built action buttons in the Control tab (Tailwind .22). Empty = panel shows its empty state. */
  actionButtons: ActionButtonDef[];
  /** Multi-feed video window layout + extra RTSP feeds 2–4 (Tailwind .22). */
  videoFeeds: VideoFeedsSettings;
}

const STORAGE_KEY = 'kite-gc-settings';

const defaults: AppSettings = {
  usbAutoConnect: true,
  lastPort: '',
  lastBaud: 115200,
  lastProtocol: 'msp',
  defaultProtocol: 'last',
  lastTransport: 'serial',
  lastHost: '',
  lastTcpPort: 5761,
  lastBleDevice: '',
  btPortNames: {},
  map: {
    // Tailwind default home view: El Paso, TX (Franklin Mountains / Rio Grande in frame).
    center: [31.7619, -106.485],
    zoom: 11,
  },
  mapProvider: 'esri-hybrid',
  mapCacheMaxMB: 200,
  customMapsPath: '',
  userMapProviders: [],
  miniMapHeadingUp: true,
  navPanelOpen: true,
  activeTab: 'uav-info',
  attitudeRateHz: 5,
  positionRateHz: 2,
  airspeedEnabled: true,
  windEnabled: false,
  directionLines: true,
  showSafehomes: true,
  terrainRadarScaleM: 120,
  terrainRadarPredictive: false,
  mavlinkFullTelemetry: false,
  flightLoggingEnabled: true,
  flightRecordingEnabled: true,
  flightLogDbPath: '',
  flightLogRawPath: '',
  flightLogRawEnabled: false,
  flightLogRawAlways: false,
  flightWeatherRecording: true,
  flightAutoLocation: true,
  logbookSortMode: 'aircraft-location-date',
  defaultWpAltitudeM: 50,
  defaultPhTimeSec: 30,
  lastAutopilotSystem: 'inav',
  lastArduVehicleClass: 'plane',
  warnAltitudeM: 120,
  batteryAlertPct: 30,
  batterySelect: {},
  gpsWidgetMode: 'ekf',
  systemMessages: 'warning',
  logLevel: 'warning',
  interface: {
    speedUnit: 'kmh',
    altitudeUnit: 'm',
    distanceUnit: 'metric',
    verticalSpeedUnit: 'ms',
    temperatureUnit: 'c',
  },
  pinnedModes: ['loiter', 'guided', 'auto'],
  panels: {
    bottom: ['getHome', 'battery', 'speed', 'ahi', 'altitude', 'compass'],
    right: ['aoa', 'home', 'rcLink', 'gps'],
  },
  phoneWidgets: DEFAULT_PHONE_WIDGETS,
  locale: 'en',
  uiScale: 1,
  stayAwake: false,
  cesiumIonToken: '',
  cesiumKeyPromptDismissed: false,
  dbBackupAck: {},
  lowPower3D: 'auto',
  highRes3D: !isMobile,
  altitudeCurtain3D: true,
  realLighting3D: true,
  // Off by default: the tileset is a live download and real GPU work, and it is only useful close to
  // the ground over a built-up area. Needs an Ion token, like World Terrain.
  buildings3D: false,
  logReplayTime: true,
  nightMode2D: 'auto',
  gcsMode: 'continuous',
  userLocation: null,
  radar: DEFAULT_RADAR,
  airspace: DEFAULT_AIRSPACE,
  relays: [],
  rcControl: DEFAULT_RC_CONTROL,
  updateCheck: DEFAULT_UPDATE_CHECK,
  telemetryApi: DEFAULT_TELEMETRY_API,
  agentBridge: DEFAULT_AGENT_BRIDGE,
  ntrip: DEFAULT_NTRIP,
  mapLines: DEFAULT_MAP_LINES,
  actionButtons: [],
  videoFeeds: DEFAULT_VIDEO_FEEDS,
};

function load(): AppSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<AppSettings>;
      return {
        ...defaults,
        ...parsed,
        // A map provider that no longer exists is replaced by its successor.
        mapProvider: currentProviderId(parsed.mapProvider ?? defaults.mapProvider),
        // Every map view resolves these on mount — drop anything a hand-edited profile broke: a wrong
        // shape, a template the 2D map would throw on, a repeated id (the first one wins).
        userMapProviders: (() => {
          if (!Array.isArray(parsed.userMapProviders)) return [];
          const seen = new Set<string>();
          return parsed.userMapProviders
            .filter((m) => {
              const ok = m && typeof m.id === 'string' && typeof m.name === 'string' && typeof m.url === 'string'
                && typeof m.maxZoom === 'number' && typeof m.attribution === 'string'
                && !seen.has(m.id) && validateTileTemplate(m.url) === null;
              if (ok) seen.add(m.id);
              return ok;
            })
            // No tile size yet (stored before it existed) → 256; an odd value → the nearest supported.
            .map((m) => ({ ...m, tileSize: normalizeTileSize(m.tileSize) }));
        })(),
        interface: {
          ...defaults.interface,
          ...(parsed.interface ?? {}),
        },
        radar: (() => {
          const dr = defaults.radar;
          const pr = (parsed.radar ?? {}) as Partial<RadarSettings>;
          const pa = (pr.adsb ?? {}) as Partial<RadarSettings['adsb']>;
          const builtinNames = new Set(BUILTIN_ADSB_PROVIDERS.map((p) => p.name));
          return {
            ...dr,
            ...pr,
            adsb: {
              ...dr.adsb,
              ...pa,
              builtins: { ...dr.adsb.builtins, ...(pa.builtins ?? {}) },
              // A built-in name cannot also be a custom row. The adsb.one row is the sample earlier defaults
              // stored; that service is gone, so it goes unless the user had switched it on.
              online: (pa.online ?? dr.adsb.online).filter(
                (p) => !builtinNames.has(p.name) && !(p.name === 'adsb.one' && !p.enabled),
              ),
              local: (pa.local ?? dr.adsb.local).map(normalizeRadarLink),
            },
            formationFlight: normalizeRadarLink({ ...dr.formationFlight, ...(pr.formationFlight ?? {}) }),
            radio: { ...dr.radio, ...(pr.radio ?? {}) },
            map: {
              ...dr.map,
              ...(pr.map ?? {}),
              visible: { ...dr.map.visible, ...(pr.map?.visible ?? {}) },
            },
            alerts: { ...dr.alerts, ...(pr.alerts ?? {}) },
          };
        })(),
        airspace: (() => {
          const da = defaults.airspace;
          const pa = (parsed.airspace ?? {}) as Partial<AirspaceSettings>;
          const pl = (pa.layers ?? {}) as Partial<AeroLayers>;
          return {
            ...da,
            ...pa,
            layers: {
              airspaces: { ...da.layers.airspaces, ...(pl.airspaces ?? {}) },
              geozones: { ...da.layers.geozones, ...(pl.geozones ?? {}) },
              fence: { ...da.layers.fence, ...(pl.fence ?? {}) },
              rally: { ...da.layers.rally, ...(pl.rally ?? {}) },
              obstacles: { ...da.layers.obstacles, ...(pl.obstacles ?? {}) },
              airports: { ...da.layers.airports, ...(pl.airports ?? {}) },
              rc: { ...da.layers.rc, ...(pl.rc ?? {}) },
            },
          };
        })(),
        rcControl: {
          ...DEFAULT_RC_CONTROL,
          ...(parsed.rcControl ?? {}),
        },
        updateCheck: {
          ...DEFAULT_UPDATE_CHECK,
          ...(parsed.updateCheck ?? {}),
        },
        telemetryApi: (() => {
          const pt = (parsed.telemetryApi ?? {}) as Partial<TelemetryApiSettings> & { udp?: unknown };
          // Pre-release shape had a UDP *target* object; the subscribe model needs only a switch.
          const udp = typeof pt.udp === 'object' && pt.udp !== null
            ? Boolean((pt.udp as { enabled?: boolean }).enabled)
            : (typeof pt.udp === 'boolean' ? pt.udp : DEFAULT_TELEMETRY_API.udp);
          return { ...DEFAULT_TELEMETRY_API, ...pt, udp };
        })(),
        agentBridge: {
          ...DEFAULT_AGENT_BRIDGE,
          ...(parsed.agentBridge ?? {}),
        },
        ntrip: {
          ...DEFAULT_NTRIP,
          ...(parsed.ntrip ?? {}),
        },
        mapLines: {
          ...DEFAULT_MAP_LINES,
          ...(parsed.mapLines ?? {}),
        },
        // Action buttons: keep only well-formed rows (a hand-edited profile must not
        // break the panel); unknown kinds are dropped.
        actionButtons: Array.isArray(parsed.actionButtons)
          ? parsed.actionButtons.filter(
              (b): b is ActionButtonDef =>
                !!b && typeof b.id === 'string' && typeof b.label === 'string'
                && (b.kind === 'servo' || b.kind === 'relay' || b.kind === 'mode' || b.kind === 'rc')
                && typeof b.channel === 'number' && typeof b.value === 'number'
                && typeof b.modeName === 'string',
            )
          : [],
        videoFeeds: (() => {
          const pv = (parsed.videoFeeds ?? {}) as Partial<VideoFeedsSettings>;
          const extra = DEFAULT_VIDEO_FEEDS.extra.map((d, i) => {
            const e = Array.isArray(pv.extra) ? pv.extra[i] : undefined;
            return {
              enabled: typeof e?.enabled === 'boolean' ? e.enabled : d.enabled,
              name: typeof e?.name === 'string' ? e.name : d.name,
              url: typeof e?.url === 'string' ? e.url : d.url,
            };
          });
          const layout: VideoLayout =
            pv.layout === 'dual' || pv.layout === 'quad' || pv.layout === 'pip' ? pv.layout : 'single';
          return { layout, extra };
        })(),
      };
    }
  } catch {
    // Ignore parse errors, use defaults
  }
  return { ...defaults };
}

function createSettingsStore() {
  const initial = load();
  const { subscribe, set, update } = writable<AppSettings>(initial);

  return {
    subscribe,
    set(value: AppSettings) {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(value));
      set(value);
    },
    update(updater: (s: AppSettings) => AppSettings) {
      update((current) => {
        const next = updater(current);
        localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
        return next;
      });
    },
    /** Update a single field without replacing the whole object */
    patch(partial: Partial<AppSettings>) {
      update((current) => {
        const next = { ...current, ...partial };
        localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
        return next;
      });
    },
  };
}

export const settings = createSettingsStore();
