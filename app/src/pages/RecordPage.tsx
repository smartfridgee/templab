import { useCallback, useEffect, useState } from 'react';
import {
  BridgeDeviceInfo,
  BridgeMessage,
  DeviceState,
  DiscoveredDevice,
  LogEntry,
  LogLevel,
  RecordingStatus,
  RecordingSummary,
  WearState,
} from '../types/telemetry';
import { bridgeClient } from '../services/bridgeClient';
import { ecgBuffer } from '../services/ecgBuffer';
import { ECGMonitor } from '../components/ECGMonitor';
import { BluetoothLogViewer } from '../components/BluetoothLogViewer';
import { NavTabs } from '../components/NavTabs';
import '../App.css';
import './RecordPage.css';

interface Activity {
  key: string;
  label: string;
  hint: string;
}

/** Situations we want in the dataset. The key becomes part of the folder name. */
const ACTIVITIES: Activity[] = [
  { key: 'sitting', label: 'Sitting (rest)', hint: 'Sit still and relaxed, normal breathing.' },
  {
    key: 'sitting_stress',
    label: 'Sitting (stress)',
    hint: 'Sit, but induce stress: mental arithmetic, timed quiz, loud noise...',
  },
  { key: 'standing', label: 'Standing', hint: 'Stand still.' },
  { key: 'lying', label: 'Lying down', hint: 'Lie on your back, relaxed.' },
  { key: 'walking', label: 'Walking', hint: 'Steady walking pace.' },
  { key: 'movement', label: 'Movement', hint: 'Arm / torso movement, stretching, turning, gestures.' },
  { key: 'running', label: 'Running', hint: 'Steady jog or run.' },
  { key: 'exercise', label: 'Exercise', hint: 'Higher physical load: stairs, squats, jumping jacks...' },
];
const CUSTOM_KEY = '__custom__';

const DURATIONS: { value: number | null; label: string }[] = [
  { value: null, label: 'Manual stop' },
  { value: 30, label: '30 s' },
  { value: 60, label: '1 min' },
  { value: 120, label: '2 min' },
  { value: 180, label: '3 min' },
  { value: 300, label: '5 min' },
  { value: 600, label: '10 min' },
];

const QUICK_MARKERS = ['Motion artifact', 'Stress start', 'Stress end', 'Speed up', 'Slow down'];

function formatClock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}

function formatStarted(iso: string | null): string {
  if (!iso) return '—';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
}

export function RecordPage() {
  const [bridgeOnline, setBridgeOnline] = useState<boolean>(bridgeClient.isOnline);
  const [deviceState, setDeviceState] = useState<DeviceState>('idle');
  const [device, setDevice] = useState<BridgeDeviceInfo | null>(null);
  const [extended, setExtended] = useState<boolean>(false);
  const [collecting, setCollecting] = useState<string[]>([]);
  const [discovered, setDiscovered] = useState<DiscoveredDevice[]>([]);
  const [selectedAddress, setSelectedAddress] = useState<string>('');
  const [heartRate, setHeartRate] = useState<number | null>(null);
  const [signalQuality, setSignalQuality] = useState<number | null>(null);
  const [wearState, setWearState] = useState<WearState | null>(null);
  const [logs, setLogs] = useState<LogEntry[]>([]);

  const [recording, setRecording] = useState<RecordingStatus>({ active: false });
  const [recordings, setRecordings] = useState<RecordingSummary[]>([]);
  const [directory, setDirectory] = useState<string>('');

  const [activityKey, setActivityKey] = useState<string>(ACTIVITIES[0].key);
  const [customLabel, setCustomLabel] = useState<string>('');
  const [notes, setNotes] = useState<string>('');
  const [durationS, setDurationS] = useState<number | null>(120);
  const [markerText, setMarkerText] = useState<string>('');

  const appendLog = useCallback((level: LogLevel, message: string) => {
    const entry: LogEntry = {
      id: Math.random().toString(36).slice(2, 9),
      timestamp: new Date().toLocaleTimeString(),
      type: level,
      message,
    };
    setLogs((prev) => [entry, ...prev.slice(0, 99)]);
  }, []);

  const handleMessage = useCallback(
    (msg: BridgeMessage) => {
      switch (msg.type) {
        case 'status':
          setDeviceState(msg.state);
          setDevice(msg.device);
          setExtended(Boolean(msg.extended));
          setCollecting(msg.collecting ?? []);
          if (msg.state === 'connected') ecgBuffer.reset();
          else if (msg.state === 'idle') {
            setHeartRate(null);
            setSignalQuality(null);
            setWearState(null);
          }
          break;
        case 'devices':
          setDiscovered(msg.devices);
          if (msg.devices.length > 0) {
            setSelectedAddress((prev) =>
              msg.devices.some((d) => d.address === prev) ? prev : msg.devices[0].address
            );
          }
          break;
        case 'ecg':
          // Straight into the ring buffer, never through React state.
          ecgBuffer.push(msg.v, msg.t, msg.fs);
          break;
        case 'heart_rate':
          setHeartRate(msg.value);
          break;
        case 'signal_quality':
          setSignalQuality(msg.value);
          break;
        case 'wear_state':
          setWearState(msg.value);
          break;
        case 'log':
          appendLog(msg.level, msg.message);
          break;
        case 'recording': {
          const { type: _type, ...status } = msg;
          void _type;
          setRecording(status);
          break;
        }
        case 'recordings':
          setRecordings(msg.items);
          setDirectory(msg.directory);
          break;
      }
    },
    [appendLog]
  );

  useEffect(() => {
    const offConn = bridgeClient.onConnection((online) => {
      setBridgeOnline(online);
      if (!online) {
        setDeviceState('idle');
        setDevice(null);
        setRecording({ active: false });
      }
    });
    const offMsg = bridgeClient.onMessage(handleMessage);
    bridgeClient.start();
    return () => {
      offConn();
      offMsg();
      // Closing the socket does not stop a recording: it runs inside the bridge.
      bridgeClient.stop();
    };
  }, [handleMessage]);

  const isConnected = deviceState === 'connected';
  const isBusy = deviceState === 'scanning' || deviceState === 'connecting';
  const isRecording = recording.active;

  const activity = ACTIVITIES.find((a) => a.key === activityKey);
  const label = activityKey === CUSTOM_KEY ? customLabel.trim() : activityKey;
  const canStart = bridgeOnline && isConnected && !isRecording && label.length > 0;

  const handleScan = () => bridgeClient.send({ type: 'scan' });
  const handleConnect = () => {
    if (!selectedAddress) return;
    ecgBuffer.reset();
    // extended: also stream motion, raw respiration, orientation (not shown live, only recorded)
    bridgeClient.send({ type: 'connect', address: selectedAddress, extended: true });
  };
  const handleDisconnect = () => bridgeClient.send({ type: 'disconnect' });

  const handleStart = () => {
    if (!canStart) return;
    bridgeClient.send({ type: 'record_start', label, notes, durationS });
  };
  const handleStop = () => bridgeClient.send({ type: 'record_stop' });
  const sendMarker = (text: string) => {
    const t = text.trim();
    if (!t || !isRecording) return;
    bridgeClient.send({ type: 'record_marker', text: t });
    appendLog('info', `Marker: ${t}`);
    setMarkerText('');
  };

  const progress =
    isRecording && recording.durationS ? Math.min(1, (recording.elapsedS ?? 0) / recording.durationS) : null;

  return (
    <div className="aidmed-app">
      <header className="app-header">
        <div className="brand-group">
          <div className="brand-logo rec-logo">
            <svg viewBox="0 0 24 24" width="28" height="28" fill="currentColor">
              <circle cx="12" cy="12" r="7" />
            </svg>
          </div>
          <div>
            <h1 className="brand-title">Raw Data Recorder</h1>
            <p className="brand-subtitle">Save unprocessed device signals for offline filter testing</p>
          </div>
        </div>
        <div className="header-status-group">
          <div className="connection-indicator">
            <span className={`status-dot ${isConnected ? 'online' : isBusy ? 'connecting' : 'offline'}`} />
            <span className="status-label">
              {isConnected
                ? `${device?.name || 'Aidmed One'} Connected`
                : deviceState === 'scanning'
                ? 'Scanning BLE...'
                : deviceState === 'connecting'
                ? 'Connecting...'
                : 'Disconnected'}
            </span>
          </div>
          <NavTabs current="record" />
        </div>
      </header>

      <main className="app-main">
        {!bridgeOnline && (
          <div className="rec-banner rec-banner-error">
            Python bridge is offline ({bridgeClient.address}). Start it with <code>npm run bridge</code> —
            recordings are written by the bridge, so it has to be running.
          </div>
        )}
        {isConnected && !extended && (
          <div className="rec-banner rec-banner-warn">
            The device is connected in basic (live monitor) mode, without motion sensors. Disconnect and
            connect again from this page to also record accelerometer, gyroscope and raw respiration.
          </div>
        )}

        {/* Connection */}
        <section className="controls-card">
          <div className="controls-left">
            {!isConnected ? (
              <>
                <button className="btn-connect" onClick={handleScan} disabled={!bridgeOnline || isBusy}>
                  {deviceState === 'scanning' ? 'Scanning (6s)...' : 'Scan for Aidlab / Aidmed'}
                </button>
                {discovered.length > 0 && (
                  <div className="device-picker-group">
                    <select
                      className="device-select"
                      value={selectedAddress}
                      onChange={(e) => setSelectedAddress(e.target.value)}
                      disabled={isBusy}
                    >
                      {discovered.map((d) => (
                        <option key={d.address} value={d.address}>
                          {d.name} ({d.address.slice(0, 8)}…{d.rssi !== null ? ` • ${d.rssi} dBm` : ''})
                        </option>
                      ))}
                    </select>
                    <button
                      className="btn-primary-small"
                      onClick={handleConnect}
                      disabled={!bridgeOnline || isBusy || !selectedAddress}
                    >
                      {deviceState === 'connecting' ? 'Connecting...' : 'Connect'}
                    </button>
                  </div>
                )}
              </>
            ) : (
              <button className="btn-disconnect" onClick={handleDisconnect} disabled={isRecording}>
                Disconnect Device
              </button>
            )}
          </div>
          <div className="controls-right">
            {device?.firmwareRevision && (
              <div className="device-tag">
                <span className="device-tag-label">FW:</span>
                <span className="device-tag-name">{device.firmwareRevision}</span>
              </div>
            )}
            {isConnected && collecting.length > 0 && (
              <div className="device-tag">
                <span className="device-tag-label">Streams:</span>
                <span className="device-tag-name">{collecting.join(', ').toLowerCase()}</span>
              </div>
            )}
          </div>
        </section>

        {/* Recording setup / status */}
        <section className="rec-card">
          {!isRecording ? (
            <>
              <h2 className="rec-heading">New recording</h2>
              <div className="rec-presets">
                {ACTIVITIES.map((a) => (
                  <button
                    key={a.key}
                    className={`rec-chip ${activityKey === a.key ? 'active' : ''}`}
                    onClick={() => setActivityKey(a.key)}
                  >
                    {a.label}
                  </button>
                ))}
                <button
                  className={`rec-chip ${activityKey === CUSTOM_KEY ? 'active' : ''}`}
                  onClick={() => setActivityKey(CUSTOM_KEY)}
                >
                  Custom…
                </button>
              </div>
              <p className="rec-hint">
                {activity ? activity.hint : 'Name the situation, it becomes part of the folder name.'}
              </p>
              {activityKey === CUSTOM_KEY && (
                <input
                  className="rec-input"
                  placeholder="Custom label, e.g. cycling"
                  value={customLabel}
                  onChange={(e) => setCustomLabel(e.target.value)}
                />
              )}
              <div className="rec-row">
                <label className="rec-field">
                  <span>Duration</span>
                  <select
                    className="device-select"
                    value={durationS ?? ''}
                    onChange={(e) => setDurationS(e.target.value === '' ? null : Number(e.target.value))}
                  >
                    {DURATIONS.map((d) => (
                      <option key={d.label} value={d.value ?? ''}>
                        {d.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="rec-field rec-field-grow">
                  <span>Notes (optional)</span>
                  <input
                    className="rec-input"
                    placeholder="Who, where, how the stress was induced, strap position, ..."
                    value={notes}
                    onChange={(e) => setNotes(e.target.value)}
                  />
                </label>
              </div>
              <button className="btn-record" onClick={handleStart} disabled={!canStart}>
                <span className="rec-dot" /> Start recording
              </button>
              {!isConnected && <p className="rec-hint">Connect to the device first.</p>}
            </>
          ) : (
            <>
              <div className="rec-live-head">
                <span className="rec-live-badge">
                  <span className="rec-dot pulse" /> REC
                </span>
                <span className="rec-live-label">{recording.label}</span>
                <span className="rec-timer">
                  {formatClock(recording.elapsedS ?? 0)}
                  {recording.durationS ? ` / ${formatClock(recording.durationS)}` : ''}
                </span>
                <button className="btn-disconnect" onClick={handleStop}>
                  ■ Stop &amp; save
                </button>
              </div>
              {progress !== null && (
                <div className="rec-progress">
                  <div className="rec-progress-fill" style={{ width: `${progress * 100}%` }} />
                </div>
              )}
              <div className="rec-counts">
                {Object.entries(recording.counts ?? {}).map(([name, n]) => (
                  <div className="rec-count" key={name}>
                    <span className="rec-count-name">{name}</span>
                    <span className="rec-count-val">{n.toLocaleString()}</span>
                  </div>
                ))}
                <div className="rec-count">
                  <span className="rec-count-name">ecg rate</span>
                  <span className="rec-count-val">
                    {recording.ecgRateHz ? `${recording.ecgRateHz} Hz` : '—'}
                  </span>
                </div>
                <div className={`rec-count ${recording.ecgGaps ? 'warn' : ''}`}>
                  <span className="rec-count-name">ecg gaps</span>
                  <span className="rec-count-val">{recording.ecgGaps ?? 0}</span>
                </div>
              </div>
              <div className="rec-row">
                <input
                  className="rec-input rec-field-grow"
                  placeholder="Add a marker to the timeline, e.g. 'started running'"
                  value={markerText}
                  onChange={(e) => setMarkerText(e.target.value)}
                  onKeyDown={(e) => e.key === 'Enter' && sendMarker(markerText)}
                />
                <button className="btn-primary-small" onClick={() => sendMarker(markerText)}>
                  Add marker
                </button>
              </div>
              <div className="rec-presets">
                {QUICK_MARKERS.map((m) => (
                  <button key={m} className="rec-chip small" onClick={() => sendMarker(m)}>
                    {m}
                  </button>
                ))}
              </div>
            </>
          )}
        </section>

        {/* Live preview, to check the signal while recording */}
        <section className="section-ecg">
          <ECGMonitor
            heartRate={heartRate}
            signalQuality={signalQuality}
            wearState={wearState}
            isConnected={isConnected}
          />
        </section>

        {/* Saved sessions */}
        <section className="rec-card">
          <div className="rec-list-head">
            <h2 className="rec-heading">Saved recordings ({recordings.length})</h2>
            <button
              className="btn-secondary-small"
              onClick={() => bridgeClient.send({ type: 'list_recordings' })}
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
          {recordings.length === 0 ? (
            <p className="rec-hint">No recordings yet.</p>
          ) : (
            <table className="rec-table">
              <thead>
                <tr>
                  <th>Label</th>
                  <th>Started</th>
                  <th>Length</th>
                  <th>ECG samples</th>
                  <th>Gaps</th>
                  <th>Status</th>
                </tr>
              </thead>
              <tbody>
                {recordings.map((r) => (
                  <tr key={r.id} title={r.notes ? `${r.path}\n${r.notes}` : r.path}>
                    <td>
                      <strong>{r.label}</strong>
                      {r.notes && <div className="rec-note">{r.notes}</div>}
                    </td>
                    <td>{formatStarted(r.startedAt)}</td>
                    <td>{r.durationS !== null ? formatClock(r.durationS) : '—'}</td>
                    <td>{(r.counts.ecg ?? 0).toLocaleString()}</td>
                    <td>{r.ecgGaps ?? '—'}</td>
                    <td>
                      <span className={`rec-status ${r.status}`}>{r.status}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <section className="section-logs">
          <BluetoothLogViewer logs={logs} onClear={() => setLogs([])} />
        </section>
      </main>
    </div>
  );
}
