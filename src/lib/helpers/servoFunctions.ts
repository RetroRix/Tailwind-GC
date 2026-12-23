// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Rick Quast

// ArduPilot SERVOx_FUNCTION values for the Setup pages' function dropdown (.23). Written from
// ArduPilot's published output-function documentation and the firmware's own parameter
// metadata (@Values in SRV_Channel) — clean-room, not copied from any other ground station.
// Anything not listed still shows as its plain number ("Function 137") — never an invented
// label — and the dropdown always includes an output's current value even when unlisted here.

const BASE: Record<number, string> = {
  [-1]: 'GPIO',
  0: 'Disabled',
  1: 'RC Passthrough',
  2: 'Flap',
  3: 'Flap (auto)',
  4: 'Aileron',
  6: 'Gimbal Pan',
  7: 'Gimbal Tilt',
  8: 'Gimbal Roll',
  9: 'Gimbal Open',
  10: 'Camera Trigger',
  11: 'Release',
  12: 'Gimbal 2 Pan',
  13: 'Gimbal 2 Tilt',
  14: 'Gimbal 2 Roll',
  15: 'Gimbal 2 Open',
  16: 'Diff. Spoiler Left 1',
  17: 'Diff. Spoiler Right 1',
  18: 'Aileron With Input',
  19: 'Elevator',
  20: 'Elevator With Input',
  21: 'Rudder',
  22: 'Sprayer Pump',
  23: 'Sprayer Trigger',
  24: 'Flaperon Left',
  25: 'Flaperon Right',
  26: 'Ground Steering',
  27: 'Parachute',
  28: 'Gripper',
  29: 'Landing Gear',
  30: 'Engine Run Enable',
  31: 'Heli RSC',
  32: 'Heli Tail RSC',
  41: 'Motor Tilt',
  42: 'Motor Tilt Yaw',
  67: 'Ignition',
  68: 'Choke',
  69: 'Starter',
  70: 'Throttle',
  71: 'Tracker Yaw',
  72: 'Tracker Pitch',
  73: 'Throttle Left',
  74: 'Throttle Right',
  75: 'Tilt Motor Left',
  76: 'Tilt Motor Right',
  77: 'Elevon Left',
  78: 'Elevon Right',
  79: 'V-Tail Left',
  80: 'V-Tail Right',
  81: 'Boost Throttle',
  86: 'Diff. Spoiler Left 2',
  87: 'Diff. Spoiler Right 2',
  88: 'Winch',
  134: 'Output MIN PWM',
  135: 'Output TRIM PWM',
  136: 'Output MAX PWM',
};

function ranged(fn: number): string | null {
  if (fn >= 33 && fn <= 40) return `Motor ${fn - 32}`;
  if (fn >= 82 && fn <= 85) return `Motor ${fn - 73}`; // Motor 9–12
  if (fn >= 51 && fn <= 66) return `RCIN ${fn - 50}`;
  if (fn >= 94 && fn <= 109) return `Scripting ${fn - 93}`;
  if (fn >= 120 && fn <= 123) return `NeoPixel ${fn - 119}`;
  if (fn >= 140 && fn <= 155) return `RCIN ${fn - 139} (scaled)`;
  return null;
}

/** Display label for a SERVOx_FUNCTION value; unlisted values show their number. */
export function servoFunctionOptionLabel(fn: number): string {
  return BASE[fn] ?? ranged(fn) ?? `Function ${fn}`;
}

/** Every known function value, ascending, for the dropdown. */
export const SERVO_FUNCTION_OPTIONS: { value: number; label: string }[] = (() => {
  const values = new Set<number>(Object.keys(BASE).map(Number));
  for (let v = 33; v <= 40; v++) values.add(v);
  for (let v = 82; v <= 85; v++) values.add(v);
  for (let v = 51; v <= 66; v++) values.add(v);
  for (let v = 94; v <= 109; v++) values.add(v);
  for (let v = 120; v <= 123; v++) values.add(v);
  for (let v = 140; v <= 155; v++) values.add(v);
  return [...values]
    .sort((a, b) => a - b)
    .map((value) => ({ value, label: servoFunctionOptionLabel(value) }));
})();
