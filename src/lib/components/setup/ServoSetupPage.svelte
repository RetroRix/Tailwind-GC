<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<!-- Servo Outputs setup page (.23): the full configuration table — function, MIN, MAX,
     TRIM, REVERSED per output, all directly editable, with the live output bar beside each
     row (SERVO_OUTPUT_RAW, held at a live rate while the Setup pages are open). Nothing is
     written until the shared batch-apply at the bottom is confirmed. -->
<script lang="ts">
  import { t } from 'svelte-i18n';
  import ChannelBar from './ChannelBar.svelte';
  import SetupApply, { type WriteOutcome } from './SetupApply.svelte';
  import { liveServoOutputs } from '$lib/stores/setup';
  import { computeChanges, servoOutputCount } from '$lib/helpers/setupParams';
  import { SERVO_FUNCTION_OPTIONS, servoFunctionOptionLabel } from '$lib/helpers/servoFunctions';

  let {
    current,
    armed,
    onWritten,
  }: {
    current: Map<string, number>;
    armed: boolean;
    onWritten: (outcomes: WriteOutcome[]) => void;
  } = $props();

  let edits = $state(new Map<string, number>());
  let outputs = $derived(servoOutputCount(current));
  let changes = $derived(computeChanges(current, edits));
  let hasLive = $derived($liveServoOutputs.some((v) => v > 0));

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

  /** Dropdown options for one output: the known table plus its current value if unlisted. */
  function optionsFor(currentFn: number) {
    if (SERVO_FUNCTION_OPTIONS.some((o) => o.value === currentFn)) return SERVO_FUNCTION_OPTIONS;
    return [...SERVO_FUNCTION_OPTIONS, { value: currentFn, label: servoFunctionOptionLabel(currentFn) }]
      .sort((a, b) => a.value - b.value);
  }

  function handleApplied(outcomes: WriteOutcome[]) {
    const next = new Map(edits);
    for (const o of outcomes) if (o.ok) next.delete(o.name);
    edits = next;
    onWritten(outcomes);
  }
</script>

<div class="sv">
  <p class="hint">{$t('setup.servoHint')}</p>
  {#if !hasLive}
    <p class="hint warn">{$t('setup.noServoStream')}</p>
  {/if}

  {#each Array.from({ length: outputs }, (_, i) => i + 1) as n}
    {@const live = $liveServoOutputs[n - 1] ?? null}
    {@const fn = Math.round(fieldValue(`SERVO${n}_FUNCTION`))}
    <div class="sv-row">
      <div class="sv-head">
        <span class="sv-name">{$t('setup.output')} {n}</span>
        <span class="sv-live">{live != null && live > 0 ? `${live} µs` : '—'}</span>
      </div>
      <ChannelBar
        value={live != null && live > 0 ? live : null}
        bandLo={fieldValue(`SERVO${n}_MIN`)}
        bandHi={fieldValue(`SERVO${n}_MAX`)}
      />
      <label class="fn-label">{$t('setup.function')}
        <select
          value={fn}
          onchange={(e) => setNum(`SERVO${n}_FUNCTION`, e.currentTarget.value)}
        >
          {#each optionsFor(fn) as o}
            <option value={o.value}>{o.value} · {o.label}</option>
          {/each}
        </select>
      </label>
      <div class="fields">
        <label>{$t('setup.min')}
          <input type="number" min="500" max="2500" step="1"
            value={fieldValue(`SERVO${n}_MIN`)}
            oninput={(e) => setNum(`SERVO${n}_MIN`, e.currentTarget.value)} />
        </label>
        <label>{$t('setup.trim')}
          <input type="number" min="500" max="2500" step="1"
            value={fieldValue(`SERVO${n}_TRIM`)}
            oninput={(e) => setNum(`SERVO${n}_TRIM`, e.currentTarget.value)} />
        </label>
        <label>{$t('setup.max')}
          <input type="number" min="500" max="2500" step="1"
            value={fieldValue(`SERVO${n}_MAX`)}
            oninput={(e) => setNum(`SERVO${n}_MAX`, e.currentTarget.value)} />
        </label>
        <label class="rev">{$t('setup.reversed')}
          <input type="checkbox"
            checked={fieldValue(`SERVO${n}_REVERSED`) === 1}
            onchange={(e) => setFlag(`SERVO${n}_REVERSED`, e.currentTarget.checked)} />
        </label>
      </div>
    </div>
  {/each}

  <SetupApply {changes} {armed} onApplied={handleApplied} onDiscard={() => { edits = new Map(); }} />
</div>

<style>
  .sv { display: flex; flex-direction: column; gap: 10px; }
  .hint { color: #9fb3bd; font-size: 12px; margin: 0; }
  .warn { color: #f39c12; }
  .sv-row { display: flex; flex-direction: column; gap: 5px; padding: 7px 8px; border: 1px solid rgba(255, 255, 255, 0.07); border-radius: 6px; }
  .sv-head { display: flex; justify-content: space-between; align-items: baseline; }
  .sv-name { font-size: 12.5px; font-weight: 600; }
  .sv-live { font-size: 12px; color: #c8c8c8; font-variant-numeric: tabular-nums; }
  .fn-label { display: flex; flex-direction: column; gap: 2px; font-size: 11px; color: #9fb3bd; }
  select { padding: 3px 5px; font-size: 12.5px; background: rgba(255,255,255,0.06); border: 1px solid rgba(255,255,255,0.15); border-radius: 4px; color: inherit; width: 100%; }
  .fields { display: flex; gap: 8px; flex-wrap: wrap; align-items: flex-end; }
  .fields label { display: flex; flex-direction: column; gap: 2px; font-size: 11px; color: #9fb3bd; }
  .fields input[type='number'] { width: 64px; padding: 3px 5px; font-size: 12.5px; background: rgba(255,255,255,0.06); border: 1px solid rgba(255,255,255,0.15); border-radius: 4px; color: inherit; }
  .fields label.rev { flex-direction: row; align-items: center; gap: 5px; padding-bottom: 4px; }
</style>
