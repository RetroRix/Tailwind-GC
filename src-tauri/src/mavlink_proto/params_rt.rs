// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marc Hoffmann (b14ckyy)

// Runtime MAVLink parameter reads (geofence params: ArduPilot FENCE_* / PX4 GF_*). Mirrors the mission
// microprotocol's request/receiver pattern via `RegisterParamReceiver`. Writes reuse
// `control::set_param` (fire-and-forget PARAM_SET). See docs/active/GEOFENCE.md.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ::mavlink::ardupilotmega::{
    MavMessage, MavParamType, PARAM_REQUEST_LIST_DATA, PARAM_REQUEST_READ_DATA, PARAM_SET_DATA,
};

use super::handler::MavlinkCommand;

const PARAM_TIMEOUT: Duration = Duration::from_secs(3);

fn pack_param_id(name: &str) -> [u8; 16] {
    let mut id = [0u8; 16];
    let b = name.as_bytes();
    let n = b.len().min(16);
    id[..n].copy_from_slice(&b[..n]);
    id
}

fn send(cmd_tx: &mpsc::Sender<MavlinkCommand>, msg: MavMessage) -> Result<(), String> {
    let (reply_tx, reply_rx) = mpsc::channel();
    cmd_tx.send(MavlinkCommand::SendMessage { msg, reply: reply_tx })
        .map_err(|_| "MAVLink handler stopped".to_string())?;
    reply_rx.recv_timeout(Duration::from_secs(5))
        .map_err(|_| "MAVLink send timed out".to_string())?
}

/// Read the given parameters by name; returns the ones the FC actually reports (missing names are
/// simply absent — e.g. FENCE_* on PX4 or GF_* on ArduPilot). Best-effort, used to populate the
/// geofence panel's core-param controls.
pub fn read_params(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    names: &[&str],
) -> HashMap<String, f32> {
    let (tx, rx) = mpsc::channel();
    if cmd_tx.send(MavlinkCommand::RegisterParamReceiver(tx)).is_err() {
        return HashMap::new();
    }
    std::thread::sleep(Duration::from_millis(10)); // let the handler pick up the registration

    let mut out: HashMap<String, f32> = HashMap::new();
    for &name in names {
        if send(cmd_tx, MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
            param_index: -1,
            target_system: fc_sysid,
            target_component: 1, // MAV_COMP_ID_AUTOPILOT1
            param_id: pack_param_id(name).into(),
        })).is_err() {
            continue;
        }
        let deadline = Instant::now() + PARAM_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() { break; }
            match rx.recv_timeout(remaining) {
                Ok(MavMessage::PARAM_VALUE(pv)) => {
                    let end = pv.param_id.iter().position(|&c| c == 0).unwrap_or(pv.param_id.len());
                    let pname: String = pv.param_id[..end].iter().map(|&c| c as char).collect();
                    out.insert(pname.clone(), pv.param_value);
                    if pname == name { break; } // got the one we asked for
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    }
    let _ = cmd_tx.send(MavlinkCommand::UnregisterParamReceiver);
    out
}

/// One FC parameter as downloaded (QGroundControl `.params` interop + the Parameters panel).
#[derive(Clone, serde::Serialize)]
pub struct ParamEntry {
    pub name: String,
    pub value: f32,
    /// MAVLink `MAV_PARAM_TYPE` (1 = int8 … 9 = real32, 10 = real64).
    pub param_type: u8,
}

/// Result of a full parameter download: what arrived, and whether it is the whole set.
#[derive(serde::Serialize)]
pub struct ParamDownload {
    pub params: Vec<ParamEntry>,
    pub expected: u16,
    pub complete: bool,
}

/// Download the FC's full parameter list (PARAM_REQUEST_LIST). Streams until every index has
/// been seen; when the stream stalls with gaps, the missing indices are re-requested individually
/// (up to three rounds). A partial result is returned rather than an error when the deadline
/// passes — the panel shows the count either way. Errors only when nothing arrives at all.
pub fn download_all_params(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
) -> Result<ParamDownload, String> {
    let (tx, rx) = mpsc::channel();
    if cmd_tx.send(MavlinkCommand::RegisterParamReceiver(tx)).is_err() {
        return Err("MAVLink handler stopped".to_string());
    }
    std::thread::sleep(Duration::from_millis(10)); // let the handler pick up the registration
    let result = collect_params(cmd_tx, fc_sysid, &rx);
    let _ = cmd_tx.send(MavlinkCommand::UnregisterParamReceiver);
    result
}

fn collect_params(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    rx: &mpsc::Receiver<MavMessage>,
) -> Result<ParamDownload, String> {
    send(cmd_tx, MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
        target_system: fc_sysid,
        target_component: 1, // MAV_COMP_ID_AUTOPILOT1
    }))?;

    let deadline = Instant::now() + Duration::from_secs(90);
    let mut by_index: std::collections::BTreeMap<u16, ParamEntry> = std::collections::BTreeMap::new();
    let mut expected: u16 = 0;
    let mut last_msg = Instant::now();
    let mut rerequest_rounds = 0;

    loop {
        if expected > 0 && by_index.len() >= expected as usize {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        // Stream stalled with gaps → re-request the missing indices (bounded rounds).
        if expected > 0 && last_msg.elapsed() > Duration::from_secs(4) && by_index.len() < expected as usize {
            if rerequest_rounds >= 3 {
                break;
            }
            rerequest_rounds += 1;
            let mut sent = 0;
            for idx in 0..expected {
                if sent >= 50 {
                    break;
                }
                if !by_index.contains_key(&idx) {
                    sent += 1;
                    let _ = send(cmd_tx, MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
                        param_index: idx as i16,
                        target_system: fc_sysid,
                        target_component: 1,
                        param_id: pack_param_id("").into(),
                    }));
                }
            }
            last_msg = Instant::now();
            continue;
        }
        // Nothing at all after 10 s: the FC is not answering (not MAVLink / no params).
        if expected == 0 && last_msg.elapsed() > Duration::from_secs(10) {
            return Err("no parameters received — the flight controller did not answer the parameter request".to_string());
        }
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(MavMessage::PARAM_VALUE(pv)) => {
                last_msg = Instant::now();
                expected = pv.param_count;
                let end = pv.param_id.iter().position(|&c| c == 0).unwrap_or(pv.param_id.len());
                let name: String = pv.param_id[..end].iter().map(|&c| c as char).collect();
                by_index.insert(pv.param_index, ParamEntry {
                    name,
                    value: pv.param_value,
                    param_type: pv.param_type as u8,
                });
            }
            Ok(_) => continue,
            Err(_) => continue,
        }
    }

    if by_index.is_empty() {
        return Err("no parameters received — the flight controller did not answer the parameter request".to_string());
    }
    let complete = expected > 0 && by_index.len() >= expected as usize;
    Ok(ParamDownload {
        params: by_index.into_values().collect(),
        expected,
        complete,
    })
}

// ── Verified writes (Setup pages, .23) ───────────────────────────────────────────────────────
//
// The Setup pages write RC_*/SERVO_* parameters through here — never through the fire-and-forget
// `control::set_param`. Every PARAM_SET is confirmed by the FC's PARAM_VALUE echo: a write only
// counts as done when the FC reports the value we asked for. A mismatch (the FC clamped or
// rejected the value) and a missing echo are both reported per parameter, never papered over.

/// One parameter write requested by the Setup pages.
#[derive(Clone, serde::Deserialize)]
pub struct ParamWrite {
    pub name: String,
    pub value: f32,
}

/// The verified outcome of one [`ParamWrite`].
#[derive(Clone, serde::Serialize)]
pub struct ParamWriteOutcome {
    pub name: String,
    pub ok: bool,
    /// The value the FC actually holds afterwards (from its echo / a re-read), when known.
    pub actual: Option<f32>,
    /// Why the write is not confirmed, when it isn't.
    pub error: Option<String>,
}

/// Whether the FC's reported value confirms a write of `expected`. ArduPilot echoes integer
/// parameters exactly; the small tolerance covers REAL32 parameters that round-trip through a
/// float conversion on the FC side.
pub fn param_values_match(expected: f32, actual: f32) -> bool {
    if expected == actual {
        return true;
    }
    if !expected.is_finite() || !actual.is_finite() {
        return false;
    }
    let tol = 0.01f32.max(expected.abs() * 0.0001);
    (expected - actual).abs() <= tol
}

/// Judge one write from the FC's echo (`None` = no PARAM_VALUE for the name arrived in time).
fn judge_write(expected: f32, echo: Option<f32>) -> ParamWriteOutcome {
    match echo {
        Some(actual) if param_values_match(expected, actual) => ParamWriteOutcome {
            name: String::new(),
            ok: true,
            actual: Some(actual),
            error: None,
        },
        Some(actual) => ParamWriteOutcome {
            name: String::new(),
            ok: false,
            actual: Some(actual),
            error: Some(format!(
                "the flight controller holds {actual} instead of {expected} (value rejected or clamped)"
            )),
        },
        None => ParamWriteOutcome {
            name: String::new(),
            ok: false,
            actual: None,
            error: Some("no confirmation from the flight controller".to_string()),
        },
    }
}

/// Extract the value for `name` from a PARAM_VALUE message, if this message is that parameter.
fn echo_value(msg: &MavMessage, name: &str) -> Option<f32> {
    if let MavMessage::PARAM_VALUE(pv) = msg {
        let end = pv.param_id.iter().position(|&c| c == 0).unwrap_or(pv.param_id.len());
        let pname: String = pv.param_id[..end].iter().map(|&c| c as char).collect();
        if pname == name {
            return Some(pv.param_value);
        }
    }
    None
}

/// Wait for the PARAM_VALUE echo of `name` until `deadline`; other parameters' echoes are
/// ignored (they can only be answers to someone else's traffic).
fn wait_echo(rx: &mpsc::Receiver<MavMessage>, name: &str, deadline: Instant) -> Option<f32> {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match rx.recv_timeout(remaining) {
            Ok(msg) => {
                if let Some(v) = echo_value(&msg, name) {
                    return Some(v);
                }
            }
            Err(_) => return None,
        }
    }
}

/// Write parameters one by one, verifying each against the FC's PARAM_VALUE echo. A failed
/// PARAM_SET is retried once; a value mismatch is settled with one authoritative re-read
/// (PARAM_REQUEST_READ) before it is reported. Returns one outcome per requested write, in
/// request order. Blocking — call from a Tauri `async` command.
pub fn write_params_verified(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    writes: &[ParamWrite],
) -> Vec<ParamWriteOutcome> {
    let (tx, rx) = mpsc::channel();
    if cmd_tx.send(MavlinkCommand::RegisterParamReceiver(tx)).is_err() {
        return writes
            .iter()
            .map(|w| ParamWriteOutcome {
                name: w.name.clone(),
                ok: false,
                actual: None,
                error: Some("MAVLink handler stopped".to_string()),
            })
            .collect();
    }
    std::thread::sleep(Duration::from_millis(10)); // let the handler pick up the registration

    let mut outcomes = Vec::with_capacity(writes.len());
    for w in writes {
        // Drop stale echoes so a late PARAM_VALUE from earlier traffic can't be mistaken for
        // this write's confirmation.
        while rx.try_recv().is_ok() {}

        let mut outcome: Option<ParamWriteOutcome> = None;
        for _attempt in 0..2 {
            let sent = send(
                cmd_tx,
                MavMessage::PARAM_SET(PARAM_SET_DATA {
                    target_system: fc_sysid,
                    target_component: 1, // MAV_COMP_ID_AUTOPILOT1
                    param_id: pack_param_id(&w.name).into(),
                    param_value: w.value,
                    param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
                }),
            );
            if let Err(e) = sent {
                outcome = Some(ParamWriteOutcome {
                    name: w.name.clone(),
                    ok: false,
                    actual: None,
                    error: Some(e),
                });
                break;
            }
            let echo = wait_echo(&rx, &w.name, Instant::now() + Duration::from_secs(2));
            match judge_write(w.value, echo) {
                o if o.ok => {
                    outcome = Some(o);
                    break;
                }
                o if o.actual.is_some() => {
                    // The FC answered with a different value. Settle it with a re-read: the
                    // echo could have raced a value the FC held before our set landed.
                    let _ = send(
                        cmd_tx,
                        MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
                            param_index: -1,
                            target_system: fc_sysid,
                            target_component: 1,
                            param_id: pack_param_id(&w.name).into(),
                        }),
                    );
                    let reread = wait_echo(&rx, &w.name, Instant::now() + Duration::from_secs(2));
                    outcome = Some(judge_write(w.value, reread.or(o.actual)));
                    break;
                }
                o => outcome = Some(o), // no echo yet — retry the set once
            }
        }
        let mut o = outcome.unwrap_or_else(|| judge_write(w.value, None));
        o.name = w.name.clone();
        outcomes.push(o);
    }

    let _ = cmd_tx.send(MavlinkCommand::UnregisterParamReceiver);
    outcomes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_values_match() {
        assert!(param_values_match(1500.0, 1500.0));
        assert!(param_values_match(0.0, 0.0));
        assert!(param_values_match(-1.0, -1.0));
    }

    #[test]
    fn near_values_match_within_tolerance() {
        assert!(param_values_match(2000.0, 2000.1));
        assert!(param_values_match(0.5, 0.505));
    }

    #[test]
    fn different_values_do_not_match() {
        assert!(!param_values_match(1500.0, 1501.0));
        assert!(!param_values_match(70.0, 33.0));
        assert!(!param_values_match(1.0, 0.0));
    }

    #[test]
    fn non_finite_never_matches() {
        assert!(!param_values_match(f32::NAN, f32::NAN));
        assert!(!param_values_match(1.0, f32::INFINITY));
        assert!(!param_values_match(f32::NEG_INFINITY, 1.0));
    }

    #[test]
    fn judge_confirms_matching_echo() {
        let o = judge_write(1100.0, Some(1100.0));
        assert!(o.ok);
        assert_eq!(o.actual, Some(1100.0));
        assert!(o.error.is_none());
    }

    #[test]
    fn judge_reports_mismatch_with_actual_value() {
        let o = judge_write(2500.0, Some(2200.0));
        assert!(!o.ok);
        assert_eq!(o.actual, Some(2200.0));
        assert!(o.error.unwrap().contains("2200"));
    }

    #[test]
    fn judge_reports_missing_echo() {
        let o = judge_write(1100.0, None);
        assert!(!o.ok);
        assert_eq!(o.actual, None);
        assert!(o.error.is_some());
    }

    #[test]
    fn echo_value_matches_by_name_only() {
        let mut id = [0u8; 16];
        id[..7].copy_from_slice(b"RC1_MIN");
        let msg = MavMessage::PARAM_VALUE(::mavlink::ardupilotmega::PARAM_VALUE_DATA {
            param_id: id.into(),
            param_value: 1100.0,
            param_type: MavParamType::MAV_PARAM_TYPE_INT16,
            param_count: 900,
            param_index: 42,
        });
        assert_eq!(echo_value(&msg, "RC1_MIN"), Some(1100.0));
        assert_eq!(echo_value(&msg, "RC2_MIN"), None);
    }
}
