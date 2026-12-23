<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<!-- Radio Calibration wizard (.23): the guided path to the same RC endpoint setup the Radio
     page offers by hand — Mission-Planner style. Center the sticks, move everything to its
     extremes, review the proposed RCx_MIN / MAX / TRIM as a diff, and only then write (through
     the shared verified batch-apply). Nothing is written before the review step, and the
     wizard never touches a parameter outside that set. -->
<script lang="ts">
  import { t } from 'svelte-i18n';
  import Button from '$lib/components/panel/Button.svelte';
  import ChannelBar from './ChannelBar.svelte';
  import SetupApply, { type WriteOutcome } from './SetupApply.svelte';
  import { liveRcChannels } from '$lib/stores/setup';
  import { computeChanges, rcChannelCount, type ParamChange } from '$lib/helpers/setupParams';

  let {
    current,
    armed,
    onWritten,
    onClose,
  }: {
    current: Map<string, number>;
    armed: boolean;
    onWritten: (outcomes: WriteOutcome[]) => void;
    onClose: () => void;
  } = $props();

  type Step = 'intro' | 'center' | 'capture' | 'review';
  let step = $state<Step>('intro');
  let centerValues = $state(new Map<number, number>());
  let capMin = $state(new Map<number, number>());
  let capMax = $state(new Map<number, number>());
  let capturing = $state(false);

  let channels = $derived(rcChannelCount(current));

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

  /** Channels that actually moved during capture (a real endpoint pair, not noise). */
  let movedChannels = $derived(
    [...capMin.keys()].filter((ch) => (capMax.get(ch) ?? 0) - (capMin.get(ch) ?? 0) > 50),
  );

  let proposal = $derived.by<ParamChange[]>(() => {
    if (step !== 'review') return [];
    const edits = new Map<string, number>();
    for (const ch of movedChannels) {
      edits.set(`RC${ch}_MIN`, capMin.get(ch)!);
      edits.set(`RC${ch}_MAX`, capMax.get(ch)!);
      const center = centerValues.get(ch);
      if (center !== undefined && center > 0) edits.set(`RC${ch}_TRIM`, center);
    }
    return computeChanges(current, edits);
  });

  function toCenter() {
    centerValues = new Map();
    step = 'center';
  }

  function recordCenter() {
    const m = new Map<number, number>();
    $liveRcChannels.forEach((v, i) => { if (v > 0) m.set(i + 1, v); });
    centerValues = m;
    capMin = new Map();
    capMax = new Map();
    capturing = true;
    step = 'capture';
  }

  function toReview() {
    capturing = false;
    step = 'review';
  }
</script>

<div class="wiz">
  <div class="wiz-head">
    <h4>{$t('setup.wizardTitle')}</h4>
    <Button onclick={onClose}>{$t('setup.wizardClose')}</Button>
  </div>

  {#if step === 'intro'}
    <p class="hint">{$t('setup.wizIntro')}</p>
    <p class="hint">{$t('setup.wizIntro2')}</p>
    <div class="row">
      <Button onclick={toCenter} disabled={channels === 0}>{$t('setup.wizBegin')}</Button>
    </div>
  {:else if step === 'center'}
    <p class="hint">{$t('setup.wizCenter')}</p>
    {#each Array.from({ length: Math.min(channels, 8) }, (_, i) => i + 1) as ch}
      <div class="bar-row">
        <span class="bar-label">{$t('setup.channel')} {ch}</span>
        <ChannelBar value={$liveRcChannels[ch - 1] ?? null} />
        <span class="bar-val">{$liveRcChannels[ch - 1] ?? '—'}</span>
      </div>
    {/each}
    <div class="row">
      <Button onclick={recordCenter}>{$t('setup.wizCenterBtn')}</Button>
      <Button onclick={() => { step = 'intro'; }}>{$t('setup.wizBack')}</Button>
    </div>
  {:else if step === 'capture'}
    <p class="capture-hint">{$t('setup.wizCapture')}</p>
    {#each Array.from({ length: Math.min(channels, 8) }, (_, i) => i + 1) as ch}
      <div class="bar-row">
        <span class="bar-label">{$t('setup.channel')} {ch}</span>
        <ChannelBar
          value={$liveRcChannels[ch - 1] ?? null}
          captureLo={capMin.get(ch) ?? null}
          captureHi={capMax.get(ch) ?? null}
        />
        <span class="bar-val">
          {capMin.get(ch) ?? '—'} … {capMax.get(ch) ?? '—'}
        </span>
      </div>
    {/each}
    <div class="row">
      <Button onclick={toReview} disabled={movedChannels.length === 0}>{$t('setup.wizCaptureBtn')}</Button>
      <Button onclick={() => { capturing = false; step = 'center'; }}>{$t('setup.wizBack')}</Button>
    </div>
  {:else if step === 'review'}
    <p class="hint">{$t('setup.wizReview')}</p>
    {#if movedChannels.length < channels}
      <p class="hint">{$t('setup.wizPartial', { values: { moved: movedChannels.length, total: channels } })}</p>
    {/if}
    <SetupApply
      changes={proposal}
      {armed}
      onApplied={(outcomes) => onWritten(outcomes)}
      onDiscard={() => { step = 'capture'; capturing = true; }}
    />
    {#if proposal.length === 0}
      <p class="hint">{$t('setup.wizNoChanges')}</p>
    {/if}
    <div class="row">
      <Button onclick={onClose}>{$t('setup.wizardClose')}</Button>
    </div>
  {/if}
</div>

<style>
  .wiz { display: flex; flex-direction: column; gap: 10px; }
  .wiz-head { display: flex; justify-content: space-between; align-items: center; }
  .wiz-head h4 { margin: 0; font-size: 13.5px; }
  .hint { color: #9fb3bd; font-size: 12px; margin: 0; }
  .capture-hint { color: #f39c12; font-size: 12.5px; margin: 0; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .bar-row { display: flex; align-items: center; gap: 8px; }
  .bar-label { font-size: 12px; font-weight: 600; width: 44px; }
  .bar-val { font-size: 11.5px; color: #c8c8c8; font-variant-numeric: tabular-nums; min-width: 86px; text-align: right; }
</style>
