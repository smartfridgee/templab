/**
 * Pure HRV batch analyzer + streaming rolling-window HrvEngine.
 *
 * - `analyzeRrSeries(samples, options)` is a pure function suitable for offline
 *   phase comparisons (e.g. Rest vs Stress vs Relaxation), CSV batch analysis,
 *   and unit testing.
 * - `HrvEngine` maintains a 6-minute rolling RR buffer so the user (or downstream
 *   ANS / Stress / Recovery modules) can query live HRV on 60 s, 120 s, or 300 s
 *   windows and inspect the session RMSSD / LF-HF trend.
 */

import { filterRrSamples } from './artifactFilter.ts';
import { computeNonlinear, computeTimeDomain } from './metrics.ts';
import { computeFrequencyDomain } from './spectral.ts';
import {
  DEFAULT_HRV_FILTER_CONFIG,
  type HrvFilterConfig,
  type HrvHistoryPoint,
  type HrvQuality,
  type HrvReadiness,
  type HrvSnapshot,
  type HrvWindowSeconds,
  type RrSample,
} from './types.ts';

const MAX_RETAINED_MS = 360_000; // keep 6 min so switching up to 5-min window works immediately
const MAX_HISTORY_POINTS = 180;
const MIN_HISTORY_INTERVAL_MS = 2_000;

export interface AnalyzeOptions {
  targetWindowS?: HrvWindowSeconds;
  filterConfig?: HrvFilterConfig;
  /** Skip Lomb-Scargle PSD if only time-domain & Poincare are needed. */
  includeSpectral?: boolean;
}

function clamp01(v: number): number {
  return Math.max(0, Math.min(1, v));
}

function round(v: number, digits = 2): number {
  const f = Math.pow(10, digits);
  return Math.round(v * f) / f;
}

export function emptySnapshot(targetWindowS: HrvWindowSeconds = 60): HrvSnapshot {
  return {
    timestampMs: null,
    timeDomain: null,
    nonlinear: null,
    frequencyDomain: null,
    quality: {
      readiness: 'waiting',
      spectralReady: false,
      windowDurationS: 0,
      targetWindowS,
      totalBeats: 0,
      validBeats: 0,
      validPairs: 0,
      artifactPct: 0,
      gapCount: 0,
      confidence: 0,
    },
  };
}

/**
 * Pure HRV analysis on an ordered sequence of RR samples.
 */
export function analyzeRrSeries(
  samples: readonly RrSample[],
  options: AnalyzeOptions = {}
): HrvSnapshot {
  const targetWindowS = options.targetWindowS ?? 60;
  const filterConfig = options.filterConfig ?? DEFAULT_HRV_FILTER_CONFIG;
  const includeSpectral = options.includeSpectral ?? true;

  if (samples.length === 0) {
    return emptySnapshot(targetWindowS);
  }

  const { beats, validCount, contiguousPairCount, gapCount } = filterRrSamples(samples, filterConfig);
  const totalBeats = beats.length;
  const windowDurationS =
    beats.length >= 2 ? beats[beats.length - 1].beatTimeS - beats[0].beatTimeS : 0;
  const artifactPct = totalBeats > 0 ? (100 * (totalBeats - validCount)) / totalBeats : 0;

  // Minimum threshold for clinically meaningful live metrics: >= 10 valid beats and >= 10 s span.
  const hasMinTime = validCount >= 10 && contiguousPairCount >= 8 && windowDurationS >= 10;
  const timeDomain = hasMinTime ? computeTimeDomain(beats) : null;
  const nonlinear = hasMinTime ? computeNonlinear(beats) : null;

  // Spectral analysis requires >= 30 s span and >= 25 valid beats.
  const frequencyDomain = includeSpectral ? computeFrequencyDomain(beats) : null;
  const spectralReady = frequencyDomain !== null;

  let readiness: HrvReadiness = 'waiting';
  if (hasMinTime) {
    // Ready once we have at least 30 s (or half of target window) and acceptable artifact rate (< 25%).
    const readySpanS = Math.min(targetWindowS, 30);
    readiness = windowDurationS >= readySpanS && artifactPct < 25 ? 'ready' : 'warming_up';
  }

  // Composite reliability score in [0, 1] for downstream ANS / Stress models:
  //   - ramps linearly with window fill up to min(targetWindowS, 60 s)
  //   - penalizes artifacts (0 at >= 30% artifacts)
  //   - gently penalizes dropout gaps
  const fillScore = clamp01(windowDurationS / Math.min(targetWindowS, 60));
  const cleanScore = clamp01(1 - artifactPct / 30);
  const gapPenalty = Math.pow(0.88, gapCount);
  const confidence = hasMinTime ? round(fillScore * cleanScore * gapPenalty, 2) : 0;

  const quality: HrvQuality = {
    readiness,
    spectralReady,
    windowDurationS: round(windowDurationS, 1),
    targetWindowS,
    totalBeats,
    validBeats: validCount,
    validPairs: contiguousPairCount,
    artifactPct: round(artifactPct, 1),
    gapCount,
    confidence,
  };

  return {
    timestampMs: samples[samples.length - 1].tsMs,
    timeDomain,
    nonlinear,
    frequencyDomain,
    quality,
  };
}

/**
 * Stateful rolling-window HRV engine for live telemetry, replay, and simulator streams.
 */
export class HrvEngine {
  private samples: RrSample[] = [];
  private history: HrvHistoryPoint[] = [];
  private windowS: HrvWindowSeconds;
  private filterConfig: HrvFilterConfig;
  private snapshot: HrvSnapshot;
  private syntheticClockMs = 0;

  constructor(
    windowS: HrvWindowSeconds = 60,
    filterConfig: HrvFilterConfig = DEFAULT_HRV_FILTER_CONFIG
  ) {
    this.windowS = windowS;
    this.filterConfig = filterConfig;
    this.snapshot = emptySnapshot(windowS);
  }

  getWindowSeconds(): HrvWindowSeconds {
    return this.windowS;
  }

  setWindowSeconds(seconds: HrvWindowSeconds): HrvSnapshot {
    this.windowS = seconds;
    this.recompute(false);
    return this.snapshot;
  }

  reset(): void {
    this.samples = [];
    this.history = [];
    this.syntheticClockMs = 0;
    this.snapshot = emptySnapshot(this.windowS);
  }

  /**
   * Append a single beat-to-beat R-R interval (ms) with optional device timestamp (ms).
   * If `tsMs` jumps backwards (e.g. replay seek without explicit reset), resets automatically.
   */
  push(rrMs: number, tsMs?: number): HrvSnapshot {
    if (!Number.isFinite(rrMs) || rrMs <= 0) {
      return this.snapshot;
    }

    let resolvedTs: number;
    if (typeof tsMs === 'number' && Number.isFinite(tsMs)) {
      resolvedTs = tsMs;
    } else {
      // Fallback when caller has no device clock: advance monotonically by rrMs.
      this.syntheticClockMs += rrMs;
      resolvedTs = this.syntheticClockMs;
    }

    if (this.samples.length > 0 && resolvedTs < this.samples[this.samples.length - 1].tsMs) {
      this.reset();
    }

    this.samples.push({ tsMs: resolvedTs, rrMs });

    // Trim buffer to MAX_RETAINED_MS (6 min) so memory stays strictly bounded.
    const retentionCutoff = resolvedTs - MAX_RETAINED_MS;
    let dropCount = 0;
    while (dropCount < this.samples.length && this.samples[dropCount].tsMs < retentionCutoff) {
      dropCount++;
    }
    if (dropCount > 0) {
      this.samples.splice(0, dropCount);
    }

    this.recompute(true);
    return this.snapshot;
  }

  getSnapshot(): HrvSnapshot {
    return this.snapshot;
  }

  getHistory(): readonly HrvHistoryPoint[] {
    return this.history;
  }

  private recompute(recordHistory: boolean): void {
    if (this.samples.length === 0) {
      this.snapshot = emptySnapshot(this.windowS);
      return;
    }

    const latestTs = this.samples[this.samples.length - 1].tsMs;
    const windowCutoff = latestTs - this.windowS * 1000;

    // Binary search for first sample inside the active rolling window.
    let lo = 0;
    let hi = this.samples.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (this.samples[mid].tsMs < windowCutoff) lo = mid + 1;
      else hi = mid;
    }

    const windowSlice = lo === 0 ? this.samples : this.samples.slice(lo);
    this.snapshot = analyzeRrSeries(windowSlice, {
      targetWindowS: this.windowS,
      filterConfig: this.filterConfig,
      includeSpectral: true,
    });

    if (
      recordHistory &&
      this.snapshot.timeDomain &&
      this.snapshot.nonlinear &&
      this.snapshot.timestampMs !== null
    ) {
      const lastPoint = this.history[this.history.length - 1];
      if (!lastPoint || this.snapshot.timestampMs - lastPoint.tsMs >= MIN_HISTORY_INTERVAL_MS) {
        this.history.push({
          tsMs: this.snapshot.timestampMs,
          rmssdMs: this.snapshot.timeDomain.rmssdMs,
          sdnnMs: this.snapshot.timeDomain.sdnnMs,
          lfHfRatio: this.snapshot.frequencyDomain?.lfHfRatio ?? null,
          baevskySi: this.snapshot.nonlinear.baevskySi,
          confidence: this.snapshot.quality.confidence,
        });
        if (this.history.length > MAX_HISTORY_POINTS) {
          this.history.shift();
        }
      }
    }
  }
}
