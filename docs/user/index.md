<p align="center" markdown>
  ![Tailwind Ground Control](assets/branding/tailwind-icon.png){ width="220" }
</p>

<p align="center" markdown>
**Go far. Get home.**
</p>

**Tailwind Ground Control (Tailwind GC)** is a modern, cross-platform ground control station for
**INAV**, **ArduPilot**, and **PX4** aircraft — planes, multirotors, VTOL, helicopters, rovers and
boats. It combines everything you expect from a GCS with a fast, intuitive interface and a few things
you won't find anywhere else — like a full 3D flight view, a fleet & battery manager, and live video
right next to the map.

![Tailwind Ground Control in 3D mode](assets/main_interface_3d.png)
/// caption
Tailwind Ground Control flying in 3D mode.
///

## What's new in Tailwind v1.1.0-tailwind.25

**The upstream 1.0.3 fix set, round two** — eight fixes ported from Kite GC's
release/1.0.x line:

-   **PX4 active waypoint and Set WP / Restart Mission** now number waypoints
    the PX4 way (no home slot), so the highlight and the jump-to-waypoint
    commands land on the item you mean.
-   **ArduPilot Rover / Boat "Set Reverse"** sends the real command
    (DO_SET_REVERSE, 194), and a mission upload containing a command the
    dialect doesn't know is refused up front instead of failing mid-upload.
-   **Mission distance and stats** follow the catalog's flight-path items — no
    phantom leg from 0°/0°, and VTOL and spline items count.
-   **`.waypoints` files carry the home line**, so Mission Planner and MAVProxy
    read the same home Tailwind planned.
-   **Terrain profile** of an ArduPilot mission no longer starts at 0/0 when
    the take-off has no coordinates.
-   **Passive telemetry detection**: stray marker bytes no longer outvote
    checksummed LTM / CRSF frames, and CRSF relay output carries heading as
    ±180°.
-   **Diagnostics log** masks the credentials in stream URLs, so a log shared
    for support never leaks a camera password.

## What's new in Tailwind v1.1.0-tailwind.24

**The Mission Planner Actions panel — now in the Control tab.** A fixed **Actions**
grid modelled on Mission Planner's Actions tab, gathering the one-click commands a
pilot reaches for in flight. Everything routes through Tailwind's existing, tested
command paths — the same mode-set, mission and guided functions behind the Vehicle
Control panel, the pinned modes and the GET HOME widget:

-   **Arm / Disarm** reflecting the vehicle's state — arming is hold-to-confirm,
    disarming a plain click.
-   **Quick modes Auto / Loiter / RTL** (RTL rides the same return-to-launch path as
    GET HOME), plus the four MP selectors with their fire buttons: **Do Action**
    (Set Servo, Set Relay, Clear ROI, Set Home Here — with the channel/PWM or relay
    fields the chosen action needs), **Set WP** (the FC's mission, home-slot aware),
    **Set Mode** (the FC's own mode list) and **Set Mount** (Retract / Neutral /
    MAVLink / RC / GPS Point / SysID mount modes).
-   **Restart Mission** and **Resume Mission**, and MP's numeric-field commands in
    your interface units: **Change Speed**, **Change Alt** (Guided only — it
    repositions the Guided target), **Set Loiter Radius** and **Set Home Alt**
    (fixed-wing where they apply; the panel disables them with the reason where
    they don't).
-   **Abort Landing**, **Message** (a short text sent to the flight controller),
    **Clear Track** (wipes the 2D map's position trail) and, on the desktop,
    **Joystick** — a jump straight to the RC control tab.
-   The panel sits alongside the user-built Action Buttons from .22 — fixed grid
    here, your own buttons there. On an INAV link the FC commands are disabled
    with an explanation (INAV accepts few of them); only Clear Track applies.

## What's new in Tailwind v1.1.0-tailwind.23

**Vehicle Setup — the Mission Planner setup pages, Tailwind-style.** A new **Setup** tab
for ArduPilot aircraft (upstream Kite has nothing like it), with both ways of working that
Mission Planner offers:

-   **The Radio Calibration wizard** — the guided path: center the sticks, move every
    stick, switch and dial to its extremes while Tailwind records the endpoints, then
    review the proposed `RCx_MIN` / `RCx_MAX` / `RCx_TRIM` as a diff before anything is
    written.
-   **Fully configurable Radio and Servo Outputs pages** — every value editable in place:
    per-channel Min/Max/Trim/Reversed with live receiver bars, the `RC_MAP` channel
    assignments, and per-output function (the full ArduPilot output-function list),
    Min/Max/Trim/Reversed with live output bars. The Radio page also carries a
    **Capture endpoints** helper that fills the fields from what your receiver actually
    sends — an aid, never a gate.
-   **Same guardrails on both paths:** writes only while disarmed, a review-and-confirm
    change list before anything is sent, and every write read back and verified against
    the flight controller's own echo before it counts as done. The pages can only write
    `RC_*` / `SERVO_*` setup parameters — enforced in the code — so the Parameters tab
    stays the general viewer it has always been.
-   **Honest limits:** on an INAV connection the Setup tab explains that INAV servo/mixer
    setup runs over MSP rules and isn't covered yet (PX4 likewise); while the tab is open
    it holds the RC and servo-output streams at 10 Hz for the live bars and restores the
    normal rates when you leave. Radio failsafe / flight-mode setup is a planned follow-on,
    not part of this release.

## What's new in Tailwind v1.1.0-tailwind.22

Five features from this week's rivals review (ArduDeck), rebuilt Tailwind-native:

-   **Terrain warning in the 3D view.** While a mission route is shown or the
    aircraft is flying toward a Guided target or waypoint, Tailwind now samples
    the terrain under the path ahead and compares it against the path altitude.
    If the terrain reaches the path — or comes within 25 m of it — a banner
    names the lowest clearance and the offending stretch is drawn on the 3D
    route in red or yellow. When terrain data isn't loaded for the path, the
    banner says exactly that instead of staying silent: no data never reads as
    "all clear".
-   **Action Buttons panel (Control tab).** Build your own buttons — fire a
    servo output to a PWM, switch a relay, change flight mode, or burst an RC
    channel override (about 3 s, then the receiver takes the channel back) —
    and fire them with one tap. Buttons are yours: the panel starts empty and
    everything you add is kept between sessions. If the autopilot is currently
    driving a button's servo or relay output itself (a motor, a gimbal, …),
    the button carries a warning badge, so a tap never silently fights the FC.
-   **Mission-Planner-style map lines, each with its own switch** (Settings →
    Map): a heading line and a track (course) line ahead of the aircraft, a
    dashed line to the Guided target or active waypoint labelled with nav
    bearing and ETA, the position trail, and a line back home. Heading, track,
    target and trail are on by default; the home line is off until you ask for
    it.
-   **Set ROI from the map.** Right-click the 2D map → "Set ROI here" and the
    camera/gimbal points at that spot (ArduPilot DO_SET_ROI), with an amber
    marker on the map. "Clear ROI" in the same menu releases it.
-   **Multi-feed video.** The Video panel now takes three extra RTSP feeds
    (feeds 2–4) beside the primary one, and the new multi-feed window shows
    them together: single, side-by-side, quad or picture-in-picture. Extra
    feeds decode through the same MJPEG path as the classic video engine, start
    when the window opens and stop when it closes. They are all off and
    unconfigured until you set them up. One honest limit: a primary feed
    running on the native video sink keeps rendering in the main video window
    and can't be composited into the grid — the cell says so instead of showing
    a black box.

## What's new in Tailwind v1.1.0-tailwind.21

A maintenance release, ported from upstream Kite GC (PRs #376, #380, #381, #383,
#385, #393 and #404 — the full 1.0.3 fix set).

-   **INAV missions: a JUMP now shows and takes the number you see.** A JUMP entry
    displayed one waypoint number but uploaded another; it now uses the displayed
    number, and a jump whose target waypoint was removed falls back to a valid
    target instead of pointing nowhere.
-   **3D map: a double-clicked aircraft or traffic contact can be left again.**
    Cesium's built-in tracking held the camera and fought Tailwind's own camera
    modes (FPV could render black, a later zoom could fail). Clicking elsewhere,
    switching camera mode or returning to the 2D map now releases the track
    cleanly.
-   **Blackbox logs: the start time is no longer shifted twice.** INAV writes the
    header time with its UTC offset; the import applied the offset a second time.
-   **Flight replay: the track colour legend now follows your unit settings**
    instead of always showing the defaults.
-   **Airspace Manager: the OpenAIP overlay is off in the 1.x line.** OpenAIP
    removed the area query from its public API, so every request failed and the
    manager stayed empty. The provider is locked to "None" (a stored provider
    and key are kept untouched), and the Nearby list now says why it is empty.
    Upstream's replacement — loading OpenAIP per country with a disk cache —
    is a 2.0 feature, listed for a pick in the weekly report.
-   **Portable copies keep their RC profiles beside the executable**
    (`data/HID-Profiles`) instead of writing into the user profile.
-   **RC control: an Xbox controller over Bluetooth is now read through XInput.**
    Over Bluetooth LE the pad was listed but its readings never arrived; the
    XInput fallback now also fires in that case, with foreground and
    single-pad guards.

## What's new in Tailwind v1.1.0-tailwind.20

A one-fix maintenance release, ported from upstream Kite GC (PR #378).

-   **INAV missions: the RTH line now ends at home.** The dashed line of an RTH entry
    was drawn to waypoint 1 on the 2D and the 3D map. It now runs to the home
    reference — the "L" launch marker, which mirrors the flight controller's home
    position when one is set — and no line is drawn when there is no home reference.
    An RTH without landing is also labelled plainly "RTH" on the map and "Land: No"
    in the panel (the old "hover" wording did not fit fixed-wing aircraft).

## What's new in Tailwind v1.1.0-tailwind.19

One headline feature: plan missions *with* an AI assistant, without handing it the aircraft.

-   **The AI Agent Bridge.** Tailwind can now run a local MCP server (Settings → **AI Agent
    Bridge**, off by default, desktop only) that an AI assistant on the same computer —
    Claude or any other MCP client — connects to. The assistant can **read** what Tailwind
    knows: link state, live telemetry, the mission stored on the FC, the mission in the
    editor, geofences, the flight logbook, and the parameter list you downloaded (with the
    same plain-language readings the Parameters tab shows). And it can **draft**: place a
    mission into the editor from a waypoint list, generate a survey with Tailwind's own
    survey generator, or lay out a geofence in the fence editor — all as ordinary editor
    drafts you review on the map and upload manually, exactly as today.
-   **A hard safety boundary.** The bridge has no arm, takeoff, mode-change, mission-upload
    or parameter-write capability at all — asking for one is refused, in words. It listens
    on 127.0.0.1 only (never the network), every request needs a token generated on your
    computer (shown in Settings, regenerable), and a `🤖` chip in the status bar names the
    agent whenever one is connected. With no FC connected, reads answer honestly that
    there is no data. Full details and a worked example: the
    [AI Agent Bridge guide](guides/ai-agent-bridge.md).

## What's new in Tailwind v1.1.0-tailwind.18

The improvements batch: the full set from the November 23 upstream review, plus two
ideas borrowed from a rival ground station and built natively.

-   **Your video, recorded with the flight.** The native RTSP stream can now be recorded to a
    Matroska file from arming to disarming, and the flight's replay plays the recording back in
    step with the log. Recordings live in one folder per flight, travel with a `.kflight` export
    (and come back on import), are offered for deletion with their flight, and a recording cut
    off by a crash is re-attached to the recovered flight.
-   **A Weather widget with wind at flight height.** The new widget shows the forecast wind at
    the altitude you actually fly, not just at the ground. During a flight the weather at the
    start point is recorded with the log, and the raw GPS receivers (position, fix, VDOP,
    accuracy, speed, course, dual-antenna yaw) are recorded and shown in the replay — DataFlash
    and ULog imports fill in the same receiver data.
-   **The flight database is manageable.** Changing the database folder moves the database with
    it (or starts a new one, or opens the one already there — with an upgrade prompt when its
    format is older and a clear stop when it is newer). The database can be exported and
    imported, and a pending format upgrade is shown — with its backup — before anything opens it.
-   **Missions: more formats, fewer surprises.** QGroundControl `.plan` files containing a
    Survey import as a generated mission; an INAV multi-mission loads as one library entry; the
    new `.kmission` file carries the mission together with its vehicle class. ArduPilot and PX4
    now offer the mission stored on the aircraft once per connection. Replay shows the guided
    (Fly Here) target the FC was steering to.
-   **Survey from your own waypoints.** One click in the polygon survey turns the current
    mission's waypoints into the survey area — no re-drawing corners you already placed.
-   **Altitude reference in one click.** The waypoint editor's altitude reference is now a
    three-way switch — Home / Sea / Terrain — instead of a click-to-cycle toggle, for INAV
    (with the physical-height conversion kept) and ArduPilot/PX4 frames alike.
-   **FrSky radio over Bluetooth.** A FrSky radio in Bluetooth trainer mode works as an RC
    input on the desktop, including PIN pairing for the older module; the session ends cleanly
    when its device disappears. Android gains the RadioMaster AX12 profile (internal ELRS).
-   **Faster, thriftier rendering.** The 2D map's direction lines, follow smoothing (20 fps in
    Power Saving), the 3D view's idle behaviour and tile pool, and the radar reference all cost
    less CPU and battery; map zoom buttons glide and repeat while held.

## What's new in Tailwind v1.1.0-tailwind.17

A maintenance batch ported from upstream Kite GC's 1.0.3 backports — fixes only, no new
features:

-   **QuadPlanes are recognised on every connect.** An ArduPilot QuadPlane (which reports
    itself as a plain fixed-wing) is now detected reliably and shown as the VTOL it is,
    instead of depending on the timing of a one-off answer during connect. The same fix
    means the EKF-type answer given at connect is no longer lost.
-   **Mission editing is safer.** Switching mission tabs keeps your flags and altitude
    mode; fly-by-home is no longer treated as the end of a mission; `.plan` files keep
    their firmware; upload messages count all tabs. An AGL waypoint whose terrain data is
    missing is never silently sent as a relative altitude, switching the altitude mode
    keeps the number when it can't convert, and INAV waypoints now move together with
    their modifier waypoints.
-   **Damaged `.tlog` files import better.** Import cuts records by their real frame
    length and resynchronises after damage instead of losing the rest of the log.
-   **The 3D follow camera no longer spins** a full turn when the heading crosses north.
-   **RC control stops with its input device.** If the gamepad or stick device behind an
    RC session disappears, the session ends instead of holding the last inputs; engaging
    without an input device is refused.
-   **Passive telemetry (CRSF) altitude fixes.** INAV's two CRSF altitude layouts are told
    apart by the frame, an altitude that matches the terrain at arming is recorded as MSL,
    and the altitude reference of a passive link survives a reconnect.
-   **ADS-B: adsb.lol is no longer a built-in source.** The built-in online feed is now
    adsb.fi (still opt-in, on its current v3 endpoint); a provider that answers with a
    rate limit and a wait time pauses the feed instead of being hammered. adsb.lol can
    still be added as a custom provider.

## What's new in Tailwind v1.1.0-tailwind.16

Six improvements ported from upstream Kite GC's development line, plus four additions of
Tailwind's own:

-   **Native RTSP is the default video path.** The built-in RTSP client (no helper process)
    is now the standard on desktop; existing installs switch over once, automatically, and
    the classic MediaMTX/ffmpeg path stays available as a fallback.
-   **The screen stays awake while armed.** On phone, tablet and desktop alike, the display
    no longer sleeps mid-flight while the vehicle is armed (and under the other awake rules:
    a feed whose arming state is unknown, a continuous raw recording, or the new *Stay awake
    without connection* setting).
-   **Two GPS receivers, shown properly.** With a dual-GPS ArduPilot setup the GPS widget
    cycles between the fused EKF view and each receiver's own fix, sats and HDOP, the
    Telemetry API reports both receivers, and the GPS sensor tile goes amber when either
    receiver is below a 3D fix.
-   **RC control is desktop-only now.** The RC tool and its Settings switch no longer appear
    on phones or tablets.
-   **Rover, boat and sub quick actions fixed.** No more Land button on a rover or boat;
    ArduSub gets **Surface** instead of RTL/Land.
-   **Android update notices follow the install source.** A store installation is pointed at
    its store; a hand-installed APK (the normal Tailwind case) gets the GitHub release page.
-   **NO LINK no longer blanks the screen.** When the link drops, the last known position,
    heading and battery stay on screen, greyed, under a red **NO LINK** bar that counts the
    time since the last data arrived — and the 2D map keeps a grey marker on the last known
    position.
-   **Re-edit a Fly Here target in place.** Click the standing guided target (marker on the
    2D map, green point on the 3D map) to reopen its form with the current values and change
    altitude, speed, heading or loiter radius without re-picking the spot. The form now has
    a speed field, too.
-   **A Parameters panel.** A new tab (MAVLink connections only) downloads the flight
    controller's full parameter list and shows readable values — bitmask parameters name
    their set bits, enums show their label next to the number.
-   **QGroundControl `.params` files.** The same panel saves the list as a `.params` file and
    loads one back: differing values are listed and counted before anything is written,
    parameters the FC doesn't know are skipped, and writing is refused while armed.

## What's new in Tailwind v1.1.0-tailwind.15

A maintenance batch ported from upstream Kite GC — the 1.0.2 fixes and the first
2.0.0-beta fixes that apply to Tailwind's line. No new features; everything here is a
correction:

-   **GPS honesty.** A receiver reporting "no fix" is no longer shown as a 3D fix —
    the GPS widget tells the truth about what the receiver actually has.
-   **A lost link stays lost, quietly.** A dropped TCP connection is now recognised as
    a lost link instead of flooding the diagnostics log with the same read error, and
    a day's log file is capped at two files of 50 MB.
-   **Update check picks the highest version.** The pre-release and patch channels no
    longer compare against whichever release happens to be listed first.
-   **Map and 3D fixes.** Following an aircraft on the 2D map redraws the model far
    less often; with High-Resolution 3D off, coarser imagery is now used only on
    standard-density screens (on HiDPI and phones it made the 3D map blurrier — that
    correction to the .13 feature is in); the High-Resolution 3D switch shows its
    stored state; on Linux, map tiles no longer show bright seams.
-   **Phone and Android fixes.** Moving a widget in the phone's column now follows
    your finger; hold-to-confirm buttons let a vertical swipe scroll the panel past
    them; the survey confirmation is no longer clipped in Power Saving mode; and
    radio telemetry over Bluetooth LE no longer needs a serial profile.
-   **Location names keep to the limit.** Flight-log location lookups stay inside
    Nominatim's one-request-per-second policy (the spacing itself arrived with the
    .14 map search; this batch adds the weather timeout and the stale-selection
    guard that complete it).

## What's new in Tailwind v1.1.0-tailwind.14

Three improvements and a batch of fixes ported from upstream Kite GC's development line:

-   **Search the map.** The magnifier in the map's toolbar opens a search line: type a
    place name and press **Enter**, then pick from the matches — or type coordinates
    (for example `48.137154, 11.576124`) to jump straight there. The target button beside
    the line jumps to your own location, and the map drops a pin where you landed. On the
    phone, the search button sits at the top of the map's corner column.
-   **Guided "Fly Here" on the 3D map.** Clicking the terrain in the 3D view now opens
    the same Fly Here form as the 2D map — in every camera mode except FPV. The
    FC-confirmed target is drawn as a green point with a dashed line from the aircraft,
    and clicking your own aircraft or a radar contact never opens the form by accident.
-   **Radar receivers over the network.** Local ADS-B receivers and FormationFlight
    modules can now connect over **TCP** and **UDP** as well as serial — point Tailwind
    at a receiver on your network (the defaults are UDP 14551 for ADS-B, UDP 14552 for
    FormationFlight). Serial ports are also checked against the flight link, so radar
    and the flight controller can't silently claim the same port.
-   **Fixes.** Leaving FPV in the 3D view returns the free camera to a controllable
    viewpoint; on tablets the 2D map's buttons sit in the corner again; the Android
    background-service notification shows Tailwind's plane instead of a placeholder;
    panels no longer vanish after opening over native video in Power Saving mode; and
    the bottom dock now gives up only the width the video window actually takes.

## What's new in Tailwind v1.1.0-tailwind.13

Four improvements ported from upstream Kite GC's development line:

-   **Your own map by URL template.** Under **Custom Online Provider** (Settings) you can
    add a map as a tile URL template (`{z}`/`{x}`/`{y}`), test it in place, and then pick
    it like any built-in provider — on the 2D map, the 3D globe, the mission preview and
    the video backdrop. It sits alongside the folder-based custom maps from v1.1.0-tailwind.11
    and the Offline Maps panel.
-   **Settings in three tabs.** The Settings panel is reorganized into **Interface**,
    **Map** and **Data** tabs. Every setting from before is in its new home — nothing was
    removed.
-   **A healthier flight database.** **Compact Database** now runs in the background
    instead of freezing the app, and reports how much space it freed; unused space is
    also reclaimed quietly in the background between flights. Importing several log
    files at once now continues past one that can't be read.
-   **Lighter 3D.** With **High-Resolution 3D** off, the globe loads one imagery level
    coarser — less bandwidth and memory on modest hardware.

## What's new in Tailwind v1.1.0-tailwind.12

A maintenance release — four fixes ported from upstream Kite GC's 1.0.2 line:

-   **Custom maps are drawn at their real tile size.** A folder map's tile size (128, 256 or
    512 px) is detected automatically from a tile header, and the map is drawn at that size: a
    512 px map appears one map zoom higher with its labels at their intended size, a 128 px map
    one lower. The Debug Monitor's Custom maps tab shows the detected size. 256 px maps are
    unchanged.
-   **A page reload can no longer strand a connection.** In release builds the reload keys
    (F5, Ctrl/Cmd+R) are blocked — a reload used to restart only the frontend while the backend
    stayed connected, leaving no way to disconnect short of quitting. If Connect ever does meet
    such a leftover link, it now offers to close it and connect again; a flight being recorded
    on it is kept.
-   **Requests identify the app correctly.** Map tiles, terrain, weather, geocoding, ADS-B,
    OpenAIP and the helper-program downloads now send Tailwind's real app version in the
    User-Agent instead of hard-coded, stale ones.
-   **More complete translations** — several hundred French, Bulgarian and Chinese strings
    that previously showed in English are translated.
-   Documentation corrected: **Airspeed** and **Radar** are on by default (the settings
    reference and the radar guide said the opposite).

Get it: [Windows + all platforms](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.12) ·
[Android APK](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.12-android.1)

## What's new in Tailwind v1.1.0-tailwind.11

New: **custom maps — offline tiles from a local folder** (desktop). Point Tailwind at a folder
in Settings → Map → Custom map location, and every subfolder becomes a map in the Tile Provider
list, right after the built-in providers:

-   Tiles use the usual `Z/X/Y` folder layout (.png / .jpg / .jpeg / .webp, any tile size —
    256, 512, …) and work across the 2D map, the 3D globe, the mission preview and the video
    backdrop — with no internet, and without going through the online tile cache.
-   Gaps are filled gracefully: a missing tile is drawn from the nearest lower zoom, and one
    level below a map's lowest level still draws from its children.
-   Each map's covered area is framed on the map ("Show map area" in Settings), backed by a
    background scan whose result is cached next to the tiles as `.kite-coverage.json`; the
    Debug Monitor's Custom maps tab shows the scan details.
-   Desktop only — the entries are hidden on Android. 3D terrain still needs internet; only
    the imagery is local. MBTiles files are not supported yet.

Full walkthrough: [Custom maps](guides/custom-maps.md).

Get it: [Windows + all platforms](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.11) ·
[Android APK](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.11-android.1)

## What's new in Tailwind v1.1.0-tailwind.10

Hotfix: **the dark map works again.** CARTO's basemap servers now answer every *CartoDB Dark
Matter* tile with an "API KEY REQUIRED" image, so the dark map showed that text instead of a
map in every earlier version. The dark map is now **ESRI Dark Gray** — the same ESRI service
as the other maps, with its label layer on top:

-   If you had CartoDB Dark Matter selected, Tailwind switches you to ESRI Dark Gray by
    itself — nothing to do.
-   ESRI's dark tiles end at zoom level 16. Zoom in further and the map enlarges the zoom-16
    tiles instead of pulling the provider's "Map data not yet available" placeholders (the
    3D globe likewise stops at 16).

Verified in the running app before release: the dark map renders El Paso with labels, and at
maximum zoom it shows enlarged real tiles — no placeholder or "API KEY" tiles anywhere.

Get it: **[Windows](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.10)** ·
**[Android](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.10-android.1)**

## What's new in Tailwind v1.1.0-tailwind.9

Rick's three picks from upstream development, backported — the mode panel now shows what your
flight controller really offers, and Blackbox import loses its training wheels:

-   **The Control panel offers the modes your ArduPilot reports** — on ArduPilot 4.7+ the
    flight controller reports its own mode list, and the panel builds its grid from it: modes
    your firmware doesn't have disappear, custom and newer modes show up. Fixed-wing planes
    get a dedicated **Takeoff** button, QuadPlane gets its full landing set (QRTL, QLand,
    Loiter-to-Q-Land, AutoLand), and confirmation modes arm by hold-to-confirm. **Pinned modes
    keep working** — a pin for a mode the FC doesn't report drops out; with no reported list
    the built-in table is used exactly as before. The Debug Monitor gains an **FC modes** tab
    showing the reported list next to the panel's table. Older firmware and INAV unaffected.
-   **INAV Blackbox logs decode natively** — no more downloading the external
    `blackbox_decode` helper: the decoder is built in, imports are faster, and Blackbox logs
    now import on mobile too. The external tool remains as a fallback via the
    `TAILWIND_BLACKBOX_LEGACY=1` environment variable (the Settings decoder row only appears
    in that mode). The Log Viewer's record store is unchanged.
-   **Small stuff** — the second battery widget reads **BAT 2**; an empty network host field
    shows a faded **localhost** hint, and connecting with it empty (or typing "localhost")
    connects to this machine — handy for SITL.

Get it: **[Windows](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.9)** ·
**[Android](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.9-android.1)**

## What's new in Tailwind v1.1.0-tailwind.8

The upstream 1.0.2 maintenance wave, ported — no flight is lost to a failed save, and rover,
boat and submarine modes are finally named (and sent) correctly:

-   **A flight whose save fails is kept, not dropped** — saving a recorded flight used to
    consume the session: if the write to the logbook failed (database busy with a long import,
    disk full), the flight silently vanished. Now a failed save keeps the recording and
    protects its temp file; the post-flight summary shows the error with a **Retry** button.
    The same protection covers the "connection lost" save, the startup recovery prompts, and
    the automatic save on re-arm. (Porting this also surfaced and fixed a bug in Tailwind's
    own crash recovery: summarizing a recovered session could fail against its temp database.)
-   **ArduSub gets its own mode table; Rover / Boat / Sub modes named correctly** — surface
    and underwater vehicles were classified with the Copter mode table (a Rover *Hold* showed
    as "Guided", a Sub *Manual* as "Avoid ADSB"), and the Sub's mode buttons sent Rover
    numbers. Mode names, the mode grid and the S.Port passthrough decoder now follow the
    actual vehicle. Copter also gains mode 28 *Turtle*; Plane gains 16 *Initialising* and
    26 *Autoland*.
-   **`.tlog` import and Log Viewer follow the first autopilot only** — on a telemetry link
    shared by several vehicles, only the first autopilot's frames make up the flight; another
    vehicle's positions and attitudes no longer interleave into one garbled track.
-   **Dialog fix** — confirm dialogs (vehicle delete, survey truncation) no longer show two
    **Cancel** buttons.

Get it: **[Windows](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.8)** ·
**[Android](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.8-android.1)**

## What's new in Tailwind v1.1.0-tailwind.7

The rivals release — the best ideas from the other ground stations, built into Tailwind:

-   **Survey patterns, finished** — draw the survey polygon by **clicking on the map**, fly it as a
    **crosshatch** (both directions) as well as a grid, compute line spacing from your **camera**
    (sensor + focal length + overlap), and append to the mission or replace it. A new **Terrain**
    tab profiles the ground under the whole mission and can **rewrite waypoint altitudes to hold
    the clearance you set** over high ground — raising only, never lowering.
-   **NTRIP / RTK corrections** — a built-in NTRIP client (**Settings → Connection**) streams RTCM
    corrections from your caster and forwards them to the aircraft over MAVLink. No second app
    babysitting the RTK feed.
-   **Traffic on the map** — ADS-B targets show **callsign + altitude** right on the 2D map, the
    flight controller's own ADS-B-in over the main link is displayed too, and an optional
    **internet traffic feed (adsb.fi)** — off by default — adds surrounding traffic tagged **NET**.
-   **Log Viewer** — open any ArduPilot **`.bin`** or **`.tlog`**, graph **any logged field**, see
    the track coloured by flight mode, and **replay** the flight with a scrubbing playhead.
-   **FPV video (wfb-ng)** — a new video source listens for **RTP/H.264 on UDP 5600** (the
    wfb-ng/OpenHD receive contract), with a **ground-rendered OSD** that stays readable while the
    picture breaks up and a **link-health strip** graphing bitrate, RTP loss and telemetry signal.
-   **Connection presets** — one-click **DroneBridge (ESP32)** and **ExpressLRS MAVLink** presets
    in the connection bar. The GPS widget also gains a **JAM** readout for GPS jamming level when
    the firmware provides it (a dash when it doesn't).

Get it: **[Windows](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.7)** ·
**[Android](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.7-android.1)**

## What's new in Tailwind v1.1.0-tailwind.6

Caught up with the upstream Kite GC fixes — the app is more honest about dead links and GPS quality, and ArduPilot editing stops fighting you:

-   **Link honesty** — if the flight controller goes quiet on an open link, the status bar says
    **"Reconnecting…"** after 3 s instead of sitting silent; a real transport loss tears the
    connection down cleanly, and a UDP peer's "port unreachable" counts as a stall, not a lost link.
-   **One GPS fix scale** — fix quality (0 none / 1 2D / 2 3D / 3 DGPS-RTK) is now the same on
    every link, and the ground station's own location falls back to the FC's home instead of being
    captured from the aircraft's first fix.
-   **ArduPilot mission editor** — leaving the mission tab ends ArduPilot edit mode, the waypoint
    popup no longer pans the waypoint under the side panel, and the raw-telemetry popup stops
    mislabelling an ArduPilot link as INAV.
-   **Fence / rally / geozone saves** — only changed parameters are written (a parameter the FC
    doesn't take is now a warning, not a failed save), and a failed save is shown under the Save
    button instead of failing silently.
-   **Quieter system messages** — the status feed defaults to **Warning** and above; a new
    **Debug** level surfaces the firmware's developer chatter when you're troubleshooting.
-   **Android log sharing** — "Share log file" lists the per-day log files so you can share exactly
    the right day's log. **SITL managers** (in `tools/simulators/`) run ArduPilot and INAV SITL
    without Mission Planner, for bench-testing without the real airframe.

Get it: **[Windows](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.6)** ·
**[Android](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.6-android.1)**

## What's new in Tailwind v1.1.0-tailwind.5

Four additions aimed at one goal — Tailwind as your all-in-one ground station:

-   **Offline Maps** — download a map area around your flying site before you lose signal, watch its
    coverage, and share it as a **.mappack** file. → [Offline Maps guide](guides/offline-maps.md)
-   **AOA widget** — a fixed-wing stall instrument with a colour stall scale, flashing **STALL** and
    **LOW SPD** warnings (needs an airspeed sensor). → [Telemetry & display](guides/telemetry-and-display.md)
-   **Pinned flight modes** — your go-to modes as one-tap buttons in the status bar.
    → [Vehicle control](guides/vehicle-control.md#pinned-flight-modes)
-   **USB auto-connect** — plug in a Cube or Pixhawk and Tailwind connects by itself.
    → [Connecting](guides/connecting.md#usb-auto-connect)

Get it: **[Windows](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.5)** ·
**[Android](https://github.com/RetroRix/Tailwind-GC/releases/tag/v1.1.0-tailwind.5-android.1)**

## Highlights

<div class="grid cards" markdown>

-   :material-cube-scan:{ .lg .middle } **Immersive 3D flight view**

    ---

    A full 3D globe with real terrain, your aircraft and track in 3D, a 3D mission overlay, an FPV
    cockpit camera, and real-time day/night lighting — switch between 2D and 3D seamlessly.

-   :material-quadcopter:{ .lg .middle } **One GCS for INAV, ArduPilot & PX4**

    ---

    Plan, fly, and log across all three autopilots with a consistent interface — including passive
    (listen-only) and relay link modes.

-   :material-warehouse:{ .lg .middle } **Fleet, Battery & Mission managers**

    ---

    Keep a library of your aircraft and batteries with full build sheets and lifetime stats, and a
    reusable mission library — all linked to your flight log.

-   :material-flash:{ .lg .middle } **Fast & intuitive**

    ---

    A performance-oriented interface with dockable widgets and panels that remembers your layout, so
    the focus stays on flying.

</div>

## Supported setups

- **Autopilots:** INAV (7.0+), ArduPilot, and PX4.
- **Aircraft:** fixed-wing, flying-wing, VTOL, multirotor, helicopter, rover, boat.
- **Connections:** USB / serial, Bluetooth (SPP & BLE), TCP, and UDP.
- **Link modes:** live control link, **passive** listen-only telemetry, or a **relay** that
  re-broadcasts to other ground stations.

## The essentials

Everything you'd expect from a ground station:

- **Live telemetry & HUD** — attitude, altitude, speed (incl. airspeed), a compass with wind and
  ground-track indicators, GPS/sensor health, link quality, and flight-mode display.
- **Customisable widget dashboard** — drag-and-drop flight widgets docked to the side and bottom.
- **2D moving map** — your aircraft, track, home and mission, with heading-up mode and day/night
  shading.
- **Mission planning** — create, upload, download and edit missions; undo/redo; survey-pattern
  generator; terrain-following / AGL waypoints.
- **[Vehicle control](guides/vehicle-control.md)** — arm/disarm, flight-mode changes, takeoff/RTL/loiter and more (ArduPilot/PX4).
- **Comfort** — a multi-language interface (English, German, French, Chinese and Bulgarian; more
  community translations welcome) and
  persistent window, layout and settings between sessions.

## What makes Tailwind special

- **Full 3D mode** — Cesium 3D globe with real terrain, a unified 3D mission overlay, an FPV cockpit
  camera with a conformal HUD, and live day/night lighting.
- **Terrain awareness** — AGL (above-ground) waypoints, a terrain-profile analysis for your mission,
  and live *terrain radar* / AGL widgets in flight.
- **Flight Logbook** — a full flight logbook no other GCS offers: automatic recording with replay,
  plus import of INAV blackbox, **ArduPilot Dataflash**, MAVLink `.tlog`, and **MWPTools-compatible
  raw-MSP** logs — unified into one searchable flight history.
- **Fleet (Vehicle) Manager** — a build sheet per aircraft (airframe, propulsion, FC, sensors, photo)
  with lifetime statistics and records, auto-linked to your flights; export/import as `.kvehicle`.
- **Battery Manager** — track each pack by serial: cycles, lifetime usage and health, with
  `.kbatt` export/import.
- **Mission Manager** — a searchable mission library shared across autopilots.
- **Safety suite** — geofences (ArduPilot/PX4), geozones (INAV), safe-home & fixed-wing autoland,
  airspace overlays (airports, controlled airspace, obstacles), and **foreign-vehicle radar** with
  ADS-B proximity & conflict alerts.
- **Live video** — low-latency RTSP video shown alongside (or behind) the map, with one-click
  map ⇄ video swapping.
- **Telemetry relay** — re-encode and forward live telemetry to other ground stations, handsets, or an
  antenna tracker.
- **RC control** — fly from the GCS with a gamepad/joystick (HID).
- **RF link analysis** — visualise signal quality to find the best antenna setup.

## Where to start

- New here? Begin with **[Installation](getting-started/installation.md)**, then your
  **[first connection](getting-started/first-connection.md)** and the
  **[quick tour](getting-started/quick-tour.md)**.
- Having trouble connecting? See **[Troubleshooting → Connection](troubleshooting/connection.md)**.

## Community

Questions, setups, flight videos — Tailwind Ground Control is built by
[RetroRix](https://github.com/RetroRix) and flies with the **Rick Squared** crew
(RC planes, FPV, PPC & PPG). Bugs and feature ideas go to GitHub:

[:fontawesome-brands-github: Tailwind GC on GitHub](https://github.com/RetroRix/Tailwind-GC){ .md-button .md-button--primary }

See **[Reporting a problem](troubleshooting/reporting-issues.md)** for what to include in a bug
report. Tailwind GC is based on the open-source [Kite GC](https://github.com/b14ckyy/Kite-GC) by
Marc Hoffmann — the original project's documentation and community are the upstream home of the
codebase Tailwind builds on.

---

Tailwind GC is free, open-source software (GPL-3.0-or-later).
