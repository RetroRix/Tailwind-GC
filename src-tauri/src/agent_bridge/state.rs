// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

//! Shared state for the AI Agent Bridge.
//!
//! Three kinds of state live here:
//! - the telemetry mirror (`ApiState`, the same DTOs the Telemetry API serves — the bridge taps
//!   the same `telemetry-*` events into its own copy, so it never depends on the Telemetry API
//!   being enabled),
//! - the editor snapshot the frontend pushes (`bridge_sync_editor`): everything that lives in
//!   the frontend's stores — the ArduPilot editor list, the geofence editor's working copy, the
//!   downloaded parameter list, the flight-log database path, link details. The INAV editor is
//!   deliberately NOT here: it lives in the backend `MissionStore` and is read/written directly.
//! - the MCP client registry (who initialized, when they were last seen) behind the in-app
//!   "agent connected" indicator.

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Condvar, Mutex};

use serde::{Deserialize, Serialize};

use crate::mavlink_proto::ArduWaypoint;
use crate::telemetry_api::state::ApiState;

/// A lat/lon pair in decimal degrees (the agent-facing convention at the sync boundary; the
/// frontend converts to/from its ×1e7 fence vertices when it builds the snapshot).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

/// One downloaded FC parameter, as pushed by the frontend (readable text computed there by the
/// same `paramMeta` helper the Parameters panel uses).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncParam {
    pub name: String,
    pub value: f64,
    pub param_type: u8,
    pub readable: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamsSnapshot {
    /// False when the last download hit its deadline with indices missing.
    pub complete: bool,
    pub params: Vec<SyncParam>,
}

/// One geofence zone in degrees / metres (converted from the editor's ×1e7 / cm by the frontend).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFenceZone {
    /// 0 = inclusion, 1 = exclusion.
    pub kind: u8,
    /// 0 = polygon, 1 = circle.
    pub shape: u8,
    pub radius_m: Option<f64>,
    pub vertices: Vec<LatLon>,
}

/// Link details only the frontend knows (its connection store is the unified truth for variant /
/// version / port across both protocols; the backend's own view is just "a protocol is active").
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSync {
    pub status: String,
    pub fc_variant: Option<String>,
    pub fc_version: Option<String>,
    pub port: Option<String>,
}

/// The frontend-pushed editor snapshot. Replaced wholesale on every sync.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSnapshot {
    /// Which mission editor is on screen: "inav" | "ardupilot" (PX4 uses the ArduPilot editor).
    pub active_editor: String,
    /// The ArduPilot editor's waypoint list (frontend-owned store).
    pub ardu_waypoints: Vec<ArduWaypoint>,
    /// The geofence editor's working copy, in degrees / metres. Empty when there is none.
    pub fence_zones: Vec<SyncFenceZone>,
    pub fence_return_point: Option<LatLon>,
    /// True when the frontend holds a fence working copy at all.
    pub fence_present: bool,
    /// The downloaded parameter list, or None when it was never downloaded this session.
    pub params: Option<ParamsSnapshot>,
    /// The flight-log database path the logbook is showing ("" = the default database).
    pub flightlog_db_path: String,
    pub link: Option<LinkSync>,
    /// A small, frontend-curated settings summary (no credentials — the frontend decides what
    /// belongs here; see `agentBridge.ts`).
    pub settings_summary: serde_json::Value,
    /// The newest draft id the frontend has applied (the draft tools' acknowledgement).
    pub last_applied_draft: u64,
}

/// One MCP client that completed `initialize` on this server run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
    #[serde(skip)]
    pub session: String,
    pub connected_at_ms: u64,
    pub last_seen_ms: u64,
}

/// Everything the bridge shares between the HTTP threads, the tool handlers and the Tauri
/// command layer.
pub struct BridgeShared {
    /// Newest value of every telemetry group (own taps; see `mod.rs`).
    pub telemetry: Mutex<ApiState>,
    /// Newest frontend editor snapshot. `None` until the frontend's first sync.
    pub editor: Mutex<Option<EditorSnapshot>>,
    /// Signalled whenever a new editor snapshot lands (draft acknowledgement waits).
    pub editor_cv: Condvar,
    /// MCP clients by session id.
    pub clients: Mutex<HashMap<String, ClientInfo>>,
    /// The bearer token, checked per request. Lives in shared state so a regenerate takes
    /// effect without restarting the server.
    pub token: Mutex<String>,
    /// Monotonic draft id source (also the MCP session id source).
    pub counter: AtomicU64,
}

impl BridgeShared {
    pub fn new() -> Self {
        Self {
            telemetry: Mutex::new(ApiState::default()),
            editor: Mutex::new(None),
            editor_cv: Condvar::new(),
            clients: Mutex::new(HashMap::new()),
            token: Mutex::new(String::new()),
            counter: AtomicU64::new(1),
        }
    }

    pub fn next_id(&self) -> u64 {
        self.counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    /// Clients seen within the liveness window — what the "agent connected" indicator shows.
    /// Streamable-HTTP clients hold no connection between calls, so liveness is "initialized on
    /// this server run and active recently", not a socket state.
    pub fn active_clients(&self, now_ms: u64) -> Vec<ClientInfo> {
        const LIVE_WINDOW_MS: u64 = 120_000;
        let mut out: Vec<ClientInfo> = self
            .clients
            .lock()
            .unwrap()
            .values()
            .filter(|c| now_ms.saturating_sub(c.last_seen_ms) <= LIVE_WINDOW_MS)
            .cloned()
            .collect();
        out.sort_by_key(|c| c.connected_at_ms);
        out
    }

    /// Wait until the frontend's snapshot acknowledges draft `id` (or the timeout passes).
    /// Returns the snapshot as it stands when the wait ends.
    pub fn wait_for_draft_ack(&self, id: u64, timeout: std::time::Duration) -> (bool, Option<EditorSnapshot>) {
        let deadline = std::time::Instant::now() + timeout;
        let mut guard = self.editor.lock().unwrap();
        loop {
            let acked = guard.as_ref().is_some_and(|s| s.last_applied_draft >= id);
            if acked {
                return (true, guard.clone());
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return (false, guard.clone());
            }
            let (g, _) = self.editor_cv.wait_timeout(guard, deadline - now).unwrap();
            guard = g;
        }
    }
}

impl Default for BridgeShared {
    fn default() -> Self {
        Self::new()
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
