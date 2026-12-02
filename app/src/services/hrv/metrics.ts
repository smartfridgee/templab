/**
 * Time-domain, Poincare (nonlinear), and geometric (Baevsky Stress Index) HRV metrics.
 *
 * Formulas follow Task Force (1996), Shaffer & Ginsberg (2017), and Kubios HRV.
 * All successive-difference metrics operate strictly on contiguous valid NN pairs
 * (never bridging across rejected artifacts or BLE dropout gaps).
 */

import type { FilteredBeat, NonlinearMetrics, TimeDomainMetrics } from './types.ts';

function sampleStd(values: readonly number[], mean: number): number {
  const n = values.length;
  if (n < 2) return 0;
  let sumSq = 0;
  for (let i = 0; i < n; i++) {
    const d = values[i] - mean;
    sumSq += d * d;
  }
  return Math.sqrt(sumSq / (n - 1));
}

function round(v: number, digits = 2): number {
  const f = Math.pow(10, digits);
  return Math.round(v * f) / f;
}

export function computeTimeDomain(beats: readonly FilteredBeat[]): TimeDomainMetrics | null {
  const validRrs: number[] = [];
  const diffs: number[] = [];

  for (let i = 0; i < beats.length; i++) {
    const b = beats[i];
    if (!b.valid) continue;
    validRrs.push(b.rrMs);
    if (b.contiguousWithPrev) {
      diffs.push(b.rrMs - beats[i - 1].rrMs);
    }
  }

  if (validRrs.length < 5 || diffs.length < 3) {
    return null;
  }

  let sumRr = 0;
  for (let i = 0; i < validRrs.length; i++) sumRr += validRrs[i];
  const meanRrMs = sumRr / validRrs.length;
  const meanHrBpm = 60000 / meanRrMs;
  const sdnnMs = sampleStd(validRrs, meanRrMs);

  let sumDiffSq = 0;
  let sumDiff = 0;
  let nn50 = 0;
  let nn20 = 0;
  for (let i = 0; i < diffs.length; i++) {
    const d = diffs[i];
    sumDiff += d;
    sumDiffSq += d * d;
    const absD = Math.abs(d);
    if (absD > 50) nn50++;
    if (absD > 20) nn20++;
  }

  const rmssdMs = Math.sqrt(sumDiffSq / diffs.length);
  const lnRmssd = Math.log(Math.max(rmssdMs, 1e-6));
  const meanDiff = sumDiff / diffs.length;
  const sdsdMs = sampleStd(diffs, meanDiff);
  const pnn50Pct = (100 * nn50) / diffs.length;
  const pnn20Pct = (100 * nn20) / diffs.length;
  const cvPct = (100 * sdnnMs) / meanRrMs;

  return {
    meanRrMs: round(meanRrMs, 1),
    meanHrBpm: round(meanHrBpm, 1),
    sdnnMs: round(sdnnMs, 1),
    rmssdMs: round(rmssdMs, 1),
    lnRmssd: round(lnRmssd, 3),
    sdsdMs: round(sdsdMs, 1),
    nn50,
    pnn50Pct: round(pnn50Pct, 1),
    nn20,
    pnn20Pct: round(pnn20Pct, 1),
    cvPct: round(cvPct, 2),
  };
}

export function computeNonlinear(beats: readonly FilteredBeat[]): NonlinearMetrics | null {
  const validRrs: number[] = [];
  const pairs: Array<[number, number]> = [];

  for (let i = 0; i < beats.length; i++) {
    const b = beats[i];
    if (!b.valid) continue;
    validRrs.push(b.rrMs);
    if (b.contiguousWithPrev) {
      pairs.push([beats[i - 1].rrMs, b.rrMs]);
    }
  }

  if (validRrs.length < 5 || pairs.length < 3) {
    return null;
  }

  // Exact Poincare rotated-axis decomposition on contiguous (NN_i, NN_{i+1}) pairs:
  //   x1 = (NN_{i+1} - NN_i) / sqrt(2)  -> SD1 (perpendicular to identity line)
  //   x2 = (NN_{i+1} + NN_i) / sqrt(2)  -> SD2 (along identity line)
  const invSqrt2 = Math.SQRT1_2;
  const x1: number[] = new Array(pairs.length);
  const x2: number[] = new Array(pairs.length);
  let meanX1 = 0;
  let meanX2 = 0;

  for (let i = 0; i < pairs.length; i++) {
    const [rr0, rr1] = pairs[i];
    const u = (rr1 - rr0) * invSqrt2;
    const v = (rr1 + rr0) * invSqrt2;
    x1[i] = u;
    x2[i] = v;
    meanX1 += u;
    meanX2 += v;
  }
  meanX1 /= pairs.length;
  meanX2 /= pairs.length;

  const sd1Ms = sampleStd(x1, meanX1);
  const sd2Ms = sampleStd(x2, meanX2);
  const sd2Sd1Ratio = sd1Ms > 1e-6 ? sd2Ms / sd1Ms : 0;
  const ellipseAreaMs2 = Math.PI * sd1Ms * sd2Ms;

  // Baevsky Stress Index (SI) with standard 50 ms histogram bin width.
  const binWidthMs = 50;
  const bins = new Map<number, number>();
  let minRr = Infinity;
  let maxRr = -Infinity;

  for (let i = 0; i < validRrs.length; i++) {
    const rr = validRrs[i];
    if (rr < minRr) minRr = rr;
    if (rr > maxRr) maxRr = rr;
    const binStart = Math.floor(rr / binWidthMs) * binWidthMs;
    bins.set(binStart, (bins.get(binStart) ?? 0) + 1);
  }

  let modalBinStart = Math.floor(minRr / binWidthMs) * binWidthMs;
  let modalCount = 0;
  for (const [binStart, count] of bins) {
    if (count > modalCount || (count === modalCount && binStart < modalBinStart)) {
      modalCount = count;
      modalBinStart = binStart;
    }
  }

  const baevskyAmoPct = (100 * modalCount) / validRrs.length;
  const baevskyMoS = (modalBinStart + binWidthMs * 0.5) / 1000;
  // Floor variation range at 0.05 s (one bin width) to avoid infinity on flat synthetic RR.
  const baevskyMxdmnS = Math.max(0.05, (maxRr - minRr) / 1000);
  const baevskySi = baevskyAmoPct / (2 * baevskyMoS * baevskyMxdmnS);
  const baevskySqrtSi = Math.sqrt(Math.max(0, baevskySi));

  return {
    sd1Ms: round(sd1Ms, 1),
    sd2Ms: round(sd2Ms, 1),
    sd2Sd1Ratio: round(sd2Sd1Ratio, 2),
    ellipseAreaMs2: round(ellipseAreaMs2, 1),
    baevskySi: round(baevskySi, 1),
    baevskySqrtSi: round(baevskySqrtSi, 2),
    baevskyAmoPct: round(baevskyAmoPct, 1),
    baevskyMoS: round(baevskyMoS, 3),
    baevskyMxdmnS: round(baevskyMxdmnS, 3),
    poincarePairs: pairs,
  };
}
