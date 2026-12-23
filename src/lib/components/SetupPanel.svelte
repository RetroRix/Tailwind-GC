<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<!-- Vehicle Setup (.23): Mission-Planner-style setup for ArduPilot — a guided Radio
     Calibration wizard AND fully editable Radio / Servo Outputs pages, both writing through
     the same verified parameter path (disarmed only, read-back confirmed). Scope is RC_* and
     SERVO_* setup parameters only; the Parameters tab stays the general viewer.
     INAV is honestly unavailable here: its servo/mixer setup runs over MSP rules, a separate
     build — the panel says so instead of showing a broken ArduPilot page. PX4 likewise uses
     its own actuator configuration and is not covered yet.
     While the panel is open it holds RC_CHANNELS / SERVO_OUTPUT_RAW at 10 Hz for live bars
     and restores the standard stream rates when closed. -->
<script lang="ts">
  import { t } from 'svelte-i18n';
  import { invoke } from '@tauri-apps/api/core';
  import { onDestroy, onMount } from 'svelte';
  import PanelShell from '$lib/components/panel/PanelShell.svelte';
  import Button from '$lib/components/panel/Button.svelte';
  import RadioSetupPage from './setup/RadioSetupPage.svelte';
  import ServoSetupPage from './setup/ServoSetupPage.svelte';
  import type { WriteOutcome } from './setup/SetupApply.svelte';
  import { fcParams, fcParamsComplete } from '$lib/stores/parameters';
  import { telemetry } from '$lib/stores/telemetry';
  import { connection } from '$lib/stores/connection';
  import { autopilotSystem } from '$lib/stores/autopilotContext';
  import { toParamMap } from '$lib/helpers/setupParams';

  interface RawParam { name: string; value: number; param_type: number }
  interface DownloadResult { params: RawParam[]; expected: number; complete: boolean }

  let view = $state<'radio' | 'servo'>('radio');
  let downloading = $state(false);
  let downloadError = $state('');

  let system = $derived($autopilotSystem);
  let protocol = $derived($connection.protocolType);
  let supported = $derived(system === 'ardupilot' && protocol === 'mavlink');
  let armed = $derived(($telemetry.armingFlags & 0x04) !== 0);
  let paramMap = $derived(toParamMap($fcParams));

  onMount(() => {
    if (supported) void invoke('mav_setup_streams', { active: true }).catch(() => {});
  });
  onDestroy(() => {
    if (supported) void invoke('mav_setup_streams', { active: false }).catch(() => {});
  });

  async function download() {
    downloading = true;
    downloadError = '';
    try {
      const res = await invoke<DownloadResult>('mav_download_params');
      fcParams.set(res.params.map((p) => ({ name: p.name, value: p.value, paramType: p.param_type })));
      fcParamsComplete.set(res.complete);
    } catch (e) {
      downloadError = String(e);
    } finally {
      downloading = false;
    }
  }

  /** Keep the shared snapshot truthful after verified writes: the FC's echoed values win. */
  function handleWritten(outcomes: WriteOutcome[]) {
    const confirmed = new Map(
      outcomes.filter((o) => o.ok).map((o) => [o.name, o.actual ?? null]),
    );
    if (confirmed.size === 0) return;
    fcParams.update((list) =>
      list
        ? list.map((p) =>
            confirmed.has(p.name) && confirmed.get(p.name) != null
              ? { ...p, value: confirmed.get(p.name)! }
              : p,
          )
        : list,
    );
  }
</script>

<PanelShell variant="compact" title={$t('setup.title')}>
  {#snippet body()}
    <div class="sp">
      {#if system === 'inav'}
        <p class="hint">{$t('setup.inavMsg')}</p>
      {:else if system === 'px4'}
        <p class="hint">{$t('setup.px4Msg')}</p>
      {:else if protocol !== 'mavlink'}
        <p class="hint">{$t('setup.needLinkMsg')}</p>
      {:else if !$fcParams}
        <p class="hint">{$t('setup.needParams')}</p>
        <div class="row">
          <Button onclick={download} disabled={downloading}>
            {downloading ? $t('setup.downloading') : $t('setup.download')}
          </Button>
        </div>
        {#if downloadError}
          <p class="error">{downloadError}</p>
        {/if}
      {:else}
        {#if !$fcParamsComplete}
          <p class="warn">{$t('setup.incomplete')}</p>
        {/if}
        <div class="seg" role="tablist">
          <button class:active={view === 'radio'} onclick={() => { view = 'radio'; }}>
            {$t('setup.tabRadio')}
          </button>
          <button class:active={view === 'servo'} onclick={() => { view = 'servo'; }}>
            {$t('setup.tabServo')}
          </button>
        </div>
        {#if view === 'radio'}
          <RadioSetupPage current={paramMap} {armed} onWritten={handleWritten} />
        {:else}
          <ServoSetupPage current={paramMap} {armed} onWritten={handleWritten} />
        {/if}
      {/if}
    </div>
  {/snippet}
</PanelShell>

<style>
  .sp { display: flex; flex-direction: column; gap: 10px; padding: 4px 2px; }
  .hint { color: #9fb3bd; font-size: 12px; margin: 0; }
  .error { color: #e74c3c; font-size: 12.5px; margin: 0; }
  .warn { color: #f39c12; font-size: 12.5px; margin: 0; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .seg { display: flex; border: 1px solid rgba(255, 255, 255, 0.15); border-radius: 6px; overflow: hidden; }
  .seg button {
    flex: 1;
    padding: 6px 8px;
    font-size: 12.5px;
    background: rgba(255, 255, 255, 0.04);
    color: #c8c8c8;
    border: none;
    cursor: pointer;
  }
  .seg button.active { background: rgba(55, 148, 219, 0.35); color: #fff; font-weight: 600; }
</style>
