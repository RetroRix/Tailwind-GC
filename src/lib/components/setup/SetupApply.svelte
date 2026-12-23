<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<!-- Shared batch-apply for the Setup pages (.23): shows the pending change set as a diff,
     asks for one explicit confirmation, then writes through the backend's verified writer
     (`mav_write_params_verified` — every PARAM_SET confirmed by the FC's echo) and reports
     per-parameter results honestly. Writes are refused while armed. Used by the Radio page,
     the Servo Outputs page and the Radio Calibration wizard alike. -->
<script lang="ts">
  import { t } from 'svelte-i18n';
  import { invoke } from '@tauri-apps/api/core';
  import Button from '$lib/components/panel/Button.svelte';
  import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
  import type { ParamChange } from '$lib/helpers/setupParams';

  export interface WriteOutcome {
    name: string;
    ok: boolean;
    actual: number | null;
    error: string | null;
  }

  let {
    changes,
    armed,
    onApplied,
    onDiscard,
  }: {
    changes: ParamChange[];
    armed: boolean;
    /** Called with the outcomes after a write run (successes already applied to the FC). */
    onApplied: (outcomes: WriteOutcome[]) => void;
    onDiscard: () => void;
  } = $props();

  let confirmDialog: ReturnType<typeof ConfirmDialog>;
  let writing = $state(false);
  let progress = $state('');
  let outcomes = $state<WriteOutcome[] | null>(null);
  let fatalError = $state('');

  async function apply() {
    if (armed || changes.length === 0) return;
    const shown = changes.slice(0, 12).map((c) => `${c.name}: ${c.oldValue ?? '—'} → ${c.newValue}`).join('\n');
    const more = changes.length > 12 ? `\n… +${changes.length - 12}` : '';
    const ans = await confirmDialog.show({
      title: $t('setup.applyTitle'),
      message: `${$t('setup.applyMsg', { values: { count: changes.length } })}\n\n${shown}${more}`,
      buttons: [{ label: $t('setup.applyConfirm'), value: 'apply', danger: true }],
    });
    if (ans !== 'apply') return;
    writing = true;
    fatalError = '';
    outcomes = null;
    try {
      const res = await invoke<WriteOutcome[]>('mav_write_params_verified', {
        writes: changes.map((c) => ({ name: c.name, value: c.newValue })),
      });
      outcomes = res;
      onApplied(res);
    } catch (e) {
      fatalError = String(e);
    } finally {
      writing = false;
      progress = '';
    }
  }

  let okCount = $derived(outcomes ? outcomes.filter((o) => o.ok).length : 0);
  let failCount = $derived(outcomes ? outcomes.length - okCount : 0);
</script>

{#if changes.length > 0 || outcomes}
  <div class="apply">
    {#if changes.length > 0}
      <p class="summary">
        {$t('setup.pendingSummary', { values: { count: changes.length } })}
      </p>
      {#if armed}
        <p class="error">{$t('setup.armedBlock')}</p>
      {/if}
      <ul class="diffs">
        {#each changes.slice(0, 40) as c}
          <li><code>{c.name}</code>: {c.oldValue ?? '—'} → <strong>{c.newValue}</strong></li>
        {/each}
        {#if changes.length > 40}
          <li>… +{changes.length - 40}</li>
        {/if}
      </ul>
      <div class="row">
        <Button onclick={apply} disabled={writing || armed}>
          {writing ? `${$t('setup.writing')} ${progress}` : $t('setup.apply')}
        </Button>
        <Button onclick={() => { outcomes = null; onDiscard(); }} disabled={writing}>{$t('setup.discard')}</Button>
      </div>
    {/if}
    {#if fatalError}
      <p class="error">{fatalError}</p>
    {/if}
    {#if outcomes}
      <p class={failCount === 0 ? 'notice' : 'warn'}>
        {$t('setup.writtenSummary', { values: { ok: okCount, total: outcomes.length } })}
      </p>
      {#if failCount > 0}
        <ul class="diffs">
          {#each outcomes.filter((o) => !o.ok) as o}
            <li><code>{o.name}</code>: {o.error ?? ''}{o.actual != null ? ` (${$t('setup.fcHolds')} ${o.actual})` : ''}</li>
          {/each}
        </ul>
      {/if}
    {/if}
  </div>
{/if}
<ConfirmDialog bind:this={confirmDialog} />

<style>
  .apply {
    border: 1px solid rgba(243, 156, 18, 0.5);
    border-radius: 6px;
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .summary { margin: 0; font-size: 12.5px; }
  .error { color: #e74c3c; font-size: 12.5px; margin: 0; }
  .warn { color: #f39c12; font-size: 12.5px; margin: 0; }
  .notice { color: #27ae60; font-size: 12.5px; margin: 0; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .diffs { margin: 0; padding-left: 16px; font-size: 12px; color: #c8c8c8; max-height: 180px; overflow-y: auto; }
  code { font-family: ui-monospace, monospace; }
</style>
