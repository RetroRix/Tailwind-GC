# AI Agent Bridge

The **AI Agent Bridge** lets an AI assistant that runs on this computer — Claude, or any other
[MCP](https://modelcontextprotocol.io) client — work *with* you in Tailwind: it can read what
Tailwind knows and prepare mission work for you, while you stay in charge of the aircraft.

Think of it as a very capable planning partner sitting next to the ground station. You can say
things like *"look at where the plane is and draft a survey of the field north of the runway at
60 m with 30 m line spacing"* — the assistant reads the telemetry, builds the survey with
Tailwind's own generator, and the draft appears in the mission editor on the map. You review it,
adjust it, and upload it yourself, exactly as you do today.

## The safety boundary (read this first)

The bridge is **read + draft only**. By design, it has no way to:

- arm or disarm, take off, land, or trigger RTL / return-to-home,
- change flight modes,
- upload a mission (or anything else) to the flight controller,
- write or change a parameter,
- calibrate, reboot, or run motors.

Drafts land in Tailwind's **editors** — the mission editor, the survey result, the fence
editor's working copy — never on the aircraft. If an assistant ever asks the bridge for one of
the actions above, the bridge refuses and says why. Everything that flies the plane stays
behind your own clicks in Tailwind.

## Turning it on

**Settings → AI Agent Bridge** (desktop only; the bridge does not exist on phone/tablet
builds). It is **off by default**.

- **Port** — the MCP endpoint's port on this computer (default `27302`; the Telemetry API
  owns 27300/27301).
- The status line shows the endpoint once running, and **which agent is connected** while one
  is. The same information appears in the status bar at the bottom of the main window:
  a `🤖 AI agent: <name>` chip is visible whenever an agent is connected.
- **Access token** — every request must carry a token that Tailwind generates on this
  computer. It is shown in the settings row so you can paste it into your AI client's
  configuration. The token is stored only on this computer, in `agent-bridge-token.txt`
  next to the flight-log database. **Regenerate** replaces it — the old token stops working
  immediately.

The server listens on **127.0.0.1 only**. There is no network/LAN option: nothing off this
computer can reach it, token or not.

## Connecting an MCP client

The endpoint is streamable HTTP:

```
http://127.0.0.1:27302/mcp
Authorization: Bearer <the token from Settings>
```

A typical client configuration (JSON-style, as most MCP clients accept):

```json
{
  "mcpServers": {
    "tailwind": {
      "type": "streamable-http",
      "url": "http://127.0.0.1:27302/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

`GET http://127.0.0.1:27302/health` answers without a token and reports whether the bridge
is up and how many agents are connected — handy when troubleshooting.

## The tools

### Read tools

| Tool | What it returns |
| --- | --- |
| `get_link_state` | Whether an FC is connected, the protocol (MSP/MAVLink), FC variant + firmware version, and the port. |
| `get_telemetry` | A live snapshot: position, altitude (MSL + relative), speed, heading, battery, GPS fix/satellites, flight mode, armed state, wind and airspeed where the FC reports them. Groups the FC has not reported are listed as missing — never invented. |
| `get_fc_mission` | The mission **stored on the flight controller**, downloaded read-only. Reading it never changes your editor draft. |
| `get_editor_mission` | The mission currently in the editor (your working draft). |
| `get_geofences` | The fence editor's zones (inclusion/exclusion, polygon/circle, radius, return point). |
| `list_flights` | The flight logbook (most recent first, with duration, distance, battery use). |
| `get_flight` | One flight's full summary: times, craft, FC, start location, weather at start, max altitude/speed, distances, battery used, notes. |
| `get_parameters` | The parameter list **after you download it** in the Parameters tab — values with the same plain-language readings the panel shows. Optional name filter. |
| `get_app_info` | Tailwind version, the active editor, and a small settings summary (units, locale — never credentials). |

With no flight controller connected, telemetry and FC-mission reads answer with a clear
"no data" result instead of guessing — the assistant is told there is nothing to report.

### Draft tools (editor only)

| Tool | What it does |
| --- | --- |
| `draft_mission` | Replaces the editor's mission with a waypoint list (lat/lon, altitude + reference, speed, and waypoint / loiter / RTH / land actions). You see it on the map immediately. |
| `draft_survey` | Builds a survey over a polygon (3+ points) or a rectangle (centre + size) with Tailwind's survey generator — altitude, line spacing, speed, orientation — and places it in the editor. |
| `draft_fence` | Replaces the fence editor's working copy with new zones (inclusion/exclusion polygons, circles with a radius, optional return point). |

Every draft result reminds the assistant — and you — that the draft is **not** on the aircraft.
Uploading stays a manual step: review the draft on the map, then use the normal Upload button.

## A worked example

With the bridge on and a plane connected, a collaboration can look like this:

> **You:** "Check the plane, then draft a survey of the rectangle centred on the pits,
> 300 by 180 metres, at 60 m, 25 m spacing, flying 12 m/s."
>
> **Assistant:** *(calls `get_link_state`, `get_telemetry`)* "Connected to ArduPlane on
> COM6, disarmed, GPS 3D fix with 14 satellites, battery 16.2 V. Drafting the survey…"
> *(calls `draft_survey`)* "Done — 46 waypoints are in the mission editor. Nothing was sent
> to the plane. Review it on the map; if it looks right, upload it from Tailwind as usual."
>
> **You:** "Shift it 40 m north and make the spacing 20 m."
>
> **Assistant:** *(calls `draft_survey` again with the adjusted centre/spacing)* "Updated
> draft is in the editor — 58 waypoints."

The same flow works for hand-built missions ("draft a 4-waypoint loop around these points,
loiter 30 seconds at the third") and for fences ("draft an inclusion fence around the field,
plus a 100 m exclusion circle over the pits"). The assistant lays out exactly what you
describe — so describe carefully, and always check the result on the map before uploading.

## Troubleshooting

- **Client can't connect / 401.** The bridge is off, the port differs from the client's
  configuration, or the token is stale (regenerating invalidates the old one — update the
  client's configuration with the token shown in Settings).
- **"Port … is already in use" in Settings.** Another program (or a second Tailwind) holds
  the port — pick a different one (1024–65535) and update the client to match.
- **`get_parameters` says no download.** The bridge serves the list you downloaded in the
  **Parameters** tab; it never downloads on its own. Download there first, then ask again.
- **`get_editor_mission` looks stale for fences/parameters.** Those live in the frontend
  editors; the bridge syncs them continuously while Tailwind is open — give it a second
  after switching panels.
- **The 🤖 chip is showing but you didn't connect anything.** Any program on this computer
  with the token can connect. Regenerate the token to cut off whatever it was, and check
  which client holds the current one.

## Privacy notes

Everything stays on this computer: the endpoint is loopback-only, telemetry and missions
are served to your local client and nowhere else, and the settings summary the bridge can
read deliberately excludes credentials (no NTRIP passwords, no tokens, no accounts).
