// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marc Hoffmann (b14ckyy)

// MAVLink Vehicle-Control Commands
// Fire a COMMAND_LONG / COMMAND_INT to the FC and wait for its COMMAND_ACK.
// Ref: https://mavlink.io/en/services/command.html
//
// Like the mission microprotocol (mission.rs), this works entirely through the MavlinkCommand
// channel — it never holds the AppState mutex during the exchange, so disconnect stays safe.
//
// MAVLink commands are NOT request→response like MSP: we send the command and the FC replies
// asynchronously with COMMAND_ACK (ACCEPTED / DENIED / TEMPORARILY_REJECTED / UNSUPPORTED / …).
// We register a receiver, send, then match the ACK by command id and resolve the blocking call.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ::mavlink::ardupilotmega::{
    MavMessage, MavCmd, MavFrame, MavResult, MavParamType, MavSeverity,
    COMMAND_LONG_DATA, COMMAND_INT_DATA, PARAM_SET_DATA, SET_HOME_POSITION_DATA, STATUSTEXT_DATA,
};

use super::handler::MavlinkCommand;

/// The autopilot is conventionally component 1 (MAV_COMP_ID_AUTOPILOT1). ArduPilot and PX4 both
/// answer commands addressed to it.
const AUTOPILOT_COMPONENT: u8 = 1;

/// How long we wait for the COMMAND_ACK before giving up. Commands are cheap; the FC acks fast.
const ACK_TIMEOUT: Duration = Duration::from_secs(3);

/// Send a `COMMAND_LONG` and wait for its `COMMAND_ACK`. `params` are param1..param7.
pub fn send_command_long(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    command: MavCmd,
    params: [f32; 7],
) -> Result<(), String> {
    let rx = register(cmd_tx)?;
    let msg = MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        target_system: fc_sysid,
        target_component: AUTOPILOT_COMPONENT,
        command,
        confirmation: 0,
        param1: params[0],
        param2: params[1],
        param3: params[2],
        param4: params[3],
        param5: params[4],
        param6: params[5],
        param7: params[6],
    });
    if let Err(e) = send(cmd_tx, msg) {
        unregister(cmd_tx);
        return Err(e);
    }
    let result = wait_for_ack(&rx, command, ACK_TIMEOUT);
    unregister(cmd_tx);
    result
}

/// Send a `COMMAND_INT` and wait for its `COMMAND_ACK`. Used for commands carrying a global
/// position (lat/lon as int32 × 1e7) — `DO_REPOSITION` — where COMMAND_LONG's f32 params would
/// lose coordinate precision. `params` are param1..param4; `x`/`y` are lat/lon × 1e7; `z` is alt (m).
#[allow(clippy::too_many_arguments)] // maps directly to COMMAND_INT's fixed field set
pub fn send_command_int(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    frame: MavFrame,
    command: MavCmd,
    params: [f32; 4],
    x: i32,
    y: i32,
    z: f32,
) -> Result<(), String> {
    let rx = register(cmd_tx)?;
    let msg = MavMessage::COMMAND_INT(COMMAND_INT_DATA {
        target_system: fc_sysid,
        target_component: AUTOPILOT_COMPONENT,
        frame,
        command,
        current: 0,
        autocontinue: 0,
        param1: params[0],
        param2: params[1],
        param3: params[2],
        param4: params[3],
        x,
        y,
        z,
    });
    if let Err(e) = send(cmd_tx, msg) {
        unregister(cmd_tx);
        return Err(e);
    }
    let result = wait_for_ack(&rx, command, ACK_TIMEOUT);
    unregister(cmd_tx);
    result
}

/// Ask the FC to stream one message at a fixed interval (MAV_CMD_SET_MESSAGE_INTERVAL, 511),
/// fire-and-forget — used by the Setup pages (.23) to raise RC_CHANNELS / SERVO_OUTPUT_RAW to a
/// live-setup rate while the pages are open. `interval_us` is the period in microseconds;
/// -1 disables the message on this channel, 0 restores the FC's default rate. SET_MESSAGE_INTERVAL
/// is sticky FC-side until reboot; the caller restores the app's standard rates when done.
pub fn set_message_interval(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    message_id: f32,
    interval_us: f32,
) -> Result<(), String> {
    send(
        cmd_tx,
        MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
            target_system: fc_sysid,
            target_component: AUTOPILOT_COMPONENT,
            command: MavCmd::MAV_CMD_SET_MESSAGE_INTERVAL,
            confirmation: 0,
            param1: message_id,
            param2: interval_us,
            param3: 0.0,
            param4: 0.0,
            param5: 0.0,
            param6: 0.0,
            param7: 0.0,
        }),
    )
}

/// Set a single FC parameter (fire-and-forget `PARAM_SET`). Used for tunables that have no dedicated
/// command — e.g. the fixed-wing loiter radius (`WP_LOITER_RAD`). ArduPilot ignores `param_type` for
/// its REAL32 params; we don't wait for the PARAM_VALUE echo (non-critical, keeps it simple).
pub fn set_param(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    name: &str,
    value: f32,
) -> Result<(), String> {
    let mut param_id = [0u8; 16];
    let bytes = name.as_bytes();
    let n = bytes.len().min(16);
    param_id[..n].copy_from_slice(&bytes[..n]);

    send(cmd_tx, MavMessage::PARAM_SET(PARAM_SET_DATA {
        target_system: fc_sysid,
        target_component: AUTOPILOT_COMPONENT,
        param_id: param_id.into(),
        param_value: value,
        param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
    }))
}

/// Send an explicit RC_CHANNELS_OVERRIDE **release** frame for the channels we were controlling
/// (`controlled_us`: positional µs, non-zero = controlled), repeated `count` times at `interval`, to
/// hand control back on a *deliberate* disengage (ArduPilot). Per the MAVLink field semantics a value of
/// 0 (CH1–8) / 65534 (CH9–18) releases that channel back to the RC radio; channels we never touched stay
/// ignored. Fire-and-forget (RC stream messages have no ACK). The caller must first disable the normal
/// RC stream so the handler doesn't interleave live overrides with these release frames.
pub fn send_rc_release(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    controlled_us: &[u16],
    count: u8,
    interval: Duration,
) -> Result<(), String> {
    let ch = crate::scheduler::rc_tx::release_channels(controlled_us);
    let msg = super::handler::rc_override_msg(fc_sysid, &ch);
    for i in 0..count {
        send(cmd_tx, msg.clone())?;
        if i + 1 < count {
            std::thread::sleep(interval);
        }
    }
    Ok(())
}

/// One-shot RC channel override burst (action buttons, Tailwind .22): hold ONE channel at
/// `pwm_us` for `count` frames spaced `interval` apart, every other channel left to the real
/// receiver (ignore sentinel). ArduPilot applies an override only while frames keep arriving
/// (RC_OVERRIDE_TIME, ≈3 s by default), so a burst is inherently momentary — the channel
/// hands back to the receiver when the burst ends and the timeout lapses. There is no
/// COMMAND_ACK for RC_CHANNELS_OVERRIDE; success means the frames were written to the link.
pub fn send_rc_override_burst(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    channel: u8,
    pwm_us: u16,
    count: u8,
    interval: Duration,
) -> Result<(), String> {
    if !(1..=crate::scheduler::rc_tx::MAV_OVERRIDE_CHANNELS as u8).contains(&channel) {
        return Err(format!("RC channel {channel} out of range"));
    }
    let mut us = [0u16; crate::scheduler::rc_tx::MAV_OVERRIDE_CHANNELS];
    us[(channel - 1) as usize] = pwm_us;
    let ch = crate::scheduler::rc_tx::override_channels(&us);
    let msg = super::handler::rc_override_msg(fc_sysid, &ch);
    for i in 0..count {
        send(cmd_tx, msg.clone())?;
        if i + 1 < count {
            std::thread::sleep(interval);
        }
    }
    Ok(())
}

/// Send a `SET_HOME_POSITION` message (the message form of the DO_SET_HOME family):
/// home moves to `lat`/`lon` (degrees × 1e7) at `alt` metres AMSL (the message itself
/// carries altitude as int32 millimetres — converted here). There is no ACK for
/// this message — the FC broadcasts HOME_POSITION once it takes the new home — so
/// success here means the message reached the link. Used by the Actions panel's
/// "Set Home Alt": the caller passes the vehicle's current position with the
/// pilot-entered altitude, so only the altitude effectively changes.
pub fn send_home_position(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    lat: i32,
    lon: i32,
    alt: f32,
) -> Result<(), String> {
    send(cmd_tx, MavMessage::SET_HOME_POSITION(SET_HOME_POSITION_DATA {
        target_system: fc_sysid,
        latitude: lat,
        longitude: lon,
        altitude: (alt * 1000.0).round() as i32,
        x: 0.0,
        y: 0.0,
        z: 0.0,
        q: [1.0, 0.0, 0.0, 0.0],
        approach_x: 0.0,
        approach_y: 0.0,
        approach_z: 0.0,
        time_usec: 0,
    }))
}

/// Send a short text to the FC as a GCS `STATUSTEXT` (Mission Planner's "Message"
/// action). The FC logs / displays it by its own rules; there is no ACK. The text is
/// truncated to the 50-byte STATUSTEXT payload.
pub fn send_statustext(
    cmd_tx: &mpsc::Sender<MavlinkCommand>,
    fc_sysid: u8,
    text: &str,
) -> Result<(), String> {
    let _ = fc_sysid; // STATUSTEXT is broadcast; it carries no target system.
    let mut buf = [0u8; 50];
    let bytes = text.as_bytes();
    let n = bytes.len().min(50);
    buf[..n].copy_from_slice(&bytes[..n]);
    send(cmd_tx, MavMessage::STATUSTEXT(STATUSTEXT_DATA {
        severity: MavSeverity::MAV_SEVERITY_INFO,
        text: buf.into(),
        id: 0,
        chunk_seq: 0,
    }))
}

// ── Internal helpers ──────────────────────────────────────────────────────────

fn register(cmd_tx: &mpsc::Sender<MavlinkCommand>) -> Result<mpsc::Receiver<MavMessage>, String> {
    let (tx, rx) = mpsc::channel();
    cmd_tx.send(MavlinkCommand::RegisterCommandReceiver(tx))
        .map_err(|_| "MAVLink handler stopped".to_string())?;
    // Same tiny race guard as mission.rs: let the handler pick up the registration before we send.
    std::thread::sleep(Duration::from_millis(10));
    Ok(rx)
}

fn unregister(cmd_tx: &mpsc::Sender<MavlinkCommand>) {
    let _ = cmd_tx.send(MavlinkCommand::UnregisterCommandReceiver);
}

/// `MISSION_SET_CURRENT` is deprecated for `MAV_CMD_DO_SET_MISSION_CURRENT`, which PX4 answers with
/// UNSUPPORTED. No ACK: the FC's next `MISSION_CURRENT` shows the result.
#[allow(deprecated)]
pub fn send_mission_set_current(cmd_tx: &mpsc::Sender<MavlinkCommand>, fc_sysid: u8, seq: u16) -> Result<(), String> {
    send(cmd_tx, MavMessage::MISSION_SET_CURRENT(::mavlink::ardupilotmega::MISSION_SET_CURRENT_DATA {
        target_system: fc_sysid,
        target_component: AUTOPILOT_COMPONENT,
        seq,
    }))
}

fn send(cmd_tx: &mpsc::Sender<MavlinkCommand>, msg: MavMessage) -> Result<(), String> {
    let (reply_tx, reply_rx) = mpsc::channel();
    cmd_tx.send(MavlinkCommand::SendMessage { msg, reply: reply_tx })
        .map_err(|_| "MAVLink handler stopped".to_string())?;
    reply_rx.recv_timeout(Duration::from_secs(5))
        .map_err(|_| "MAVLink send timed out".to_string())?
}

/// Wait for the COMMAND_ACK that matches `command`. `IN_PROGRESS` acks are intermediate (some
/// commands report progress) — keep waiting for the final result.
fn wait_for_ack(
    rx: &mpsc::Receiver<MavMessage>,
    command: MavCmd,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("No COMMAND_ACK from FC (timed out)".into());
        }
        match rx.recv_timeout(remaining) {
            Ok(MavMessage::COMMAND_ACK(ack)) if ack.command == command => {
                return match ack.result {
                    MavResult::MAV_RESULT_ACCEPTED => Ok(()),
                    MavResult::MAV_RESULT_IN_PROGRESS => continue,
                    MavResult::MAV_RESULT_TEMPORARILY_REJECTED =>
                        Err("Command temporarily rejected — try again".into()),
                    MavResult::MAV_RESULT_DENIED =>
                        Err("Command denied by the flight controller".into()),
                    MavResult::MAV_RESULT_UNSUPPORTED =>
                        Err("Command not supported by this firmware".into()),
                    MavResult::MAV_RESULT_FAILED =>
                        Err("Command failed on the flight controller".into()),
                    other => Err(format!("Command rejected: {:?}", other)),
                };
            }
            Ok(_) => continue, // ack for a different command, or stray msg — keep waiting
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err("No COMMAND_ACK from FC (timed out)".into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("MAVLink handler stopped".into());
            }
        }
    }
}
