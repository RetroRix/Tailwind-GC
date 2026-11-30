// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

//! The bridge's seam to the running app.
//!
//! Tool handlers never touch Tauri directly: everything that needs the `AppHandle`, the
//! `AppState` or the `MissionStore` goes through this trait. Production uses `TauriEffects`;
//! the unit tests use a recording mock, so the tool logic (including the safety boundary) is
//! testable without a GUI or a flight controller.

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::mavlink_proto::ArduWaypoint;
use crate::mission::store::MissionStore;
use crate::mission::types::{Mission, Waypoint};
use crate::state::{ActiveProtocol, AppState};

/// A mission read from the flight controller, in whichever native shape the link speaks.
pub enum FcMission {
    Mavlink(Vec<ArduWaypoint>),
    Msp(Vec<Waypoint>),
}

pub trait BridgeEffects: Send + Sync {
    /// "msp" | "mavlink" | "passive" while a link is up, `None` when disconnected.
    fn link_protocol(&self) -> Option<&'static str>;

    /// Download the mission stored on the FC. Read-only with respect to the editor: the MSP
    /// path downloads into a scratch list and never touches the editor store.
    /// Blocking (link round-trips) — call from a worker thread.
    fn fc_mission(&self) -> Result<FcMission, String>;

    /// The INAV editor's current mission (the backend `MissionStore` is its source of truth).
    fn editor_inav(&self) -> Mission;

    /// Replace the INAV editor's waypoint list (editor state only — never the FC).
    fn set_editor_inav(&self, waypoints: Vec<Waypoint>);

    /// Emit a Tauri event to the frontend (draft application + editor refresh).
    fn emit(&self, event: &str, payload: Value);

    fn app_version(&self) -> String;
}

pub struct TauriEffects {
    pub app: AppHandle,
}

impl BridgeEffects for TauriEffects {
    fn link_protocol(&self) -> Option<&'static str> {
        let state = self.app.state::<AppState>();
        let proto = state.protocol.lock().ok()?;
        match proto.as_ref() {
            Some(ActiveProtocol::Msp(_)) => Some("msp"),
            Some(ActiveProtocol::Mavlink(_)) => Some("mavlink"),
            Some(ActiveProtocol::PassiveTelemetry(_)) => Some("passive"),
            None => None,
        }
    }

    fn fc_mission(&self) -> Result<FcMission, String> {
        let state = self.app.state::<AppState>();
        let proto = state.protocol.lock().map_err(|e| e.to_string())?;
        match proto.as_ref() {
            Some(ActiveProtocol::Mavlink(h)) => {
                // Clone what the exchange needs, then run it after the lock is released
                // (same pattern as `ardu_mission_download`).
                let cmd_tx = h.cmd_tx_clone();
                let sysid = h.fc_sysid;
                let reserve_home = !h.fc_variant.eq_ignore_ascii_case("px4");
                drop(proto);
                let items = crate::mavlink_proto::mission::download(
                    &cmd_tx,
                    sysid,
                    reserve_home,
                    ::mavlink::ardupilotmega::MavMissionType::MAV_MISSION_TYPE_MISSION,
                    |_, _| {},
                )?;
                Ok(FcMission::Mavlink(items))
            }
            Some(ActiveProtocol::Msp(handle)) => {
                use crate::mission::codec;
                use crate::msp::types::{MSP_WP, MSP_WP_GETINFO};
                // The MSP download normally lands in the editor store (that is what the
                // Mission Manager's Download button wants). A bridge read must not clobber
                // the user's draft: download into a scratch list and leave the store exactly
                // as it was. The protocol guard stays held for the exchange, the same way
                // `mission_download` holds it (the scheduler handle is not Clone).
                let info_payload = handle.msp_request(MSP_WP_GETINFO, &[])?;
                let info = codec::decode_wp_getinfo(&info_payload)?;
                let mut waypoints = Vec::with_capacity(info.wp_count as usize);
                for i in 1..=info.wp_count {
                    let wp_payload = handle.msp_request(MSP_WP, &[i])?;
                    waypoints.push(codec::decode_wp(&wp_payload)?);
                }
                Ok(FcMission::Msp(waypoints))
            }
            Some(ActiveProtocol::PassiveTelemetry(_)) => {
                Err("The current link is listen-only (passive telemetry) — it cannot read the FC's mission.".into())
            }
            None => Err("Not connected".into()),
        }
    }

    fn editor_inav(&self) -> Mission {
        self.app.state::<MissionStore>().snapshot()
    }

    fn set_editor_inav(&self, waypoints: Vec<Waypoint>) {
        self.app.state::<MissionStore>().set_waypoints(waypoints);
    }

    fn emit(&self, event: &str, payload: Value) {
        let _ = self.app.emit(event, payload);
    }

    fn app_version(&self) -> String {
        self.app.package_info().version.to_string()
    }
}
