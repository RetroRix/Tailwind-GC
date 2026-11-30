// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

//! The MCP protocol layer of the AI Agent Bridge — JSON-RPC 2.0 over streamable HTTP.
//!
//! Deliberately transport-thin: `handle_rpc` takes a request body and returns the response
//! body (or `None` for notifications), so the whole protocol surface is unit-testable without
//! a socket. The server runs stateless per request except for the client registry: an
//! `initialize` records the client (name/version) behind the in-app indicator and returns a
//! session id the client may send back; requests are accepted with or without it.

use std::sync::Arc;

use serde_json::{json, Value};

use super::effects::BridgeEffects;
use super::state::{now_ms, BridgeShared, ClientInfo};
use super::tools;

/// Protocol versions this bridge speaks; an unknown client version gets the newest known
/// one it can fall back to (2025-03-26 — the streamable-HTTP revision).
const KNOWN_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const FALLBACK_PROTOCOL: &str = "2025-03-26";

const SERVER_INSTRUCTIONS: &str = "Tailwind Ground Control's AI Agent Bridge. Read tools report what Tailwind knows \
    (link state, live telemetry, the FC's stored mission, the editor's mission draft, geofences, flight log, \
    downloaded parameters). Draft tools place mission / survey / geofence drafts into Tailwind's editors ONLY — \
    nothing is ever sent to the flight controller by this bridge. The user reviews every draft on the map and \
    uploads it manually. There are no tools to arm, change modes, upload missions or write parameters, and \
    asking for them will be refused. When a read returns available:false there is no data — say so instead of guessing.";

pub struct RpcOutcome {
    /// Response body to send, or `None` (notification-only input → HTTP 202, no body).
    pub body: Option<String>,
    /// A session id created by an `initialize` in this request (→ `Mcp-Session-Id` header).
    pub session: Option<String>,
}

pub fn handle_rpc(body: &str, shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>, session_hdr: Option<&str>) -> RpcOutcome {
    if let Some(sid) = session_hdr {
        touch_client(shared, sid);
    }
    let parsed: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(e) => {
            return RpcOutcome { body: Some(error_body(Value::Null, -32700, &format!("Parse error: {e}"))), session: None };
        }
    };
    if let Some(batch) = parsed.as_array() {
        let mut responses = Vec::new();
        let mut session = None;
        for req in batch {
            let (resp, sess) = handle_one(req, shared, fx);
            if let Some(r) = resp {
                responses.push(r);
            }
            if sess.is_some() {
                session = sess;
            }
        }
        return RpcOutcome {
            body: if responses.is_empty() { None } else { Some(Value::Array(responses).to_string()) },
            session,
        };
    }
    let (resp, session) = handle_one(&parsed, shared, fx);
    RpcOutcome { body: resp.map(|v| v.to_string()), session }
}

fn error_body(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn result_body(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_value(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// One request object → (response, new session). Notifications return (None, None).
fn handle_one(req: &Value, shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> (Option<Value>, Option<String>) {
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let id = req.get("id").cloned();
    if id.is_none() {
        // A notification (initialized / cancelled / anything else): MCP defines no reply.
        return (None, None);
    }
    let id = id.unwrap();
    match method {
        "initialize" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let requested = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("");
            let protocol = if KNOWN_PROTOCOLS.contains(&requested) { requested } else { FALLBACK_PROTOCOL };
            let client = params.get("clientInfo").cloned().unwrap_or(Value::Null);
            let name = client.get("name").and_then(|v| v.as_str()).unwrap_or("unknown agent").to_string();
            let version = client.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let session = format!("tw-{:x}-{}", shared.next_id(), now_ms());
            let now = now_ms();
            shared.clients.lock().unwrap().insert(session.clone(), ClientInfo {
                name: name.clone(),
                version: version.clone(),
                session: session.clone(),
                connected_at_ms: now,
                last_seen_ms: now,
            });
            log::info!("[agent-bridge] MCP client connected: {name} {version}");
            (Some(result_body(id, json!({
                "protocolVersion": protocol,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "tailwind-agent-bridge", "version": fx.app_version() },
                "instructions": SERVER_INSTRUCTIONS,
            }))), Some(session))
        }
        "ping" => (Some(result_body(id, json!({}))), None),
        "tools/list" => (Some(result_body(id, json!({ "tools": tools::tool_defs() }))), None),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            if let Some(refusal) = tools::refusal_for(name) {
                return (Some(result_body(id, json!({
                    "content": [{ "type": "text", "text": refusal }],
                    "isError": true,
                }))), None);
            }
            if !tools::tool_names().contains(&name) {
                return (Some(error_value(id, -32602, &format!("Unknown tool: {name}. Call tools/list for the available tools."))), None);
            }
            let out = tools::call_tool(name, &args, shared, fx);
            (Some(result_body(id, json!({
                "content": [{ "type": "text", "text": out.text }],
                "isError": out.is_error,
            }))), None)
        }
        _ => (Some(error_value(id, -32601, &format!("Method not found: {method}"))), None),
    }
}

fn touch_client(shared: &BridgeShared, session: &str) {
    if let Some(c) = shared.clients.lock().unwrap().get_mut(session) {
        c.last_seen_ms = now_ms();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission::types::{Mission, Waypoint};

    struct Fx;
    impl BridgeEffects for Fx {
        fn link_protocol(&self) -> Option<&'static str> { None }
        fn fc_mission(&self) -> Result<crate::agent_bridge::effects::FcMission, String> { Err("Not connected".into()) }
        fn editor_inav(&self) -> Mission { Mission::new() }
        fn set_editor_inav(&self, _w: Vec<Waypoint>) {}
        fn emit(&self, _e: &str, _p: Value) {}
        fn app_version(&self) -> String { "1.1.0-test".into() }
    }

    fn fx() -> Arc<dyn BridgeEffects> {
        Arc::new(Fx)
    }

    #[test]
    fn initialize_negotiates_and_registers_the_client() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"TestAgent","version":"0.1"}}}"#,
            &shared, &fx(), None,
        );
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        assert_eq!(body["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(body["result"]["serverInfo"]["name"], "tailwind-agent-bridge");
        assert!(out.session.is_some());
        let clients = shared.active_clients(now_ms());
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].name, "TestAgent");
    }

    #[test]
    fn unknown_protocol_version_falls_back() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2099-01-01","clientInfo":{"name":"X","version":"1"}}}"#,
            &shared, &fx(), None,
        );
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        assert_eq!(body["result"]["protocolVersion"], FALLBACK_PROTOCOL);
    }

    #[test]
    fn notifications_get_no_reply() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &shared, &fx(), None,
        );
        assert!(out.body.is_none());
    }

    #[test]
    fn tools_list_and_call_round_trip() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, &shared, &fx(), None);
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        assert_eq!(body["result"]["tools"].as_array().unwrap().len(), 12);

        let out = handle_rpc(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_telemetry","arguments":{}}}"#,
            &shared, &fx(), None,
        );
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        let text = body["result"]["content"][0]["text"].as_str().unwrap();
        let inner: Value = serde_json::from_str(text).unwrap();
        assert_eq!(inner["available"], false, "no FC → honest no-data through the wire");
    }

    #[test]
    fn dangerous_call_is_a_refusal_result_not_a_crash() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"arm_vehicle","arguments":{}}}"#,
            &shared, &fx(), None,
        );
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        assert_eq!(body["result"]["isError"], true);
        assert!(body["result"]["content"][0]["text"].as_str().unwrap().contains("Refused"));
    }

    #[test]
    fn garbage_body_is_a_parse_error() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc("not json", &shared, &fx(), None);
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        assert_eq!(body["error"]["code"], -32700);
    }

    #[test]
    fn batch_mixes_requests_and_notifications() {
        let shared = Arc::new(BridgeShared::new());
        let out = handle_rpc(
            r#"[{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":9,"method":"ping"}]"#,
            &shared, &fx(), None,
        );
        let body: Value = serde_json::from_str(out.body.as_ref().unwrap()).unwrap();
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["id"], 9);
    }
}
