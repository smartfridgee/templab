// Data models shared by the UI, the bridge client and the demo simulator.
//
// BLE decoding happens in the Python bridge (bridge/aidlab_bridge.py) through
// the official Aidlab SDK. The UI only gets decoded values over a WebSocket.

export type WearState = 'proper' | 'upside_down' | 'loose' | 'detached' | 'unknown' | 'unsettled';

/** Connection state reported by the bridge. */
export type DeviceState = 'idle' | 'scanning' | 'connecting' | 'connected';

export interface DeviceInfo {
  manufacturer: string | null;
  modelNumber: string | null;
  serialNumber: string | null;
  firmwareRevision: string | null;
  hardwareRevision: string | null;
}

export interface BridgeDeviceInfo {
  address: string;
  name: string | null;
  firmwareRevision: string | null;
  hardwareRevision: string | null;
  serialNumber: string | null;
  manufacturer: string | null;
}

export interface DiscoveredDevice {
  address: string;
  name: string;
  rssi: number | null;
}

export type LogLevel = 'info' | 'success' | 'warn' | 'error';

export interface LogEntry {
  id: string;
  timestamp: string;
  type: LogLevel;
  message: string;
}

/** Low-rate vitals. ECG samples are NOT stored here (see services/ecgBuffer.ts). */
export interface Vitals {
  heartRate: number | null; // BPM
  rrIntervals: number[]; // ms, most recent last
  skinTemperature: number | null; // °C
  respirationRate: number | null; // breaths/min
  batteryLevel: number | null; // %
  steps: number | null;
  signalQuality: number | null; // 0..100
  wearState: WearState | null;
}

/** Messages sent by the bridge (and the demo simulator, which uses the same format). */
export type BridgeMessage =
  | {
      type: 'status';
      state: DeviceState;
      device: BridgeDeviceInfo | null;
      /** True when the connection also streams motion / raw respiration (recorder page). */
      extended?: boolean;
      collecting?: string[];
    }
  | { type: 'devices'; devices: DiscoveredDevice[] }
  | { type: 'ecg'; fs: number; t: number[]; v: number[] } // t: unix ms, v: millivolts
  | { type: 'heart_rate'; value: number }
  | { type: 'rr'; value: number; t?: number }
  | { type: 'skin_temperature'; value: number }
  | { type: 'respiration_rate'; value: number }
  | { type: 'battery'; value: number }
  | { type: 'steps'; value: number }
  | { type: 'signal_quality'; value: number }
  | { type: 'wear_state'; value: WearState }
  | { type: 'log'; level: LogLevel; message: string }
  | ({ type: 'recording' } & RecordingStatus)
  | { type: 'recordings'; directory: string; items: RecordingSummary[] }
  | ({ type: 'replay_state' } & ReplayState)
  /** A recorded sample / vital, in the same shape as the live messages. Never sent for live data. */
  | { type: 'replay_frame'; frame: BridgeMessage }
  | { type: 'marker'; text: string };

/** Commands sent to the bridge. */
export type BridgeCommand =
  | { type: 'scan' }
  | { type: 'connect'; address: string; extended?: boolean }
  | { type: 'disconnect' }
  | { type: 'record_start'; label: string; notes: string; durationS: number | null }
  | { type: 'record_stop' }
  | { type: 'record_marker'; text: string }
  | { type: 'list_recordings' }
  | { type: 'replay_load'; id: string }
  | { type: 'replay_play' }
  | { type: 'replay_pause' }
  | { type: 'replay_stop' }
  | { type: 'replay_unload' }
  | { type: 'replay_seek'; positionS: number }
  | { type: 'replay_speed'; speed: number }
  | { type: 'replay_loop'; loop: boolean };

/** Live state of the recording running in the bridge. */
export interface RecordingStatus {
  active: boolean;
  id?: string;
  label?: string;
  startedAt?: string;
  elapsedS?: number;
  durationS?: number | null;
  /** Samples written so far, per stream (ecg, accelerometer, ...). */
  counts?: Record<string, number>;
  ecgRateHz?: number | null;
  ecgGaps?: number;
}

/** A saved recording session (one folder with meta.json + CSV files). */
export interface RecordingSummary {
  id: string;
  label: string;
  notes: string;
  startedAt: string | null;
  durationS: number | null;
  status: 'recording' | 'complete' | 'interrupted' | 'unknown';
  stopReason: string | null;
  counts: Record<string, number>;
  ecgGaps: number | null;
  path: string;
}

export type ReplayPlayState = 'idle' | 'paused' | 'playing' | 'ended';

/** Playback state of the recording replayed by the bridge. */
export interface ReplayState {
  state: ReplayPlayState;
  speed: number;
  loop: boolean;
  /** Incremented whenever the stream jumps (load, seek, loop): the UI must clear its signal buffer. */
  epoch: number;
  id?: string;
  label?: string;
  notes?: string;
  startedAt?: string;
  durationS?: number;
  positionS?: number;
  counts?: Record<string, number>;
  markers?: { tS: number; text: string }[];
}
