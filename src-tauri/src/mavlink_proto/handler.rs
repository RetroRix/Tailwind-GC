// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marc Hoffmann (b14ckyy)

// MAVLink Handler
// Dedicated thread that owns the ByteTransport and handles MAVLink communication.
// Unlike MSP (poll-based), MAVLink is push-based: the FC streams telemetry,
// the GCS sends heartbeats and occasional commands.

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ::mavlink::ardupilotmega::{MavMessage, RC_CHANNELS_OVERRIDE_DATA, MANUAL_CONTROL_DATA};
use ::mavlink::{MavHeader, Message};
use tauri::{AppHandle, Emitter};

use crate::flightlog::recorder::FlightRecorderHandle;
use crate::scheduler::rc_tx::{self, RcTxHandle};
use crate::scheduler::telemetry::{
    AttitudeData, GpsData, AltitudeData, AnalogData, StatusData,
    SensorStatusData, AirspeedData, AoaData, WindData, Misc2Data, BatteryInstanceData, GpsReceiverData,
};
use crate::transport::ByteTransport;

use super::codec::{self, MavSequence};
use super::parser::MavParser;

/// GCS heartbeat interval (1 Hz as per MAVLink spec)
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);

/// Read timeout while RC override is streaming. The loop is read-driven, so the idle read timeout (50 ms)
/// would otherwise quantize the RC send rate (a 25 Hz request landing on a 50 ms grid only managed ~15
/// Hz). 10 ms granularity lets even 25 Hz stream accurately; restored to the idle value on disengage.
const RC_READ_TIMEOUT_FAST: Duration = Duration::from_millis(10);
/// Idle read timeout (matches the transports' construction default) — restored when RC isn't streaming.
const RC_READ_TIMEOUT_IDLE: Duration = Duration::from_millis(50);

/// Commands sent to the handler thread via channel
// SendMessage carries a MavMessage; boxing would ripple through all send sites in the handler
#[allow(clippy::large_enum_variant)]
pub enum MavlinkCommand {
    /// Stop the handler and return the transport
    Stop,
    /// Send a MAVLink message to the FC
    SendMessage {
        msg: MavMessage,
        reply: mpsc::Sender<Result<(), String>>,
    },
    /// Register a channel to receive MISSION_* messages during an active operation
    RegisterMissionReceiver(mpsc::Sender<MavMessage>),
    /// Unregister the mission receiver — telemetry dispatch resumes for all messages
    UnregisterMissionReceiver,
    /// Register a channel to receive COMMAND_ACK during an active command operation
    /// (mode switch / arm / takeoff / reposition / …). See `control.rs`.
    RegisterCommandReceiver(mpsc::Sender<MavMessage>),
    /// Unregister the command-ack receiver
    UnregisterCommandReceiver,
    /// Register a channel to receive PARAM_VALUE during an active param read/write (see `params_rt.rs`)
    RegisterParamReceiver(mpsc::Sender<MavMessage>),
    /// Unregister the param receiver
    UnregisterParamReceiver,
}

/// Handle for interacting with the running MAVLink handler
pub struct MavlinkHandle {
    cmd_tx: mpsc::Sender<MavlinkCommand>,
    thread: Option<thread::JoinHandle<Option<Box<dyn ByteTransport>>>>,
    /// System ID of the connected FC (from handshake)
    pub fc_sysid: u8,
    /// FC variant string from the handshake ("ArduPlane"/"ArduCopter"/"PX4"/…). Drives firmware-
    /// specific mission handling — notably the home-slot convention (ArduPilot reserves mission item 0
    /// for home, PX4 does not).
    pub fc_variant: String,
}

impl MavlinkHandle {
    /// Send a MAVLink message through the handler (blocks until sent)
    #[allow(dead_code)]
    pub fn send_message(&self, msg: MavMessage) -> Result<(), String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.cmd_tx
            .send(MavlinkCommand::SendMessage { msg, reply: reply_tx })
            .map_err(|_| "Handler thread gone".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "Handler send timeout".to_string())?
    }

    /// Clone the command sender — callers can use this to drive mission operations
    /// without holding the AppState mutex for the duration of the operation.
    pub fn cmd_tx_clone(&self) -> mpsc::Sender<MavlinkCommand> {
        self.cmd_tx.clone()
    }

    /// Stop the handler and return the transport for cleanup
    pub fn stop(mut self) -> Option<Box<dyn ByteTransport>> {
        let _ = self.cmd_tx.send(MavlinkCommand::Stop);
        self.thread
            .take()
            .and_then(|t| t.join().ok())
            .flatten()
    }
}

/// Start the MAVLink handler on a dedicated thread
pub fn start(
    transport: Box<dyn ByteTransport>,
    fc_sysid: u8,
    fc_compid: u8,
    fc_variant: String,
    app_handle: AppHandle,
    recorder: Option<FlightRecorderHandle>,
    rc_tx: RcTxHandle,
) -> MavlinkHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel::<MavlinkCommand>();

    let handle_variant = fc_variant.clone();
    let thread = thread::spawn(move || {
        handler_loop(transport, fc_sysid, fc_compid, fc_variant, app_handle, cmd_rx, recorder, rc_tx)
    });

    MavlinkHandle {
        cmd_tx,
        thread: Some(thread),
        fc_sysid,
        fc_variant: handle_variant,
    }
}

/// Main handler loop — runs until Stop command received
fn handler_loop(
    mut transport: Box<dyn ByteTransport>,
    fc_sysid: u8,
    fc_compid: u8,
    fc_variant: String,
    app_handle: AppHandle,
    cmd_rx: mpsc::Receiver<MavlinkCommand>,
    recorder: Option<FlightRecorderHandle>,
    rc_tx: RcTxHandle,
) -> Option<Box<dyn ByteTransport>> {
    let mut parser = MavParser::new();
    let mut seq = MavSequence::new();
    let mut buf = [0u8; 1024];
    let mut last_heartbeat = Instant::now() - HEARTBEAT_INTERVAL; // Send immediately
    // Stall watchdog (ADR-042 counterpart of "peer loss is not link loss"): the transport may stay open
    // while the vehicle goes quiet — radio dropout, SITL paused, a UDP peer gone. Nothing is torn down;
    // the status bar is told the FC is not being heard (`telemetry-fc-link`, the same signal the MSP
    // scheduler emits) and told again when frames resume. Same threshold as MSP's STALL_WARN_AFTER.
    const STALL_WARN_AFTER: Duration = Duration::from_secs(3);
    let mut last_fc_rx = Instant::now();
    let mut stall_warned = false;
    let mut read_errors = crate::transport::ReadErrorThrottle::new();
    let mut msg_count: u64 = 0;
    let mut debug_tracker = super::debug::MavlinkDebugTracker::new();
    // Always-on link-rate meter (release too) — feeds the Relay panel's live RX/TX readout.
    let mut link_stats = crate::link_stats::LinkStats::new();

    // Accumulated analog state — MAVLink splits battery data across multiple messages
    let mut analog = AnalogState::default();
    // Per-instance battery monitors (ArduPilot/PX4 multi-battery): latest BATTERY_STATUS per id.
    let mut batteries: std::collections::BTreeMap<u8, BatteryInstanceData> =
        std::collections::BTreeMap::new();
    let mut fused = FusedPos::default();

    // Active mission operation receiver — when set, MISSION_* messages are forwarded
    // here instead of being dispatched as telemetry events.
    let mut mission_fwd: Option<mpsc::Sender<MavMessage>> = None;

    // Active command operation receiver — when set, COMMAND_ACK is forwarded here so the
    // blocking command helper (control.rs) can match the ACK to the command it sent.
    let mut cmd_fwd: Option<mpsc::Sender<MavMessage>> = None;
    let mut param_fwd: Option<mpsc::Sender<MavMessage>> = None;

    // QuadPlane detection robustness: a QuadPlane reports MAV_TYPE_FIXED_WING, so the only reliable
    // signal is the Q_ENABLE parameter. The single pre-handler PARAM_REQUEST_READ can be lost on a
    // noisy link (then a QuadPlane is mistaken for a plain plane until reconnect), so we re-request it
    // a few times here until the FC answers. Bounded so a plain plane (no/zero Q_ENABLE) stops soon.
    let is_ardupilot = fc_variant.starts_with("Ardu");
    // PX4 takes RC over MANUAL_CONTROL (#69); everything else (ArduPilot) over RC_CHANNELS_OVERRIDE (#70).
    let is_px4 = fc_variant == "PX4";
    let mut quadplane_seen = false;
    let mut param_probes: u8 = 0;
    let mut last_param_probe = Instant::now();
    const MAX_PARAM_PROBES: u8 = 6;
    const PARAM_PROBE_INTERVAL: Duration = Duration::from_millis(1200);

    // FC-reported mode list (AVAILABLE_MODES, ArduPilot 4.7+ — see modes.rs): the enumerator asks
    // index by index once the connect burst is through; a complete list is emitted to the frontend
    // as `available-modes`. Firmware that never answers is not asked again. ArduPilot only — the
    // handler's single vehicle is the connected FC (upstream keys this per vehicle; Tailwind is
    // single-vehicle, so one enumerator for the link's autopilot).
    let mut mode_enum: Option<super::modes::ModeEnumerator> = if is_ardupilot {
        Some(super::modes::ModeEnumerator::new(fc_sysid, Instant::now()))
    } else {
        None
    };
    // A vehicle heard again after this much silence gets its mode list re-read (it may have rebooted
    // into a different mode set).
    const MODE_REREAD_AFTER_SILENCE: Duration = Duration::from_secs(5);

    let gcs_header = codec::gcs_header();

    // RC override streaming (ArduPilot, docs/active/MAVLINK_RC_CONTROL.md §3). We stream
    // RC_CHANNELS_OVERRIDE from the shared RcTxState while engaged + the frontend heartbeat is fresh,
    // at the user-selected rate. `rc_override_last` paces it. On disengage we deliberately do NOT send a
    // release frame (see the streaming block). PX4 (MANUAL_CONTROL) is not handled here yet.
    let mut rc_override_last = Instant::now();
    // Tracks whether the read timeout is currently in fast (streaming) mode, so we only re-set it on a
    // transition rather than every loop.
    let mut rc_fast_read = false;

    log::info!("MAVLink handler started (FC sysid={} compid={})", fc_sysid, fc_compid);

    loop {
        // 1. Check for commands (non-blocking)
        match cmd_rx.try_recv() {
            Ok(MavlinkCommand::Stop) => {
                log::info!("MAVLink handler stopping (processed {} messages)", msg_count);
                if let Some(ref rec) = recorder {
                    if let Ok(mut r) = rec.lock() { r.shutdown(); }
                }
                return Some(transport);
            }
            Ok(MavlinkCommand::SendMessage { msg, reply }) => {
                let frame = codec::serialize_v2(&gcs_header, &msg, &mut seq);
                debug_tracker.on_tx(msg.message_id(), frame.len());
                link_stats.on_tx(frame.len());
                // Record our outgoing frame to the tlog too (mission upload, commands, …) → a faithful
                // bidirectional .tlog, like Mission Planner / QGC.
                if let Some(ref rec) = recorder {
                    if let Ok(mut r) = rec.lock() { r.write_raw_mavlink_frame(&frame); }
                }
                let result = transport
                    .write_bytes(&frame)
                    .map_err(|e| format!("MAVLink send failed: {}", e));
                let _ = reply.send(result);
                continue;
            }
            Ok(MavlinkCommand::RegisterMissionReceiver(tx)) => {
                log::debug!("MAVLink mission receiver registered");
                mission_fwd = Some(tx);
                continue;
            }
            Ok(MavlinkCommand::UnregisterMissionReceiver) => {
                log::debug!("MAVLink mission receiver unregistered");
                mission_fwd = None;
                continue;
            }
            Ok(MavlinkCommand::RegisterCommandReceiver(tx)) => {
                log::debug!("MAVLink command receiver registered");
                cmd_fwd = Some(tx);
                continue;
            }
            Ok(MavlinkCommand::UnregisterCommandReceiver) => {
                log::debug!("MAVLink command receiver unregistered");
                cmd_fwd = None;
                continue;
            }
            Ok(MavlinkCommand::RegisterParamReceiver(tx)) => {
                log::debug!("MAVLink param receiver registered");
                param_fwd = Some(tx);
                continue;
            }
            Ok(MavlinkCommand::UnregisterParamReceiver) => {
                log::debug!("MAVLink param receiver unregistered");
                param_fwd = None;
                continue;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                log::warn!("MAVLink handler command channel disconnected");
                if let Some(ref rec) = recorder {
                    if let Ok(mut r) = rec.lock() { r.shutdown(); }
                }
                return Some(transport);
            }
        }

        // 2. Send GCS heartbeat at 1 Hz
        if last_heartbeat.elapsed() >= HEARTBEAT_INTERVAL {
            let hb_msg = codec::gcs_heartbeat();
            let frame = codec::serialize_v2(&gcs_header, &hb_msg, &mut seq);
            debug_tracker.on_tx(hb_msg.message_id(), frame.len());
            link_stats.on_tx(frame.len());
            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() { r.write_raw_mavlink_frame(&frame); }
            }
            if let Err(e) = transport.write_bytes(&frame) {
                log::warn!("Failed to send GCS heartbeat: {}", e);
            }
            last_heartbeat = Instant::now();
        }

        // 2a. RC streaming. ArduPilot → RC_CHANNELS_OVERRIDE (#70); PX4 → MANUAL_CONTROL (#69). Both stream
        // from the shared RcTxState while engaged + the frontend heartbeat is fresh, at the selected rate.
        {
            let now = Instant::now();
            let (alive, msg, interval) = match rc_tx.lock() {
                Ok(s) => {
                    let has_payload = if is_px4 { s.mav_manual.is_some() } else { !s.mav_override_us.is_empty() };
                    let alive = s.enabled && now.duration_since(s.last_update) < rc_tx::RC_DEADMAN && has_payload;
                    let msg = if !alive {
                        None
                    } else if is_px4 {
                        s.mav_manual.map(|m| manual_control_msg(fc_sysid, &m))
                    } else {
                        Some(rc_override_msg(fc_sysid, &rc_tx::override_channels(&s.mav_override_us)))
                    };
                    (alive, msg, s.raw_interval)
                }
                Err(_) => (false, None, rc_tx::RC_RAW_DEFAULT_INTERVAL),
            };

            // Shorten the read timeout while streaming so the send cadence isn't capped by the 50 ms idle
            // read; restore it on disengage. Only toggled on transition.
            if alive != rc_fast_read {
                transport.set_read_timeout(if alive { RC_READ_TIMEOUT_FAST } else { RC_READ_TIMEOUT_IDLE });
                rc_fast_read = alive;
            }

            if alive && now.duration_since(rc_override_last) >= interval {
                if let Some(m) = msg {
                    send_mav_frame(&mut *transport, &gcs_header, &mut seq, &m,
                        &mut debug_tracker, &mut link_stats, &recorder);
                    // Catch-up scheduling: advance by exactly one interval so loop jitter doesn't drag the
                    // long-term rate below target. If we've fallen more than one interval behind (engage,
                    // or a stall), resync to now instead of bursting to catch up.
                    rc_override_last += interval;
                    if now.duration_since(rc_override_last) > interval {
                        rc_override_last = now;
                    }
                }
            }
            // On disengage / deadman we intentionally send NO release frame. With the GCS as the sole RC
            // source (no physical RX) an explicit release fires ArduPilot's RC failsafe instantly; simply
            // stopping the stream lets the FC hold the last override for RC_OVERRIDE_TIME (~3 s, ArduPilot)
            // / COM_RC_LOSS_T (PX4) as a re-engage grace window before its own failsafe takes over.
        }

        // 2b. Re-probe Q_ENABLE until the FC answers (robust QuadPlane detection — see above).
        if is_ardupilot && !quadplane_seen && param_probes < MAX_PARAM_PROBES
            && last_param_probe.elapsed() >= PARAM_PROBE_INTERVAL
        {
            super::params::request_quadplane_flag(&mut *transport, fc_sysid);
            param_probes += 1;
            last_param_probe = Instant::now();
        }

        // 2c. Mode-list enumeration: ask for the next AVAILABLE_MODES index when due. Paused while a
        // mission operation owns the link, so the requests can't interleave with a mission transfer.
        if mission_fwd.is_none() {
            if let Some(index) = mode_enum.as_mut().and_then(|e| e.poll(Instant::now())) {
                let msg = super::modes::request_msg(fc_sysid, fc_compid, index);
                send_mav_frame(&mut *transport, &gcs_header, &mut seq, &msg,
                    &mut debug_tracker, &mut link_stats, &recorder);
            }
        }

        // 3. Read incoming bytes and parse MAVLink frames
        match transport.read_bytes(&mut buf) {
            Ok(0) => {}
            Ok(n) => {
                for frame in parser.parse_bytes(&buf[..n]) {
                    if frame.header.system_id != fc_sysid { continue; }

                    msg_count += 1;
                    // Only the autopilot component feeds the stall watchdog: peripherals on the FC's
                    // sysid (a SIYI air unit, a gimbal, CAN nodes) keep heartbeating while the FC
                    // itself may be gone — see the HEARTBEAT component gate below.
                    if frame.header.component_id == fc_compid {
                        let silent_for = last_fc_rx.elapsed();
                        last_fc_rx = Instant::now();
                        if stall_warned {
                            stall_warned = false;
                            log::warn!("Link recovered — MAVLink frames from the FC resumed");
                            let _ = app_handle.emit("telemetry-fc-link", FcLinkAlive { alive: true });
                            if silent_for >= MODE_REREAD_AFTER_SILENCE
                                && mode_enum.as_mut().is_some_and(|e| e.restart(Instant::now()))
                            {
                                log::info!("AVAILABLE_MODES: FC heard again after a stall — reading the mode list again");
                            }
                        }
                    }
                    debug_tracker.on_rx(frame.message.message_id(), frame.raw_bytes.len());
                    link_stats.on_rx(frame.raw_bytes.len());

                    // Record raw frame to tlog before any forwarding
                    if !frame.raw_bytes.is_empty() {
                        if let Some(ref rec) = recorder {
                            if let Ok(mut r) = rec.lock() {
                                r.write_raw_mavlink_frame(&frame.raw_bytes);
                            }
                        }
                    }

                    // Forward MISSION_* messages to any active mission operation.
                    // This keeps mission protocol messages out of the telemetry stream.
                    if is_mission_message(&frame.message) {
                        if let Some(ref tx) = mission_fwd {
                            if tx.send(frame.message).is_err() {
                                // Receiver dropped — operation likely timed out
                                mission_fwd = None;
                            }
                            continue;
                        }
                    }

                    // Forward COMMAND_ACK to any active command operation so the helper can match it
                    // to the command it sent (mode/arm/takeoff/reposition/…). Otherwise it falls
                    // through to dispatch (which logs it at trace level).
                    if matches!(frame.message, MavMessage::COMMAND_ACK(_)) {
                        if let Some(ref tx) = cmd_fwd {
                            if tx.send(frame.message).is_err() {
                                cmd_fwd = None;
                            }
                            continue;
                        }
                    }

                    // Forward PARAM_VALUE to an active param read/write (fence params). Otherwise it
                    // falls through to dispatch (the handshake EKF-type reader).
                    if matches!(frame.message, MavMessage::PARAM_VALUE(_)) {
                        if let Some(ref tx) = param_fwd {
                            if tx.send(frame.message).is_err() {
                                param_fwd = None;
                            }
                            continue;
                        }
                    }

                    // AVAILABLE_MODES / _MONITOR feed the mode-list enumerator; they are consumed
                    // here (validated to the autopilot component) and never dispatched as telemetry.
                    match frame.message {
                        MavMessage::AVAILABLE_MODES(ref m) => {
                            if super::modes::from_autopilot(&frame.header, fc_sysid, fc_compid) {
                                if let Some(list) = mode_enum.as_mut().and_then(|e| e.on_mode(m)) {
                                    let _ = app_handle.emit("available-modes", super::modes::AvailableModesEvent { modes: &list });
                                }
                            }
                            continue;
                        }
                        MavMessage::AVAILABLE_MODES_MONITOR(ref m) => {
                            if super::modes::from_autopilot(&frame.header, fc_sysid, fc_compid) {
                                if let Some(e) = mode_enum.as_mut() { e.on_monitor(m.seq); }
                            }
                            continue;
                        }
                        _ => {}
                    }

                    // Only the autopilot component drives mode + armed. Peripherals sharing the FC's
                    // system_id (gimbal, companion, CAN nodes — e.g. a SIYI air unit) also emit ~1 Hz
                    // HEARTBEATs with custom_mode=0/0xFFFF and no armed bit; dispatching those flipped
                    // the mode to ARDU_MODE_<n> and flapped armed true/false (a spurious 1 Hz disarm →
                    // End-Flight-popup loop). Their frames are still recorded to the tlog above; they're
                    // just not treated as telemetry. Non-HEARTBEAT messages are unaffected (ADS-B,
                    // gimbal feedback, etc. legitimately come from other components on the same sysid).
                    if matches!(frame.message, MavMessage::HEARTBEAT(_)) && frame.header.component_id != fc_compid {
                        continue;
                    }

                    dispatch_message(&frame.header, &frame.message, &fc_variant, &app_handle, &mut analog, &mut batteries, &mut fused, &mut quadplane_seen, &recorder);
                }
            }
            Err(crate::transport::TransportError::Timeout) => {}
            Err(crate::transport::TransportError::Disconnected) => {
                // Real transport loss (serial unplugged, socket closed): the same `connection-lost` the
                // MSP scheduler emits — the frontend tears the connection state down on it and shows
                // "disconnected" instead of sitting on a dead "connected" state until the user clicks
                // Disconnect. `shutdown_lost` offers the recording-recovery prompt (ADR-042) like MSP.
                log::warn!("MAVLink transport disconnected — tearing down");
                if let Some(ref rec) = recorder {
                    if let Ok(mut r) = rec.lock() { r.shutdown_lost(); }
                }
                let _ = app_handle.emit("connection-lost", ());
                return Some(transport);
            }
            Err(e) => {
                // Not a known link loss, so no teardown — but it may repeat on every pass.
                read_errors.on_error("MAVLink read error", &e);
            }
        }

        // 3b. Stall watchdog: warn once at the default level when the FC has been silent for a while
        //     although the transport is still open, and flip the status bar to "not alive". No teardown.
        if !stall_warned && last_fc_rx.elapsed() >= STALL_WARN_AFTER {
            stall_warned = true;
            log::warn!(
                "Link stalled — no MAVLink frame from the FC for {:.0}s (transport still open)",
                last_fc_rx.elapsed().as_secs_f32()
            );
            let _ = app_handle.emit("telemetry-fc-link", FcLinkAlive { alive: false });
        }

        // 4. Emit debug stats to the Debug Monitor (throttled internally; no-op in release)
        debug_tracker.maybe_emit(&app_handle);
        // Always-on link-rate emit (Relay panel) — throttled internally, compiled in release too.
        link_stats.maybe_emit(&app_handle);
    }
}

/// Build an `RC_CHANNELS_OVERRIDE` message (ArduPilot RC injection). `ch` is the 18-channel positional
/// wire array already carrying the per-band ignore sentinels (see rc_tx::override_channels). Also reused
/// for the deliberate-disengage release frame (rc_tx::release_channels), hence `pub(crate)`.
pub(crate) fn rc_override_msg(fc_sysid: u8, ch: &[u16; rc_tx::MAV_OVERRIDE_CHANNELS]) -> MavMessage {
    MavMessage::RC_CHANNELS_OVERRIDE(RC_CHANNELS_OVERRIDE_DATA {
        target_system: fc_sysid,
        target_component: 1, // MAV_COMP_ID_AUTOPILOT1
        chan1_raw: ch[0], chan2_raw: ch[1], chan3_raw: ch[2], chan4_raw: ch[3],
        chan5_raw: ch[4], chan6_raw: ch[5], chan7_raw: ch[6], chan8_raw: ch[7],
        chan9_raw: ch[8], chan10_raw: ch[9], chan11_raw: ch[10], chan12_raw: ch[11],
        chan13_raw: ch[12], chan14_raw: ch[13], chan15_raw: ch[14], chan16_raw: ch[15],
        chan17_raw: ch[16], chan18_raw: ch[17],
    })
}

/// Build a `MANUAL_CONTROL` message (PX4 RC injection). Axes already normalised to [-1000,1000];
/// `s`/`t` (pitch/roll-only extra-DOF axes) are unused. aux1–6 + enabled_extensions carry the optional
/// continuous extension axes.
fn manual_control_msg(fc_sysid: u8, m: &rc_tx::ManualControl) -> MavMessage {
    MavMessage::MANUAL_CONTROL(MANUAL_CONTROL_DATA {
        x: m.x, y: m.y, z: m.z, r: m.r,
        buttons: m.buttons,
        target: fc_sysid,
        buttons2: m.buttons2,
        enabled_extensions: m.ext,
        s: 0, t: 0,
        aux1: m.aux[0], aux2: m.aux[1], aux3: m.aux[2],
        aux4: m.aux[3], aux5: m.aux[4], aux6: m.aux[5],
    })
}

/// Serialize + send one streamed RC message (override / manual), with the same send-path bookkeeping as
/// the command channel (debug stats, link meter, tlog record).
fn send_mav_frame(
    transport: &mut dyn ByteTransport,
    header: &MavHeader,
    seq: &mut MavSequence,
    msg: &MavMessage,
    debug_tracker: &mut super::debug::MavlinkDebugTracker,
    link_stats: &mut crate::link_stats::LinkStats,
    recorder: &Option<FlightRecorderHandle>,
) {
    let frame = codec::serialize_v2(header, msg, seq);
    debug_tracker.on_tx(msg.message_id(), frame.len());
    link_stats.on_tx(frame.len());
    if let Some(ref rec) = recorder {
        if let Ok(mut r) = rec.lock() { r.write_raw_mavlink_frame(&frame); }
    }
    if let Err(e) = transport.write_bytes(&frame) {
        log::warn!("Failed to send streamed RC frame: {}", e);
    }
}

/// Returns true for MAVLink messages that belong to the mission microprotocol.
// We intentionally still recognise the deprecated non-`_INT` MISSION_REQUEST / MISSION_ITEM:
// older/legacy flight controllers may emit them, and routing them is harmless (we author with
// the `_INT` variants). Hence `#[allow(deprecated)]` rather than dropping the legacy arms.
#[allow(deprecated)]
fn is_mission_message(msg: &MavMessage) -> bool {
    matches!(msg,
        MavMessage::MISSION_REQUEST_LIST(_)
        | MavMessage::MISSION_COUNT(_)
        | MavMessage::MISSION_CLEAR_ALL(_)
        | MavMessage::MISSION_ACK(_)
        | MavMessage::MISSION_REQUEST_INT(_)
        | MavMessage::MISSION_REQUEST(_)
        | MavMessage::MISSION_ITEM_INT(_)
        | MavMessage::MISSION_ITEM(_)
    )
}

/// Payload of `telemetry-fc-link` — the status bar's FC liveness. Same shape the MSP scheduler and the
/// passive-telemetry handler emit (`false` while the FC is silent on an open transport, `true` once
/// frames resume). Kept module-local like the other event payloads here.
#[derive(Clone, serde::Serialize)]
struct FcLinkAlive {
    alive: bool,
}

/// Authoritative FC home, emitted as the protocol-agnostic `home-position` event (same `{lat,lon,alt}`
/// shape the MSP path emits). MAVLink-adapter-local so we don't reach into the MSP / unified telemetry
/// pipeline — the frontend listener turns it into the locked green "H".
#[derive(serde::Serialize)]
struct HomeEvent {
    lat: f64,
    lon: f64,
    alt: f64,
}

/// The FC's active navigation target (`guided-target` event), from POSITION_TARGET_GLOBAL_INT —
/// GCS_Common fills it from the vehicle's `get_target_location()` (ArduPlane: `next_WP_loc`, Copter:
/// `flightmode->get_wp`). Only meaningful as the *guided* target while the FC is in its guided mode;
/// in AUTO/RTL the same message carries the current mission WP / home, so the frontend gates on the
/// active mode. `alt` is AMSL (GCS_Common sends frame GLOBAL).
#[derive(serde::Serialize)]
struct GuidedTargetEvent {
    lat: f64,
    lon: f64,
    alt: f64,
}

/// Accumulated analog/battery state — MAVLink splits data across SYS_STATUS,
/// BATTERY_STATUS, and RC_CHANNELS. We merge and emit a complete AnalogData.
#[derive(Default)]
struct AnalogState {
    voltage: f64,
    current: f64,
    power: f64,
    mah_drawn: u32,
    battery_percentage: u8,
    rssi: u16,
    cell_count: u8,
}

impl AnalogState {
    fn to_analog_data(&self) -> AnalogData {
        AnalogData {
            voltage: self.voltage,
            current: self.current,
            power: self.power,
            mah_drawn: self.mah_drawn,
            battery_percentage: self.battery_percentage,
            rssi: self.rssi,
            cell_count: self.cell_count,
        }
    }
}

/// One receiver as GPS_RAW_INT / GPS2_RAW last reported it. Speed and course are kept only for a link
/// that never sends GLOBAL_POSITION_INT.
#[derive(Clone, Copy)]
struct RawGps {
    data: GpsReceiverData,
    ground_speed: f64,
    course: f64,
    at: std::time::Instant,
}

/// A receiver whose message stopped coming counts as lost; its stream is requested at 1 Hz.
const GPS_RECEIVER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Splits the overlapping ArduPilot GPS messages into single owners: GLOBAL_POSITION_INT (fused) owns the
/// position — emitting a receiver's raw lat/lon too zig-zags the track — and the receivers own fix type
/// and sats, which GLOBAL_POSITION_INT lacks (else the UI flashes 0 sats).
#[derive(Default, Clone, Copy)]
struct FusedPos {
    /// Index = receiver id. A port is listed once it reported more than "no receiver" and then stays.
    receivers: [Option<RawGps>; 2],
    valid: bool,
    lat: f64,
    lon: f64,
    alt_msl: f64,
    ground_speed: f64,
    course: f64,
    fix_type: u8,
    num_sat: u8,
    /// A receiver reported (GPS_RAW_INT / GPS2_RAW): its fix type stands from then on, "no fix" included.
    raw_seen: bool,
}

fn unified_fix(raw: ::mavlink::ardupilotmega::GpsFixType) -> u8 {
    use ::mavlink::ardupilotmega::GpsFixType::*;
    match raw {
        GPS_FIX_TYPE_NO_GPS | GPS_FIX_TYPE_NO_FIX => 0,
        GPS_FIX_TYPE_2D_FIX => 1,
        GPS_FIX_TYPE_3D_FIX => 2,
        GPS_FIX_TYPE_DGPS | GPS_FIX_TYPE_RTK_FLOAT | GPS_FIX_TYPE_RTK_FIXED | GPS_FIX_TYPE_STATIC
        | GPS_FIX_TYPE_PPP => 3,
    }
}

/// `yaw` of GPS_RAW_INT / GPS2_RAW in cdeg: 0 = not provided, u16::MAX = configured but not available,
/// 36000 = north.
fn gps_yaw_deg(raw: u16) -> Option<f64> {
    (1..=36000).contains(&raw).then(|| (raw % 36000) as f64 / 100.0)
}

/// One GPS_RAW_INT (id 0) or GPS2_RAW (id 1). The FC does not report which receiver it navigates on, so
/// fix type, sat count and HDOP of `telemetry-gps` come from the better one: higher fix, then more sats.
fn on_gps_receiver(rx: RawGps, fused: &mut FusedPos, app_handle: &AppHandle, recorder: &Option<FlightRecorderHandle>) {
    if let Some(slot) = fused.receivers.get_mut(rx.data.id as usize) {
        if slot.is_some() || rx.data.fix_raw > 0 {
            *slot = Some(rx);
        }
    }
    // A receiver that went silent would otherwise keep winning with its last fix.
    for r in fused.receivers.iter_mut().flatten() {
        if rx.at.duration_since(r.at) > GPS_RECEIVER_TIMEOUT {
            r.data.fix_raw = 0;
            r.data.fix_type = 0;
            r.data.num_sat = 0;
            r.data.hdop = None;
        }
    }
    // STATIC (7) and PPP (8) sit above RTK fixed (6) in the enum but are not the better fix.
    let rank = |raw: u8| if raw > 6 { 4 } else { raw };
    let best = fused
        .receivers
        .iter()
        .flatten()
        .max_by_key(|r| (rank(r.data.fix_raw), r.data.num_sat, std::cmp::Reverse(r.data.id)))
        .copied()
        .unwrap_or(rx);
    fused.fix_type = best.data.fix_type;
    fused.num_sat = best.data.num_sat;
    fused.raw_seen = true;

    let list: Vec<GpsReceiverData> = fused.receivers.iter().flatten().map(|r| r.data).collect();
    if !list.is_empty() {
        let _ = app_handle.emit("telemetry-gps-receivers", &list);
    }

    // Position from the fused GLOBAL_POSITION_INT; until the first one arrives from ONE receiver, the
    // first that has a fix — two raw streams taken in turn sawtooth the track.
    let data = if fused.valid {
        GpsData {
            fix_type: fused.fix_type,
            num_sat: fused.num_sat,
            lat: fused.lat,
            lon: fused.lon,
            alt_msl: fused.alt_msl,
            ground_speed: fused.ground_speed,
            course: fused.course,
        }
    } else {
        let src = fused.receivers.iter().flatten().find(|r| r.data.fix_type > 0).copied().unwrap_or(rx);
        GpsData {
            fix_type: fused.fix_type,
            num_sat: fused.num_sat,
            lat: src.data.lat,
            lon: src.data.lon,
            alt_msl: src.data.alt_msl,
            ground_speed: src.ground_speed,
            course: src.course,
        }
    };
    let _ = app_handle.emit("telemetry-gps", &data);

    // Same stats event INAV uses (MSP_GPSSTATISTICS), so the HDOP readout is one path for both protocols.
    if let Some(hdop) = best.data.hdop {
        let _ = app_handle.emit("telemetry-gps-stats", serde_json::json!({ "hdop": hdop }));
    }

    // A port that never had a receiver (GPS2_RAW with "no GPS") is not listed and not recorded.
    let listed = fused.receivers.get(rx.data.id as usize).is_some_and(|r| r.is_some());
    if let Some(ref rec) = recorder {
        if let Ok(mut r) = rec.lock() {
            // `on_gps` first: the first fix can be what starts the session.
            r.on_gps(&data);
            if listed {
                r.on_gps_receiver(&rx.data);
            }
        }
    }
}

/// MISSION_CURRENT → the displayed 1-based WP number (0 = none). ArduPilot: `seq` as is (home is item 0).
/// PX4 has no home item: `seq` is the 0-based index; 65535 in `total` is "no mission", in `seq` "no
/// current item".
fn active_wp_from_mission_current(seq: u16, total: u16, px4: bool) -> u16 {
    if !px4 {
        seq
    } else if seq == u16::MAX || total == u16::MAX {
        0
    } else {
        seq + 1
    }
}

/// Dispatch a received MAVLink message to the same Tauri events as the MSP scheduler.
/// This ensures widgets/store work identically regardless of protocol.
#[allow(clippy::too_many_arguments)] // dispatch helper threading the handler's mutable decode state
fn dispatch_message(header: &MavHeader, message: &MavMessage, fc_variant: &str, app_handle: &AppHandle, analog: &mut AnalogState, batteries: &mut std::collections::BTreeMap<u8, BatteryInstanceData>, fused: &mut FusedPos, quadplane_seen: &mut bool, recorder: &Option<FlightRecorderHandle>) {
    match message {
        // ── HEARTBEAT → telemetry-status + telemetry-flightmode ─────
        MavMessage::HEARTBEAT(hb) => {
            let armed_bit = ::mavlink::ardupilotmega::MavModeFlag::MAV_MODE_FLAG_SAFETY_ARMED;
            let armed = hb.base_mode.bits() & armed_bit.bits() != 0;

            // Encode arming_flags compatible with recorder's ARMED_FLAG (bit 2 = 0x04)
            // Recorder checks: (arming_flags & 0x04) != 0 → armed
            let arming_flags: u32 = if armed { 0x04 } else { 0 };
            // ArduPilot encodes the flight mode as a single raw custom_mode value. We keep it in
            // StatusData as a forensic field, and classify it into the canonical model below.
            let flight_mode_flags = hb.custom_mode;

            let data = StatusData {
                arming_flags,
                flight_mode_flags,
                cpu_load: 0, // Not available from HEARTBEAT
                sensor_status: 0,
                msp_rc_override: false,
            };
            let _ = app_handle.emit("telemetry-status", &data);

            // Flight mode (canonical, protocol-agnostic). See docs/active/FLIGHT_MODE_UNIFIED.md.
            let fm = crate::flightmode::classify_mavlink(hb.custom_mode, fc_variant);
            let _ = app_handle.emit("telemetry-flightmode", &fm);
            crate::link_status::on_status(&data);
            crate::link_status::on_flightmode(&fm);

            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() {
                    r.on_status(&data);
                    r.on_flightmode(&fm);
                }
            }
        }

        // ── HOME_POSITION → home-position ───────────────────────────
        // Authoritative FC home from the aircraft's memory (pushed at ~0.2 Hz + on home change), so
        // the map shows a consistent home instead of guessing from the GPS fix at arm.
        MavMessage::HOME_POSITION(home) => {
            let data = HomeEvent {
                lat: home.latitude as f64 / 1e7,
                lon: home.longitude as f64 / 1e7,
                alt: home.altitude as f64 / 1000.0, // mm AMSL → m
            };
            crate::link_status::on_home(data.lat, data.lon);
            let _ = app_handle.emit("home-position", &data);
        }

        // ── ADSB_VEHICLE → radar pipeline ───────────────────────────
        // Traffic from an ADS-B receiver on the FC (ArduPilot ADS-B in, or INAV emitting MAVLink
        // ADSB_VEHICLE) arrives on the primary link: map it with the same decoder the dedicated
        // serial-receiver source uses and push it into the radar aggregator (merged by ICAO and
        // tagged AdsbReceiver — FC-received traffic, never internet/NET). A no-op while the radar
        // pipeline is stopped (the ingest channel is None then).
        MavMessage::ADSB_VEHICLE(av) => {
            if let Some(v) = crate::radar::sources::adsb_mavlink::map_adsb_vehicle(av, crate::radar::now_ms()) {
                let state = tauri::Manager::state::<crate::state::AppState>(app_handle);
                if let Ok(guard) = state.radar_ingest.lock() {
                    if let Some(tx) = guard.as_ref() {
                        let _ = tx.send(crate::radar::source::SourceUpdate {
                            source: crate::radar::vehicle::VehicleSource::AdsbReceiver,
                            vehicles: vec![v],
                        });
                    }
                };
            }
        }

        // ── POSITION_TARGET_GLOBAL_INT → guided-target ──────────────
        // Requested at 1 Hz (SET_MESSAGE_INTERVAL) — keeps the map's Guided marker on the FC's
        // actual loiter/goto point, including targets set by another GCS. See GuidedTargetEvent.
        MavMessage::POSITION_TARGET_GLOBAL_INT(pt) => {
            let data = GuidedTargetEvent {
                lat: pt.lat_int as f64 / 1e7,
                lon: pt.lon_int as f64 / 1e7,
                alt: pt.alt as f64, // m AMSL
            };
            let _ = app_handle.emit("guided-target", &data);
            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() {
                    r.on_nav_target(crate::flightlog::nav_target(pt.lat_int, pt.lon_int, pt.alt));
                }
            }
        }

        // ── MISSION_CURRENT → telemetry-nav-status (active waypoint) ─
        // Same event shape as MSP_NAV_STATUS, so widget and map highlight need no protocol branch;
        // numbering in `active_wp_from_mission_current`.
        MavMessage::MISSION_CURRENT(mc) => {
            let _ = app_handle.emit("telemetry-nav-status", serde_json::json!({
                "active_wp_number": active_wp_from_mission_current(mc.seq, mc.total, fc_variant == "PX4"),
                "nav_state": 0u8, // ArduPilot has no INAV nav_state; mission detection uses flight mode
                // Items without the home slot. 0 = field not filled (ArduPilot also sends it for an empty
                // mission), 65535 = no mission: both say nothing to offer.
                "mission_total": Some(mc.total).filter(|t| (1..u16::MAX).contains(t)),
            }));
        }

        // ── ATTITUDE → telemetry-attitude ───────────────────────────
        MavMessage::ATTITUDE(att) => {
            let data = AttitudeData {
                roll: att.roll.to_degrees() as f64,
                pitch: -(att.pitch.to_degrees() as f64), // MAVLink: up=positive → INAV: down=positive
                yaw: (att.yaw.to_degrees() as f64).rem_euclid(360.0),
            };
            let _ = app_handle.emit("telemetry-attitude", &data);
            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() { r.on_attitude(&data); }
            }
        }

        // ── GLOBAL_POSITION_INT → telemetry-gps + telemetry-altitude
        MavMessage::GLOBAL_POSITION_INT(gpi) => {
            // fix_type / num_sat belong to the receiver messages — leave them.
            fused.valid = true;
            fused.lat = gpi.lat as f64 / 1e7;
            fused.lon = gpi.lon as f64 / 1e7;
            fused.alt_msl = gpi.alt as f64 / 1000.0; // mm → m
            fused.ground_speed = ((gpi.vx as f64).powi(2) + (gpi.vy as f64).powi(2)).sqrt() / 100.0; // cm/s → m/s
            // Course over ground from the fused horizontal velocity (vx=North, vy=East). NOTE: `gpi.hdg`
            // is the vehicle HEADING (yaw), not COG — heading is sourced from ATTITUDE.yaw, so don't
            // conflate it into `course` here. Below a walking pace COG is just atan2 of velocity noise,
            // so hold the previous value.
            if fused.ground_speed > 0.5 {
                fused.course = (gpi.vy as f64).atan2(gpi.vx as f64).to_degrees().rem_euclid(360.0);
            }

            let gps = GpsData {
                // ArduPilot sends GLOBAL_POSITION_INT without a fix too (position 0/0), so only a real
                // position on a link that never carried a receiver message is taken as a 3D fix.
                fix_type: if fused.raw_seen || (gpi.lat == 0 && gpi.lon == 0) { fused.fix_type } else { 2 },
                num_sat: fused.num_sat,
                lat: fused.lat,
                lon: fused.lon,
                alt_msl: fused.alt_msl,
                ground_speed: fused.ground_speed,
                course: fused.course,
            };
            let _ = app_handle.emit("telemetry-gps", &gps);
            crate::link_status::on_gps(&gps);

            let alt = AltitudeData {
                altitude: gpi.relative_alt as f64 / 1000.0, // mm → m (relative = baro-like)
                vario: gpi.vz as f64 / -100.0,              // cm/s NED down → m/s climb-positive
            };
            let _ = app_handle.emit("telemetry-altitude", &alt);

            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() {
                    r.on_gps(&gps);
                    r.on_altitude(&alt);
                }
            }
        }

        // ── GPS_RAW_INT / GPS2_RAW → telemetry-gps (fix, sats, hdop) + telemetry-gps-receivers ──
        // `eph` is HDOP × 100 (u16::MAX = unknown). Sensor health stays with SYS_STATUS.
        MavMessage::GPS_RAW_INT(gps) => {
            on_gps_receiver(RawGps {
                data: GpsReceiverData {
                    id: 0,
                    fix_type: unified_fix(gps.fix_type),
                    fix_raw: gps.fix_type as u8,
                    num_sat: gps.satellites_visible,
                    hdop: (gps.eph != u16::MAX).then(|| gps.eph as f64 / 100.0),
                    lat: gps.lat as f64 / 1e7,
                    lon: gps.lon as f64 / 1e7,
                    alt_msl: gps.alt as f64 / 1000.0, // mm → m
                    vdop: (gps.epv != u16::MAX).then(|| gps.epv as f64 / 100.0),
                    h_acc_m: (gps.h_acc > 0).then(|| gps.h_acc as f64 / 1000.0),
                    v_acc_m: (gps.v_acc > 0).then(|| gps.v_acc as f64 / 1000.0),
                    speed_ms: (gps.vel != u16::MAX).then(|| gps.vel as f64 / 100.0),
                    course_deg: (gps.cog != u16::MAX).then(|| gps.cog as f64 / 100.0),
                    yaw_deg: gps_yaw_deg(gps.yaw),
                },
                ground_speed: gps.vel as f64 / 100.0, // cm/s → m/s
                course: gps.cog as f64 / 100.0,       // cdeg → deg
                at: std::time::Instant::now(),
            }, fused, app_handle, recorder);

            // GPS jamming indicator — BLOCKED on the pinned dialect: current common.xml defines
            // GPS_RAW_INT.jamming_indicator (u8, 0–255), but mavlink 0.17.1's bundled common.xml
            // ends GPS_RAW_INT's extension fields at `yaw`, so the generated GPS_RAW_INT_DATA has
            // no such field and there is nothing to parse here yet. The payload type
            // (`GpsJammingData`, scheduler::telemetry) and the frontend `telemetry-gps-jamming`
            // listener + GPS-widget indicator already exist with an honest no-data state; when a
            // crate bump exposes the field, emit it here as
            // `GpsJammingData { jamming_indicator: Some(gps.jamming_indicator) }`.
        }
        MavMessage::GPS2_RAW(gps) => {
            on_gps_receiver(RawGps {
                data: GpsReceiverData {
                    id: 1,
                    fix_type: unified_fix(gps.fix_type),
                    fix_raw: gps.fix_type as u8,
                    num_sat: gps.satellites_visible,
                    hdop: (gps.eph != u16::MAX).then(|| gps.eph as f64 / 100.0),
                    lat: gps.lat as f64 / 1e7,
                    lon: gps.lon as f64 / 1e7,
                    alt_msl: gps.alt as f64 / 1000.0,
                    vdop: (gps.epv != u16::MAX).then(|| gps.epv as f64 / 100.0),
                    h_acc_m: (gps.h_acc > 0).then(|| gps.h_acc as f64 / 1000.0),
                    v_acc_m: (gps.v_acc > 0).then(|| gps.v_acc as f64 / 1000.0),
                    speed_ms: (gps.vel != u16::MAX).then(|| gps.vel as f64 / 100.0),
                    course_deg: (gps.cog != u16::MAX).then(|| gps.cog as f64 / 100.0),
                    yaw_deg: gps_yaw_deg(gps.yaw),
                },
                ground_speed: gps.vel as f64 / 100.0,
                course: gps.cog as f64 / 100.0,
                at: std::time::Instant::now(),
            }, fused, app_handle, recorder);
        }

        // ── SYS_STATUS → telemetry-analog (battery) ────────────────
        MavMessage::SYS_STATUS(sys) => {
            // Estimate cell count from voltage (3.0–4.2V per cell)
            let voltage_v = sys.voltage_battery as f64 / 1000.0; // mV → V
            let cell_count = if voltage_v > 0.5 {
                ((voltage_v / 3.7).round() as u8).max(1)
            } else {
                0
            };

            analog.voltage = voltage_v;
            analog.current = sys.current_battery as f64 / 100.0; // cA → A
            analog.power = analog.voltage * analog.current;
            analog.cell_count = cell_count;
            if sys.battery_remaining >= 0 {
                analog.battery_percentage = sys.battery_remaining as u8;
            }

            let _ = app_handle.emit("telemetry-analog", &analog.to_analog_data());
            crate::link_status::on_analog(&analog.to_analog_data());
            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() { r.on_analog(&analog.to_analog_data()); }
            }

            // Per-sensor hardware health from the standard MAVLink sensor bitmasks. We map to the
            // same 0=NONE / 1=OK / 3=UNHEALTHY model MSP_SENSOR_STATUS uses (3-state: "enabled" is
            // intentionally ignored — a not-present sensor is simply hidden in the header bar).
            use ::mavlink::ardupilotmega::MavSysStatusSensor as Sns;
            let present = sys.onboard_control_sensors_present;
            let health = sys.onboard_control_sensors_health;
            let s3 = |bit: Sns| -> u8 {
                if !present.contains(bit) { 0 } else if health.contains(bit) { 1 } else { 3 }
            };
            // Pre-arm readiness: ArduPilot/PX4 publish the prearm-check result via the PREARM_CHECK bit
            // (enabled = checks active, health = all passed) — the same signal QGC/MP use for "Ready to
            // Fly". 0=unknown (bit absent), 1=ready, 2=blocked. Authoritative + 1 Hz, unlike the periodic
            // "PreArm: …" STATUSTEXT (which we keep only for the human-readable tooltip detail).
            let enabled = sys.onboard_control_sensors_enabled;
            let prearm = {
                let bit = Sns::MAV_SYS_STATUS_PREARM_CHECK;
                if !enabled.contains(bit) { 0 } else if health.contains(bit) { 1 } else { 2 }
            };
            let sensor_data = SensorStatusData {
                gyro: s3(Sns::MAV_SYS_STATUS_SENSOR_3D_GYRO),
                acc: s3(Sns::MAV_SYS_STATUS_SENSOR_3D_ACCEL),
                mag: s3(Sns::MAV_SYS_STATUS_SENSOR_3D_MAG),
                baro: s3(Sns::MAV_SYS_STATUS_SENSOR_ABSOLUTE_PRESSURE),
                gps: s3(Sns::MAV_SYS_STATUS_SENSOR_GPS),
                rangefinder: s3(Sns::MAV_SYS_STATUS_SENSOR_LASER_POSITION),
                pitot: s3(Sns::MAV_SYS_STATUS_SENSOR_DIFFERENTIAL_PRESSURE),
                opflow: s3(Sns::MAV_SYS_STATUS_SENSOR_OPTICAL_FLOW),
                prearm,
                // The FC's own "RC input valid" flag. ArduPilot sets RC_RECEIVER health for any live RC
                // source, incl. a MAVLink-RC override (SIYI) with no serial RX — a far more robust
                // "transmitter present" signal than the receiver RSSI (which such links leave at 255).
                rc_receiver: s3(Sns::MAV_SYS_STATUS_SENSOR_RC_RECEIVER),
            };
            let _ = app_handle.emit("telemetry-sensor-status", &sensor_data);
        }

        // ── VFR_HUD → telemetry-airspeed ───────────────────────────
        // Altitude is intentionally NOT emitted here: VFR_HUD.alt is MSL, but the altitude widget +
        // recorder expect the relative (above-home) value. GLOBAL_POSITION_INT owns altitude
        // (relative_alt) and vario (vz); VFR_HUD only contributes airspeed.
        MavMessage::VFR_HUD(hud) => {
            let airspeed = AirspeedData {
                airspeed: hud.airspeed as f64, // m/s
            };
            let _ = app_handle.emit("telemetry-airspeed", &airspeed);

            // Throttle output (0–100%). MAVLink has no live uptime/flight-time in this message — those
            // stay 0 here (the frontend seeds its flight timer elsewhere); only throttle is meaningful.
            let misc2 = Misc2Data {
                throttle_pct: hud.throttle.min(100) as u8,
                auto_throttle: false,
                uptime_s: 0,
                flight_time_s: 0,
            };
            let _ = app_handle.emit("telemetry-misc2", &misc2);

            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() { r.on_airspeed(&airspeed); r.on_misc2(&misc2); }
            }
        }

        // ── NAMED_VALUE_FLOAT → telemetry-aoa (Tailwind) ───────────
        // ArduPilot sends angle-of-attack / sideslip as named floats ("AOA", "SSA", degrees)
        // when an airspeed sensor is fitted. Everything else with this message id is ignored.
        MavMessage::NAMED_VALUE_FLOAT(nvf) => {
            let name = nvf.name.to_str().unwrap_or("");
            let data = match name {
                "AOA" => Some(AoaData { aoa_deg: Some(nvf.value as f64), ssa_deg: None }),
                "SSA" => Some(AoaData { aoa_deg: None, ssa_deg: Some(nvf.value as f64) }),
                _ => None,
            };
            if let Some(d) = data {
                let _ = app_handle.emit("telemetry-aoa", &d);
            }
        }

        // ── WIND → telemetry-wind ──────────────────────────────────
        // ArduPilot's EKF wind estimate. `direction` is the bearing the wind blows FROM (deg);
        // `speed` is horizontal m/s. PX4 sends the same estimate as WIND_COV below, and INAV has its
        // own MSP2_INAV_WIND from 10.0 on.
        MavMessage::WIND(w) => {
            let wind = WindData {
                direction_from_deg: w.direction as f64,
                speed_ms: w.speed as f64,
            };
            let _ = app_handle.emit("telemetry-wind", &wind);

            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() { r.on_wind(&wind); }
            }
        }

        // ── WIND_COV → telemetry-wind ──────────────────────────────────
        // PX4's wind estimate (it has no WIND, just as ArduPilot has no WIND_COV). `wind_x`/`wind_y`
        // are the north/east components of the wind *velocity* — the direction the air moves TOWARD —
        // so the bearing is turned around into the FROM convention `WindData` carries. Either field
        // reads NaN while the estimate is unknown.
        MavMessage::WIND_COV(w) => {
            let (north, east) = (w.wind_x as f64, w.wind_y as f64);
            if north.is_finite() && east.is_finite() {
                let wind = WindData {
                    direction_from_deg: (east.atan2(north).to_degrees() + 180.0).rem_euclid(360.0),
                    speed_ms: north.hypot(east),
                };
                let _ = app_handle.emit("telemetry-wind", &wind);

                if let Some(ref rec) = recorder {
                    if let Ok(mut r) = rec.lock() { r.on_wind(&wind); }
                }
            }
        }

        // ── RC_CHANNELS → RSSI (merged into analog state) + live channel µs (RC-control seed) ──
        MavMessage::RC_CHANNELS(rc) => {
            // Current RC channel µs, CH1..chancount — the RC-control engage seed reads the last value
            // (the MAVLink equivalent of MSP_RC; same `telemetry-rc-channels` event the seed listens to).
            let all = [
                rc.chan1_raw, rc.chan2_raw, rc.chan3_raw, rc.chan4_raw, rc.chan5_raw, rc.chan6_raw,
                rc.chan7_raw, rc.chan8_raw, rc.chan9_raw, rc.chan10_raw, rc.chan11_raw, rc.chan12_raw,
                rc.chan13_raw, rc.chan14_raw, rc.chan15_raw, rc.chan16_raw, rc.chan17_raw, rc.chan18_raw,
            ];
            let n = (rc.chancount as usize).clamp(1, all.len());
            let channels: Vec<u16> = all[..n].to_vec();
            let _ = app_handle.emit("telemetry-rc-channels", &channels);

            // rssi is 0–254 in RC_CHANNELS (255 = invalid), map to 0–1023 like INAV
            analog.rssi = (rc.rssi as u16) * 4;
            let _ = app_handle.emit("telemetry-analog", &analog.to_analog_data());
            crate::link_status::on_analog(&analog.to_analog_data());
            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() { r.on_analog(&analog.to_analog_data()); }
            }
            // RC link: ArduPilot/PX4 expose only the receiver RSSI over MAVLink (no LQ/SNR in a
            // standard field). Surface it as a normalized RSSI-only link for the RC Link widget.
            if rc.rssi != 255 {
                let ls = crate::scheduler::telemetry::LinkStatsData {
                    rssi_percent: Some((rc.rssi as f32) / 254.0 * 100.0),
                    ..Default::default()
                };
                let _ = app_handle.emit("telemetry-linkstats", &ls);
            }
        }

        // ── SERVO_OUTPUT_RAW → live servo outputs (Setup pages, .23) ──
        // Only port 0 (the main output bank) is surfaced; a second bank (outputs 17–32 on
        // large boards) has no consumer in the Setup pages yet. The message is in the reduced
        // stream config's ballast list, so it normally only flows while the Setup pages hold
        // it at a live rate via MAV_CMD_SET_MESSAGE_INTERVAL (see `mav_setup_streams`).
        MavMessage::SERVO_OUTPUT_RAW(so) => {
            if so.port == 0 {
                let outputs = [
                    so.servo1_raw, so.servo2_raw, so.servo3_raw, so.servo4_raw,
                    so.servo5_raw, so.servo6_raw, so.servo7_raw, so.servo8_raw,
                    so.servo9_raw, so.servo10_raw, so.servo11_raw, so.servo12_raw,
                    so.servo13_raw, so.servo14_raw, so.servo15_raw, so.servo16_raw,
                ];
                let _ = app_handle.emit("telemetry-servo-outputs", &outputs);
            }
        }

        // ── BATTERY_STATUS → per-instance battery (multi-battery) + primary into analog ───
        // ArduPilot/PX4 send one BATTERY_STATUS per configured monitor, keyed by `id`. Total pack
        // voltage is the sum of the non-0xFFFF entries in `voltages[]` (mV); current is cA, consumed
        // is mAh, remaining is %, temperature is centi-°C (INT16_MAX = invalid).
        MavMessage::BATTERY_STATUS(bat) => {
            let voltage = bat
                .voltages
                .iter()
                .filter(|&&v| v != u16::MAX)
                .map(|&v| v as f64)
                .sum::<f64>()
                / 1000.0;
            let current = if bat.current_battery >= 0 { bat.current_battery as f64 / 100.0 } else { 0.0 };
            let mah = if bat.current_consumed >= 0 { bat.current_consumed as u32 } else { 0 };
            let pct = if bat.battery_remaining >= 0 { bat.battery_remaining as u8 } else { 0 };
            let cell_count = if voltage > 0.5 { ((voltage / 3.7).round() as u8).max(1) } else { 0 };
            let temperature = if bat.temperature != i16::MAX { Some(bat.temperature as f64 / 100.0) } else { None };

            batteries.insert(bat.id, BatteryInstanceData {
                id: bat.id, voltage, current, mah_drawn: mah, percentage: pct, cell_count, temperature,
            });
            let list: Vec<BatteryInstanceData> = batteries.values().cloned().collect();
            let _ = app_handle.emit("telemetry-batteries", &list);

            // Primary monitor (id 0) also feeds the single-battery analog path (top bar / widgets).
            if bat.id == 0 {
                analog.mah_drawn = mah;
                if bat.current_battery >= 0 {
                    analog.current = current;
                    analog.power = analog.voltage * analog.current;
                }
                if bat.battery_remaining >= 0 {
                    analog.battery_percentage = pct;
                }
                let _ = app_handle.emit("telemetry-analog", &analog.to_analog_data());
            crate::link_status::on_analog(&analog.to_analog_data());
            }

            if let Some(ref rec) = recorder {
                if let Ok(mut r) = rec.lock() {
                    r.on_batteries(&list);
                    if bat.id == 0 { r.on_analog(&analog.to_analog_data()); }
                }
            }
        }

        // ── STATUSTEXT → mavlink-statustext ─────────────────────────
        MavMessage::STATUSTEXT(st) => {
            let text: String = st.text.iter().filter(|&&c| c != 0).map(|&c| c as char).collect();
            log::info!(
                "FC STATUSTEXT [sev={:?}]: {}",
                st.severity,
                text
            );
            let _ = app_handle.emit("mavlink-statustext", serde_json::json!({
                "severity": st.severity as u8,
                "text": text,
            }));
        }

        // ── EKF_STATUS_REPORT → telemetry-ekf-status ────────────────
        // Estimator health for the header EKF indicator. Mission-Planner-style thresholds on the
        // worst normalised variance: green < 0.5, amber 0.5–0.8, red ≥ 0.8. Flags escalate: a GPS
        // glitch forces red; an uninitialised filter or no absolute horizontal position forces at
        // least amber (CONST_POS_MODE is a deliberate no-GPS mode, so it does not count as a fault).
        MavMessage::EKF_STATUS_REPORT(ekf) => {
            use ::mavlink::ardupilotmega::EkfStatusFlags as Ekf;
            let flags = ekf.flags;
            let max_var = ekf
                .velocity_variance
                .max(ekf.pos_horiz_variance)
                .max(ekf.pos_vert_variance)
                .max(ekf.compass_variance);
            let mut status: u8 = if max_var >= 0.8 { 3 } else if max_var >= 0.5 { 2 } else { 1 };
            if flags.contains(Ekf::EKF_GPS_GLITCHING) {
                status = status.max(3);
            }
            if flags.contains(Ekf::EKF_UNINITIALIZED)
                || (!flags.contains(Ekf::EKF_POS_HORIZ_ABS) && !flags.contains(Ekf::EKF_CONST_POS_MODE))
            {
                status = status.max(2);
            }
            let _ = app_handle.emit("telemetry-ekf-status", serde_json::json!({
                "status": status,
                "max_variance": max_var,
                "flags": flags.bits(),
            }));
        }

        // ── PARAM_VALUE → telemetry-ekf-type (AHRS_EKF_TYPE only) ───
        // Reply to the one-shot AHRS_EKF_TYPE read issued on connect (see params.rs). 2 = EKF2,
        // 3 = EKF3; anything else is shown as a generic "EKF" label frontend-side.
        MavMessage::PARAM_VALUE(pv) => {
            let end = pv.param_id.iter().position(|&c| c == 0).unwrap_or(pv.param_id.len());
            let name: String = pv.param_id[..end].iter().map(|&c| c as char).collect();
            if name == "AHRS_EKF_TYPE" {
                let ekf_type = pv.param_value as i32;
                eprintln!("[MAVLINK-PARAM] AHRS_EKF_TYPE = {}", ekf_type);
                let _ = app_handle.emit("telemetry-ekf-type", serde_json::json!({
                    "ekf_type": ekf_type,
                }));
            } else if name == "Q_ENABLE" {
                // Q_ENABLE = 1 → QuadPlane (the mission planner upgrades the vehicle class to quadplane;
                // a plain plane reports FIXED_WING and Q_ENABLE = 0 / no param). See params.rs.
                *quadplane_seen = true; // got the answer → the loop stops re-probing
                let quadplane = pv.param_value as i32 >= 1;
                eprintln!("[MAVLINK-PARAM] Q_ENABLE = {} (quadplane={})", pv.param_value, quadplane);
                let _ = app_handle.emit("telemetry-vehicle", serde_json::json!({
                    "quadplane": quadplane,
                }));
                // Annotate the recorded fc_variant so replay/logbook show "QuadPlane" (it reports
                // MAV_TYPE_FIXED_WING, so the recorded variant would otherwise read plain ArduPlane).
                if quadplane {
                    if let Some(ref rec) = recorder {
                        if let Ok(mut r) = rec.lock() { r.set_quadplane(); }
                    }
                }
            } else if name == "LOG_BACKEND_TYPE" || name == "SDLOG_MODE" {
                // Logging backend (requested in connect_mavlink): ArduPilot bitmask 0 = none, PX4 mode
                // -1 = disabled. Lands in the stored FcInfo (the UAV Info panel's "Save to vehicle
                // library" reads `blackbox`) and reaches the frontend via telemetry-vehicle.
                let value = pv.param_value as i32;
                let blackbox = if name == "SDLOG_MODE" { value >= 0 } else { value != 0 };
                eprintln!("[MAVLINK-PARAM] {} = {} (blackbox={})", name, value, blackbox);
                if let Ok(mut info) = tauri::Manager::state::<crate::state::AppState>(app_handle).fc_info.lock() {
                    if let Some(i) = info.as_mut() { i.blackbox = Some(blackbox); }
                }
                let _ = app_handle.emit("telemetry-vehicle", serde_json::json!({
                    "blackbox": blackbox,
                }));
            }
        }

        _ => {
            // Log unhandled messages at trace level
            log::trace!("MAVLink msg_id={} from sysid={}", message.message_id(), header.system_id);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::{active_wp_from_mission_current, gps_yaw_deg};

    #[test]
    fn gps_yaw_sentinels() {
        assert_eq!(gps_yaw_deg(0), None, "not provided");
        assert_eq!(gps_yaw_deg(u16::MAX), None, "configured but not available");
        assert_eq!(gps_yaw_deg(36001), None);
        assert_eq!(gps_yaw_deg(1), Some(0.01));
        assert_eq!(gps_yaw_deg(27150), Some(271.5));
        assert_eq!(gps_yaw_deg(36000), Some(0.0), "north");
    }

    #[test]
    fn mission_current_numbering_per_autopilot() {
        assert_eq!(active_wp_from_mission_current(3, 9, false), 3);
        assert_eq!(active_wp_from_mission_current(0, 9, false), 0);
        assert_eq!(active_wp_from_mission_current(0, 6, true), 1);
        assert_eq!(active_wp_from_mission_current(4, 6, true), 5);
        assert_eq!(active_wp_from_mission_current(0, u16::MAX, true), 0);
        assert_eq!(active_wp_from_mission_current(u16::MAX, 6, true), 0);
    }
}
