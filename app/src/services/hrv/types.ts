/**
 * Core HRV (Heart Rate Variability) domain types.
 *
 * Follows Task Force of the European Society of Cardiology & NASPE (1996),
 * Shaffer & Ginsberg (2017), and Kubios HRV conventions. Designed as a stable,
 * self-contained foundation for downstream ANS (Fight-or-Flight vs Chillout),
 * Stress Score, Recovery, and Experimental Phase analysis modules.
 */

export type HrvWindowSeconds = 60 | 120 | 300;

export interface RrSample {
  /** Device timestamp in Unix ms (or monotonic ms). */
  tsMs: number;
  /** Beat-to-beat R-R interval in milliseconds. */
  rrMs: number;
}

export type ArtifactReason = 'valid' | 'out_of_range' | 'ectopic';

export interface FilteredBeat {
  /** Original device timestamp (ms). */
  tsMs: number;
  /** R-R interval (ms). */
  rrMs: number;
  /**
   * Reconstructed physiological beat time in seconds (starts at 0 for the window).
   * Advances by `rrMs / 1000` inside continuous segments (avoiding BLE packet
   * quantization jitter) and by actual elapsed `tsMs` across dropouts.
   */
  beatTimeS: number;
  /** True when the beat passed physiological range & ectopic artifact filters. */
  valid: boolean;
  reason: ArtifactReason;
  /**
   * True only when both this beat and the immediately preceding beat are valid
   * AND no timestamp dropout separated them. Successive-difference metrics
   * (RMSSD, SDSD, pNN50, pNN20, Poincare SD1/SD2) strictly use contiguous pairs.
   */
  contiguousWithPrev: boolean;
  /** True when a dropout gap preceded this beat. */
  precededByGap: boolean;
}

export interface TimeDomainMetrics {
  /** Mean normal-to-normal (NN) interval, ms. */
  meanRrMs: number;
  /** Mean heart rate derived from mean NN (60000 / meanRrMs), BPM. */
  meanHrBpm: number;
  /** Sample standard deviation of valid NN intervals (N-1), ms. Overall ANS variability. */
  sdnnMs: number;
  /** Root mean square of contiguous successive NN differences, ms. Primary vagal/PNS marker. */
  rmssdMs: number;
  /** Natural log of RMSSD (linearizes parasympathetic tone; used by Firstbeat/Kubios). */
  lnRmssd: number;
  /** Sample standard deviation of contiguous successive NN differences, ms. */
  sdsdMs: number;
  /** Number of contiguous NN pairs differing by > 50 ms. */
  nn50: number;
  /** Percentage of contiguous NN pairs differing by > 50 ms (%). */
  pnn50Pct: number;
  /** Number of contiguous NN pairs differing by > 20 ms. */
  nn20: number;
  /** Percentage of contiguous NN pairs differing by > 20 ms (%). Sensitive in short/stressed windows. */
  pnn20Pct: number;
  /** Coefficient of variation: 100 * SDNN / meanRR (%). */
  cvPct: number;
}

export interface NonlinearMetrics {
  /** Poincare short-term variability perpendicular to the line of identity, ms (vagal). */
  sd1Ms: number;
  /** Poincare long-term variability along the line of identity, ms. */
  sd2Ms: number;
  /** Ratio SD2 / SD1 (higher = lower vagal / higher sympathetic dominance). */
  sd2Sd1Ratio: number;
  /** Area of the Poincare ellipse (pi * SD1 * SD2), ms^2. */
  ellipseAreaMs2: number;
  /** Baevsky Stress Index (SI = AMo / (2 * Mo * MxDMn)). Typical rest: 50-150, stress: > 200. */
  baevskySi: number;
  /** Square root of Baevsky SI (used by Kubios SNS index to linearize right-skewed SI). */
  baevskySqrtSi: number;
  /** Mode amplitude AMo (% of NN intervals in the modal 50 ms bin). */
  baevskyAmoPct: number;
  /** Mode bin center Mo (seconds). */
  baevskyMoS: number;
  /** Variation range MxDMn = max(NN) - min(NN) (seconds). */
  baevskyMxdmnS: number;
  /** Contiguous valid (NN_i, NN_{i+1}) pairs in ms for Poincare scatter plotting. */
  poincarePairs: Array<[number, number]>;
}

export interface PsdPoint {
  freqHz: number;
  /** One-sided power spectral density, ms^2 / Hz. */
  powerMs2Hz: number;
}

export interface FrequencyDomainMetrics {
  /** Very Low Frequency power (0.0033 - 0.04 Hz), ms^2. Reliable only on >= 120 s windows. */
  vlfMs2: number;
  /** Low Frequency power (0.04 - 0.15 Hz), ms^2. Baroreflex / mixed SNS+PNS. */
  lfMs2: number;
  /** High Frequency power (0.15 - 0.40 Hz), ms^2. Parasympathetic / RSA breathing band. */
  hfMs2: number;
  /** Total spectral power (VLF + LF + HF), ms^2. */
  totalPowerMs2: number;
  /** Normalized LF power: 100 * LF / (LF + HF), n.u. */
  lfNu: number;
  /** Normalized HF power: 100 * HF / (LF + HF), n.u. */
  hfNu: number;
  /** Sympathovagal balance ratio LF / HF. */
  lfHfRatio: number;
  /** Dominant frequency in the LF band (Hz). */
  lfPeakHz: number;
  /** Dominant frequency in the HF band (Hz); hfPeakHz * 60 estimates respiration rate (Br/min). */
  hfPeakHz: number;
  /** True when the window spans >= 60 s (LF band resolves >= 2.4 cycles). */
  lfReliable: boolean;
  /** True when the window spans >= 120 s (VLF band is meaningful). */
  vlfReliable: boolean;
  /** Lomb-Scargle PSD curve for plotting (0.004 - 0.50 Hz). */
  psd: PsdPoint[];
}

export type HrvReadiness = 'waiting' | 'warming_up' | 'ready';

export interface HrvQuality {
  readiness: HrvReadiness;
  /** True when frequency-domain Lomb-Scargle PSD is available (>= 30 s & >= 25 valid beats). */
  spectralReady: boolean;
  /** Actual physiological time span covered by beats in the current window (seconds). */
  windowDurationS: number;
  /** Configured rolling window length (seconds). */
  targetWindowS: HrvWindowSeconds;
  /** Total raw RR intervals in the window. */
  totalBeats: number;
  /** Valid NN intervals after range & ectopic filtering. */
  validBeats: number;
  /** Contiguous valid NN pairs used for RMSSD / pNN50 / Poincare. */
  validPairs: number;
  /** Rejected beats as percentage of totalBeats (0 - 100). */
  artifactPct: number;
  /** Number of timestamp dropouts detected in the window. */
  gapCount: number;
  /**
   * Overall window reliability in [0, 1] for downstream consumers (e.g. Stress / ANS classifiers).
   * Accounts for window fill ratio, artifact fraction, and dropout gaps.
   */
  confidence: number;
}

export interface HrvSnapshot {
  /** Device timestamp (ms) of the latest beat, or null when empty. */
  timestampMs: number | null;
  timeDomain: TimeDomainMetrics | null;
  nonlinear: NonlinearMetrics | null;
  frequencyDomain: FrequencyDomainMetrics | null;
  quality: HrvQuality;
}

export interface HrvHistoryPoint {
  tsMs: number;
  rmssdMs: number;
  sdnnMs: number;
  lfHfRatio: number | null;
  baevskySi: number;
  confidence: number;
}

export interface HrvFilterConfig {
  /** Minimum plausible RR interval (ms). Default 300 ms (200 BPM). */
  minRrMs: number;
  /** Maximum plausible RR interval (ms). Default 2000 ms (30 BPM). */
  maxRrMs: number;
  /** Maximum relative deviation from local median before flagging ectopic/artifact. Default 0.25 (25%). */
  ectopicThresholdRatio: number;
  /** Odd window size (in beats) for local median reference. Default 11. */
  medianWindowBeats: number;
}

export const DEFAULT_HRV_FILTER_CONFIG: HrvFilterConfig = {
  minRrMs: 300,
  maxRrMs: 2000,
  ectopicThresholdRatio: 0.25,
  medianWindowBeats: 11,
};
