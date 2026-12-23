<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<!-- Radio setup page (.23): every RC channel with its live value and directly editable
     MIN / MAX / TRIM / REVERSED, the RC_MAP channel-mapping assignments, and a capture
     helper that records observed endpoints while the pilot moves the sticks and fills the
     fields — an aid, never a gate: values can always be typed by hand. Nothing is written
     until the shared batch-apply at the bottom is confirmed. The guided wizard (same data,
     walked step by step) opens from the header for anyone who prefers it. -->
<script lang="ts">
  import { t } from 'svelte-i18n';
  import Button from '$lib/components/panel/Button.svelte';
  import ChannelBar from './ChannelBar.svelte';
  import SetupApply, { type WriteOutcome } from './SetupApply.svelte';
  import RadioCalWizard from './RadioCalWizard.svelte';
  import { liveRcChannels } from '$lib/stores/setup';
  import {
    computeChanges, rcChannelCount, rcMapEntries,
  } from '$lib/helpers/setupParams';

  let {
    current,
    armed,
    onWritten,
  }: {
    /** Downloaded parameter snapshot as a name → value map. */
    current: Map<string, number>;
    armed: boolean;
    onWritten: (outcomes: WriteOutcome[]) => void;
  } = $props();

  let edits = $state(new Map<string, number>());
  let wizardOpen = $state(false);

  let channels = $derived(rcChannelCount(current));
  let mapEntries = $derived(rcMapEntries(current));
  let changes = $derived(computeChanges(current, edits));

  /** Which control axis (if any) each channel currently drives, from RC_MAP_*. */
  let axisByChannel = $derived.by(() => {
    const m = new Map<number, string>();
    for (const e of mapEntries) m.set(Math.round(fieldValue(e.param)), e.label);
    return m;
  });

  function fieldValue(name: string): number {
    return edits.get(name) ?? current.get(name) ?? 0;
  }

  function setNum(name: string, raw: string) {
    const v = Number(raw);
    const next = new Map(edits);
    if (raw.trim() === '' || !Number.isFinite(v)) next.delete(name);
    else if (current.get(name) === Math.round(v)) next.delete(name);
    else next.set(name, Math.round(v));
    edits = next;
  }

  function setFlag(name: string, on: boolean) {
    const next = new Map(edits);
    const v = on ? 1 : 0;
    if (current.get(name) === v) next.delete(name);
    else next.set(name, v);
    edits = next;
  }

  // ── Capture helper ──────────────────────────────────────────────────────────
  let capturing = $state(false);
  let capMin = $state(new Map<number, number>());
  let capMax = $state(new Map<number, number>());

  $effect(() => {
    if (!capturing) return;
    const live = $liveRcChannels;
    const lo = new Map(capMin);
    const hi = new Map(capMax);
    let dirty = false;
    live.forEach((v, i) => {
      if (v <= 0) return;
      const ch = i + 1;
      if (lo.get(ch) === undefined || v < lo.get(ch)!) { lo.set(ch, v); dirty = true; }
      if (hi.get(ch) === undefined || v > hi.get(ch)!) { hi.set(ch, v); dirty = true; }
    });
    if (dirty) { capMin = lo; capMax = hi; }
  });

  let capturedChannels = $derived(
    [...capMin.keys()].filter((ch) => (capMax.get(ch) ?? 0) - (capMin.get(ch) ?? 0) > 50),
  );

  function fillFromCapture() {
    const next = new Map(edits);
    for (const ch of capturedChannels) {
      next.set(`RC${ch}_MIN`, capMin.get(ch)!);
      next.set(`RC${ch}_MAX`, capMax.get(ch)!);
    }
    edits = next;
  }

  function trimsFromCurrent() {
    const next = new Map(edits);
    $liveRcChannels.forEach((v, i) => {
      if (v > 0 && current.has(`RC${i + 1}_TRIM`)) next.set(`RC${i + 1}_TRIM`, v);
    });
    edits = next;
  }

  function handleApplied(outcomes: WriteOutcome[]) {
    const next = new Map(edits);
    for (const o of outcomes) if (o.ok) next.delete(o.name);
    edits = next;
    onWritten(outcomes);
  }
</script>

{#if wizardOpen}
  <RadioCalWizard {current} {armed} {onWritten} onClose={() => { wizardOpen = false; }} />
{:else}
  <div class="rs">
    <div class="rs-head">
      <p class="hint">{$t('setup.radioHint')}</p>
      <Button onclick={() => { wizardOpen = true; }}>{$t('setup.wizardOpen')}</Button>
    </div>

    <div class="capture-box">
      {#if capturing}
        <p class="capture-hint">{$t('setup.captureHint')}</p>
        <div class="row">
          <Button variant="warning" onclick={() => { capturing = false; }}>{$t('setup.captureStop')}</Button>
          {#if capturedChannels.length > 0}
            <Button onclick={fillFromCapture}>{$t('setup.captureFill')}</Button>
            <Button onclick={trimsFromCurrent}>{$t('setup.captureTrims')}</Button>
          {/if}
        </div>
      {:else}
        <div class="row">
          <Button onclick={() => { capturing = true; capMin = new Map(); capMax = new Map(); }}>
            {$t('setup.captureStart')}
          </Button>
          {#if capturedChannels.length > 0}
            <Button onclick={fillFromCapture}>{$t('setup.captureFill')}</Button>
            <Button onclick={trimsFromCurrent}>{$t('setup.captureTrims')}</Button>
            <Button onclick={() => { capMin = new Map(); capMax = new Map(); }}>{$t('setup.captureClear')}</Button>
          {/if}
        </div>
        {#if capturedChannels.length > 0}
          <p class="hint">{$t('setup.captureDone', { values: { count: capturedChannels.length } })}</p>
        {/if}
      {/if}
    </div>

    {#each Array.from({ length: channels }, (_, i) => i + 1) as ch}
      {@const live = $liveRcChannels[ch - 1] ?? null}
      <div class="ch-row">
        <div class="ch-head">
          <span class="ch-name">
            {$t('setup.channel')} {ch}
            {#if axisByChannel.get(ch)}<span class="axis">{axisByChannel.get(ch)}</span>{/if}
          </span>
          <span class="ch-live">{live != null && live > 0 ? `${live} µs` : '—'}</span>
        </div>
        <ChannelBar
          value={live != null && live > 0 ? live : null}
          bandLo={fieldValue(`RC${ch}_MIN`)}
          bandHi={fieldValue(`RC${ch}_MAX`)}
          captureLo={capMin.get(ch) ?? null}
          captureHi={capMax.get(ch) ?? null}
        />
        <div class="fields">
          <label>{$t('setup.min')}
            <input type="number" min="500" max="2500" step="1"
              value={fieldValue(`RC${ch}_MIN`)}
              oninput={(e) => setNum(`RC${ch}_MIN`, e.currentTarget.value)} />
          </label>
          <label>{$t('setup.trim')}
            <input type="number" min="500" max="2500" step="1"
              value={fieldValue(`RC${ch}_TRIM`)}
              oninput={(e) => setNum(`RC${ch}_TRIM`, e.currentTarget.value)} />
          </label>
          <label>{$t('setup.max')}
            <input type="number" min="500" max="2500" step="1"
              value={fieldValue(`RC${ch}_MAX`)}
              oninput={(e) => setNum(`RC${ch}_MAX`, e.currentTarget.value)} />
          </label>
          <label class="rev">{$t('setup.reversed')}
            <input type="checkbox"
              checked={fieldValue(`RC${ch}_REVERSED`) === 1}
              onchange={(e) => setFlag(`RC${ch}_REVERSED`, e.currentTarget.checked)} />
          </label>
        </div>
      </div>
    {/each}

    {#if mapEntries.length > 0}
      <h4>{$t('setup.mapTitle')}</h4>
      <p class="hint">{$t('setup.mapHint')}</p>
      {#each mapEntries as e}
        <div class="map-row">
          <span class="map-label">{e.label}</span>
          <select
            value={Math.round(fieldValue(e.param))}
            onchange={(ev) => setNum(e.param, ev.currentTarget.value)}
          >
            {#each Array.from({ length: 16 }, (_, i) => i + 1) as ch}
              <option value={ch}>{$t('setup.channel')} {ch}</option>
            {/each}
          </select>
        </div>
      {/each}
    {/if}

    <SetupApply {changes} {armed} onApplied={handleApplied} onDiscard={() => { edits = new Map(); }} />
  </div>
{/if}

<style>
  .rs { display: flex; flex-direction: column; gap: 10px; }
  .rs-head { display: flex; flex-direction: column; gap: 8px; }
  .hint { color: #9fb3bd; font-size: 12px; margin: 0; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .capture-box { border: 1px solid rgba(255, 255, 255, 0.12); border-radius: 6px; padding: 8px 10px; display: flex; flex-direction: column; gap: 8px; }
  .capture-hint { color: #f39c12; font-size: 12.5px; margin: 0; }
  .ch-row { display: flex; flex-direction: column; gap: 5px; padding: 7px 8px; border: 1px solid rgba(255, 255, 255, 0.07); border-radius: 6px; }
  .ch-head { display: flex; justify-content: space-between; align-items: baseline; }
  .ch-name { font-size: 12.5px; font-weight: 600; }
  .axis { color: #37a8db; font-weight: 600; margin-left: 6px; font-size: 11.5px; }
  .ch-live { font-size: 12px; color: #c8c8c8; font-variant-numeric: tabular-nums; }
  .fields { display: flex; gap: 8px; flex-wrap: wrap; align-items: flex-end; }
  .fields label { display: flex; flex-direction: column; gap: 2px; font-size: 11px; color: #9fb3bd; }
  .fields input[type='number'] { width: 64px; padding: 3px 5px; font-size: 12.5px; background: rgba(255,255,255,0.06); border: 1px solid rgba(255,255,255,0.15); border-radius: 4px; color: inherit; }
  .fields label.rev { flex-direction: row; align-items: center; gap: 5px; padding-bottom: 4px; }
  h4 { margin: 6px 0 0; font-size: 13px; }
  .map-row { display: flex; justify-content: space-between; align-items: center; padding: 3px 0; }
  .map-label { font-size: 12.5px; font-weight: 600; }
  select { padding: 3px 5px; font-size: 12.5px; background: rgba(255,255,255,0.06); border: 1px solid rgba(255,255,255,0.15); border-radius: 4px; color: inherit; }
</style>
