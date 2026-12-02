import React, { useMemo } from 'react';
import {
  BAND_HF,
  BAND_LF,
  BAND_VLF,
  type FrequencyDomainMetrics,
  type HrvHistoryPoint,
  type HrvSnapshot,
  type HrvWindowSeconds,
  type NonlinearMetrics,
} from '../services/hrv';
import './HrvPanel.css';

interface HrvPanelProps {
  snapshot: HrvSnapshot;
  history: readonly HrvHistoryPoint[];
  windowSeconds: HrvWindowSeconds;
  onWindowChange: (seconds: HrvWindowSeconds) => void;
  isConnected: boolean;
  replay?: boolean;
}

const WINDOWS: Array<{ s: HrvWindowSeconds; label: string }> = [
  { s: 60, label: '60s' },
  { s: 120, label: '2 min' },
  { s: 300, label: '5 min' },
];

const PoincarePlot: React.FC<{
  nonlinear: NonlinearMetrics | null;
  meanRrMs: number | null;
  isConnected: boolean;
}> = ({ nonlinear, meanRrMs, isConnected }) => {
  const size = 240;
  const pad = 32;
  const plotSize = size - pad * 2;

  const geometry = useMemo(() => {
    if (!nonlinear || nonlinear.poincarePairs.length === 0 || meanRrMs === null) return null;
    let minVal = Infinity;
    let maxVal = -Infinity;
    for (const [x, y] of nonlinear.poincarePairs) {
      if (x < minVal) minVal = x;
      if (y < minVal) minVal = y;
      if (x > maxVal) maxVal = x;
      if (y > maxVal) maxVal = y;
    }
    const margin = Math.max(40, (maxVal - minVal) * 0.2);
    const domainMin = Math.floor((minVal - margin) / 50) * 50;
    const domainMax = Math.ceil((maxVal + margin) / 50) * 50;
    const span = Math.max(100, domainMax - domainMin);

    const toX = (v: number) => pad + ((v - domainMin) / span) * plotSize;
    const toY = (v: number) => size - pad - ((v - domainMin) / span) * plotSize;
    const scale = plotSize / span;

    return {
      domainMin,
      domainMax,
      cx: toX(meanRrMs),
      cy: toY(meanRrMs),
      rx: Math.max(1.5, nonlinear.sd2Ms * scale),
      ry: Math.max(1.5, nonlinear.sd1Ms * scale),
      points: nonlinear.poincarePairs.map(([x, y]) => [toX(x), toY(y)] as const),
    };
  }, [nonlinear, meanRrMs, plotSize]);

  return (
    <div className="hrv-chart-box">
      <div className="hrv-chart-head">
        <span className="hrv-chart-title">Poincaré Plot (NNₙ vs NNₙ₊₁)</span>
        {nonlinear && (
          <span className="hrv-chart-badge">
            SD2/SD1 <strong>{nonlinear.sd2Sd1Ratio.toFixed(2)}</strong>
          </span>
        )}
      </div>

      {geometry && isConnected ? (
        <svg viewBox={`0 0 ${size} ${size}`} className="hrv-svg poincare-svg" role="img" aria-label="Poincare HRV plot">
          {/* Plot frame */}
          <rect x={pad} y={pad} width={plotSize} height={plotSize} fill="#070d14" stroke="#1e3142" strokeWidth="1" />

          {/* Grid quarters */}
          {[0.25, 0.5, 0.75].map((f) => {
            const gx = pad + f * plotSize;
            const gy = pad + f * plotSize;
            return (
              <g key={f}>
                <line x1={gx} y1={pad} x2={gx} y2={pad + plotSize} stroke="#0f202c" strokeWidth="1" />
                <line x1={pad} y1={gy} x2={pad + plotSize} y2={gy} stroke="#0f202c" strokeWidth="1" />
              </g>
            );
          })}

          {/* Identity line y = x */}
          <line
            x1={pad}
            y1={size - pad}
            x2={size - pad}
            y2={pad}
            stroke="#1f4152"
            strokeWidth="1"
            strokeDasharray="4 4"
          />

          {/* Scatter points */}
          {geometry.points.map(([px, py], idx) => {
            const isNewest = idx === geometry.points.length - 1;
            return (
              <circle
                key={idx}
                cx={px}
                cy={py}
                r={isNewest ? 3.4 : 2.1}
                fill={isNewest ? '#6ee7b7' : '#10b981'}
                fillOpacity={isNewest ? 1 : 0.6}
              />
            );
          })}

          {/* SD1/SD2 confidence ellipse rotated -45 deg in SVG coords (up-right identity axis) */}
          <g transform={`translate(${geometry.cx} ${geometry.cy}) rotate(-45)`}>
            <ellipse
              cx={0}
              cy={0}
              rx={geometry.rx}
              ry={geometry.ry}
              fill="rgba(6, 182, 212, 0.12)"
              stroke="#06b6d4"
              strokeWidth="1.6"
            />
            {/* SD2 axis (along identity line) */}
            <line x1={-geometry.rx} y1={0} x2={geometry.rx} y2={0} stroke="#10b981" strokeWidth="1.2" />
            {/* SD1 axis (perpendicular, vagal short-term) */}
            <line x1={0} y1={-geometry.ry} x2={0} y2={geometry.ry} stroke="#22d3ee" strokeWidth="1.4" />
          </g>

          {/* Axis labels */}
          <text x={pad} y={size - 10} className="hrv-axis-label">
            {geometry.domainMin} ms
          </text>
          <text x={size - pad} y={size - 10} textAnchor="end" className="hrv-axis-label">
            {geometry.domainMax} ms
          </text>
          <text x={pad + plotSize / 2} y={size - 10} textAnchor="middle" className="hrv-axis-title">
            NNₙ
          </text>
          <text
            x={11}
            y={pad + plotSize / 2}
            textAnchor="middle"
            transform={`rotate(-90 11 ${pad + plotSize / 2})`}
            className="hrv-axis-title"
          >
            NNₙ₊₁
          </text>
        </svg>
      ) : (
        <div className="hrv-chart-empty">
          {isConnected ? 'Waiting for ≥ 10 s of clean RR intervals...' : 'Connect device or start Replay'}
        </div>
      )}

      <div className="hrv-chart-footer">
        <span>
          <i className="dot dot-cyan" /> SD1: <strong>{nonlinear && isConnected ? `${nonlinear.sd1Ms} ms` : '—'}</strong>
        </span>
        <span>
          <i className="dot dot-green" /> SD2: <strong>{nonlinear && isConnected ? `${nonlinear.sd2Ms} ms` : '—'}</strong>
        </span>
        <span>
          Area: <strong>{nonlinear && isConnected ? `${Math.round(nonlinear.ellipseAreaMs2)} ms²` : '—'}</strong>
        </span>
      </div>
    </div>
  );
};

const PsdSpectrumPlot: React.FC<{
  spectral: FrequencyDomainMetrics | null;
  windowDurationS: number;
  isConnected: boolean;
}> = ({ spectral, windowDurationS, isConnected }) => {
  const width = 420;
  const height = 220;
  const padL = 40;
  const padR = 14;
  const padT = 16;
  const padB = 30;
  const plotW = width - padL - padR;
  const plotH = height - padT - padB;
  const maxFreq = 0.5;

  const paths = useMemo(() => {
    if (!spectral || spectral.psd.length < 2) return null;
    let maxP = 0;
    for (const p of spectral.psd) {
      if (p.powerMs2Hz > maxP) maxP = p.powerMs2Hz;
    }
    const yMax = Math.max(100, maxP * 1.15);
    const toX = (f: number) => padL + (Math.min(maxFreq, Math.max(0, f)) / maxFreq) * plotW;
    const toY = (p: number) => padT + plotH - (Math.min(yMax, Math.max(0, p)) / yMax) * plotH;

    const bandArea = (lo: number, hi: number): string => {
      const pts = spectral.psd.filter((p) => p.freqHz >= lo && p.freqHz <= hi);
      if (pts.length === 0) return '';
      const baseY = padT + plotH;
      const cmds = [`M ${toX(pts[0].freqHz).toFixed(1)} ${baseY.toFixed(1)}`];
      for (const p of pts) {
        cmds.push(`L ${toX(p.freqHz).toFixed(1)} ${toY(p.powerMs2Hz).toFixed(1)}`);
      }
      cmds.push(`L ${toX(pts[pts.length - 1].freqHz).toFixed(1)} ${baseY.toFixed(1)} Z`);
      return cmds.join(' ');
    };

    const line = spectral.psd
      .map((p, i) => `${i === 0 ? 'M' : 'L'} ${toX(p.freqHz).toFixed(1)} ${toY(p.powerMs2Hz).toFixed(1)}`)
      .join(' ');

    return {
      yMax: Math.round(yMax),
      line,
      vlfArea: bandArea(BAND_VLF[0], BAND_VLF[1]),
      lfArea: bandArea(BAND_LF[0], BAND_LF[1]),
      hfArea: bandArea(BAND_HF[0], BAND_HF[1]),
      toX,
    };
  }, [spectral, plotW, plotH]);

  const progressPct = Math.min(100, Math.round((windowDurationS / 30) * 100));

  return (
    <div className="hrv-chart-box">
      <div className="hrv-chart-head">
        <span className="hrv-chart-title">Lomb-Scargle Spectrum (PSD)</span>
        {spectral && isConnected && (
          <span className="hrv-chart-badge">
            HF peak <strong>{spectral.hfPeakHz.toFixed(2)} Hz</strong> (~{Math.round(spectral.hfPeakHz * 60)} Br/min)
          </span>
        )}
      </div>

      {paths && spectral && isConnected ? (
        <svg viewBox={`0 0 ${width} ${height}`} className="hrv-svg psd-svg" role="img" aria-label="HRV PSD spectrum">
          <rect x={padL} y={padT} width={plotW} height={plotH} fill="#070d14" stroke="#1e3142" strokeWidth="1" />

          {/* Vertical band dividers (0.04, 0.15, 0.40 Hz) */}
          {[0.04, 0.15, 0.4].map((f) => (
            <line
              key={f}
              x1={paths.toX(f)}
              y1={padT}
              x2={paths.toX(f)}
              y2={padT + plotH}
              stroke="#1a3444"
              strokeWidth="1"
              strokeDasharray="3 3"
            />
          ))}

          {/* Shaded physiological bands */}
          {paths.vlfArea && <path d={paths.vlfArea} fill="rgba(148, 163, 184, 0.25)" />}
          {paths.lfArea && <path d={paths.lfArea} fill="rgba(245, 158, 11, 0.34)" />}
          {paths.hfArea && <path d={paths.hfArea} fill="rgba(16, 185, 129, 0.36)" />}

          {/* PSD curve */}
          <path d={paths.line} fill="none" stroke="#e2e8f0" strokeWidth="1.6" strokeLinejoin="round" />

          {/* Band labels */}
          <text x={paths.toX(0.02)} y={padT + 13} textAnchor="middle" className="hrv-band-tag vlf">
            VLF
          </text>
          <text x={paths.toX(0.095)} y={padT + 13} textAnchor="middle" className="hrv-band-tag lf">
            LF
          </text>
          <text x={paths.toX(0.275)} y={padT + 13} textAnchor="middle" className="hrv-band-tag hf">
            HF (RSA)
          </text>

          {/* X-axis frequency ticks */}
          {[0, 0.04, 0.15, 0.4, 0.5].map((f) => (
            <text key={f} x={paths.toX(f)} y={height - 10} textAnchor="middle" className="hrv-axis-label">
              {f === 0 ? '0' : f.toFixed(2)}
            </text>
          ))}
          <text x={width - padR} y={height - 10} textAnchor="end" className="hrv-axis-title">
            Hz
          </text>

          {/* Y-axis max label */}
          <text x={padL - 5} y={padT + 9} textAnchor="end" className="hrv-axis-label">
            {paths.yMax >= 1000 ? `${(paths.yMax / 1000).toFixed(1)}k` : paths.yMax}
          </text>
          <text x={padL - 5} y={padT + plotH} textAnchor="end" className="hrv-axis-label">
            0
          </text>
        </svg>
      ) : (
        <div className="hrv-chart-empty">
          {isConnected ? (
            <div className="hrv-warmup-box">
              <span>Collecting ≥ 30 s for Lomb-Scargle PSD ({windowDurationS.toFixed(0)} / 30 s)</span>
              <div className="hrv-progress">
                <div className="hrv-progress-fill" style={{ width: `${progressPct}%` }} />
              </div>
            </div>
          ) : (
            'Connect device or start Replay'
          )}
        </div>
      )}

      <div className="hrv-chart-footer">
        <span>
          <i className="dot dot-slate" /> VLF:{' '}
          <strong>{spectral && isConnected ? `${Math.round(spectral.vlfMs2)} ms²` : '—'}</strong>
        </span>
        <span>
          <i className="dot dot-amber" /> LF:{' '}
          <strong>{spectral && isConnected ? `${Math.round(spectral.lfMs2)} ms²` : '—'}</strong>
          {spectral && isConnected && !spectral.lfReliable && <em className="hrv-subtle"> (&lt;60s)</em>}
        </span>
        <span>
          <i className="dot dot-green" /> HF:{' '}
          <strong>{spectral && isConnected ? `${Math.round(spectral.hfMs2)} ms²` : '—'}</strong>
        </span>
      </div>
    </div>
  );
};

const RmssdSparkline: React.FC<{ history: readonly HrvHistoryPoint[] }> = ({ history }) => {
  if (history.length < 3) return null;
  const w = 600;
  const h = 44;
  let min = Infinity;
  let max = -Infinity;
  for (const p of history) {
    if (p.rmssdMs < min) min = p.rmssdMs;
    if (p.rmssdMs > max) max = p.rmssdMs;
  }
  const span = Math.max(10, max - min);
  const pts = history
    .map((p, i) => {
      const x = (i / (history.length - 1)) * w;
      const y = h - 4 - ((p.rmssdMs - min) / span) * (h - 8);
      return `${i === 0 ? 'M' : 'L'} ${x.toFixed(1)} ${y.toFixed(1)}`;
    })
    .join(' ');

  return (
    <div className="hrv-trend-bar">
      <div className="hrv-trend-meta">
        <span>RMSSD Session Trend</span>
        <span className="hrv-trend-range">
          min {min.toFixed(1)} ms · max {max.toFixed(1)} ms
        </span>
      </div>
      <svg viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" className="hrv-sparkline">
        <path d={pts} fill="none" stroke="#10b981" strokeWidth="2" strokeLinejoin="round" />
      </svg>
    </div>
  );
};

export const HrvPanel: React.FC<HrvPanelProps> = ({
  snapshot,
  history,
  windowSeconds,
  onWindowChange,
  isConnected,
  replay = false,
}) => {
  const { timeDomain: td, nonlinear: nl, frequencyDomain: fd, quality: q } = snapshot;

  const statusPill = (() => {
    if (!isConnected) return { text: 'Standby', cls: 'inactive' };
    if (q.readiness === 'waiting') {
      return { text: `Collecting (${q.windowDurationS.toFixed(0)}s / 10s)`, cls: 'warn' };
    }
    if (q.readiness === 'warming_up') {
      return { text: `Warming up (${q.windowDurationS.toFixed(0)}s)`, cls: 'warn' };
    }
    return { text: `Ready • ${q.windowDurationS.toFixed(0)}s (${q.validBeats} NN)`, cls: 'active' };
  })();

  const siTone = (() => {
    if (!nl || !isConnected) return '';
    if (nl.baevskySi > 250) return 'warn-high';
    if (nl.baevskySi < 150) return 'tone-good';
    return '';
  })();

  return (
    <div className="hrv-panel-card">
      <div className="hrv-panel-header">
        <div className="hrv-title-group">
          <span className="card-icon hrv-icon">
            <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="2">
              <path d="M3 12h3l2-6 4 12 3-8 2 2h4" />
            </svg>
          </span>
          <div>
            <div className="hrv-title-row">
              <h2 className="hrv-title">Heart Rate Variability (HRV)</h2>
              {replay && <span className="hrv-replay-tag">REPLAY</span>}
            </div>
            <p className="hrv-subtitle">
              Artifact-filtered NN analysis • Time-domain, Poincaré &amp; Lomb-Scargle PSD
            </p>
          </div>
        </div>

        <div className="hrv-header-controls">
          <span className={`status-pill ${statusPill.cls}`}>{statusPill.text}</span>

          {isConnected && q.totalBeats > 0 && (
            <span
              className={`hrv-quality-pill ${q.artifactPct > 10 || q.gapCount > 0 ? 'warn' : ''}`}
              title={`Confidence ${Math.round(q.confidence * 100)}% | Artifacts ${q.artifactPct}% | Gaps ${q.gapCount}`}
            >
              Conf {Math.round(q.confidence * 100)}% · Art {q.artifactPct.toFixed(0)}%
              {q.gapCount > 0 ? ` · ${q.gapCount} gap${q.gapCount > 1 ? 's' : ''}` : ''}
            </span>
          )}

          <div className="hrv-window-group" role="group" aria-label="HRV analysis window">
            {WINDOWS.map((w) => (
              <button
                key={w.s}
                type="button"
                className={`btn-toolbar-toggle ${windowSeconds === w.s ? 'active' : ''}`}
                onClick={() => onWindowChange(w.s)}
                title={`Rolling ${w.label} HRV analysis window`}
              >
                {w.label}
              </button>
            ))}
          </div>
        </div>
      </div>

      {/* Primary KPI Grid */}
      <div className="hrv-kpi-grid">
        <div className="hrv-kpi hero">
          <span className="hrv-kpi-label">RMSSD</span>
          <div className="hrv-kpi-value-row">
            <span className="hrv-kpi-value">{isConnected && td ? td.rmssdMs.toFixed(1) : '--'}</span>
            <span className="hrv-kpi-unit">ms</span>
          </div>
          <span className="hrv-kpi-sub">
            {isConnected && td ? `ln(RMSSD) ${td.lnRmssd.toFixed(2)} · Vagal (PNS)` : 'Primary parasympathetic marker'}
          </span>
        </div>

        <div className="hrv-kpi">
          <span className="hrv-kpi-label">SDNN</span>
          <div className="hrv-kpi-value-row">
            <span className="hrv-kpi-value">{isConnected && td ? td.sdnnMs.toFixed(1) : '--'}</span>
            <span className="hrv-kpi-unit">ms</span>
          </div>
          <span className="hrv-kpi-sub">
            {isConnected && td ? `CV ${td.cvPct.toFixed(1)}% · Mean NN ${td.meanRrMs} ms` : 'Overall ANS variability'}
          </span>
        </div>

        <div className="hrv-kpi">
          <span className="hrv-kpi-label">pNN50</span>
          <div className="hrv-kpi-value-row">
            <span className="hrv-kpi-value">{isConnected && td ? td.pnn50Pct.toFixed(1) : '--'}</span>
            <span className="hrv-kpi-unit">%</span>
          </div>
          <span className="hrv-kpi-sub">
            {isConnected && td ? `pNN20 ${td.pnn20Pct.toFixed(1)}% · NN50: ${td.nn50}` : 'Pairs |ΔNN| > 50 ms'}
          </span>
        </div>

        <div className="hrv-kpi">
          <span className="hrv-kpi-label">LF / HF</span>
          <div className="hrv-kpi-value-row">
            <span className="hrv-kpi-value">{isConnected && fd ? fd.lfHfRatio.toFixed(2) : '--'}</span>
            <span className="hrv-kpi-unit">ratio</span>
          </div>
          <span className="hrv-kpi-sub">
            {isConnected && fd
              ? `LF ${fd.lfNu.toFixed(0)} · HF ${fd.hfNu.toFixed(0)} n.u.`
              : isConnected
              ? `Available after 30 s (${q.windowDurationS.toFixed(0)}s)`
              : 'Sympathovagal balance'}
          </span>
        </div>

        <div className="hrv-kpi">
          <span className="hrv-kpi-label">Baevsky SI</span>
          <div className="hrv-kpi-value-row">
            <span className={`hrv-kpi-value ${siTone}`}>{isConnected && nl ? nl.baevskySi.toFixed(0) : '--'}</span>
            <span className="hrv-kpi-unit">idx</span>
          </div>
          <span className="hrv-kpi-sub">
            {isConnected && nl
              ? `√SI ${nl.baevskySqrtSi.toFixed(2)} · AMo ${nl.baevskyAmoPct.toFixed(0)}%`
              : 'Rest ~50–150 · Stress >200'}
          </span>
        </div>
      </div>

      {/* Scientific Visuals */}
      <div className="hrv-charts-grid">
        <PoincarePlot nonlinear={nl} meanRrMs={td?.meanRrMs ?? null} isConnected={isConnected} />
        <PsdSpectrumPlot spectral={fd} windowDurationS={q.windowDurationS} isConnected={isConnected} />
      </div>

      {isConnected && <RmssdSparkline history={history} />}
    </div>
  );
};
