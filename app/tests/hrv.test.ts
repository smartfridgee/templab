import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  HrvEngine,
  analyzeRrSeries,
  filterRrSamples,
  type RrSample,
} from '../src/services/hrv/index.ts';

function buildSeries(rrs: number[], startTs = 1_700_000_000_000): RrSample[] {
  const out: RrSample[] = [];
  let t = startTs;
  for (const rr of rrs) {
    out.push({ tsMs: t, rrMs: rr });
    t += rr;
  }
  return out;
}

test('exact time-domain and Poincare math on alternating NN sequence', () => {
  // Alternating 800, 860, 800, 860... over 60 beats (~50 s):
  //   mean RR = 830 ms, HR = 72.3 bpm
  //   every successive diff is +-60 ms -> RMSSD = 60.0 ms, pNN50 = 100%, pNN20 = 100%
  //   Poincare x1 = +-60 / sqrt(2) = +-42.426 ms -> SD1 ~= 42.8 ms (sample N-1)
  const rrs = Array.from({ length: 60 }, (_, i) => (i % 2 === 0 ? 800 : 860));
  const snap = analyzeRrSeries(buildSeries(rrs), { targetWindowS: 60 });

  assert.equal(snap.quality.readiness, 'ready');
  assert.equal(snap.quality.artifactPct, 0);
  assert.equal(snap.quality.gapCount, 0);
  assert.ok(snap.timeDomain);
  assert.equal(snap.timeDomain.meanRrMs, 830);
  assert.equal(snap.timeDomain.meanHrBpm, 72.3);
  assert.equal(snap.timeDomain.rmssdMs, 60);
  assert.equal(snap.timeDomain.pnn50Pct, 100);
  assert.equal(snap.timeDomain.pnn20Pct, 100);
  assert.ok(Math.abs(snap.timeDomain.lnRmssd - Math.log(60)) < 0.01);

  assert.ok(snap.nonlinear);
  assert.ok(snap.nonlinear.sd1Ms >= 42 && snap.nonlinear.sd1Ms <= 43.5);
  assert.ok(snap.nonlinear.poincarePairs.length === 59);
});

test('artifact filter rejects out-of-range and ectopic beats without bridging RMSSD', () => {
  // Clean 800 / 820 alternating sequence (true RMSSD = 20 ms), with 2 injected artifacts:
  //   index 15: ectopic missed beat (1600 ms = 2x)
  //   index 30: out-of-range noise spike (180 ms)
  const rrs = Array.from({ length: 50 }, (_, i) => (i % 2 === 0 ? 800 : 820));
  rrs[15] = 1600;
  rrs[30] = 180;

  const filtered = filterRrSamples(buildSeries(rrs));
  assert.equal(filtered.beats[15].valid, false);
  assert.equal(filtered.beats[15].reason, 'ectopic');
  assert.equal(filtered.beats[16].contiguousWithPrev, false, 'must not bridge across ectopic beat');
  assert.equal(filtered.beats[30].valid, false);
  assert.equal(filtered.beats[30].reason, 'out_of_range');
  assert.equal(filtered.beats[31].contiguousWithPrev, false, 'must not bridge across out-of-range spike');

  const snap = analyzeRrSeries(buildSeries(rrs));
  assert.ok(snap.timeDomain);
  // True RMSSD of clean pairs is 20 ms; without artifact filtering it would blow up to > 150 ms.
  assert.ok(
    Math.abs(snap.timeDomain.rmssdMs - 20) < 0.5,
    `expected RMSSD ~20 ms after filtering, got ${snap.timeDomain.rmssdMs}`
  );
  assert.equal(snap.quality.validBeats, 48);
});

test('handles Aidlab ~250 ms BLE packet jitter as contiguous while catching real 4.7 s dropout', () => {
  const samples: RrSample[] = [];
  let ts = 1_700_000_000_000;
  for (let i = 0; i < 40; i++) {
    const rr = 700 + (i % 2 === 0 ? -10 : 10);
    // Simulate Aidlab's 250 ms packet timestamp quantization (+-125 ms jitter)
    const quantizedTs = i === 25 ? ts + 4712 : Math.round(ts / 250) * 250;
    samples.push({ tsMs: quantizedTs, rrMs: rr });
    ts = (i === 25 ? quantizedTs : ts) + rr;
  }
  const filtered = filterRrSamples(samples);
  assert.equal(filtered.gapCount, 1);
  assert.equal(filtered.beats[25].precededByGap, true);
  assert.equal(filtered.beats[25].contiguousWithPrev, false);
});

test('Lomb-Scargle PSD recovers exact LF and HF band power and peak frequencies (Parseval)', () => {
  // Construct a 150 s unevenly sampled beat series:
  //   RR(t) = 850 + 40 * sin(2*pi*0.10*t) + 50 * sin(2*pi*0.25*t)
  // Expected theoretical one-sided powers:
  //   LF (0.04 - 0.15 Hz): A^2 / 2 = 40^2 / 2 = 800 ms^2, peak at 0.10 Hz
  //   HF (0.15 - 0.40 Hz): A^2 / 2 = 50^2 / 2 = 1250 ms^2, peak at 0.25 Hz
  //   LF / HF = 800 / 1250 = 0.64
  const samples: RrSample[] = [];
  let tSec = 0;
  const originMs = 1_700_000_000_000;
  while (tSec < 150) {
    const rr =
      850 +
      40 * Math.sin(2 * Math.PI * 0.1 * tSec) +
      50 * Math.sin(2 * Math.PI * 0.25 * tSec);
    samples.push({ tsMs: originMs + Math.round(tSec * 1000), rrMs: rr });
    tSec += rr / 1000;
  }

  const snap = analyzeRrSeries(samples, { targetWindowS: 120 });
  assert.ok(snap.frequencyDomain, 'spectral metrics must be computed');
  const fd = snap.frequencyDomain;

  assert.ok(Math.abs(fd.lfPeakHz - 0.1) <= 0.008, `LF peak ${fd.lfPeakHz} Hz != 0.10 Hz`);
  assert.ok(Math.abs(fd.hfPeakHz - 0.25) <= 0.008, `HF peak ${fd.hfPeakHz} Hz != 0.25 Hz`);
  assert.ok(Math.abs(fd.lfMs2 - 800) / 800 < 0.15, `LF power ${fd.lfMs2} ms^2 far from 800`);
  assert.ok(Math.abs(fd.hfMs2 - 1250) / 1250 < 0.15, `HF power ${fd.hfMs2} ms^2 far from 1250`);
  assert.ok(Math.abs(fd.lfHfRatio - 0.64) < 0.12, `LF/HF ${fd.lfHfRatio} far from 0.64`);
  assert.equal(fd.lfReliable, true);
  assert.equal(fd.vlfReliable, true);
});

test('HrvEngine supports live window switching and resets on backwards seek', () => {
  const engine = new HrvEngine(60);
  const start = 1_700_000_000_000;
  let ts = start;
  // Push 130 s of beats: first 65 s low variability (+-10 ms), last 65 s high variability (+-45 ms)
  for (let i = 0; i < 160; i++) {
    const amp = ts - start < 65_000 ? 10 : 45;
    const rr = 800 + (i % 2 === 0 ? -amp : amp);
    engine.push(rr, ts);
    ts += rr;
  }

  const snap60 = engine.getSnapshot();
  assert.ok(snap60.timeDomain);
  assert.ok(snap60.timeDomain.rmssdMs > 80, `60s window should reflect high-HRV tail, got ${snap60.timeDomain.rmssdMs}`);

  const snap120 = engine.setWindowSeconds(120);
  assert.ok(snap120.timeDomain);
  assert.ok(
    snap120.timeDomain.rmssdMs < snap60.timeDomain.rmssdMs,
    `120s window (${snap120.timeDomain.rmssdMs}) should blend lower earlier segment`
  );
  assert.ok(engine.getHistory().length > 10);

  // Backwards timestamp (e.g. replay seek) resets cleanly
  const afterSeek = engine.push(800, start + 1000);
  assert.equal(afterSeek.quality.totalBeats, 1);
  assert.equal(afterSeek.quality.readiness, 'waiting');
});

test('real Aidmed One recordings (if present) produce physiologically consistent HRV', () => {
  const here = path.dirname(fileURLToPath(import.meta.url));
  const recRoot = path.resolve(here, '..', 'recordings');
  const rec1 = path.join(recRoot, '20261125_111256_sitting', 'rr.csv');
  const rec2 = path.join(recRoot, '20261202_103516_sitting', 'rr.csv');
  if (!fs.existsSync(rec1) || !fs.existsSync(rec2)) {
    return; // recordings are gitignored; skip on clean CI checkout
  }

  const loadRr = (csvPath: string): RrSample[] =>
    fs
      .readFileSync(csvPath, 'utf8')
      .trim()
      .split('\n')
      .slice(1)
      .map((line) => {
        const [devTs, , rr] = line.split(',');
        return { tsMs: Number(devTs), rrMs: Number(rr) };
      });

  const s1 = analyzeRrSeries(loadRr(rec1), { targetWindowS: 120 });
  const s2 = analyzeRrSeries(loadRr(rec2), { targetWindowS: 60 });

  assert.ok(s1.timeDomain && s1.nonlinear && s1.frequencyDomain);
  assert.ok(s2.timeDomain && s2.nonlinear);
  assert.equal(s2.quality.gapCount, 1, 'should detect the 4.7 s dropout in 20261202_103516_sitting');
  assert.ok(
    s1.timeDomain.rmssdMs > s2.timeDomain.rmssdMs * 2,
    `relaxed session RMSSD (${s1.timeDomain.rmssdMs}) should be much higher than activated session (${s2.timeDomain.rmssdMs})`
  );
  assert.ok(
    s1.nonlinear.baevskySi < s2.nonlinear.baevskySi,
    `relaxed session Baevsky SI (${s1.nonlinear.baevskySi}) should be lower than activated session (${s2.nonlinear.baevskySi})`
  );
});
