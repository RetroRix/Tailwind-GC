<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<script module lang="ts">
  // Persisted across panel close/reopen (module scope outlives the component instance):
  // the last-entered values stick like the Vehicle Control panel's inputs.
  const savedInputs = { changeAlt: 50, changeSpeed: 10, loiterRad: 80, homeAlt: 0, servoPwm: 1500 };
</script>

<script lang="ts">
  // MP-style Actions panel (Tailwind .24) — Mission Planner's Actions tab as a fixed
  // grid in the Control tab: quick mode buttons, the four dropdown selectors with
  // their fire buttons, mission buttons, and the numeric-field commands. Every button
  // routes through the EXISTING vehicleControl plumbing (the same functions the
  // Vehicle Control panel, the pinned modes and the GET HOME widget use) — this panel
  // gathers, it does not re-implement. Live only on a MAVLink connection; INAV gets
  // the honest subset (Clear Track) with the rest disabled and labelled.
  import { t } from 'svelte-i18n';
  import PanelShell from '$lib/components/panel/PanelShell.svelte';
  import Button from '$lib/components/panel/Button.svelte';
  import HoldToConfirm from '$lib/components/panel/HoldToConfirm.svelte';
  import UnitStepper from '$lib/components/UnitStepper.svelte';
  import { autopilotSystem } from '$lib/stores/autopilotContext';
  import { arduVehicleClass, arduMission, arduMissionFcSynced, MAV_CMD_SHORT } from '$lib/stores/missionArdupilot';
  import { offeredModes, type MavMode } from '$lib/helpers/mavModes';
  import { fcModes } from '$lib/stores/fcModes';
  import { telemetry } from '$lib/stores/telemetry';
  import { connection } from '$lib/stores/connection';
  import type { InterfaceSettings } from '$lib/stores/settings';
  import {
    controlAvailable, isArmed, activeMode, busyAction, lastFeedback,
    setMode, arm, disarm, rtl, missionStart, missionRestart, missionSetCurrent,
    changeAlt, changeSpeed, setLoiterRadius, abortLanding,
    fireServo, fireRelay, clearRoi, setHomeHere,
    setMountMode, setHomeAlt, sendFcMessage, clearTrack,
  } from '$lib/controllers/vehicleControl';

  let {
    interfaceSettings,
    rcAvailable = false,
    onOpenRc = undefined,
  }: {
    interfaceSettings: InterfaceSettings;
    /** Desktop RC control tab is available (desktop + master switch) — gates the Joystick button. */
    rcAvailable?: boolean;
    onOpenRc?: () => void;
  } = $props();

  const sys = $derived($autopilotSystem);
  const cls = $derived($arduVehicleClass);
  const available = $derived($controlAvailable);
  // INAV speaks MAVLink for telemetry but accepts few of these commands; the panel is
  // honest about that instead of firing commands the FC will refuse or ignore.
  const inav = $derived(sys === 'inav');
  const fcOk = $derived(available && !inav);
  const allModes = $derived(offeredModes(sys, cls, $fcModes));
  const autoMode = $derived(allModes.find((m) => m.key === 'auto'));
  const loiterMode = $derived(allModes.find((m) => m.key === 'loiter'));
  const activeKey = $derived($activeMode?.key ?? '');
  const isFixedWing = $derived(cls === 'plane' || cls === 'quadplane');
  const inGuided = $derived($activeMode?.guided === true);
  const busy = (a: string) => $busyAction === a;
  const anyBusy = $derived($busyAction !== null);

  // ── Selectors (MP's left column) ──────────────────────────────────────────
  type DoActionId = 'servo' | 'relay' | 'roiNone' | 'home';
  let doAction = $state<DoActionId>('servo');
  let servoChannel = $state(1);
  let servoPwm = $state(savedInputs.servoPwm);
  let relayIndex = $state(0);
  let relayOn = $state(true);
  function fireDoAction() {
    if (!fcOk) return;
    if (doAction === 'servo') void fireServo(servoChannel, servoPwm);
    else if (doAction === 'relay') void fireRelay(relayIndex, relayOn ? 1 : 0);
    else if (doAction === 'roiNone') void clearRoi();
    else void setHomeHere();
  }

  // Set WP — same home-slot convention as the Vehicle Control panel: ArduPilot item 0
  // is home (displayed WP n → FC seq n), PX4 has no home slot (WP n → seq n−1). Only
  // offered while the working mission is in sync with the FC's.
  let setWpNum = $state(1);
  const wpCount = $derived($arduMission.length);
  const homeSlot = $derived(sys === 'px4' ? 0 : 1);
  function wpLabel(i: number): string {
    const wp = $arduMission[i];
    const short = wp ? (MAV_CMD_SHORT[wp.command] ?? '') : '';
    return short ? `WP ${i + 1} · ${short}` : `WP ${i + 1}`;
  }
  function fireSetWp() {
    const idx = setWpNum - 1;
    if (idx < 0 || idx >= wpCount) return;
    void missionSetCurrent(idx + homeSlot);
  }

  let modeKey = $state('');
  const selectedMode = $derived(allModes.find((m) => m.key === modeKey));
  function fireSetMode() { if (selectedMode) void setMode(selectedMode); }

  const MOUNT_MODES = [
    { value: 0, label: () => $t('mpActions.mountRetract') },
    { value: 1, label: () => $t('mpActions.mountNeutral') },
    { value: 2, label: () => $t('mpActions.mountMavlink') },
    { value: 3, label: () => $t('mpActions.mountRc') },
    { value: 4, label: () => $t('mpActions.mountGps') },
    { value: 5, label: () => $t('mpActions.mountSysid') },
  ];
  let mountMode = $state(1);

  // ── Numeric-field commands (MP's right column) ────────────────────────────
  let changeAltVal = $state(savedInputs.changeAlt);
  let changeSpeedVal = $state(savedInputs.changeSpeed);
  let loiterRadVal = $state(savedInputs.loiterRad);
  let homeAltVal = $state(savedInputs.homeAlt);
  $effect(() => {
    savedInputs.changeAlt = changeAltVal;
    savedInputs.changeSpeed = changeSpeedVal;
    savedInputs.loiterRad = loiterRadVal;
    savedInputs.homeAlt = homeAltVal;
    savedInputs.servoPwm = servoPwm;
  });
  // Seed Set Home Alt from the vehicle's current AMSL altitude once per connection —
  // the field-elevation correction is the usual intent, and the pilot edits from there.
  let homeAltSeeded = $state(false);
  $effect(() => {
    if ($connection.status !== 'connected') { homeAltSeeded = false; return; }
    if (!homeAltSeeded && $telemetry.fixType >= 2 && $telemetry.altMsl !== 0) {
      homeAltSeeded = true;
      homeAltVal = Math.round($telemetry.altMsl);
    }
  });

  // ── Message ───────────────────────────────────────────────────────────────
  let messageText = $state('');
  async function fireMessage() {
    const text = messageText.trim();
    if (!text || !fcOk) return;
    if (await sendFcMessage(text)) messageText = '';
  }

  const feedback = $derived($lastFeedback);
  function actionLabel(action: string): string { return $t(`control.action.${action}`, { default: action }); }
  function pickMode(m: MavMode | undefined) { if (m) void setMode(m); }
</script>

<PanelShell variant="compact" title={$t('mpActions.title')}>
  {#snippet body()}
    {#if !available}
      <div class="ap-notice">{$t('mpActions.notConnected')}</div>
      <div class="ap-row">
        <Button variant="standard" size="sm" full onclick={() => clearTrack()}>{$t('mpActions.clearTrack')}</Button>
      </div>
    {:else}
      <div class="ap">
        {#if inav}<div class="ap-notice">{$t('mpActions.inavNote')}</div>{/if}

        <!-- Arm / Disarm — state-reflecting; arming is hold-to-confirm, disarm a plain click. -->
        <div class="ap-armrow">
          <span class="ap-armstate" class:armed={$isArmed}>{$isArmed ? $t('mpActions.armed') : $t('mpActions.disarmed')}</span>
          {#if !$isArmed}
            <div class="ap-armbtn">
              <HoldToConfirm variant="danger" duration={1200} busy={busy('arm')} disabled={!fcOk} onconfirm={() => arm()}>
                {$t('mpActions.armHold')}
              </HoldToConfirm>
            </div>
          {:else}
            <div class="ap-armbtn">
              <Button variant="danger" full disabled={!fcOk || busy('disarm')} onclick={() => disarm()}>
                {$t('mpActions.disarm')}
              </Button>
            </div>
          {/if}
        </div>

        <!-- Quick modes: Auto / Loiter set the FC mode; RTL rides the same rtl() path
             as the GET HOME widget and the Vehicle Control panel. -->
        <div class="ap-row3">
          <Button variant="mode" size="sm" active={activeKey === 'auto'} disabled={!fcOk || !autoMode || anyBusy} onclick={() => pickMode(autoMode)}>Auto</Button>
          <Button variant="mode" size="sm" active={activeKey === 'loiter'} disabled={!fcOk || !loiterMode || anyBusy} onclick={() => pickMode(loiterMode)}>Loiter</Button>
          <div class="ap-hold">
            <HoldToConfirm variant="warning" busy={busy('rtl')} disabled={!fcOk} onconfirm={() => rtl()}>RTL</HoldToConfirm>
          </div>
        </div>

        <!-- Selectors (MP's left column) -->
        <section class="ap-sec">
          <div class="ap-selrow">
            <select class="ap-select" bind:value={doAction} disabled={!fcOk} aria-label={$t('mpActions.doAction')}>
              <option value="servo">{$t('mpActions.doServo')}</option>
              <option value="relay">{$t('mpActions.doRelay')}</option>
              <option value="roiNone">{$t('mpActions.doRoiNone')}</option>
              <option value="home">{$t('mpActions.doHome')}</option>
            </select>
            <Button variant="standard" size="sm" disabled={!fcOk || anyBusy} onclick={fireDoAction}>{$t('mpActions.doAction')}</Button>
          </div>
          {#if doAction === 'servo'}
            <div class="ap-subrow">
              <label class="ap-field"><span>{$t('mpActions.servoChannel')}</span>
                <input type="number" bind:value={servoChannel} min="1" max="16" step="1" disabled={!fcOk} />
              </label>
              <label class="ap-field"><span>{$t('mpActions.pwm')}</span>
                <input type="number" bind:value={servoPwm} min="800" max="2200" step="10" disabled={!fcOk} />
              </label>
            </div>
          {:else if doAction === 'relay'}
            <div class="ap-subrow">
              <label class="ap-field"><span>{$t('mpActions.relayIndex')}</span>
                <input type="number" bind:value={relayIndex} min="0" max="5" step="1" disabled={!fcOk} />
              </label>
              <label class="ap-field"><span>{$t('mpActions.relayOn')}/{$t('mpActions.relayOff')}</span>
                <select class="ap-select" bind:value={relayOn} disabled={!fcOk}>
                  <option value={true}>{$t('mpActions.relayOn')}</option>
                  <option value={false}>{$t('mpActions.relayOff')}</option>
                </select>
              </label>
            </div>
          {/if}

          <div class="ap-selrow">
            <select class="ap-select" bind:value={setWpNum} disabled={!fcOk || !$arduMissionFcSynced || wpCount === 0} aria-label={$t('mpActions.setWp')}>
              {#each Array(wpCount) as _, i}<option value={i + 1}>{wpLabel(i)}</option>{/each}
            </select>
            <Button variant="standard" size="sm" disabled={!fcOk || !$arduMissionFcSynced || wpCount === 0 || busy('setWp')} onclick={fireSetWp}>{$t('mpActions.setWp')}</Button>
          </div>
          {#if !$arduMissionFcSynced}<div class="ap-hint">{$t('mpActions.setWpHint')}</div>{/if}

          <div class="ap-selrow">
            <select class="ap-select" bind:value={modeKey} disabled={!fcOk} aria-label={$t('mpActions.setMode')}>
              <option value="">—</option>
              {#each allModes as m (m.key)}<option value={m.key}>{m.name}</option>{/each}
            </select>
            <Button variant="standard" size="sm" disabled={!fcOk || !selectedMode || anyBusy} onclick={fireSetMode}>{$t('mpActions.setMode')}</Button>
          </div>

          <div class="ap-selrow">
            <select class="ap-select" bind:value={mountMode} disabled={!fcOk} aria-label={$t('mpActions.setMount')}>
              {#each MOUNT_MODES as mm}<option value={mm.value}>{mm.label()}</option>{/each}
            </select>
            <Button variant="standard" size="sm" disabled={!fcOk || busy('setMount')} onclick={() => setMountMode(mountMode)}>{$t('mpActions.setMount')}</Button>
          </div>
        </section>

        <!-- Mission buttons -->
        <div class="ap-row">
          <Button variant="standard" size="sm" full disabled={!fcOk || busy('missionRestart')} onclick={() => missionRestart()}>{$t('mpActions.restartMission')}</Button>
          <Button variant="standard" size="sm" full disabled={!fcOk || busy('missionStart')} onclick={() => missionStart()}>{$t('mpActions.resumeMission')}</Button>
        </div>

        <!-- Numeric-field commands (MP's right column) -->
        <section class="ap-sec">
          <div class="ap-numrow">
            <UnitStepper bind:value={changeSpeedVal} kind="speed" settings={interfaceSettings} min={1} max={100} step={1} disabled={!fcOk} />
            <Button variant="standard" size="sm" disabled={!fcOk || busy('changeSpeed')} onclick={() => changeSpeed(changeSpeedVal, isFixedWing)}>{$t('mpActions.changeSpeed')}</Button>
          </div>
          <div class="ap-numrow">
            <UnitStepper bind:value={changeAltVal} kind="altitude" settings={interfaceSettings} min={1} max={5000} step={5} disabled={!fcOk || !inGuided} />
            <Button variant="standard" size="sm" disabled={!fcOk || !inGuided || busy('changeAlt')} title={inGuided ? '' : $t('mpActions.changeAltNeedsGuided')} onclick={() => changeAlt(changeAltVal)}>{$t('mpActions.changeAlt')}</Button>
          </div>
          {#if !inGuided}<div class="ap-hint">{$t('mpActions.changeAltNeedsGuided')}</div>{/if}
          <div class="ap-numrow">
            <UnitStepper bind:value={loiterRadVal} kind="length" settings={interfaceSettings} min={10} max={2000} step={10} disabled={!fcOk || !isFixedWing} />
            <Button variant="standard" size="sm" disabled={!fcOk || !isFixedWing || busy('setLoiterRadius')} title={isFixedWing ? '' : $t('mpActions.setLoiterFixedWing')} onclick={() => setLoiterRadius(loiterRadVal)}>{$t('mpActions.setLoiterRadius')}</Button>
          </div>
          {#if !isFixedWing}<div class="ap-hint">{$t('mpActions.setLoiterFixedWing')}</div>{/if}
          <div class="ap-numrow">
            <UnitStepper bind:value={homeAltVal} kind="altitude" settings={interfaceSettings} min={0} max={10000} step={5} disabled={!fcOk} />
            <Button variant="standard" size="sm" disabled={!fcOk || busy('setHomeAlt')} onclick={() => setHomeAlt(homeAltVal)}>{$t('mpActions.setHomeAlt')}</Button>
          </div>
        </section>

        <!-- Remaining MP buttons -->
        <div class="ap-row">
          <Button variant="standard" size="sm" full disabled={!fcOk || !isFixedWing || busy('abortLanding')} title={isFixedWing ? '' : $t('mpActions.abortFixedWing')} onclick={() => abortLanding()}>{$t('mpActions.abortLanding')}</Button>
          <Button variant="standard" size="sm" full onclick={() => clearTrack()}>{$t('mpActions.clearTrack')}</Button>
        </div>
        {#if !isFixedWing}<div class="ap-hint">{$t('mpActions.abortFixedWing')}</div>{/if}

        <div class="ap-msgrow">
          <input
            type="text"
            class="ap-msginput"
            bind:value={messageText}
            placeholder={$t('mpActions.messagePlaceholder')}
            maxlength="50"
            disabled={!fcOk}
            aria-label={$t('mpActions.message')}
            onkeydown={(e) => { if (e.key === 'Enter') void fireMessage(); }}
          />
          <Button variant="standard" size="sm" disabled={!fcOk || !messageText.trim() || busy('message')} onclick={fireMessage}>{$t('mpActions.message')}</Button>
        </div>

        {#if rcAvailable && onOpenRc}
          <div class="ap-row">
            <Button variant="data" size="sm" full onclick={onOpenRc}>{$t('mpActions.joystick')}</Button>
          </div>
        {/if}
      </div>
    {/if}
  {/snippet}

  {#snippet footer()}
    {#if feedback}
      <div class="ap-feedback" class:ok={feedback.ok} class:err={!feedback.ok}>
        <span class="ap-fb-action">{actionLabel(feedback.action)}</span>
        <span class="ap-fb-msg">{feedback.ok ? $t('control.ack.ok') : feedback.message}</span>
      </div>
    {/if}
  {/snippet}
</PanelShell>

<style>
  .ap { display: flex; flex-direction: column; gap: 10px; padding: 4px 2px; }
  .ap-notice {
    padding: 8px 10px; border-radius: 6px; font-size: 12px; line-height: 1.45;
    background: color-mix(in srgb, var(--warn, #d97706) 14%, transparent);
    color: var(--text);
  }
  .ap-armrow { display: flex; align-items: center; gap: 8px; }
  .ap-armstate { font-weight: 700; font-size: 12px; letter-spacing: 0.06em; color: var(--muted, #888); min-width: 74px; }
  .ap-armstate.armed { color: var(--danger, #dc2626); }
  .ap-armbtn { flex: 1; }
  .ap-row { display: flex; gap: 8px; }
  .ap-row3 { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 8px; align-items: stretch; }
  .ap-hold { display: flex; }
  .ap-hold > :global(*) { flex: 1; }
  .ap-sec { display: flex; flex-direction: column; gap: 7px; }
  .ap-selrow { display: grid; grid-template-columns: 1fr auto; gap: 8px; align-items: center; }
  .ap-numrow { display: grid; grid-template-columns: 1fr auto; gap: 8px; align-items: center; }
  .ap-subrow { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; }
  .ap-field { display: flex; flex-direction: column; gap: 3px; font-size: 11px; color: var(--muted, #888); }
  .ap-field input {
    width: 100%; box-sizing: border-box; padding: 5px 7px; border-radius: 5px;
    border: 1px solid var(--border, #444); background: var(--panel-input, transparent); color: var(--text);
    font-size: 12px;
  }
  .ap-select {
    width: 100%; box-sizing: border-box; padding: 5px 7px; border-radius: 5px;
    border: 1px solid var(--border, #444); background: var(--panel-input, transparent); color: var(--text);
    font-size: 12px; min-height: 28px;
  }
  .ap-hint { font-size: 11px; color: var(--muted, #888); line-height: 1.4; }
  .ap-msgrow { display: grid; grid-template-columns: 1fr auto; gap: 8px; align-items: center; }
  .ap-msginput {
    width: 100%; box-sizing: border-box; padding: 6px 8px; border-radius: 5px;
    border: 1px solid var(--border, #444); background: var(--panel-input, transparent); color: var(--text);
    font-size: 12px;
  }
  .ap-feedback {
    display: flex; gap: 8px; align-items: baseline; padding: 6px 9px; border-radius: 6px;
    font-size: 12px; line-height: 1.4;
  }
  .ap-feedback.ok { background: color-mix(in srgb, var(--ok, #16a34a) 14%, transparent); }
  .ap-feedback.err { background: color-mix(in srgb, var(--danger, #dc2626) 14%, transparent); }
  .ap-fb-action { font-weight: 600; white-space: nowrap; }
  .ap-fb-msg { overflow: hidden; text-overflow: ellipsis; }
</style>
