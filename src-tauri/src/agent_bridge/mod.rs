// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

//! AI Agent Bridge — a local MCP (Model Context Protocol) server inside Tailwind.
//!
//! An AI assistant (Claude or any MCP client) connects over streamable HTTP on
//! **127.0.0.1 only** and gets two kinds of tools: READ tools over what Tailwind knows
//! (link state, live telemetry, the FC's stored mission, the editor's draft mission,
//! geofences, the flight log, the downloaded parameter list) and DRAFT tools that place
//! mission / survey / geofence drafts into Tailwind's editors. Drafts are ordinary editor
//! state — the user reviews them on the map and uploads manually. **Nothing in this module
//! can act on the aircraft**: no arm, no mode change, no upload, no parameter write exists
//! here, and calls to such names are refused in words (see `tools::refusal_for`).
//!
//! Off by default behind `settings.agentBridge` (pushed by the frontend on every change,
//! the Telemetry API pattern). Desktop only: on mobile the configure command reports the
//! bridge as unavailable and never binds. A locally generated bearer token (stored in a
//! file next to the flight-log database, shown in Settings) authenticates every request —
//! loopback keeps the neighbourhood out, the token keeps other local programs honest.
//!
//! Tap: like the Telemetry API, the bridge registers backend listeners for the
//! `telemetry-*` events into its own mirror (`state.rs`), so it serves current values
//! whether or not the Telemetry API is enabled. Editor state that lives in the frontend
//! arrives through `bridge_sync_editor`.

pub mod effects;
pub mod http;
pub mod rpc;
pub mod state;
pub mod tools;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Listener, State};

use http::McpServer;
use state::{BridgeShared, ClientInfo, EditorSnapshot};

/// `settings.agentBridge`, pushed by the frontend on every change (idempotent reconfigure).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeConfig {
    pub enabled: bool,
    /// TCP port on 127.0.0.1 (default 27302 — the Telemetry API owns 27300/27301).
    pub port: u16,
}

/// What the settings row and the status bar show.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub running: bool,
    pub endpoint: Option<String>,
    pub port: u16,
    pub token: Option<String>,
    pub clients: Vec<ClientInfo>,
    pub error: Option<String>,
}

struct RunningBridge {
    config: BridgeConfig,
    #[allow(dead_code)] // held for its Drop (stops the accept loop)
    server: McpServer,
    endpoint: String,
}

/// Managed by Tauri. Listeners are registered once, lazily, on the first
/// `bridge_configure` (which has the `AppHandle`).
pub struct AgentBridge {
    shared: Arc<BridgeShared>,
    running: Mutex<Option<RunningBridge>>,
    last_error: Mutex<Option<String>>,
    started: AtomicBool,
}

impl AgentBridge {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(BridgeShared::new()),
            running: Mutex::new(None),
            last_error: Mutex::new(None),
            started: AtomicBool::new(false),
        }
    }

    fn ensure_started(&self, app: &AppHandle) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        // The token first — the server checks it from shared state on every request.
        let token = load_or_create_token();
        *self.shared.token.lock().unwrap() = token;

        // One listener per unified telemetry event → its slot in the bridge's own mirror
        // (the Telemetry API pattern; producers are untouched).
        macro_rules! tap {
            ($event:literal, $ty:ty, $field:ident, $stamp:expr) => {{
                let shared = self.shared.clone();
                app.listen($event, move |ev| match serde_json::from_str::<$ty>(ev.payload()) {
                    Ok(d) => {
                        let mut st = shared.telemetry.lock().unwrap();
                        st.$field = Some(d);
                        if $stamp {
                            st.last_update_ms = Some(state::now_ms());
                        }
                    }
                    Err(e) => log::debug!("[agent-bridge] {} payload not understood: {e}", $event),
                });
            }};
        }
        use crate::telemetry_api::state as ts;
        tap!("telemetry-attitude", ts::Attitude, attitude, true);
        tap!("telemetry-gps", ts::Gps, gps, true);
        tap!("telemetry-gps-stats", ts::GpsStats, gps_stats, true);
        tap!("telemetry-gps-receivers", Vec<ts::GpsReceiver>, gps_receivers, true);
        tap!("telemetry-altitude", ts::Altitude, altitude, true);
        tap!("telemetry-alt-ref", ts::AltRef, alt_ref, false);
        tap!("telemetry-analog", ts::Analog, analog, true);
        tap!("telemetry-batteries", Vec<ts::BatteryInstance>, batteries, true);
        tap!("telemetry-status", ts::Status, status, true);
        tap!("telemetry-sensor-status", ts::Sensors, sensors, true);
        tap!("telemetry-flightmode", ts::FlightMode, flight_mode, true);
        tap!("telemetry-nav-status", ts::Nav, nav, true);
        tap!("telemetry-ekf-status", ts::EkfStatus, ekf_status, true);
        tap!("telemetry-ekf-type", ts::EkfType, ekf_type, false);
        tap!("telemetry-linkstats", ts::Link, link, true);
        tap!("telemetry-fc-link", ts::FcLink, fc_link, false);
        tap!("telemetry-misc2", ts::Misc, misc, true);
        tap!("telemetry-wind", ts::Wind, wind, true);
        tap!("telemetry-airspeed", ts::Airspeed, airspeed, true);
        tap!("telemetry-vehicle", ts::Vehicle, vehicle, false);
        tap!("telemetry-protocol", ts::PassiveProtocol, passive_protocol, false);
        tap!("home-position", ts::Home, home, false);
    }

    fn configure(&self, app: &AppHandle, cfg: BridgeConfig) -> BridgeStatus {
        // Desktop only: on mobile the bridge never binds (the settings UI hides it there too).
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = app;
            let running = self.running.lock().unwrap();
            if cfg.enabled {
                *self.last_error.lock().unwrap() =
                    Some("The AI Agent Bridge is available on desktop only.".to_string());
            }
            return self.status_locked(&running, cfg.port);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.configure_desktop(app, cfg)
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn configure_desktop(&self, app: &AppHandle, cfg: BridgeConfig) -> BridgeStatus {
        let mut running = self.running.lock().unwrap();
        if !cfg.enabled {
            if running.take().is_some() {
                log::info!("[agent-bridge] stopped");
            }
            *self.last_error.lock().unwrap() = None;
            return self.status_locked(&running, cfg.port);
        }
        if cfg.port < 1024 {
            *self.last_error.lock().unwrap() =
                Some(format!("Port {} is not usable — pick 1024–65535.", cfg.port));
            return self.status_locked(&running, cfg.port);
        }
        if running.as_ref().is_some_and(|r| r.config == cfg) {
            return self.status_locked(&running, cfg.port);
        }
        // Drop the old server first so its port is free for the rebuild.
        if running.take().is_some() {
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        let fx: Arc<dyn effects::BridgeEffects> = Arc::new(effects::TauriEffects { app: app.clone() });
        match McpServer::open(cfg.port, self.shared.clone(), fx) {
            Ok(server) => {
                let endpoint = format!("http://{}/mcp", server.addr());
                log::info!("[agent-bridge] started: {endpoint}");
                *self.last_error.lock().unwrap() = None;
                *running = Some(RunningBridge { config: cfg.clone(), server, endpoint });
            }
            Err(e) => {
                log::warn!("[agent-bridge] not started: {e}");
                *self.last_error.lock().unwrap() = Some(e);
            }
        }
        self.status_locked(&running, cfg.port)
    }

    fn status_locked(&self, running: &Option<RunningBridge>, port: u16) -> BridgeStatus {
        let token = self.shared.token.lock().unwrap().clone();
        match running {
            Some(r) => BridgeStatus {
                running: true,
                endpoint: Some(r.endpoint.clone()),
                port: r.config.port,
                token: if token.is_empty() { None } else { Some(token) },
                clients: self.shared.active_clients(state::now_ms()),
                error: None,
            },
            None => BridgeStatus {
                running: false,
                endpoint: None,
                port,
                token: if token.is_empty() { None } else { Some(token) },
                clients: Vec::new(),
                error: self.last_error.lock().unwrap().clone(),
            },
        }
    }

    pub fn status(&self, port: u16) -> BridgeStatus {
        self.status_locked(&self.running.lock().unwrap(), port)
    }
}

impl Default for AgentBridge {
    fn default() -> Self {
        Self::new()
    }
}

// ── Token ───────────────────────────────────────────────────────────────────

/// The token file lives next to the flight-log database (a folder the user can find —
/// Settings shows the database location for the logbook, and the guide names the file).
fn token_path() -> std::path::PathBuf {
    std::path::PathBuf::from(crate::commands::flightlog::flightlog_default_db_path())
        .join("agent-bridge-token.txt")
}

fn generate_token() -> String {
    // Local entropy mix (time, pid, a RandomState hash, the shared counter) through MD5 —
    // the token only has to be unguessable to other programs on the same machine.
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut seed = Vec::new();
    seed.extend_from_slice(&state::now_ms().to_le_bytes());
    seed.extend_from_slice(&std::process::id().to_le_bytes());
    seed.extend_from_slice(&RandomState::new().build_hasher().finish().to_le_bytes());
    seed.extend_from_slice(&std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos().to_le_bytes()).unwrap_or([0; 16]));
    // The md-5 crate's digest API (there is no md5::compute — that's the other crate).
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    hasher.update(&seed);
    format!("{:x}", hasher.finalize())
}

fn persist_token(token: &str) {
    let path = token_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(&path, token) {
        log::warn!("[agent-bridge] could not persist the token to {}: {e}", path.display());
    }
}

fn load_or_create_token() -> String {
    if let Ok(raw) = std::fs::read_to_string(token_path()) {
        let t = raw.trim().to_string();
        if t.len() >= 16 {
            return t;
        }
    }
    let token = generate_token();
    persist_token(&token);
    token
}

// ── Tauri commands ──────────────────────────────────────────────────────────

/// (Re)configure the bridge — called on every `settings.agentBridge` change and at start-up.
#[tauri::command]
pub fn bridge_configure(app: AppHandle, bridge: State<AgentBridge>, config: BridgeConfig) -> BridgeStatus {
    bridge.ensure_started(&app);
    bridge.configure(&app, config)
}

/// Current status for the settings row + the status bar (endpoints, clients, token, error).
#[tauri::command]
pub fn bridge_status(app: AppHandle, bridge: State<AgentBridge>, port: u16) -> BridgeStatus {
    bridge.ensure_started(&app);
    bridge.status(port)
}

/// Replace the bearer token (the old one stops working immediately) and persist the new one.
#[tauri::command]
pub fn bridge_regenerate_token(app: AppHandle, bridge: State<AgentBridge>, port: u16) -> BridgeStatus {
    bridge.ensure_started(&app);
    let token = generate_token();
    persist_token(&token);
    *bridge.shared.token.lock().unwrap() = token;
    log::info!("[agent-bridge] token regenerated");
    bridge.status(port)
}

/// The frontend's editor-state sync — everything the read/draft tools serve that lives in
/// the frontend's stores, plus the draft acknowledgement counter.
#[tauri::command]
pub fn bridge_sync_editor(bridge: State<AgentBridge>, snapshot: EditorSnapshot) {
    let mut guard = bridge.shared.editor.lock().unwrap();
    *guard = Some(snapshot);
    drop(guard);
    bridge.shared.editor_cv.notify_all();
}
