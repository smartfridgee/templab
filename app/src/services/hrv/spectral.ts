/**
 * Frequency-domain HRV via exact Lomb-Scargle periodogram on the unevenly
 * sampled beat timeline.
 *
 * Why Lomb-Scargle instead of uniform spline resampling + FFT:
 *   - NN intervals are inherently unevenly sampled (one point per heartbeat)
 *     and contain occasional dropout gaps after artifact removal.
 *   - Lomb-Scargle handles irregular spacing and gaps directly without
 *     introducing interpolation low-pass distortion (Clifford & Tarassenko 2005).
 *   - Scaled to physical one-sided PSD units (ms^2 / Hz) so that integrating
 *     over a sinusoidal component of amplitude A recovers A^2 / 2 (Parseval).
 */

import type { FilteredBeat, FrequencyDomainMetrics, PsdPoint } from './types.ts';

const MIN_FREQ_HZ = 0.004;
const MAX_FREQ_HZ = 0.5;
const FREQ_STEP_HZ = 0.004; // 125 bins: 0.004 .. 0.500 Hz

export const BAND_VLF: readonly [number, number] = [0.0033, 0.04];
export const BAND_LF: readonly [number, number] = [0.04, 0.15];
export const BAND_HF: readonly [number, number] = [0.15, 0.4];

/** Ordinary least-squares linear detrending to remove DC & slow drift before PSD. */
function detrendLinear(t: readonly number[], y: readonly number[]): number[] {
  const n = t.length;
  let meanT = 0;
  let meanY = 0;
  for (let i = 0; i < n; i++) {
    meanT += t[i];
    meanY += y[i];
  }
  meanT /= n;
  meanY /= n;

  let cov = 0;
  let varT = 0;
  for (let i = 0; i < n; i++) {
    const dt = t[i] - meanT;
    cov += dt * (y[i] - meanY);
    varT += dt * dt;
  }
  const slope = varT > 1e-12 ? cov / varT : 0;
  const intercept = meanY - slope * meanT;

  const out = new Array<number>(n);
  for (let i = 0; i < n; i++) {
    out[i] = y[i] - (intercept + slope * t[i]);
  }
  return out;
}

/** Trapezoidal integration of PSD within [fLo, fHi] Hz, plus peak frequency. */
function integrateBand(
  psd: readonly PsdPoint[],
  fLo: number,
  fHi: number
): { power: number; peakHz: number } {
  let power = 0;
  let peakPower = -1;
  let peakHz = (fLo + fHi) * 0.5;

  for (let i = 0; i < psd.length; i++) {
    const p = psd[i];
    if (p.freqHz >= fLo && p.freqHz <= fHi) {
      if (p.powerMs2Hz > peakPower) {
        peakPower = p.powerMs2Hz;
        peakHz = p.freqHz;
      }
    }
    if (i > 0) {
      const prev = psd[i - 1];
      const segLo = Math.max(prev.freqHz, fLo);
      const segHi = Math.min(p.freqHz, fHi);
      if (segHi > segLo) {
        const span = p.freqHz - prev.freqHz;
        const pLo = prev.powerMs2Hz + ((p.powerMs2Hz - prev.powerMs2Hz) * (segLo - prev.freqHz)) / span;
        const pHi = prev.powerMs2Hz + ((p.powerMs2Hz - prev.powerMs2Hz) * (segHi - prev.freqHz)) / span;
        power += 0.5 * (pLo + pHi) * (segHi - segLo);
      }
    }
  }
  return { power, peakHz };
}

function round(v: number, digits = 2): number {
  const f = Math.pow(10, digits);
  return Math.round(v * f) / f;
}

/**
 * Computes Lomb-Scargle PSD and Task Force band powers.
 * Requires at least 25 valid beats covering at least 30 seconds.
 */
export function computeFrequencyDomain(beats: readonly FilteredBeat[]): FrequencyDomainMetrics | null {
  const times: number[] = [];
  const values: number[] = [];

  for (let i = 0; i < beats.length; i++) {
    const b = beats[i];
    if (!b.valid) continue;
    times.push(b.beatTimeS);
    values.push(b.rrMs);
  }

  const n = times.length;
  if (n < 25) return null;

  const durationS = times[n - 1] - times[0];
  if (durationS < 30) return null;

  const y = detrendLinear(times, values);

  // Physical one-sided PSD scaling factor:
  // For a sinusoid A cos(w0 t), unnormalized P_LS(w0) = (N / 4) A^2 and main-lobe
  // equivalent noise bandwidth is 1 / T, so (2 * T / N) * P_LS integrates to A^2 / 2.
  const scale = (2 * durationS) / n;

  const psd: PsdPoint[] = [];
  const numBins = Math.round((MAX_FREQ_HZ - MIN_FREQ_HZ) / FREQ_STEP_HZ) + 1;

  for (let k = 0; k < numBins; k++) {
    const freqHz = MIN_FREQ_HZ + k * FREQ_STEP_HZ;
    const w = 2 * Math.PI * freqHz;

    // Phase offset tau making cos/sin orthogonal on the irregular time grid.
    let sumSin2 = 0;
    let sumCos2 = 0;
    for (let j = 0; j < n; j++) {
      const twoWt = 2 * w * times[j];
      sumSin2 += Math.sin(twoWt);
      sumCos2 += Math.cos(twoWt);
    }
    const tau = Math.atan2(sumSin2, sumCos2) / (2 * w);

    let yc = 0;
    let ys = 0;
    let cc = 0;
    let ss = 0;
    for (let j = 0; j < n; j++) {
      const arg = w * (times[j] - tau);
      const c = Math.cos(arg);
      const s = Math.sin(arg);
      yc += y[j] * c;
      ys += y[j] * s;
      cc += c * c;
      ss += s * s;
    }

    const pCos = cc > 1e-12 ? (yc * yc) / cc : 0;
    const pSin = ss > 1e-12 ? (ys * ys) / ss : 0;
    const pLs = 0.5 * (pCos + pSin);
    const powerMs2Hz = pLs * scale;

    psd.push({
      freqHz: round(freqHz, 4),
      powerMs2Hz: round(powerMs2Hz, 2),
    });
  }

  const vlf = integrateBand(psd, BAND_VLF[0], BAND_VLF[1]);
  const lf = integrateBand(psd, BAND_LF[0], BAND_LF[1]);
  const hf = integrateBand(psd, BAND_HF[0], BAND_HF[1]);
  const totalPowerMs2 = vlf.power + lf.power + hf.power;
  const lfPlusHf = lf.power + hf.power;
  const lfNu = lfPlusHf > 1e-9 ? (100 * lf.power) / lfPlusHf : 0;
  const hfNu = lfPlusHf > 1e-9 ? (100 * hf.power) / lfPlusHf : 0;
  const lfHfRatio = hf.power > 1e-9 ? lf.power / hf.power : 0;

  return {
    vlfMs2: round(vlf.power, 1),
    lfMs2: round(lf.power, 1),
    hfMs2: round(hf.power, 1),
    totalPowerMs2: round(totalPowerMs2, 1),
    lfNu: round(lfNu, 1),
    hfNu: round(hfNu, 1),
    lfHfRatio: round(lfHfRatio, 2),
    lfPeakHz: round(lf.peakHz, 3),
    hfPeakHz: round(hf.peakHz, 3),
    lfReliable: durationS >= 60,
    vlfReliable: durationS >= 120,
    psd,
  };
}
