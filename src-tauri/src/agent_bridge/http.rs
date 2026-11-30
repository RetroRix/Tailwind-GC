// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

//! Minimal HTTP/1.1 server for the MCP endpoint — hand-rolled on `std::net`, the way
//! `telemetry_api/http.rs` and `video/mjpeg_server.rs` do it, so no HTTP crate enters the
//! tree for one route.
//!
//! Routes:
//!   POST /mcp     — the MCP streamable-HTTP endpoint (Bearer-token authenticated)
//!   GET  /health  — `{ ok, server, clients }`, unauthenticated like the Telemetry API's
//!   GET  /mcp     — 405 (this server is stateless; it offers no server-initiated stream)
//!
//! Loopback only, ever: the listener binds 127.0.0.1 in `mod.rs` and there is no LAN option.
//! One thread per connection, `Connection: close`, bounded header/body sizes and timeouts.
//! The request→response mapping is a pure function (`respond`) so the auth + routing rules
//! are unit-tested without a socket.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::effects::BridgeEffects;
use super::rpc;
use super::state::{now_ms, BridgeShared};

const READ_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

pub struct McpServer {
    addr: String,
    running: Arc<AtomicBool>,
}

impl McpServer {
    /// Bind 127.0.0.1:`port` and serve until dropped.
    pub fn open(port: u16, shared: Arc<BridgeShared>, fx: Arc<dyn BridgeEffects>) -> Result<Self, String> {
        let addr = format!("127.0.0.1:{port}");
        let listener = TcpListener::bind(&addr).map_err(|e| format!("bind {addr}: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| format!("set_nonblocking: {e}"))?;
        let running = Arc::new(AtomicBool::new(true));
        let r = running.clone();
        thread::spawn(move || {
            while r.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let shared = shared.clone();
                        let fx = fx.clone();
                        thread::spawn(move || handle(stream, &shared, &fx));
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(50)),
                    Err(e) => {
                        log::warn!("[agent-bridge] accept error: {e}");
                        thread::sleep(Duration::from_millis(200));
                    }
                }
            }
        });
        Ok(Self { addr, running })
    }

    pub fn addr(&self) -> &str {
        &self.addr
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

// ── Request handling ────────────────────────────────────────────────────────

pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub body: Option<String>,
    pub session: Option<String>,
}

fn json_error(status: u16, code: i64, message: &str) -> Response {
    Response {
        status,
        body: Some(serde_json::json!({
            "jsonrpc": "2.0", "id": null,
            "error": { "code": code, "message": message },
        }).to_string()),
        session: None,
    }
}

/// Route + authenticate + dispatch one parsed request. Pure — unit-tested below.
pub fn respond(req: &Request, shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) -> Response {
    let path = req.path.split('?').next().unwrap_or("");
    match (req.method.as_str(), path) {
        ("GET", "/health") => Response {
            status: 200,
            body: Some(serde_json::json!({
                "ok": true,
                "server": "tailwind-agent-bridge",
                "clients": shared.active_clients(now_ms()).len(),
            }).to_string()),
            session: None,
        },
        ("POST", "/mcp") => {
            let token = shared.token.lock().unwrap().clone();
            let authorized = req.header("authorization")
                .map(|h| h.strip_prefix("Bearer ").map(|t| t == token).unwrap_or(false))
                .unwrap_or(false);
            if !authorized {
                return json_error(401, -32001, "Unauthorized: the MCP endpoint needs the bridge token (Authorization: Bearer <token> — shown in Tailwind under Settings → AI Agent Bridge).");
            }
            let body = match std::str::from_utf8(&req.body) {
                Ok(b) => b,
                Err(_) => return json_error(400, -32700, "Request body is not valid UTF-8."),
            };
            let out = rpc::handle_rpc(body, shared, fx, req.header("mcp-session-id"));
            Response {
                status: if out.body.is_some() { 200 } else { 202 },
                body: out.body,
                session: out.session,
            }
        }
        ("GET", "/mcp") => json_error(405, -32000, "This MCP server is stateless and offers no GET stream. POST JSON-RPC requests to /mcp."),
        _ => json_error(404, -32000, "Not found. The bridge serves POST /mcp and GET /health."),
    }
}

fn handle(mut stream: TcpStream, shared: &Arc<BridgeShared>, fx: &Arc<dyn BridgeEffects>) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = stream.set_nonblocking(false);

    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    // Request line + headers, byte-bounded.
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut header_bytes = 0usize;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                header_bytes += n;
                if header_bytes > MAX_HEADER_BYTES {
                    return;
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    headers.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let probe = Request { method: method.clone(), path: path.clone(), headers: headers.clone(), body: Vec::new() };
    let mut body: Vec<u8> = Vec::new();
    if method == "POST" {
        match probe.header("content-length").and_then(|v| v.parse::<usize>().ok()) {
            Some(len) if len <= MAX_BODY_BYTES => {
                body = vec![0u8; len];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
            }
            Some(_) => {
                write_response(&mut stream, &json_error(413, -32000, "Request body too large."));
                return;
            }
            None => {
                write_response(&mut stream, &json_error(411, -32000, "Content-Length required."));
                return;
            }
        }
    }

    let req = Request { method, path, headers, body };
    let resp = respond(&req, shared, fx);
    write_response(&mut stream, &resp);
}

fn write_response(stream: &mut TcpStream, resp: &Response) {
    let status_text = match resp.status {
        200 => "200 OK",
        202 => "202 Accepted",
        400 => "400 Bad Request",
        401 => "401 Unauthorized",
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        411 => "411 Length Required",
        413 => "413 Payload Too Large",
        _ => "500 Internal Server Error",
    };
    let body = resp.body.as_deref().unwrap_or("");
    let mut head = format!(
        "HTTP/1.1 {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Expose-Headers: Mcp-Session-Id\r\nConnection: close\r\n",
        body.len(),
    );
    if let Some(s) = &resp.session {
        head += &format!("Mcp-Session-Id: {s}\r\n");
    }
    head += "\r\n";
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_bridge::effects::FcMission;
    use crate::mission::types::{Mission, Waypoint};

    struct Fx;
    impl BridgeEffects for Fx {
        fn link_protocol(&self) -> Option<&'static str> { None }
        fn fc_mission(&self) -> Result<FcMission, String> { Err("Not connected".into()) }
        fn editor_inav(&self) -> Mission { Mission::new() }
        fn set_editor_inav(&self, _w: Vec<Waypoint>) {}
        fn emit(&self, _e: &str, _p: serde_json::Value) {}
        fn app_version(&self) -> String { "1.1.0-test".into() }
    }

    fn shared_with_token() -> Arc<BridgeShared> {
        let s = Arc::new(BridgeShared::new());
        *s.token.lock().unwrap() = "test-token".to_string();
        s
    }

    fn req(method: &str, path: &str, auth: Option<&str>, body: &str) -> Request {
        let mut headers = Vec::new();
        if let Some(a) = auth {
            headers.push(("Authorization".to_string(), a.to_string()));
        }
        Request { method: method.into(), path: path.into(), headers, body: body.as_bytes().to_vec() }
    }

    #[test]
    fn mcp_requires_the_bearer_token() {
        let shared = shared_with_token();
        let fx: Arc<dyn BridgeEffects> = Arc::new(Fx);
        // No header.
        let r = respond(&req("POST", "/mcp", None, "{}"), &shared, &fx);
        assert_eq!(r.status, 401);
        // Wrong token.
        let r = respond(&req("POST", "/mcp", Some("Bearer nope"), "{}"), &shared, &fx);
        assert_eq!(r.status, 401);
        // Right token.
        let r = respond(&req("POST", "/mcp", Some("Bearer test-token"), r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#), &shared, &fx);
        assert_eq!(r.status, 200);
    }

    #[test]
    fn health_is_open_and_get_mcp_is_405() {
        let shared = shared_with_token();
        let fx: Arc<dyn BridgeEffects> = Arc::new(Fx);
        let r = respond(&req("GET", "/health", None, ""), &shared, &fx);
        assert_eq!(r.status, 200);
        assert!(r.body.unwrap().contains("\"ok\":true"));
        let r = respond(&req("GET", "/mcp", None, ""), &shared, &fx);
        assert_eq!(r.status, 405);
        let r = respond(&req("GET", "/nope", None, ""), &shared, &fx);
        assert_eq!(r.status, 404);
    }

    #[test]
    fn live_socket_round_trip() {
        // Bind an ephemeral port by probing, then serve the real server on it.
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let shared = shared_with_token();
        let fx: Arc<dyn BridgeEffects> = Arc::new(Fx);
        let server = McpServer::open(port, shared, fx).unwrap();

        let mut sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(), body
        );
        sock.write_all(request.as_bytes()).unwrap();
        let mut raw = String::new();
        sock.read_to_string(&mut raw).unwrap();
        assert!(raw.starts_with("HTTP/1.1 200"), "{raw}");
        assert!(raw.contains("get_telemetry"), "{raw}");
        assert!(raw.contains("draft_mission"), "{raw}");
        drop(server);
    }
}
