/**
 * RR-interval preprocessing: physiological range gate, dropout gap detection,
 * packet-jitter-free beat clock reconstruction, and local-median ectopic filter.
 *
 * Why beat-clock reconstruction matters on Aidlab / Aidmed One:
 *   Aidlab streams telemetry in ~250 ms session packets, so raw `device_ts_ms`
 *   on RR samples has +/- 250 ms quantization jitter while `rr_ms` itself is
 *   measured directly from the 250 Hz ECG (4 ms resolution). Advancing beat time
 *   by `rr_ms / 1000` inside contiguous segments removes packet jitter from
 *   Lomb-Scargle HF spectra, while falling back to elapsed `device_ts_ms` across
 *   real dropouts preserves true phase alignment and prevents RMSSD/SD1 from
 *   bridging across missing beats.
 */

import {
  DEFAULT_HRV_FILTER_CONFIG,
  type ArtifactReason,
  type FilteredBeat,
  type HrvFilterConfig,
  type RrSample,
} from './types.ts';

function medianOf(values: number[]): number {
  const sorted = values.slice().sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : 0.5 * (sorted[mid - 1] + sorted[mid]);
}

/**
 * Returns true if the device timestamp jump from the previous beat indicates
 * one or more missing beats (rather than Aidlab's ~250 ms BLE packet jitter).
 */
export function isTimestampGap(prevTsMs: number, currTsMs: number, currRrMs: number): boolean {
  const dtMs = currTsMs - prevTsMs;
  if (dtMs < 0) return true;
  // Normal Aidlab BLE packetization introduces up to ~300 ms timestamp jitter around rrMs.
  const maxContiguousMs = Math.max(currRrMs * 1.8, currRrMs + 650);
  return dtMs > maxContiguousMs;
}

export interface FilterResult {
  beats: FilteredBeat[];
  validCount: number;
  contiguousPairCount: number;
  gapCount: number;
}

/**
 * Filters a chronologically ordered sequence of RR samples into clean NN beats
 * with explicit contiguity and gap flags.
 */
export function filterRrSamples(
  samples: readonly RrSample[],
  config: HrvFilterConfig = DEFAULT_HRV_FILTER_CONFIG
): FilterResult {
  const n = samples.length;
  if (n === 0) {
    return { beats: [], validCount: 0, contiguousPairCount: 0, gapCount: 0 };
  }

  // Pass 1: Physiological range gate & dropout gap detection + beat-time reconstruction.
  const inRange: boolean[] = new Array(n);
  const precededByGap: boolean[] = new Array(n);
  const beatTimeS: number[] = new Array(n);
  let gapCount = 0;

  for (let i = 0; i < n; i++) {
    const s = samples[i];
    inRange[i] = Number.isFinite(s.rrMs) && s.rrMs >= config.minRrMs && s.rrMs <= config.maxRrMs;

    if (i === 0) {
      precededByGap[i] = false;
      beatTimeS[i] = 0;
    } else {
      const prev = samples[i - 1];
      const refRr = inRange[i] ? s.rrMs : 800;
      const gap = isTimestampGap(prev.tsMs, s.tsMs, refRr);
      precededByGap[i] = gap;
      if (gap) {
        gapCount++;
        const dtS = Math.max(refRr / 1000, (s.tsMs - prev.tsMs) / 1000);
        beatTimeS[i] = beatTimeS[i - 1] + dtS;
      } else {
        beatTimeS[i] = beatTimeS[i - 1] + refRr / 1000;
      }
    }
  }

  // Pass 2: Local-median ectopic / artifact rejection (Malik / Karlsson style).
  // Uses a centered neighborhood of in-range beats excluding the beat itself when possible.
  const halfWin = Math.max(2, Math.floor(config.medianWindowBeats / 2));
  const beats: FilteredBeat[] = new Array(n);
  let validCount = 0;
  let contiguousPairCount = 0;

  for (let i = 0; i < n; i++) {
    const s = samples[i];
    let reason: ArtifactReason = 'valid';

    if (!inRange[i]) {
      reason = 'out_of_range';
    } else {
      const neighbors: number[] = [];
      const lo = Math.max(0, i - halfWin);
      const hi = Math.min(n - 1, i + halfWin);
      for (let j = lo; j <= hi; j++) {
        if (j !== i && inRange[j]) {
          neighbors.push(samples[j].rrMs);
        }
      }
      // Need at least 3 surrounding beats to judge ectopic deviation reliably.
      if (neighbors.length >= 3) {
        const localMed = medianOf(neighbors);
        const relDiff = Math.abs(s.rrMs - localMed) / localMed;
        if (relDiff > config.ectopicThresholdRatio) {
          reason = 'ectopic';
        }
      }
    }

    const valid = reason === 'valid';
    if (valid) validCount++;

    const contiguousWithPrev = i > 0 && valid && beats[i - 1].valid && !precededByGap[i];
    if (contiguousWithPrev) contiguousPairCount++;

    beats[i] = {
      tsMs: s.tsMs,
      rrMs: s.rrMs,
      beatTimeS: beatTimeS[i],
      valid,
      reason,
      contiguousWithPrev,
      precededByGap: precededByGap[i],
    };
  }

  return { beats, validCount, contiguousPairCount, gapCount };
}
