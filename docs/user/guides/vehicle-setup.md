# Vehicle Setup (ArduPilot)

The **Setup** tab is Tailwind's Mission-Planner-style setup area for ArduPilot aircraft:
a guided **Radio Calibration wizard** for anyone who wants to be walked through it, and
fully editable **Radio** and **Servo Outputs** pages for anyone who would rather set values
by hand. Both paths write through the same machinery, with the same guardrails.

!!! note "ArduPilot only, for now"
    INAV configures its servos and mixer over MSP rules — a different system that these
    pages don't cover yet; on an INAV connection the Setup tab says so and points you at
    INAV Configurator. PX4's actuator configuration is likewise not covered yet.

## The guardrails

- **Disarmed only.** Nothing is written while the aircraft is armed.
- **Review before write.** Edits collect into a change list at the bottom of the page —
  parameter, old value, new value. Writing takes one explicit confirmation, and the list
  is shown again in the confirmation dialog.
- **Read-back verification.** Every value is written with MAVLink `PARAM_SET` and only
  counts as done when the flight controller echoes the same value back. A value the FC
  clamps or rejects is reported with what the FC actually holds — never silently assumed.
- **Setup parameters only.** These pages can only ever write `RC_*` and `SERVO_*` setup
  parameters (enforced in the code, not just the UI). The general
  [Parameters](parameters.md) tab stays a viewer / `.params` file exchange.

Setup works from the downloaded parameter list — the same one the Parameters tab uses —
so every value shown is the value the FC actually holds. If you haven't downloaded it yet,
the Setup tab offers the download first. While the Setup tab is open, Tailwind holds the
`RC_CHANNELS` and `SERVO_OUTPUT_RAW` streams at 10 Hz so the bars move live, and restores
the normal stream rates when you leave.

## Radio page

One row per receiver channel (every channel the FC exposes `RC` parameters for):

- the **live value** and bar, with the configured Min..Max range shaded,
- editable **Min / Trim / Max** fields and a **Reversed** toggle,
- the control axis the channel drives (from `RC_MAP`), shown next to the channel number.

Below the channels, the **Channel mapping** section assigns which receiver channel drives
Roll, Pitch, Yaw, Throttle and the flight-mode channel (`RC_MAP_*`).

### Capture endpoints (helper)

**Capture endpoints** records the lowest and highest value each channel actually sends
while you move every stick, switch and dial to its extremes (shown as an orange band on
the bars). **Fill Min/Max from capture** drops the recorded endpoints into the fields, and
**Set trims from current** copies the live values into the Trim fields. Capturing only
fills fields — nothing is written until you review and apply the changes, and you can
always type values by hand instead.

## Radio Calibration wizard

**Radio Calibration wizard…** (top of the Radio page) is the guided version of the same
calibration:

1. **Center** — put every stick centered and every switch/dial at its middle (or normal
   flight) position, then confirm. Those values become the trims.
2. **Capture** — move every stick, switch and dial slowly to all of its extremes while
   Tailwind records the endpoints.
3. **Review** — the proposed `RCx_MIN` / `RCx_MAX` / `RCx_TRIM` values are shown as a
   diff against what the FC holds now. Channels that didn't move keep their current
   values. Confirming writes them with the same read-back verification as the pages.

Propellers off — calibration is a bench job.

## Servo Outputs page

One row per output the FC exposes (`SERVO1..N`):

- the **live output** bar (from `SERVO_OUTPUT_RAW`),
- a **Function** dropdown with the ArduPilot output-function list (motors, control
  surfaces, gimbals, RC passthrough, scripting, …). A function value Tailwind has no label
  for still shows as its number — never an invented name,
- editable **Min / Trim / Max** fields and a **Reversed** toggle.

!!! tip "Follow-on, not in this release"
    Radio failsafe and flight-mode channel setup are natural next pages for this area;
    they are deliberately not part of this first Setup release.
