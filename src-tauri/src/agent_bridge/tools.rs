// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

//! The MCP tool surface of the AI Agent Bridge.
//!
//! READ tools serve what Tailwind knows — link state, the live telemetry snapshot, the FC's
//! stored mission, the editor's mission, the geofence draft, the flight log, the downloaded
//! parameter list, app info. With no data they say so (`available: false` + why) — never a
//! fabricated zero, matching Tailwind's honest no-data pattern everywhere else.
//!
//! DRAFT tools write to the mission / geofence EDITORS only — the same state the user edits
//! by hand. Nothing here can reach the flight controller: there is no arm, no mode change, no
//! upload, no parameter write anywhere in this module, and `refusal_for` answers those names
//! explicitly so an agent that asks hears the boundary instead of a bare "unknown tool".

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::mavlink_proto::ArduWaypoint;
use crate::mission::types::{
    Waypoint, WpAction, ALT_MODE_AGL, ALT_MODE_AMSL, ALT_MODE_REL, P3_ALT_TYPE, WP_FLAG_LAST,
    WP_FLAG_NORMAL,
};

use super::effects::{BridgeEffects, FcMission};
use super::state::{now_ms, BridgeShared, EditorSnapshot, LatLon};

/// How long a frontend-applied draft waits for the UI's acknowledgement sync.
const DRAFT_ACK_TIMEOUT: Duration = Duration::from_millis(3000);

/// The editor waypoint cap the app itself enforces (`MAX_WAYPOINTS_TOTAL` in the frontend).
const MAX_WAYPOINTS: usize = 120;

pub struct ToolOutcome {
    pub text: String,
    pub is_error: bool,
}

fn ok(value: Value) -> ToolOutcome {
    ToolOutcome { text: serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string()), is_error: false }
}

/// A truthful "there is no such data" answer — a result, not an error.
fn no_data(message: &str) -> ToolOutcome {
    ok(json!({ "available": false, "message": message }))
}

fn err(message: impl Into<String>) -> ToolOutcome {
    ToolOutcome { text: message.into(), is_error: true }
}

// ── Safety boundary ─────────────────────────────────────────────────────────

/// Substrings (on the lowercased tool name) that mark an action on the aircraft. The bridge
/// registers no such tools; this list exists so a call to one gets a spoken refusal.
const REFUSED_MARKERS: &[&str] = &[
    "arm", "takeoff", "take_off", "land_now", "rtl", "return_to_launch", "set_mode",
    "change_mode", "upload", "set_param", "write_param", "calibr", "reboot", "motor",
    "servo", "relay", "fly_to", "guided", "pause_mission", "resume_mission", "start_mission",
    "kill", "prearm", "force_arm", "emergency",
];

/// The refusal text for an out-of-scope tool name, or `None` when the name is not one.
pub fn refusal_for(name: &str) -> Option<String> {
    let n = name.to_lowercase();
    if REFUSED_MARKERS.iter().any(|m| n.contains(m)) {
        Some(format!(
            "Refused: '{name}' would act on the aircraft. The AI Agent Bridge is read + draft only — \
             it can read telemetry, missions, geofences, parameters and flight logs, and it can place \
             drafts in Tailwind's mission and geofence editors for the user to review. Arming, takeoff, \
             mode changes, mission uploads, parameter writes and anything else that flies the plane stay \
             behind the user's own actions in Tailwind, by design."
        ))
    } else {
        None
    }
}

// ── Tool definitions ────────────────────────────────────────────────────────

fn latlon_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "lat": { "type": "number", "description": "Latitude in decimal degrees (WGS84)." },
            "lon": { "type": "number", "description": "Longitude in decimal degrees (WGS84)." }
        },
        "required": ["lat", "lon"]
    })
}

pub fn tool_defs() -> Value {
    let wp_item = json!({
        "type": "object",
        "properties": {
            "lat": { "type": "number", "description": "Latitude in decimal degrees." },
            "lon": { "type": "number", "description": "Longitude in decimal degrees." },
            "alt_m": { "type": "number", "description": "Altitude in metres (default 50)." },
            "alt_reference": { "type": "string", "enum": ["relative", "amsl", "agl"], "description": "Altitude reference (default relative = above home)." },
            "action": { "type": "string", "enum": ["waypoint", "poshold_time", "land", "rth"], "description": "Waypoint action (default waypoint). poshold_time holds for hold_time_s; rth ends the mission (INAV) / RTL item (ArduPilot)." },
            "hold_time_s": { "type": "number", "description": "Hold time in seconds for poshold_time." },
            "speed_mps": { "type": "number", "description": "Speed toward this waypoint in m/s (0 / omitted = the FC's cruise default). On ArduPilot drafts this becomes one DO_CHANGE_SPEED item at the head of the mission." }
        },
        "required": ["lat", "lon"]
    });
    json!([
        {
            "name": "get_link_state",
            "description": "The flight-controller link: whether one is connected, which protocol (MSP / MAVLink / passive), the FC variant and firmware version, and how fresh the telemetry is.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_telemetry",
            "description": "The latest live telemetry snapshot: position, attitude, altitude, speed, battery, GPS, flight mode and armed state. Groups the FC has not reported are omitted (never zero-filled). With no FC connected this returns available:false.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_fc_mission",
            "description": "Download and return the mission currently stored on the connected flight controller (read-only — the editor's draft is left untouched). Returns available:false when no FC is connected or the link is listen-only.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_editor_mission",
            "description": "The mission currently in Tailwind's mission editor (the user's draft — not necessarily what's on the FC). Says which editor (INAV or ArduPilot) is active.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_geofences",
            "description": "The geofence zones in Tailwind's geofence editor (the working draft: inclusion/exclusion polygons and circles, plus the return point). These are editor drafts — what is enforced on the FC is whatever the user last saved from the editor.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_flights",
            "description": "List flights in Tailwind's flight log (newest first): id, start time, craft, duration, distance, max altitude/speed.",
            "inputSchema": { "type": "object", "properties": { "limit": { "type": "number", "description": "Max flights to return (default 50, max 200)." } } }
        },
        {
            "name": "get_flight",
            "description": "One flight's summary from the flight log: times, craft, FC, location, weather at start, max altitude/speed/distance, battery used, notes.",
            "inputSchema": { "type": "object", "properties": { "flight_id": { "type": "number", "description": "The flight id from list_flights." } }, "required": ["flight_id"] }
        },
        {
            "name": "get_parameters",
            "description": "The FC parameter list as downloaded in Tailwind's Parameters panel, with human-readable values where known. Returns available:false until the user downloads the list in the panel (it is a snapshot, not a live read).",
            "inputSchema": { "type": "object", "properties": {
                "filter": { "type": "string", "description": "Case-insensitive substring filter on parameter names." },
                "limit": { "type": "number", "description": "Max parameters to return (default 100, max 500)." }
            } }
        },
        {
            "name": "get_app_info",
            "description": "Tailwind's version, platform, the bridge's own status (endpoint, connected agents) and a short settings summary.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "draft_mission",
            "description": "DRAFT ONLY: replace the mission in Tailwind's mission editor with the given waypoints. The user sees the draft on the map, can edit it, and uploads it manually — this tool never sends anything to the flight controller.",
            "inputSchema": { "type": "object", "properties": { "waypoints": { "type": "array", "items": wp_item, "description": "1–120 waypoints, in flight order." } }, "required": ["waypoints"] }
        },
        {
            "name": "draft_survey",
            "description": "DRAFT ONLY: generate a survey (lawnmower) mission with Tailwind's own survey generator and place it in the mission editor, replacing what's there. Give either a polygon (3+ points) or a rectangle (center + length/width). The user reviews and uploads manually.",
            "inputSchema": { "type": "object", "properties": {
                "shape": { "type": "string", "enum": ["polygon", "rectangle"] },
                "points": { "type": "array", "items": latlon_schema(), "description": "Polygon corners in order (shape=polygon)." },
                "center": latlon_schema(),
                "length_m": { "type": "number", "description": "Rectangle length in metres (shape=rectangle)." },
                "width_m": { "type": "number", "description": "Rectangle width in metres (shape=rectangle)." },
                "orientation_deg": { "type": "number", "description": "Rectangle orientation / track direction in degrees (0 = north). Polygon surveys default to the longest edge." },
                "altitude_m": { "type": "number", "description": "Survey altitude in metres (default 50)." },
                "line_spacing_m": { "type": "number", "description": "Distance between survey lines in metres (default 30)." },
                "speed_mps": { "type": "number", "description": "Survey speed in m/s (default: the generator's 15)." },
                "alt_reference": { "type": "string", "enum": ["relative", "amsl", "agl"], "description": "Altitude reference (default relative). 'agl' = above ground level (terrain-following)." }
            }, "required": ["shape"] }
        },
        {
            "name": "draft_fence",
            "description": "DRAFT ONLY: replace the zones in Tailwind's geofence editor with the given draft zones (inclusion/exclusion polygons and circles, optional return point). Nothing is written to the FC — the user reviews and saves from the editor manually.",
            "inputSchema": { "type": "object", "properties": {
                "zones": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["inclusion", "exclusion"] },
                        "shape": { "type": "string", "enum": ["polygon", "circle"] },
                        "vertices": { "type": "array", "items": latlon_schema(), "description": "Polygon corners in order (shape=polygon, 3+ points)." },
                        "center": latlon_schema(),
                        "radius_m": { "type": "number", "description": "Circle radius in metres (shape=circle)." }
                    },
                    "required": ["kind", "shape"]
                } },
                "return_point": latlon_schema()
            }, "required": ["zones"] }
        }
    ])
}

pub fn tool_names() -> Vec<&'static str> {
    vec![
        "get_link_state", "get_telemetry", "get_fc_mission", "get_editor_mission",
        "get_geofences", "list_flights", "get_flight", "get_parameters", "get_app_info",
        "draft_mission", "draft_survey", "draft_fence",
    ]
}

// ── Dispatch ────────────────────────────────────────────────────────────────

pub fn call_tool(name: &str, args: &Value, shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> ToolOutcome {
    match name {
        "get_link_state" => tool_link_state(shared, fx),
        "get_telemetry" => tool_telemetry(shared, fx),
        "get_fc_mission" => tool_fc_mission(fx),
        "get_editor_mission" => tool_editor_mission(shared, fx),
        "get_geofences" => tool_geofences(shared),
        "list_flights" => tool_list_flights(shared, args),
        "get_flight" => tool_get_flight(shared, args),
        "get_parameters" => tool_parameters(shared, args),
        "get_app_info" => tool_app_info(shared, fx),
        "draft_mission" => tool_draft_mission(shared, fx, args),
        "draft_survey" => tool_draft_survey(shared, fx, args),
        "draft_fence" => tool_draft_fence(shared, fx, args),
        _ => err(format!("Unknown tool: {name}")),
    }
}

fn snapshot(shared: &BridgeShared) -> Option<EditorSnapshot> {
    shared.editor.lock().unwrap().clone()
}

/// Which editor a draft targets: the frontend's word when it has synced, else the link's
/// protocol (MSP → INAV editor, anything else → ArduPilot editor).
fn active_editor(shared: &BridgeShared, fx: &Arc<dyn BridgeEffects>) -> String {
    if let Some(s) = snapshot(shared) {
        return s.active_editor;
    }
    match fx.link_protocol() {
        Some("msp") => "inav".to_string(),
        _ => "ardupilot".to_string(),
    }
}

fn telemetry_age_s(shared: &BridgeShared) -> Option<f64> {
    let st = shared.telemetry.lock().unwrap();
    st.last_update_ms.map(|t| (now_ms().saturating_sub(t)) as f64 / 1000.0)
}

// ── Read tools ──────────────────────────────────────────────────────────────

fn tool_link_state(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> ToolOutcome {
    let proto = fx.link_protocol();
    let snap = snapshot(shared);
    let link = snap.as_ref().and_then(|s| s.link.as_ref());
    let alive = {
        let st = shared.telemetry.lock().unwrap();
        st.fc_link.as_ref().map(|f| f.alive)
    };
    ok(json!({
        "available": true,
        "connected": proto.is_some(),
        "protocol": proto,
        "fcLinkAlive": alive,
        "fcVariant": link.and_then(|l| l.fc_variant.clone()),
        "fcVersion": link.and_then(|l| l.fc_version.clone()),
        "port": link.and_then(|l| l.port.clone()),
        "telemetryAgeSeconds": telemetry_age_s(shared),
    }))
}

fn tool_telemetry(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> ToolOutcome {
    let Some(proto) = fx.link_protocol() else {
        return no_data("No flight controller is connected. Connect in Tailwind first — telemetry reads return live FC data only, never placeholders.");
    };
    let st = shared.telemetry.lock().unwrap();
    let mut out = json!({
        "available": true,
        "protocol": proto,
        "telemetryAgeSeconds": st.last_update_ms.map(|t| (now_ms().saturating_sub(t)) as f64 / 1000.0),
    });
    let mut missing: Vec<&str> = Vec::new();
    if let Some(g) = &st.gps {
        out["position"] = json!({
            "latDeg": g.lat, "lonDeg": g.lon, "altMslM": g.alt_msl,
            "groundSpeedMps": g.ground_speed, "courseDeg": g.course,
            "fixType": g.fix_type, "satellites": g.num_sat,
        });
    } else { missing.push("position"); }
    if let Some(a) = &st.attitude {
        out["attitude"] = json!({ "rollDeg": a.roll, "pitchDeg": a.pitch, "headingDeg": a.yaw });
    } else { missing.push("attitude"); }
    if let Some(a) = &st.altitude {
        out["altitude"] = json!({ "relativeM": a.altitude, "varioMps": a.vario });
    } else { missing.push("altitude"); }
    if let Some(b) = st.batteries.as_ref().and_then(|v| v.first()) {
        out["battery"] = json!({
            "voltageV": b.voltage, "currentA": b.current, "percent": b.percentage,
            "mahDrawn": b.mah_drawn, "cellCount": b.cell_count,
        });
    } else if let Some(a) = &st.analog {
        out["battery"] = json!({
            "voltageV": a.voltage, "currentA": a.current, "percent": a.battery_percentage,
            "mahDrawn": a.mah_drawn, "cellCount": a.cell_count,
        });
    } else { missing.push("battery"); }
    if let Some(f) = &st.flight_mode {
        out["flightMode"] = json!(f.primary);
    } else { missing.push("flightMode"); }
    if let Some(s) = &st.status {
        out["armed"] = json!(s.arming_flags & (1 << 2) != 0);
    } else { missing.push("armedState"); }
    if let Some(h) = &st.home {
        out["home"] = json!({ "latDeg": h.lat, "lonDeg": h.lon, "altM": h.alt });
    }
    if let Some(w) = &st.wind {
        out["wind"] = json!({ "directionFromDeg": w.direction_from_deg, "speedMps": w.speed_ms });
    }
    if let Some(a) = &st.airspeed {
        out["airspeedMps"] = json!(a.airspeed);
    }
    if !missing.is_empty() {
        out["notReportedByFc"] = json!(missing);
    }
    ok(out)
}

fn inav_wp_json(wp: &Waypoint) -> Value {
    let action = match wp.action {
        WpAction::Waypoint => "waypoint",
        WpAction::PosholdUnlim => "poshold_unlimited",
        WpAction::PosholdTime => "poshold_time",
        WpAction::Rth => "rth",
        WpAction::SetPoi => "set_poi",
        WpAction::Jump => "jump",
        WpAction::SetHead => "set_head",
        WpAction::Land => "land",
    };
    let alt_reference = match wp.alt_mode {
        ALT_MODE_AMSL => "amsl",
        ALT_MODE_AGL => "agl",
        _ => "relative",
    };
    json!({
        "seq": wp.number,
        "action": action,
        "actionId": wp.action as u8,
        "latDeg": wp.lat as f64 / 1e7,
        "lonDeg": wp.lon as f64 / 1e7,
        "altM": wp.altitude as f64 / 100.0,
        "altReference": alt_reference,
        "p1": wp.p1, "p2": wp.p2, "p3": wp.p3,
        "endOfMission": wp.flag == WP_FLAG_LAST,
    })
}

fn ardu_wp_json(wp: &ArduWaypoint, seq: usize) -> Value {
    json!({
        "seq": seq,
        "command": wp.command,
        "frame": wp.frame,
        "param1": wp.param1, "param2": wp.param2, "param3": wp.param3, "param4": wp.param4,
        "latDeg": wp.lat as f64 / 1e7,
        "lonDeg": wp.lon as f64 / 1e7,
        "altM": wp.alt,
        "autocontinue": wp.autocontinue,
    })
}

fn tool_fc_mission(fx: &Arc<dyn BridgeEffects>) -> ToolOutcome {
    match fx.fc_mission() {
        Ok(FcMission::Mavlink(items)) => ok(json!({
            "available": true,
            "source": "flight controller (MAVLink)",
            "count": items.len(),
            "items": items.iter().enumerate().map(|(i, w)| ardu_wp_json(w, i)).collect::<Vec<_>>(),
        })),
        Ok(FcMission::Msp(wps)) => ok(json!({
            "available": true,
            "source": "flight controller (MSP)",
            "count": wps.len(),
            "items": wps.iter().map(inav_wp_json).collect::<Vec<_>>(),
        })),
        Err(e) if e == "Not connected" => no_data("No flight controller is connected — there is no FC mission to read."),
        Err(e) => err(format!("Reading the FC mission failed: {e}")),
    }
}

fn tool_editor_mission(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> ToolOutcome {
    let editor = active_editor(shared, fx);
    if editor == "inav" {
        let m = fx.editor_inav();
        return ok(json!({
            "available": true,
            "editor": "inav",
            "count": m.waypoints.len(),
            "modified": m.dirty,
            "items": m.waypoints.iter().map(inav_wp_json).collect::<Vec<_>>(),
        }));
    }
    let Some(snap) = snapshot(shared) else {
        return no_data("The ArduPilot editor's state has not synced from the app yet — give Tailwind a moment after launch.");
    };
    ok(json!({
        "available": true,
        "editor": "ardupilot",
        "count": snap.ardu_waypoints.len(),
        "items": snap.ardu_waypoints.iter().enumerate().map(|(i, w)| ardu_wp_json(w, i)).collect::<Vec<_>>(),
    }))
}

fn tool_geofences(shared: &Arc<BridgeShared>) -> ToolOutcome {
    let Some(snap) = snapshot(shared) else {
        return no_data("The geofence editor's state has not synced from the app yet.");
    };
    if !snap.fence_present {
        return no_data("There is no geofence in the editor. On a MAVLink link the fence editor loads the FC's fence on connect; an agent can also place a draft with draft_fence.");
    }
    ok(json!({
        "available": true,
        "editor": "geofence (working draft)",
        "zones": snap.fence_zones.iter().map(|z| json!({
            "kind": if z.kind == 1 { "exclusion" } else { "inclusion" },
            "shape": if z.shape == 1 { "circle" } else { "polygon" },
            "radiusM": z.radius_m,
            "vertices": z.vertices.iter().map(|v| json!({ "lat": v.lat, "lon": v.lon })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "returnPoint": snap.fence_return_point.map(|p| json!({ "lat": p.lat, "lon": p.lon })),
    }))
}

fn db_path(shared: &BridgeShared) -> Option<String> {
    snapshot(shared).map(|s| s.flightlog_db_path).filter(|p| !p.is_empty())
}

fn tool_list_flights(shared: &Arc<BridgeShared>, args: &Value) -> ToolOutcome {
    let limit = args.get("limit").and_then(|v| v.as_f64()).map(|v| v as usize).unwrap_or(50).clamp(1, 200);
    match crate::commands::flightlog::flightlog_list(db_path(shared)) {
        Ok(flights) => {
            let total = flights.len();
            let items: Vec<Value> = flights.iter().take(limit).map(|f| serde_json::to_value(f).unwrap_or(Value::Null)).collect();
            ok(json!({ "available": true, "total": total, "returned": items.len(), "flights": items }))
        }
        Err(e) => err(format!("Reading the flight log failed: {e}")),
    }
}

fn tool_get_flight(shared: &Arc<BridgeShared>, args: &Value) -> ToolOutcome {
    let Some(id) = args.get("flight_id").and_then(|v| v.as_i64()) else {
        return err("get_flight needs a numeric flight_id (see list_flights).");
    };
    match crate::commands::flightlog::flightlog_get(id, db_path(shared)) {
        Ok(Some(f)) => ok(json!({
            "available": true,
            "id": f.id,
            "startTime": f.start_time,
            "endTime": f.end_time,
            "durationSec": f.duration_sec,
            "source": f.source,
            "craftName": f.craft_name,
            "fcVariant": f.fc_variant,
            "fcVersion": f.fc_version,
            "protocol": f.protocol,
            "startLatDeg": f.start_lat,
            "startLonDeg": f.start_lon,
            "locationName": f.location_name,
            "weather": { "tempC": f.weather_temp_c, "windMps": f.weather_wind_ms, "windDeg": f.weather_wind_deg, "description": f.weather_desc },
            "maxAltM": f.max_alt_m,
            "maxSpeedMps": f.max_speed_ms,
            "maxDistanceM": f.max_distance_m,
            "totalDistanceM": f.total_distance_m,
            "batteryUsedMah": f.battery_used_mah,
            "notes": f.notes,
            "pilotName": f.pilot_name,
        })),
        Ok(None) => no_data(&format!("No flight with id {id} exists in the flight log.")),
        Err(e) => err(format!("Reading the flight failed: {e}")),
    }
}

fn tool_parameters(shared: &Arc<BridgeShared>, args: &Value) -> ToolOutcome {
    let Some(snap) = snapshot(shared) else {
        return no_data("The parameter list has not synced from the app yet.");
    };
    let Some(params) = snap.params else {
        return no_data("Parameters have not been downloaded in Tailwind yet. Open the Parameters panel and download the list — the bridge serves that snapshot, it does not start a download on its own.");
    };
    let filter = args.get("filter").and_then(|v| v.as_str()).map(|s| s.to_lowercase());
    let limit = args.get("limit").and_then(|v| v.as_f64()).map(|v| v as usize).unwrap_or(100).clamp(1, 500);
    let matched: Vec<&super::state::SyncParam> = params.params.iter()
        .filter(|p| filter.as_ref().is_none_or(|f| p.name.to_lowercase().contains(f)))
        .collect();
    let total = matched.len();
    ok(json!({
        "available": true,
        "complete": params.complete,
        "totalInList": params.params.len(),
        "matching": total,
        "returned": matched.len().min(limit),
        "parameters": matched.iter().take(limit).map(|p| json!({
            "name": p.name, "value": p.value, "readable": p.readable,
        })).collect::<Vec<_>>(),
    }))
}

fn tool_app_info(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> ToolOutcome {
    let snap = snapshot(shared);
    let clients: Vec<Value> = shared.active_clients(now_ms()).iter()
        .map(|c| json!({ "name": c.name, "version": c.version }))
        .collect();
    ok(json!({
        "app": "Tailwind Ground Control",
        "version": fx.app_version(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "activeEditor": snap.as_ref().map(|s| s.active_editor.clone()),
        "bridge": { "clients": clients },
        "settings": snap.map(|s| s.settings_summary).unwrap_or_else(|| json!({})),
    }))
}

// ── Draft tools ─────────────────────────────────────────────────────────────

struct AgentWaypoint {
    lat: f64,
    lon: f64,
    alt_m: f64,
    alt_reference: String,
    action: String,
    hold_time_s: f64,
    speed_mps: Option<f64>,
}

fn parse_agent_waypoints(args: &Value) -> Result<Vec<AgentWaypoint>, ToolOutcome> {
    let Some(list) = args.get("waypoints").and_then(|v| v.as_array()) else {
        return Err(err("draft_mission needs a 'waypoints' array."));
    };
    if list.is_empty() || list.len() > MAX_WAYPOINTS {
        return Err(err(format!("A draft mission needs 1–{MAX_WAYPOINTS} waypoints (got {}).", list.len())));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, w) in list.iter().enumerate() {
        let (Some(lat), Some(lon)) = (w.get("lat").and_then(|v| v.as_f64()), w.get("lon").and_then(|v| v.as_f64())) else {
            return Err(err(format!("Waypoint {} needs numeric lat and lon.", i + 1)));
        };
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return Err(err(format!("Waypoint {} has an out-of-range position ({lat}, {lon}).", i + 1)));
        }
        let action = w.get("action").and_then(|v| v.as_str()).unwrap_or("waypoint").to_string();
        if !["waypoint", "poshold_time", "land", "rth"].contains(&action.as_str()) {
            return Err(err(format!("Waypoint {}: unknown action '{action}' (waypoint | poshold_time | land | rth).", i + 1)));
        }
        let alt_reference = w.get("alt_reference").and_then(|v| v.as_str()).unwrap_or("relative").to_string();
        if !["relative", "amsl", "agl"].contains(&alt_reference.as_str()) {
            return Err(err(format!("Waypoint {}: unknown alt_reference '{alt_reference}' (relative | amsl | agl).", i + 1)));
        }
        out.push(AgentWaypoint {
            lat,
            lon,
            alt_m: w.get("alt_m").and_then(|v| v.as_f64()).unwrap_or(50.0),
            alt_reference,
            action,
            hold_time_s: w.get("hold_time_s").and_then(|v| v.as_f64()).unwrap_or(0.0),
            speed_mps: w.get("speed_mps").and_then(|v| v.as_f64()).filter(|s| *s > 0.0),
        });
    }
    Ok(out)
}

fn alt_mode_of(reference: &str) -> u8 {
    match reference {
        "amsl" => ALT_MODE_AMSL,
        "agl" => ALT_MODE_AGL,
        _ => ALT_MODE_REL,
    }
}

/// Build an INAV editor waypoint, keeping the p3 alt-type bit consistent with the alt mode —
/// the same convention `commands::mission::apply_alt_mode` maintains.
fn to_inav_waypoint(w: &AgentWaypoint, number: u8, last: bool) -> Waypoint {
    let action = match w.action.as_str() {
        "poshold_time" => WpAction::PosholdTime,
        "land" => WpAction::Land,
        "rth" => WpAction::Rth,
        _ => WpAction::Waypoint,
    };
    let alt_mode = alt_mode_of(&w.alt_reference);
    let mut p3: i16 = 0;
    if alt_mode == ALT_MODE_AMSL {
        p3 |= P3_ALT_TYPE as i16;
    }
    let p1: i16 = match w.action.as_str() {
        "poshold_time" => w.hold_time_s.round().clamp(0.0, i16::MAX as f64) as i16,
        // INAV waypoint speed lives in p1 (cm/s; 0 = the FC's cruise default).
        _ => w.speed_mps.map(|s| (s * 100.0).round().clamp(0.0, i16::MAX as f64) as i16).unwrap_or(0),
    };
    Waypoint {
        number,
        action,
        lat: (w.lat * 1e7).round() as i32,
        lon: (w.lon * 1e7).round() as i32,
        altitude: (w.alt_m * 100.0).round() as i32,
        p1,
        p2: 0,
        p3,
        flag: if last { WP_FLAG_LAST } else { WP_FLAG_NORMAL },
        alt_mode,
    }
}

fn to_ardu_waypoints(list: &[AgentWaypoint]) -> Vec<ArduWaypoint> {
    let mut out = Vec::with_capacity(list.len() + 1);
    if let Some(speed) = list.iter().find_map(|w| w.speed_mps) {
        // MAV_CMD_DO_CHANGE_SPEED (178), ground speed, no throttle change.
        out.push(ArduWaypoint {
            command: 178, frame: 2, param1: 1.0, param2: speed as f32, param3: -1.0, param4: 0.0,
            lat: 0, lon: 0, alt: 0.0, autocontinue: true,
        });
    }
    for w in list {
        let frame: u8 = match w.alt_reference.as_str() {
            "amsl" => 0,  // MAV_FRAME_GLOBAL
            "agl" => 10,  // MAV_FRAME_GLOBAL_TERRAIN_ALT
            _ => 3,       // MAV_FRAME_GLOBAL_RELATIVE_ALT
        };
        let (command, frame, lat, lon) = match w.action.as_str() {
            "rth" => (20, 2, 0, 0), // NAV_RETURN_TO_LAUNCH — no position
            "land" => (21, frame, (w.lat * 1e7).round() as i32, (w.lon * 1e7).round() as i32),
            "poshold_time" => (19, frame, (w.lat * 1e7).round() as i32, (w.lon * 1e7).round() as i32), // NAV_LOITER_TIME
            _ => (16, frame, (w.lat * 1e7).round() as i32, (w.lon * 1e7).round() as i32),
        };
        out.push(ArduWaypoint {
            command,
            frame,
            param1: if w.action == "poshold_time" { w.hold_time_s as f32 } else { 0.0 },
            param2: 0.0,
            param3: 0.0,
            param4: 0.0,
            lat,
            lon,
            alt: w.alt_m as f32,
            autocontinue: true,
        });
    }
    out
}

const DRAFT_NOTE: &str = "Draft only: this lives in Tailwind's editor. Nothing was sent to the flight controller — the user reviews it on the map and uploads it manually.";

fn tool_draft_mission(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>, args: &Value) -> ToolOutcome {
    let list = match parse_agent_waypoints(args) {
        Ok(l) => l,
        Err(e) => return e,
    };
    let editor = active_editor(shared, fx);
    let draft_id = shared.next_id();
    if editor == "inav" {
        let n = list.len();
        let wps: Vec<Waypoint> = list.iter().enumerate()
            .map(|(i, w)| to_inav_waypoint(w, (i + 1) as u8, i + 1 == n))
            .collect();
        fx.set_editor_inav(wps);
        // Ping the frontend so its mirror refreshes and the user sees the draft appear.
        fx.emit("bridge-draft-mission", json!({ "draftId": draft_id, "editor": "inav" }));
        let count = fx.editor_inav().waypoints.len();
        return ok(json!({
            "applied": true, "editor": "inav", "waypointCount": count, "note": DRAFT_NOTE,
        }));
    }
    let wps = to_ardu_waypoints(&list);
    let payload = match serde_json::to_value(&wps) {
        Ok(v) => v,
        Err(e) => return err(format!("Could not serialize the draft: {e}")),
    };
    fx.emit("bridge-draft-mission", json!({ "draftId": draft_id, "editor": "ardupilot", "waypoints": payload }));
    let (acked, snap) = shared.wait_for_draft_ack(draft_id, DRAFT_ACK_TIMEOUT);
    if !acked {
        return err("The draft was sent to Tailwind's window but the UI did not confirm it within 3 s. Check the Tailwind window — if the mission did not appear, the draft was not applied.");
    }
    let count = snap.map(|s| s.ardu_waypoints.len()).unwrap_or(0);
    ok(json!({
        "applied": true, "editor": "ardupilot", "waypointCount": count, "note": DRAFT_NOTE,
    }))
}

fn parse_latlon(v: &Value) -> Option<LatLon> {
    Some(LatLon {
        lat: v.get("lat")?.as_f64()?,
        lon: v.get("lon")?.as_f64()?,
    })
}

fn valid_latlon(p: &LatLon) -> bool {
    (-90.0..=90.0).contains(&p.lat) && (-180.0..=180.0).contains(&p.lon)
}

fn tool_draft_survey(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>, args: &Value) -> ToolOutcome {
    let shape = args.get("shape").and_then(|v| v.as_str()).unwrap_or("");
    let mut payload = json!({
        "shape": shape,
        "altitudeM": args.get("altitude_m").and_then(|v| v.as_f64()).unwrap_or(50.0),
        "lineSpacingM": args.get("line_spacing_m").and_then(|v| v.as_f64()).unwrap_or(30.0),
        "speedMps": args.get("speed_mps").and_then(|v| v.as_f64()),
        "altReference": args.get("alt_reference").and_then(|v| v.as_str()).unwrap_or("relative"),
        "orientationDeg": args.get("orientation_deg").and_then(|v| v.as_f64()),
    });
    if payload["altitudeM"].as_f64().is_none_or(|a| a <= 0.0) || payload["lineSpacingM"].as_f64().is_none_or(|s| s <= 0.0) {
        return err("draft_survey needs a positive altitude_m and line_spacing_m.");
    }
    match shape {
        "polygon" => {
            let Some(points) = args.get("points").and_then(|v| v.as_array()) else {
                return err("A polygon survey needs a 'points' array of 3+ lat/lon corners.");
            };
            if points.len() < 3 {
                return err("A polygon survey needs at least 3 points.");
            }
            let mut pts = Vec::with_capacity(points.len());
            for p in points {
                let Some(ll) = parse_latlon(p) else { return err("Every polygon point needs numeric lat and lon."); };
                if !valid_latlon(&ll) { return err("A polygon point is out of range."); }
                pts.push(json!({ "lat": ll.lat, "lng": ll.lon }));
            }
            payload["points"] = json!(pts);
        }
        "rectangle" => {
            let Some(center) = args.get("center").and_then(parse_latlon) else {
                return err("A rectangle survey needs a 'center' lat/lon.");
            };
            if !valid_latlon(&center) { return err("The rectangle center is out of range."); }
            let (Some(length), Some(width)) = (
                args.get("length_m").and_then(|v| v.as_f64()),
                args.get("width_m").and_then(|v| v.as_f64()),
            ) else {
                return err("A rectangle survey needs length_m and width_m.");
            };
            if length <= 0.0 || width <= 0.0 {
                return err("Rectangle length_m and width_m must be positive.");
            }
            payload["center"] = json!({ "lat": center.lat, "lng": center.lon });
            payload["lengthM"] = json!(length);
            payload["widthM"] = json!(width);
        }
        _ => return err("draft_survey needs shape 'polygon' or 'rectangle'."),
    }
    let editor = active_editor(shared, fx);
    let draft_id = shared.next_id();
    payload["draftId"] = json!(draft_id);
    payload["editor"] = json!(editor);
    fx.emit("bridge-draft-survey", payload);
    let (acked, snap) = shared.wait_for_draft_ack(draft_id, DRAFT_ACK_TIMEOUT);
    if !acked {
        return err("The survey draft was sent to Tailwind's window but the UI did not confirm it within 3 s — it was not applied. (Surveys are generated by the app's own survey generator, in the window.)");
    }
    let count = if editor == "inav" {
        fx.editor_inav().waypoints.len()
    } else {
        snap.map(|s| s.ardu_waypoints.len()).unwrap_or(0)
    };
    ok(json!({
        "applied": true, "editor": editor, "waypointCount": count, "note": DRAFT_NOTE,
    }))
}

fn tool_draft_fence(shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>, args: &Value) -> ToolOutcome {
    let Some(zones) = args.get("zones").and_then(|v| v.as_array()) else {
        return err("draft_fence needs a 'zones' array.");
    };
    if zones.is_empty() {
        return err("draft_fence needs at least one zone (to clear the fence draft, the user does that in the editor).");
    }
    let mut out_zones = Vec::with_capacity(zones.len());
    for (i, z) in zones.iter().enumerate() {
        let kind = z.get("kind").and_then(|v| v.as_str()).unwrap_or("inclusion");
        let shape = z.get("shape").and_then(|v| v.as_str()).unwrap_or("");
        if !["inclusion", "exclusion"].contains(&kind) {
            return err(format!("Zone {}: kind must be 'inclusion' or 'exclusion'.", i + 1));
        }
        match shape {
            "polygon" => {
                let Some(verts) = z.get("vertices").and_then(|v| v.as_array()) else {
                    return err(format!("Zone {}: a polygon needs a 'vertices' array.", i + 1));
                };
                if verts.len() < 3 {
                    return err(format!("Zone {}: a polygon needs at least 3 vertices.", i + 1));
                }
                let mut vs = Vec::with_capacity(verts.len());
                for v in verts {
                    let Some(ll) = parse_latlon(v) else { return err(format!("Zone {}: every vertex needs numeric lat and lon.", i + 1)); };
                    if !valid_latlon(&ll) { return err(format!("Zone {}: a vertex is out of range.", i + 1)); }
                    vs.push(json!({ "lat": ll.lat, "lon": ll.lon }));
                }
                out_zones.push(json!({ "kind": kind, "shape": "polygon", "vertices": vs }));
            }
            "circle" => {
                let Some(center) = z.get("center").and_then(parse_latlon) else {
                    return err(format!("Zone {}: a circle needs a 'center' lat/lon.", i + 1));
                };
                if !valid_latlon(&center) { return err(format!("Zone {}: the circle center is out of range.", i + 1)); }
                let Some(radius) = z.get("radius_m").and_then(|v| v.as_f64()).filter(|r| *r > 0.0) else {
                    return err(format!("Zone {}: a circle needs a positive radius_m.", i + 1));
                };
                out_zones.push(json!({ "kind": kind, "shape": "circle", "center": { "lat": center.lat, "lon": center.lon }, "radiusM": radius }));
            }
            _ => return err(format!("Zone {}: shape must be 'polygon' or 'circle'.", i + 1)),
        }
    }
    let return_point = match args.get("return_point") {
        Some(v) if !v.is_null() => {
            let Some(ll) = parse_latlon(v) else { return err("return_point needs numeric lat and lon."); };
            if !valid_latlon(&ll) { return err("return_point is out of range."); }
            Some(ll)
        }
        _ => None,
    };
    let draft_id = shared.next_id();
    fx.emit("bridge-draft-fence", json!({
        "draftId": draft_id,
        "zones": out_zones,
        "returnPoint": return_point.map(|p| json!({ "lat": p.lat, "lon": p.lon })),
    }));
    let (acked, snap) = shared.wait_for_draft_ack(draft_id, DRAFT_ACK_TIMEOUT);
    if !acked {
        return err("The fence draft was sent to Tailwind's window but the UI did not confirm it within 3 s — it was not applied.");
    }
    let count = snap.map(|s| s.fence_zones.len()).unwrap_or(0);
    ok(json!({
        "applied": true, "editor": "geofence", "zoneCount": count, "note": DRAFT_NOTE,
    }))
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_bridge::state::{EditorSnapshot, LinkSync, ParamsSnapshot, SyncParam};
    use crate::mission::types::Mission;
    use crate::telemetry_api::state::{Gps, Status};
    use std::sync::Mutex;

    /// A recording BridgeEffects: no Tauri, no FC. When `ack_drafts` is set, an emitted
    /// frontend draft is applied to the shared snapshot the way the real frontend does
    /// (store the waypoints + advance last_applied_draft), which is the draft ack.
    struct MockFx {
        protocol: Option<&'static str>,
        inav: Mutex<Vec<Waypoint>>,
        shared: Arc<BridgeShared>,
        ack_drafts: bool,
    }

    impl MockFx {
        fn new(protocol: Option<&'static str>, shared: Arc<BridgeShared>, ack_drafts: bool) -> Arc<Self> {
            Arc::new(Self { protocol, inav: Mutex::new(Vec::new()), shared, ack_drafts })
        }
        fn sync_snapshot(&self, draft_id: u64, ardu: Vec<ArduWaypoint>) {
            let mut guard = self.shared.editor.lock().unwrap();
            let mut snap = guard.clone().unwrap_or(EditorSnapshot {
                active_editor: "ardupilot".into(),
                ardu_waypoints: vec![],
                fence_zones: vec![],
                fence_return_point: None,
                fence_present: false,
                params: None,
                flightlog_db_path: String::new(),
                link: None,
                settings_summary: json!({}),
                last_applied_draft: 0,
            });
            snap.ardu_waypoints = ardu;
            snap.last_applied_draft = draft_id;
            *guard = Some(snap);
            drop(guard);
            self.shared.editor_cv.notify_all();
        }
    }

    impl BridgeEffects for MockFx {
        fn link_protocol(&self) -> Option<&'static str> {
            self.protocol
        }
        fn fc_mission(&self) -> Result<FcMission, String> {
            match self.protocol {
                None => Err("Not connected".into()),
                Some("mavlink") => Ok(FcMission::Mavlink(vec![ArduWaypoint {
                    command: 16, frame: 3, param1: 0.0, param2: 0.0, param3: 0.0, param4: 0.0,
                    lat: 480_000_000, lon: 110_000_000, alt: 100.0, autocontinue: true,
                }])),
                _ => Ok(FcMission::Msp(vec![])),
            }
        }
        fn editor_inav(&self) -> Mission {
            let mut m = Mission::new();
            m.waypoints = self.inav.lock().unwrap().clone();
            m
        }
        fn set_editor_inav(&self, waypoints: Vec<Waypoint>) {
            *self.inav.lock().unwrap() = waypoints;
        }
        fn emit(&self, event: &str, payload: Value) {
            if !self.ack_drafts {
                return;
            }
            if event == "bridge-draft-mission" {
                let id = payload["draftId"].as_u64().unwrap_or(0);
                let wps: Vec<ArduWaypoint> = serde_json::from_value(payload["waypoints"].clone()).unwrap_or_default();
                self.sync_snapshot(id, wps);
            }
        }
        fn app_version(&self) -> String {
            "1.1.0-test".into()
        }
    }

    fn dynfx(fx: &Arc<MockFx>) -> Arc<dyn BridgeEffects> {
        fx.clone()
    }

    fn parse(out: &ToolOutcome) -> Value {
        serde_json::from_str(&out.text).expect("tool output is JSON")
    }

    #[test]
    fn telemetry_without_fc_is_honest_no_data() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(None, shared.clone(), true);
        let out = call_tool("get_telemetry", &json!({}), &shared, &dynfx(&fx));
        assert!(!out.is_error);
        let v = parse(&out);
        assert_eq!(v["available"], false);
        assert!(v.get("position").is_none(), "no fabricated position");
        assert!(v.get("battery").is_none(), "no fabricated battery");
    }

    #[test]
    fn telemetry_with_fc_reports_real_groups_only() {
        let shared = Arc::new(BridgeShared::new());
        {
            let mut st = shared.telemetry.lock().unwrap();
            st.gps = Some(Gps { fix_type: 3, num_sat: 14, lat: 48.1, lon: 11.5, alt_msl: 550.0, ground_speed: 12.0, course: 90.0 });
            st.status = Some(Status { arming_flags: 1 << 2, flight_mode_flags: 0, cpu_load: 10, sensor_status: 0, msp_rc_override: false });
            st.last_update_ms = Some(now_ms());
        }
        let fx = MockFx::new(Some("mavlink"), shared.clone(), true);
        let out = call_tool("get_telemetry", &json!({}), &shared, &dynfx(&fx));
        let v = parse(&out);
        assert_eq!(v["available"], true);
        assert_eq!(v["position"]["latDeg"], 48.1);
        assert_eq!(v["armed"], true);
        assert!(v["notReportedByFc"].as_array().unwrap().iter().any(|g| g == "battery"));
    }

    #[test]
    fn dangerous_tool_names_are_refused_with_the_boundary() {
        for name in ["arm", "disarm_vehicle", "takeoff", "mission_upload", "set_parameter", "set_mode", "rtl"] {
            let r = refusal_for(name).unwrap_or_else(|| panic!("{name} must be refused"));
            assert!(r.contains("Refused"), "{r}");
            assert!(r.contains("read + draft only"), "{r}");
        }
        for name in tool_names() {
            assert!(refusal_for(name).is_none(), "own tool {name} must not be refused");
        }
    }

    #[test]
    fn tool_list_registers_exactly_the_safe_surface() {
        let defs = tool_defs();
        let names: Vec<&str> = defs.as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), tool_names().len());
        for n in tool_names() {
            assert!(names.contains(&n), "{n} in defs");
        }
    }

    #[test]
    fn fc_mission_without_fc_is_no_data() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(None, shared.clone(), true);
        let out = call_tool("get_fc_mission", &json!({}), &shared, &dynfx(&fx));
        assert_eq!(parse(&out)["available"], false);
    }

    #[test]
    fn draft_mission_inav_writes_the_editor_store() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(Some("msp"), shared.clone(), true);
        let out = call_tool("draft_mission", &json!({
            "waypoints": [
                { "lat": 48.0, "lon": 11.0, "alt_m": 40.0 },
                { "lat": 48.001, "lon": 11.001, "alt_m": 60.0, "alt_reference": "amsl" }
            ]
        }), &shared, &dynfx(&fx));
        assert!(!out.is_error, "{}", out.text);
        let v = parse(&out);
        assert_eq!(v["waypointCount"], 2);
        let stored = fx.inav.lock().unwrap();
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0].lat, 480_000_000);
        assert_eq!(stored[0].altitude, 4000);
        assert_eq!(stored[0].flag, WP_FLAG_NORMAL);
        assert_eq!(stored[1].flag, WP_FLAG_LAST);
        assert_eq!(stored[1].alt_mode, ALT_MODE_AMSL);
        assert!(stored[1].p3 & P3_ALT_TYPE as i16 != 0, "AMSL sets the p3 alt-type bit");
        assert_eq!(stored[0].p3 & P3_ALT_TYPE as i16, 0, "REL clears it");
    }

    #[test]
    fn draft_mission_ardu_waits_for_the_ui_ack() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(Some("mavlink"), shared.clone(), true);
        let out = call_tool("draft_mission", &json!({
            "waypoints": [{ "lat": 48.0, "lon": 11.0, "alt_m": 40.0, "speed_mps": 8.0 }]
        }), &shared, &dynfx(&fx));
        assert!(!out.is_error, "{}", out.text);
        let v = parse(&out);
        // The DO_CHANGE_SPEED head item + the waypoint.
        assert_eq!(v["waypointCount"], 2);
        let snap = shared.editor.lock().unwrap().clone().unwrap();
        assert_eq!(snap.ardu_waypoints[0].command, 178);
        assert_eq!(snap.ardu_waypoints[1].command, 16);
        assert_eq!(snap.ardu_waypoints[1].frame, 3, "relative altitude frame");
    }

    #[test]
    fn draft_mission_ardu_without_ack_is_an_error_not_a_claim() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(Some("mavlink"), shared.clone(), false);
        let out = call_tool("draft_mission", &json!({
            "waypoints": [{ "lat": 48.0, "lon": 11.0 }]
        }), &shared, &dynfx(&fx));
        assert!(out.is_error);
        assert!(out.text.contains("did not confirm"), "{}", out.text);
    }

    #[test]
    fn draft_validation_rejects_bad_input() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(Some("msp"), shared.clone(), true);
        let fx_dyn = dynfx(&fx);
        let out = call_tool("draft_mission", &json!({ "waypoints": [] }), &shared, &fx_dyn);
        assert!(out.is_error);
        let out = call_tool("draft_mission", &json!({ "waypoints": [{ "lat": 480.0, "lon": 11.0 }] }), &shared, &fx_dyn);
        assert!(out.is_error);
        let out = call_tool("draft_survey", &json!({ "shape": "polygon", "points": [{ "lat": 1.0, "lon": 1.0 }] }), &shared, &fx_dyn);
        assert!(out.is_error);
        let out = call_tool("draft_fence", &json!({ "zones": [{ "kind": "inclusion", "shape": "circle", "radius_m": 10.0 }] }), &shared, &fx_dyn);
        assert!(out.is_error, "circle without center must fail");
    }

    #[test]
    fn parameters_need_a_download_first() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(Some("mavlink"), shared.clone(), true);
        let fx_dyn = dynfx(&fx);
        // No snapshot at all.
        let out = call_tool("get_parameters", &json!({}), &shared, &fx_dyn);
        assert_eq!(parse(&out)["available"], false);
        // Snapshot without a parameter download.
        {
            let mut guard = shared.editor.lock().unwrap();
            *guard = Some(EditorSnapshot {
                active_editor: "ardupilot".into(),
                ardu_waypoints: vec![],
                fence_zones: vec![],
                fence_return_point: None,
                fence_present: false,
                params: None,
                flightlog_db_path: String::new(),
                link: Some(LinkSync { status: "connected".into(), fc_variant: Some("ArduPlane".into()), fc_version: None, port: None }),
                settings_summary: json!({}),
                last_applied_draft: 0,
            });
        }
        let out = call_tool("get_parameters", &json!({}), &shared, &fx_dyn);
        let v = parse(&out);
        assert_eq!(v["available"], false);
        assert!(v["message"].as_str().unwrap().contains("Parameters panel"));
        // With a download: filter + readable values come through.
        {
            let mut guard = shared.editor.lock().unwrap();
            guard.as_mut().unwrap().params = Some(ParamsSnapshot {
                complete: true,
                params: vec![
                    SyncParam { name: "WPNAV_SPEED".into(), value: 1200.0, param_type: 9, readable: None },
                    SyncParam { name: "BATT_MONITOR".into(), value: 4.0, param_type: 9, readable: Some("4 (voltage and current)".into()) },
                ],
            });
        }
        let out = call_tool("get_parameters", &json!({ "filter": "batt" }), &shared, &fx_dyn);
        let v = parse(&out);
        assert_eq!(v["available"], true);
        assert_eq!(v["matching"], 1);
        assert_eq!(v["parameters"][0]["name"], "BATT_MONITOR");
    }

    #[test]
    fn link_state_reports_disconnected_honestly() {
        let shared = Arc::new(BridgeShared::new());
        let fx = MockFx::new(None, shared.clone(), true);
        let out = call_tool("get_link_state", &json!({}), &shared, &dynfx(&fx));
        let v = parse(&out);
        assert_eq!(v["connected"], false);
        assert!(v["protocol"].is_null());
    }
}
