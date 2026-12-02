import { useCallback, useEffect, useRef, useState } from 'react';
import {
  BridgeMessage,
  LogEntry,
  LogLevel,
  RecordingSummary,
  ReplayState,
  WearState,
} from '../types/telemetry';
import { telemetry } from '../services/telemetry';
import { ecgBuffer } from '../services/ecgBuffer';
import {
  HrvEngine,
  emptySnapshot,
  type HrvHistoryPoint,
  type HrvSnapshot,
  type HrvWindowSeconds,
} from '../services/hrv';
import { ECGMonitor } from '../components/ECGMonitor';
import { HrvPanel } from '../components/HrvPanel';
import { HeartRateCard, TemperatureCard, RespirationCard } from '../components/ParameterCard';
import { BluetoothLogViewer } from '../components/BluetoothLogViewer';
import { NavTabs } from '../components/NavTabs';
import '../App.css';
import './RecordPage.css';
import './ReplayPage.css';

const SPEEDS = [0.25, 0.5, 1, 2, 4];

function formatClock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}

function formatStarted(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
}

const IDLE: ReplayState = { state: 'idle', speed: 1, loop: false, epoch: -1 };

export function ReplayPage() {
  const [bridgeOnline, setBridgeOnline] = useState<boolean>(telemetry.isOnline);
  const [replay, setReplay] = useState<ReplayState>(IDLE);
  const [recordings, setRecordings] = useState<RecordingSummary[]>([]);
  const [directory, setDirectory] = useState<string>('');
  const [selectedId, setSelectedId] = useState<string>('');
  const [scrub, setScrub] = useState<number | null>(null);

  const [heartRate, setHeartRate] = useState<number | null>(null);
  const [rrIntervals, setRrIntervals] = useState<number[]>([]);
  const [temperature, setTemperature] = useState<number | null>(null);
  const [respirationRate, setRespirationRate] = useState<number | null>(null);
  const [steps, setSteps] = useState<number | null>(null);
  const [signalQuality, setSignalQuality] = useState<number | null>(null);
  const [wearState, setWearState] = useState<WearState | null>(null);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [hrvWindow, setHrvWindow] = useState<HrvWindowSeconds>(60);
  const [hrvSnapshot, setHrvSnapshot] = useState<HrvSnapshot>(() => emptySnapshot(60));
  const [hrvHistory, setHrvHistory] = useState<readonly HrvHistoryPoint[]>([]);

  const epochRef = useRef<number>(IDLE.epoch);
  const hrvEngineRef = useRef<HrvEngine>(new HrvEngine(60));

  const handleHrvWindowChange = useCallback((seconds: HrvWindowSeconds) => {
    setHrvWindow(seconds);
    setHrvSnapshot(hrvEngineRef.current.setWindowSeconds(seconds));
  }, []);

  const appendLog = useCallback((level: LogLevel, message: string) => {
    const entry: LogEntry = {
      id: Math.random().toString(36).slice(2, 9),
      timestamp: new Date().toLocaleTimeString(),
      type: level,
      message,
    };
    setLogs((prev) => [entry, ...prev.slice(0, 99)]);
  }, []);

  const clearSignals = useCallback(() => {
    ecgBuffer.reset();
    hrvEngineRef.current.reset();
    setHrvSnapshot(hrvEngineRef.current.getSnapshot());
    setHrvHistory([]);
    setHeartRate(null);
    setRrIntervals([]);
    setTemperature(null);
    setRespirationRate(null);
    setSteps(null);
    setSignalQuality(null);
    setWearState(null);
  }, []);

  /** A recorded sample, same shape as live ones. */
  const handleFrame = useCallback(
    (msg: BridgeMessage) => {
      switch (msg.type) {
        case 'ecg':
          ecgBuffer.push(msg.v, msg.t, msg.fs);
          break;
        case 'heart_rate':
          setHeartRate(msg.value);
          break;
        case 'rr': {
          setRrIntervals((prev) => [...prev.slice(-19), msg.value]);
          const snap = hrvEngineRef.current.push(msg.value, msg.t);
          setHrvSnapshot(snap);
          setHrvHistory([...hrvEngineRef.current.getHistory()]);
          break;
        }
        case 'skin_temperature':
          setTemperature(msg.value);
          break;
        case 'respiration_rate':
          setRespirationRate(msg.value);
          break;
        case 'steps':
          setSteps(msg.value);
          break;
        case 'signal_quality':
          setSignalQuality(msg.value);
          break;
        case 'wear_state':
          setWearState(msg.value);
          break;
        case 'marker':
          appendLog('info', `Marker: ${msg.text}`);
          break;
      }
    },
    [appendLog]
  );

  const handleMessage = useCallback(
    (msg: BridgeMessage) => {
      switch (msg.type) {
        // Only replay_* messages are used here: live data is ignored on this page.
        case 'replay_frame':
          handleFrame(msg.frame);
          break;
        case 'replay_state': {
          const { type: _type, ...state } = msg;
          void _type;
          if (state.epoch !== epochRef.current) {
            epochRef.current = state.epoch;
            clearSignals();
          }
          setReplay(state);
          if (state.id) setSelectedId((prev) => prev || state.id!);
          break;
        }
        case 'recordings':
          setRecordings(msg.items);
          setDirectory(msg.directory);
          setSelectedId((prev) => prev || msg.items.find((r) => (r.counts.ecg ?? 0) > 0)?.id || '');
          break;
        case 'log':
          appendLog(msg.level, msg.message);
          break;
      }
    },
    [appendLog, clearSignals, handleFrame]
  );

  useEffect(() => {
    const offConn = telemetry.onConnection((online) => {
      setBridgeOnline(online);
      if (!online) setReplay(IDLE);
    });
    const offMsg = telemetry.onMessage(handleMessage);
    telemetry.start();
    return () => {
      offConn();
      offMsg();
      telemetry.stop();
    };
  }, [handleMessage]);

  const loaded = replay.state !== 'idle';
  const playing = replay.state === 'playing';
  const duration = replay.durationS ?? 0;
  const position = scrub ?? replay.positionS ?? 0;
  const replayable = recordings.filter((r) => (r.counts.ecg ?? 0) > 0);

  const send = (cmd: Parameters<typeof telemetry.send>[0]) => telemetry.send(cmd);
  const commitSeek = () => {
    if (scrub !== null) send({ type: 'replay_seek', positionS: scrub });
    setScrub(null);
  };

  return (
    <div className="aidmed-app replay-page">
      <header className="app-header">
        <div className="brand-group">
          <div className="brand-logo replay-logo">
            <svg viewBox="0 0 24 24" width="28" height="28" fill="currentColor">
              <path d="M8 5v14l11-7z" />
            </svg>
          </div>
          <div>
            <h1 className="brand-title">Replay</h1>
            <p className="brand-subtitle">Recorded data played back as if it were live</p>
          </div>
        </div>
        <div className="header-status-group">
          <span className={`replay-badge ${playing ? 'on' : ''}`}>
            {playing ? '▶ REPLAY' : loaded ? '⏸ REPLAY' : 'REPLAY'} · not live
          </span>
          <NavTabs current="replay" />
        </div>
      </header>

      <div className="replay-stripe">
        {loaded
          ? `REPLAY of recording “${replay.label}” (${formatStarted(replay.startedAt)}). Nothing on this page comes from the device.`
          : 'REPLAY MODE. Nothing on this page comes from the device. Pick a recording below.'}
      </div>

      <main className="app-main">
        {!bridgeOnline && (
          <div className="rec-banner rec-banner-error">
            Python bridge is offline ({telemetry.address}). Start it with <code>npm run bridge</code> (or run the
            desktop app with <code>npm run tauri dev</code> to replay natively without Python).
          </div>
        )}

        {/* Recording picker */}
        <section className="rec-card">
          <div className="rec-list-head">
            <h2 className="rec-heading">Choose a recording ({replayable.length})</h2>
            <button
              className="btn-secondary-small"
              onClick={() => send({ type: 'list_recordings' })}
              disabled={!bridgeOnline}
            >
              Refresh
            </button>
          </div>
          {directory && (
            <p className="rec-hint">
              Folder: <code>{directory}</code>
            </p>
          )}
          {replayable.length === 0 ? (
            <p className="rec-hint">No recordings with ECG data yet. Make one on the Recorder page.</p>
          ) : (
            <table className="rec-table replay-table">
              <thead>
                <tr>
                  <th />
                  <th>Label</th>
                  <th>Started</th>
                  <th>Length</th>
                  <th>ECG samples</th>
                  <th>Status</th>
                </tr>
              </thead>
              <tbody>
                {replayable.map((r) => (
                  <tr
                    key={r.id}
                    className={r.id === selectedId ? 'selected' : ''}
                    onClick={() => setSelectedId(r.id)}
                    onDoubleClick={() => send({ type: 'replay_load', id: r.id })}
                  >
                    <td>
                      <input
                        type="radio"
                        name="recording"
                        checked={r.id === selectedId}
                        onChange={() => setSelectedId(r.id)}
                      />
                    </td>
                    <td>
                      <strong>{r.label}</strong>
                      {r.notes && <div className="rec-note">{r.notes}</div>}
                    </td>
                    <td>{formatStarted(r.startedAt)}</td>
                    <td>{r.durationS !== null ? formatClock(r.durationS) : '—'}</td>
                    <td>{(r.counts.ecg ?? 0).toLocaleString()}</td>
                    <td>
                      <span className={`rec-status ${r.status}`}>{r.status}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <div className="rec-row">
            <button
              className="btn-replay"
              disabled={!bridgeOnline || !selectedId || selectedId === replay.id}
              onClick={() => send({ type: 'replay_load', id: selectedId })}
            >
              {loaded && selectedId !== replay.id ? 'Load selected' : loaded ? 'Loaded' : 'Load recording'}
            </button>
          </div>
        </section>

        {/* Player */}
        <section className="rec-card replay-player">
          <div className="rec-live-head">
            <span className="replay-badge on small">REPLAY</span>
            <span className="rec-live-label">{loaded ? replay.label : 'No recording loaded'}</span>
            <span className="rec-timer">
              {formatClock(position)} / {formatClock(duration)}
            </span>
          </div>

          <div className="replay-seek">
            <input
              type="range"
              min={0}
              max={Math.max(duration, 0.01)}
              step={0.1}
              value={Math.min(position, duration)}
              disabled={!loaded}
              onChange={(e) => setScrub(Number(e.target.value))}
              onPointerUp={commitSeek}
              onKeyUp={commitSeek}
            />
            {loaded &&
              duration > 0 &&
              (replay.markers ?? []).map((m, i) => (
                <span
                  key={i}
                  className="replay-marker"
                  style={{ left: `${(m.tS / duration) * 100}%` }}
                  title={`${formatClock(m.tS)} ${m.text}`}
                />
              ))}
          </div>

          <div className="rec-row replay-controls">
            {playing ? (
              <button className="btn-replay" onClick={() => send({ type: 'replay_pause' })}>
                ⏸ Pause
              </button>
            ) : (
              <button className="btn-replay" disabled={!loaded} onClick={() => send({ type: 'replay_play' })}>
                {replay.state === 'ended' ? '↻ Play again' : '▶ Play'}
              </button>
            )}
            <button className="btn-secondary-small" disabled={!loaded} onClick={() => send({ type: 'replay_stop' })}>
              ■ Stop
            </button>
            <label className="rec-field">
              <span>Speed</span>
              <select
                className="device-select"
                value={replay.speed}
                onChange={(e) => send({ type: 'replay_speed', speed: Number(e.target.value) })}
              >
                {SPEEDS.map((s) => (
                  <option key={s} value={s}>
                    {s}×
                  </option>
                ))}
              </select>
            </label>
            <label className="checkbox-control">
              <input
                type="checkbox"
                checked={replay.loop}
                onChange={(e) => send({ type: 'replay_loop', loop: e.target.checked })}
              />{' '}
              Loop
            </label>
            <button className="btn-secondary-small" disabled={!loaded} onClick={() => send({ type: 'replay_unload' })}>
              Unload
            </button>
          </div>
          {loaded && replay.notes && <p className="rec-hint">Notes: {replay.notes}</p>}
          {loaded && replay.counts && (
            <div className="rec-counts">
              {Object.entries(replay.counts).map(([name, n]) => (
                <div className="rec-count" key={name}>
                  <span className="rec-count-name">{name}</span>
                  <span className="rec-count-val">{n.toLocaleString()}</span>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="section-ecg">
          <ECGMonitor
            heartRate={heartRate}
            signalQuality={signalQuality}
            wearState={wearState}
            isConnected={loaded}
            replay
          />
        </section>

        <section className="section-hrv">
          <HrvPanel
            snapshot={hrvSnapshot}
            history={hrvHistory}
            windowSeconds={hrvWindow}
            onWindowChange={handleHrvWindowChange}
            isConnected={loaded}
            replay
          />
        </section>

        <section className="section-metrics-grid">
          <HeartRateCard
            heartRate={heartRate}
            sensorContact={loaded ? true : null}
            wearState={wearState}
            isUpsideDown={wearState === 'upside_down'}
            rrIntervals={rrIntervals}
            isConnected={loaded}
          />
          <TemperatureCard temperature={temperature} isConnected={loaded} />
          <RespirationCard
            respirationRate={respirationRate}
            steps={steps}
            activity={playing ? 'Replaying' : 'Replay paused'}
            isConnected={loaded}
          />
        </section>

        <section className="section-logs">
          <BluetoothLogViewer logs={logs} onClear={() => setLogs([])} />
        </section>
      </main>
    </div>
  );
}
