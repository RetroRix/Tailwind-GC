<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<script lang="ts">
  // Action Buttons (Tailwind .22) — user-built one-tap outputs in the Control tab:
  // servo outputs (DO_SET_SERVO), relays (DO_SET_RELAY), flight modes, and momentary
  // RC channel overrides. Buttons are configured here, persisted in settings
  // (`actionButtons`), and fire ONLY on an explicit press — the same trust class as
  // the quick actions in MavCommandPanel. A button whose output the autopilot is
  // currently driving (per SERVOx_FUNCTION / RELAYx_FUNCTION) carries a warning
  // badge — see stores/actionButtons.ts.
  import { t } from 'svelte-i18n';
  import PanelShell from '$lib/components/panel/PanelShell.svelte';
  import Button from '$lib/components/panel/Button.svelte';
  import { settings, type ActionButtonDef, type ActionButtonKind } from '$lib/stores/settings';
  import { autopilotSystem } from '$lib/stores/autopilotContext';
  import { arduVehicleClass } from '$lib/stores/missionArdupilot';
  import { offeredModes } from '$lib/helpers/mavModes';
  import { fcModes } from '$lib/stores/fcModes';
  import {
    controlAvailable, busyAction, setMode, fireServo, fireRelay, fireRcOverride,
  } from '$lib/controllers/vehicleControl';
  import { actionConflicts, refreshActionConflicts } from '$lib/stores/actionButtons';
  import { connection } from '$lib/stores/connection';

  const buttons = $derived($settings.actionButtons ?? []);
  const modes = $derived(offeredModes($autopilotSystem, $arduVehicleClass, $fcModes));
  const available = $derived($controlAvailable);

  let editing = $state(false);
  let draft = $state<ActionButtonDef | null>(null);

  // Conflict badges follow the configured outputs + the connection (a fresh FC may
  // assign them differently). Single param reads only — see the store.
  $effect(() => {
    void $connection.status;
    void buttons;
    if (buttons.length) void refreshActionConflicts(buttons);
    else actionConflicts.set({});
  });

  function resolveMode(b: ActionButtonDef) {
    const name = b.modeName.trim().toLowerCase();
    return modes.find((m) => m.name.toLowerCase() === name || m.key.toLowerCase() === name) ?? null;
  }

  function press(b: ActionButtonDef): void {
    if (!available) return;
    if (b.kind === 'servo') void fireServo(b.channel, b.value);
    else if (b.kind === 'relay') void fireRelay(b.channel, b.value);
    else if (b.kind === 'rc') void fireRcOverride(b.channel, b.value);
    else {
      const m = resolveMode(b);
      if (m) void setMode(m);
    }
  }

  function kindSummary(b: ActionButtonDef): string {
    switch (b.kind) {
      case 'servo': return `SERVO${b.channel} → ${b.value} µs`;
      case 'relay': return `Relay ${b.channel} → ${b.value ? 'ON' : 'OFF'}`;
      case 'rc': return `RC${b.channel} → ${b.value} µs · ~3 s`;
      case 'mode': return `Mode: ${b.modeName}`;
    }
  }

  function newDraft(): ActionButtonDef {
    return { id: crypto.randomUUID(), label: '', kind: 'servo', channel: 5, value: 1500, modeName: '' };
  }

  function startAdd(): void {
    draft = newDraft();
    editing = true;
  }

  function startEdit(b: ActionButtonDef): void {
    draft = { ...b };
    editing = true;
  }

  function saveDraft(): void {
    if (!draft) return;
    const d: ActionButtonDef = {
      ...draft,
      label: draft.label.trim() || kindSummary(draft),
      channel: Math.round(draft.channel),
      value: Math.round(draft.value),
    };
    const exists = buttons.some((b) => b.id === d.id);
    settings.patch({
      actionButtons: exists ? buttons.map((b) => (b.id === d.id ? d : b)) : [...buttons, d],
    });
    draft = null;
    editing = false;
  }

  function removeButton(id: string): void {
    settings.patch({ actionButtons: buttons.filter((b) => b.id !== id) });
    if (draft?.id === id) { draft = null; editing = false; }
  }

  const KINDS: { id: ActionButtonKind; label: string }[] = [
    { id: 'servo', label: 'Servo output' },
    { id: 'relay', label: 'Relay' },
    { id: 'mode', label: 'Flight mode' },
    { id: 'rc', label: 'RC channel override' },
  ];
</script>

<PanelShell variant="compact" title={$t('actions.title')}>
  {#if buttons.length === 0 && !editing}
    <p class="ab-empty">{$t('actions.empty')}</p>
  {/if}

  <div class="ab-grid">
    {#each buttons as b (b.id)}
      {@const conflict = $actionConflicts[b.id]}
      {@const modeMissing = b.kind === 'mode' && available && !resolveMode(b)}
      <div class="ab-cell">
        <button
          class="ab-btn"
          class:conflict={!!conflict}
          disabled={!available || modeMissing || $busyAction !== null}
          title={conflict ?? kindSummary(b)}
          onclick={() => press(b)}
        >
          <span class="ab-label">{b.label}</span>
          <span class="ab-sub">{kindSummary(b)}</span>
          {#if conflict}<span class="ab-warn" title={conflict}>⚠ {$t('actions.drivenByAutopilot')}</span>{/if}
          {#if modeMissing}<span class="ab-warn">⚠ {$t('actions.modeUnavailable')}</span>{/if}
        </button>
        {#if editing}
          <div class="ab-cell-tools">
            <button class="ab-mini" onclick={() => startEdit(b)}>{$t('actions.edit')}</button>
            <button class="ab-mini danger" onclick={() => removeButton(b.id)}>{$t('actions.delete')}</button>
          </div>
        {/if}
      </div>
    {/each}
  </div>

  {#if !available}
    <p class="ab-note">{$t('actions.needConnection')}</p>
  {/if}

  <div class="ab-footer">
    <Button onclick={startAdd}>{$t('actions.add')}</Button>
    <Button onclick={() => { editing = !editing; if (!editing) draft = null; }}>
      {editing ? $t('actions.done') : $t('actions.edit')}
    </Button>
  </div>

  {#if editing && draft}
    <div class="ab-form">
      <label class="ab-field">
        <span>{$t('actions.label')}</span>
        <input type="text" bind:value={draft.label} placeholder="e.g. Drop servo" maxlength="40" />
      </label>
      <label class="ab-field">
        <span>{$t('actions.kind')}</span>
        <select bind:value={draft.kind}>
          {#each KINDS as k}<option value={k.id}>{k.label}</option>{/each}
        </select>
      </label>
      {#if draft.kind === 'servo' || draft.kind === 'rc'}
        <label class="ab-field">
          <span>{draft.kind === 'servo' ? $t('actions.channelServo') : $t('actions.channelRc')}</span>
          <input type="number" bind:value={draft.channel} min="1" max={draft.kind === 'servo' ? 16 : 18} step="1" />
        </label>
        <label class="ab-field">
          <span>{$t('actions.pwm')}</span>
          <input type="number" bind:value={draft.value} min="800" max="2200" step="10" />
        </label>
      {:else if draft.kind === 'relay'}
        <label class="ab-field">
          <span>{$t('actions.relayIndex')}</span>
          <input type="number" bind:value={draft.channel} min="0" max="5" step="1" />
        </label>
        <label class="ab-field">
          <span>{$t('actions.relayValue')}</span>
          <select bind:value={draft.value}>
            <option value={1}>ON (1)</option>
            <option value={0}>OFF (0)</option>
          </select>
        </label>
      {:else if draft.kind === 'mode'}
        <label class="ab-field">
          <span>{$t('actions.modeName')}</span>
          {#if modes.length}
            <select bind:value={draft.modeName}>
              <option value="">—</option>
              {#each modes as m}<option value={m.name}>{m.name}</option>{/each}
            </select>
          {:else}
            <input type="text" bind:value={draft.modeName} placeholder="GUIDED" maxlength="24" />
          {/if}
        </label>
      {/if}
      {#if draft.kind === 'rc'}
        <p class="ab-note">{$t('actions.rcHint')}</p>
      {/if}
      <div class="ab-footer">
        <Button onclick={saveDraft}>{$t('actions.save')}</Button>
        <Button onclick={() => { draft = null; }}>{$t('actions.cancel')}</Button>
      </div>
    </div>
  {/if}
</PanelShell>

<style>
  .ab-empty, .ab-note { font-size: 12px; opacity: 0.75; margin: 4px 0; }
  .ab-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(118px, 1fr)); gap: 6px; margin: 6px 0; }
  .ab-cell { display: flex; flex-direction: column; gap: 3px; }
  .ab-btn {
    display: flex; flex-direction: column; align-items: flex-start; gap: 1px;
    padding: 7px 9px; border-radius: 6px; cursor: pointer; text-align: left;
    border: 1px solid rgba(55, 168, 219, 0.45); background: rgba(55, 168, 219, 0.1); color: inherit;
  }
  .ab-btn:disabled { opacity: 0.45; cursor: default; }
  .ab-btn.conflict { border-color: rgba(230, 162, 60, 0.8); background: rgba(230, 162, 60, 0.12); }
  .ab-label { font-size: 12.5px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%; }
  .ab-sub { font-size: 10.5px; opacity: 0.7; white-space: nowrap; }
  .ab-warn { font-size: 10.5px; color: #e6a23c; white-space: normal; }
  .ab-cell-tools { display: flex; gap: 4px; }
  .ab-mini {
    flex: 1; font-size: 10.5px; padding: 2px 4px; border-radius: 4px; cursor: pointer;
    border: 1px solid rgba(255, 255, 255, 0.25); background: transparent; color: inherit;
  }
  .ab-mini.danger { border-color: rgba(220, 80, 80, 0.6); color: #e88; }
  .ab-footer { display: flex; gap: 6px; margin-top: 6px; }
  .ab-form {
    margin-top: 8px; padding: 8px; border: 1px solid rgba(255, 255, 255, 0.15);
    border-radius: 6px; display: flex; flex-direction: column; gap: 6px;
  }
  .ab-field { display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 12px; }
  .ab-field input, .ab-field select {
    width: 150px; padding: 3px 6px; border-radius: 4px; color: inherit;
    border: 1px solid rgba(255, 255, 255, 0.25); background: rgba(0, 0, 0, 0.25);
  }
</style>
