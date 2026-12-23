<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Rick Quast
-->

<!-- One live µs bar for the Setup pages: a marker on the 800–2200 µs scale, an optional
     configured-range band (the MIN..MAX the FC will use) and an optional capture band
     (endpoints observed while the capture helper runs). -->
<script lang="ts">
  let {
    value = null,
    bandLo = null,
    bandHi = null,
    captureLo = null,
    captureHi = null,
  }: {
    value?: number | null;
    bandLo?: number | null;
    bandHi?: number | null;
    captureLo?: number | null;
    captureHi?: number | null;
  } = $props();

  const LO = 800;
  const HI = 2200;
  const pct = (v: number) => Math.max(0, Math.min(100, ((v - LO) / (HI - LO)) * 100));
</script>

<div class="bar" aria-hidden="true">
  {#if bandLo != null && bandHi != null && bandHi > bandLo}
    <div class="band" style="left:{pct(bandLo)}%;width:{pct(bandHi) - pct(bandLo)}%"></div>
  {/if}
  {#if captureLo != null && captureHi != null && captureHi > captureLo}
    <div class="capture" style="left:{pct(captureLo)}%;width:{pct(captureHi) - pct(captureLo)}%"></div>
  {/if}
  <div class="center"></div>
  {#if value != null}
    <div class="marker" style="left:{pct(value)}%"></div>
  {/if}
</div>

<style>
  .bar {
    position: relative;
    height: 12px;
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.08);
    overflow: hidden;
    flex: 1;
    min-width: 90px;
  }
  .band {
    position: absolute;
    top: 0;
    bottom: 0;
    background: rgba(55, 148, 219, 0.35);
  }
  .capture {
    position: absolute;
    top: 0;
    bottom: 0;
    background: rgba(243, 156, 18, 0.4);
  }
  .center {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 50%;
    width: 1px;
    background: rgba(255, 255, 255, 0.35);
  }
  .marker {
    position: absolute;
    top: 1px;
    bottom: 1px;
    width: 3px;
    margin-left: -1.5px;
    border-radius: 1px;
    background: #f5f6fa;
    box-shadow: 0 0 3px rgba(0, 0, 0, 0.7);
  }
</style>
