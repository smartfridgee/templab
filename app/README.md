# Aidmed One / Aidlab Monitor (Tauri V2 + Official Aidlab SDK Bridge)

## Why this architecture?
Aidlab and Aidmed One firmware (`>= 3.6`) transmit all biosignals over the `51366E80` BLE command characteristic using a proprietary, compressed framing protocol that is decoded by Aidlab's native C++ SDK (`aidlabsdk.dylib` / `.dll` / `.so` shipped in the MIT-licensed `aidlabsdk` Python package).

1. **Python BLE Bridge ([bridge/aidlab_bridge.py](bridge/aidlab_bridge.py))**: Uses `aidlabsdk` + `bleak` to scan, connect, and decode real 250 Hz ECG samples (in physical Volts -> converted to mV), heart rate, RR intervals, respiration rate, skin temperature, battery, steps, and electrode wear state, streaming them over `ws://127.0.0.1:8765`.
2. **Zero-Drop Ring Buffer ([src/services/ecgBuffer.ts](src/services/ecgBuffer.ts))**: Incoming 250 Hz ECG batches bypass React state entirely and are written directly into a typed-array ring buffer so React state batching never drops packets.
3. **RBJ Biquad Display Filter ([src/services/ecgFilter.ts](src/services/ecgFilter.ts))**: Primed 0.5 Hz high-pass (removes electrode DC offset & breathing wander), 50/60 Hz notch (removes powerline hum), and 40 Hz low-pass (monitor bandwidth).
4. **Calibrated 60 FPS Canvas Monitor ([src/components/ECGMonitor.tsx](src/components/ECGMonitor.tsx))**: Renders standard 25 mm/s, 10 mm/mV ECG paper with a 1 mV calibration pulse, ICU Sweep (erase bar) and Strip-Chart Scroll modes.

## Quick Start

### 1. Install & Run the Python BLE Bridge
```bash
cd app
python3 -m pip install -r bridge/requirements.txt
npm run bridge
```

### 2. Run the Frontend / Tauri App
```bash
cd app
npm install
npm run dev
# or for the Tauri desktop window:
npm run tauri dev
```

## Raw data recorder (`#/record`)

Records unprocessed device signals to disk so filters and algorithms can be tested offline on real data instead of the simulator.

1. Start the bridge (`npm run bridge`) and the UI (`npm run dev`).
2. Open **http://localhost:1420/#/record** (or click **● Recorder** in the header of the live monitor).
3. Scan, **connect from this page** (it also enables motion / raw respiration streams), pick the situation
   (sitting, sitting with stress, standing, lying, walking, movement, running, exercise or a custom label),
   optionally set a duration and notes, press **Start recording**. Markers can be added to the timeline while recording
   (e.g. "started running").

Recording runs inside the bridge, so a closed or reloaded browser tab does not lose data. The session is finalized
when you stop it, the duration elapses, the device disconnects, or the bridge shuts down.

Sessions are saved to `app/recordings/<timestamp>_<label>/` (change with `npm run bridge -- --recordings-dir <path>`):

| File | Columns |
|---|---|
| `meta.json` | label, notes, device/firmware, start/end, duration, stop reason, per-stream sample counts, ECG gaps and measured sample rate |
| `ecg.csv` | `device_ts_ms, host_ts_ms, ecg_mV` (250 Hz, raw, unfiltered) |
| `heart_rate.csv`, `rr.csv`, `respiration_rate.csv`, `skin_temperature.csv`, `steps.csv`, `signal_quality.csv` | `device_ts_ms, host_ts_ms, value` |
| `accelerometer.csv`, `gyroscope.csv`, `magnetometer.csv`, `quaternion.csv`, `orientation.csv`, `respiration.csv`, `body_position.csv` | extended streams, only present if the firmware supports them |
| `events.csv` | `host_ts_ms, kind, text`: start/stop, markers, wear state changes |

Loading in Python:

```python
import pandas as pd
ecg = pd.read_csv("recordings/20261125_103000_sitting/ecg.csv")
fs = 250
signal = ecg["ecg_mV"].to_numpy()
```

## Replay of recordings (`#/replay`)

A separate page (purple theme, permanent **REPLAY · not live** badge and banner) that plays a saved session back
as if it were streaming from the device: ECG, heart rate, RR, respiration rate, temperature, steps, signal quality,
wear state and your markers. Open **http://localhost:1420/#/replay**, pick a recording, **Load**, **Play**.

- Controls: play / pause / stop, seek bar (markers shown as ticks), speed 0.25× to 4×, loop.
- The bridge reads the CSV files and sends the recorded samples with their original device timestamps, in the same
  message format as live data, but wrapped in `replay_frame` messages. The live monitor and recorder pages ignore
  those, so a replay can never show up as live data, and replays are never recorded.
- Works without a device; only the bridge has to be running.
- Motion / raw respiration streams are saved but not replayed (the monitor does not display them).

Tests (no device needed): `python3 -m unittest discover -s bridge -p "test_*.py"`.
