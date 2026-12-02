# Aidmed One / Aidlab Monitor (Tauri V2 + Official Aidlab SDK Bridge)

## Why this architecture?
Aidlab and Aidmed One firmware (`>= 3.6`) transmit all biosignals over the `51366E80` BLE command characteristic using a proprietary, compressed framing protocol that is decoded by Aidlab's native C++ SDK (`aidlabsdk.dylib` / `.dll` / `.so` shipped in the MIT-licensed `aidlabsdk` Python package).

1. **Python BLE Bridge ([bridge/aidlab_bridge.py](bridge/aidlab_bridge.py))**: Uses `aidlabsdk` + `bleak` to scan, connect, and decode real 250 Hz ECG samples (in physical Volts -> converted to mV), heart rate, RR intervals, respiration rate, skin temperature, battery, steps, and electrode wear state, streaming them over `ws://127.0.0.1:8765`.
2. **Zero-Drop Ring Buffer ([src/services/ecgBuffer.ts](src/services/ecgBuffer.ts))**: Incoming 250 Hz ECG batches bypass React state entirely and are written directly into a typed-array ring buffer so React state batching never drops packets.
3. **RBJ Biquad Display Filter ([src/services/ecgFilter.ts](src/services/ecgFilter.ts))**: Primed 0.5 Hz high-pass (removes electrode DC offset & breathing wander), 50/60 Hz notch (removes powerline hum), and 40 Hz low-pass (monitor bandwidth).
4. **Calibrated 60 FPS Canvas Monitor ([src/components/ECGMonitor.tsx](src/components/ECGMonitor.tsx))**: Renders standard 25 mm/s, 10 mm/mV ECG paper with a 1 mV calibration pulse, ICU Sweep (erase bar) and Strip-Chart Scroll modes.

## Native engine (no Python)

Inside the Tauri app the whole Bluetooth path is native:

```
Aidlab / Aidmed One --BLE--> btleplug (Rust) --raw chunks--> official Aidlab SDK core (C ABI, vendored)
                                                                     |
React UI  <-- Tauri Channel (same JSON schema as the bridge) <-- session actor (src-tauri/src/session.rs)
```

| Part | File |
|---|---|
| SDK C ABI + safe wrapper (callbacks -> queues, frame queue) | `src-tauri/src/aidlab/{ffi,core}.rs` |
| Scan / connect / device info / device time / collect / BLE + Replay actors | `src-tauri/src/session.rs` |
| Native raw-signal CSV / `meta.json` recorder (compatible with Python/Pandas) | `src-tauri/src/recorder.rs` |
| Native session replayer (play/pause/seek/speed/loop/markers) | `src-tauri/src/replay.rs` |
| UI <-> engine message schema (identical to the Python bridge) | `src-tauri/src/messages.rs`, `src/types/telemetry.ts` |
| Transport selection (native in Tauri, Python bridge in a browser) | `src/services/telemetry.ts` |
| Vendored SDK binaries (MIT, from the official Apple SDK and Android AAR 2.9.1) | `src-tauri/vendor/aidlab/` |

All three views (**Live Monitor**, **Recorder**, and **Replay**) work natively inside Tauri without Python.
Supports firmware 3.6.0 and newer (protocol v3 and v4). Cross-platform Aidlab SDK binaries are vendored in
`src-tauri/vendor/aidlab/` and wired automatically by `build.rs`:
- **macOS / iOS**: static `libaidlab_sdk.a`
- **Android**: shared `libaidlab_sdk.so` (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86`)
- **Windows (`x86_64`)**: `aidlabsdk.dll` loaded dynamically via `dlopen2` (bundled via `tauri.windows.conf.json`)
- **Linux (`x86_64`, `aarch64`)**: `libaidlab_sdk.so` loaded dynamically via `dlopen2` (bundled via `tauri.linux.conf.json`)

See the root [../README.md](../README.md) for full cross-platform prerequisites (macOS, Windows, Linux).

### Run

```bash
cd app
npm install
npm run tauri dev      # desktop window, native BLE + Recorder + Replay + HRV
npm run test:rust      # SDK / recorder / replay tests, no device needed
npm run test:hrv       # HRV math & Lomb-Scargle PSD tests, no device needed
```

Add `?source=bridge` to the URL to force the Python bridge inside Tauri.
macOS asks for Bluetooth permission on the first scan.

## Python bridge (optional: browser-only dev mode)

If you prefer running the UI in a regular browser (`npm run dev` on `http://localhost:1420`) instead of
the Tauri window, you can still use `bridge/aidlab_bridge.py`. Both engines share the exact same
`app/recordings/` folder and CSV/`meta.json` format.

```bash
python3 -m pip install -r bridge/requirements.txt
npm run bridge          # ws://127.0.0.1:8765
npm run dev             # browser: http://localhost:1420
```
