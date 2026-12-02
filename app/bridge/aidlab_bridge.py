#!/usr/bin/env python3
"""
Aidlab / Aidmed One -> WebSocket bridge.

Why this exists
---------------
Aidlab and Aidmed One firmware (>= 3.6) send every biosignal through one BLE
command characteristic (51366E80), using a proprietary, compressed framing
protocol. Only Aidlab's official native SDK decodes it. The SDK is MIT licensed
and ships with the `aidlabsdk` Python package as aidlabsdk.dylib / .dll / .so.
Guessing the byte layout in TypeScript gives noise, so this bridge:

  1. scans for and connects to the device with the official SDK (BLE via bleak),
  2. starts live collection of ECG and the vitals,
  3. streams the decoded samples to the React UI over a local WebSocket.

The UI only displays the data. It never parses BLE bytes.

Usage
-----
    python3 -m pip install -r bridge/requirements.txt
    python3 bridge/aidlab_bridge.py            # ws://127.0.0.1:8765

Protocol (JSON text frames)
---------------------------
Client -> bridge:
    {"type": "scan"}
    {"type": "connect", "address": "<address from scan>", "extended": false}
                                    extended=true also streams raw respiration, motion
                                    (accelerometer/gyroscope/magnetometer), orientation
                                    and body position. Used by the recorder page.
    {"type": "disconnect"}
    {"type": "record_start", "label": str, "notes": str, "durationS": number | null}
    {"type": "record_stop"}
    {"type": "record_marker", "text": str}   annotate the running recording
    {"type": "list_recordings"}
    {"type": "replay_load", "id": "<recording id>"}   replay a saved session (see replay.py)
    {"type": "replay_play"} {"type": "replay_pause"} {"type": "replay_stop"} {"type": "replay_unload"}
    {"type": "replay_seek", "positionS": number}
    {"type": "replay_speed", "speed": 0.25|0.5|1|2|4}
    {"type": "replay_loop", "loop": bool}

Bridge -> client:
    {"type": "status", "state": "idle|scanning|connecting|connected", "device": {...} | null,
        "extended": bool, "collecting": [data type names]}
    {"type": "recording", "active": bool, "id", "label", "elapsedS", "durationS", "counts": {...}}
    {"type": "recordings", "directory": str, "items": [...]}   saved sessions (see recorder.py)
    {"type": "replay_state", "state": "idle|paused|playing|ended", "positionS", "durationS", ...}
    {"type": "replay_frame", "frame": {...}}   a recorded sample/vital, same shape as the live
                                               messages above, wrapped so it is never mistaken for
                                               live data (live pages ignore replay_* messages)
    {"type": "devices", "devices": [{"address", "name", "rssi"}]}
    {"type": "ecg", "fs": 250, "t": [ms...], "v": [mV...]}      batched, ~25 frames/s
    {"type": "heart_rate", "value": bpm}
    {"type": "rr", "value": ms}
    {"type": "skin_temperature", "value": degC}
    {"type": "respiration_rate", "value": breaths_per_min}
    {"type": "battery", "value": percent}
    {"type": "steps", "value": n}
    {"type": "signal_quality", "value": 0..100}
    {"type": "wear_state", "value": "proper|upside_down|loose|detached|unknown|unsettled"}
    {"type": "log", "level": "info|success|warn|error", "message": str}
"""

from __future__ import annotations

import argparse
import asyncio
import json
import logging
import re
import sys
import time
from pathlib import Path
from typing import Any

from recorder import Recorder
from replay import Replayer, ReplayError

try:
    from aidlab import (
        BleakTransport,
        DataType,
        Device,
        DeviceDelegate,
        DeviceEventType,
        DisconnectReason,
        WearState,
        WearStateEvent,
    )
    from bleak import BleakScanner
except ImportError as exc:  # pragma: no cover - friendly message for missing deps
    sys.stderr.write(
        f"Missing dependency: {exc}.\n"
        "Install the bridge requirements with:\n"
        "    python3 -m pip install -r bridge/requirements.txt\n"
    )
    sys.exit(1)

try:  # websockets >= 13
    from websockets.asyncio.server import ServerConnection, serve
except ImportError:  # pragma: no cover - older websockets
    from websockets.server import WebSocketServerProtocol as ServerConnection  # type: ignore
    from websockets.server import serve  # type: ignore

log = logging.getLogger("aidlab-bridge")

ECG_SAMPLE_RATE_HZ = 250
FLUSH_INTERVAL_S = 0.04  # 25 ECG frames per second to the UI

# Aidlab/Aidmed user service, advertised by the devices.
AIDLAB_USER_SERVICE = "44366e80-cf3a-11e1-9ab4-0002a5d5c51b"
NAME_PREFIXES = ("aidlab", "aidmed")

# What we ask the device to stream live. Types the firmware does not support
# are dropped automatically (see _collect_supported).
LIVE_DATA_TYPES = [
    DataType.ECG,
    DataType.HEART_RATE,
    DataType.RR,
    DataType.RESPIRATION_RATE,
    DataType.SKIN_TEMPERATURE,
    DataType.STEPS,
]
# Extra streams for the recorder page. They cost BLE bandwidth, so they are only
# requested when the client connects with "extended": true.
EXTENDED_DATA_TYPES = [
    DataType.RESPIRATION,
    DataType.MOTION,
    DataType.ORIENTATION,
    DataType.BODY_POSITION,
]
LIVE_EVENTS = [DeviceEventType.WEAR_STATE]
DEFAULT_RECORDINGS_DIR = Path(__file__).resolve().parent.parent / "recordings"

WEAR_STATE_NAMES = {
    WearState.PLACED_PROPERLY: "proper",
    WearState.PLACED_UPSIDE_DOWN: "upside_down",
    WearState.LOOSE: "loose",
    WearState.DETACHED: "detached",
    WearState.UNKNOWN: "unknown",
    WearState.UNSETTLED: "unsettled",
}


class Bridge(DeviceDelegate):
    def __init__(self, recordings_dir: Path = DEFAULT_RECORDINGS_DIR) -> None:
        self.recorder = Recorder(recordings_dir)
        self.replayer = Replayer(recordings_dir)
        self.extended = False
        self.collecting: list[str] = []
        self.clients: set[ServerConnection] = set()
        self.state = "idle"
        self.device: Device | None = None
        self.device_info: dict[str, Any] | None = None
        self.scan_results: dict[str, Any] = {}  # address -> BLEDevice
        self._op_lock = asyncio.Lock()

        # ECG samples gathered between flushes.
        self._ecg_t: list[int] = []
        self._ecg_v: list[float] = []

    # ------------------------------------------------------------------ I/O

    async def broadcast(self, message: dict[str, Any]) -> None:
        if not self.clients:
            return
        data = json.dumps(message, separators=(",", ":"))
        dead = []
        for ws in list(self.clients):
            try:
                await ws.send(data)
            except Exception:
                dead.append(ws)
        for ws in dead:
            self.clients.discard(ws)

    def emit(self, message: dict[str, Any]) -> None:
        """Fire-and-forget broadcast, safe to call from SDK callbacks (they run on the event loop)."""
        asyncio.get_running_loop().create_task(self.broadcast(message))

    def log(self, level: str, message: str) -> None:
        py_level = {"info": logging.INFO, "success": logging.INFO, "warn": logging.WARNING}.get(level, logging.ERROR)
        log.log(py_level, message)
        self.emit({"type": "log", "level": level, "message": message})

    def status_message(self) -> dict[str, Any]:
        return {
            "type": "status",
            "state": self.state,
            "device": self.device_info,
            "extended": self.extended,
            "collecting": self.collecting,
        }

    async def set_state(self, state: str) -> None:
        self.state = state
        await self.broadcast(self.status_message())

    async def ecg_flush_loop(self) -> None:
        last_status = 0.0
        while True:
            await asyncio.sleep(FLUSH_INTERVAL_S)
            if self.recorder.active:
                self.recorder.flush()
                if self.recorder.expired:
                    await self.stop_recording("duration")
                elif time.monotonic() - last_status >= 1.0:
                    last_status = time.monotonic()
                    await self.broadcast(self.recorder.status())
            if not self._ecg_v:
                continue
            t, v = self._ecg_t, self._ecg_v
            self._ecg_t, self._ecg_v = [], []
            await self.broadcast({"type": "ecg", "fs": ECG_SAMPLE_RATE_HZ, "t": t, "v": v})

    # -------------------------------------------------------------- replay

    async def replay_loop(self) -> None:
        """Feeds the replayer's frames to the clients while a session is playing."""
        last_status = 0.0
        while True:
            await asyncio.sleep(FLUSH_INTERVAL_S)
            r = self.replayer
            if r.state != "playing":
                continue
            was_epoch = r.epoch
            frames = r.tick(time.monotonic())
            for frame in frames:
                await self.broadcast({"type": "replay_frame", "frame": frame})
            now = time.monotonic()
            if r.state != "playing" or r.epoch != was_epoch or now - last_status >= 0.25:
                last_status = now
                await self.broadcast(r.status())
                if r.state == "ended":
                    self.log("info", "Replay finished.")

    async def handle_replay(self, kind: str, msg: dict[str, Any]) -> None:
        r = self.replayer
        if kind == "replay_load":
            session_id = str(msg.get("id", ""))
            try:
                await asyncio.to_thread(r.load, session_id)
            except ReplayError as exc:
                self.log("error", f"Replay: {exc}")
            else:
                self.log("success", f"Replay loaded: {r.session_id} ({r.duration_ms / 1000:.0f} s)")
        elif kind == "replay_play":
            r.play(time.monotonic())
        elif kind == "replay_pause":
            r.pause()
        elif kind == "replay_stop":
            r.stop()
        elif kind == "replay_unload":
            r.unload()
        elif kind == "replay_seek":
            pos = msg.get("positionS")
            if isinstance(pos, (int, float)):
                r.seek(float(pos))
        elif kind == "replay_speed":
            speed = msg.get("speed")
            if isinstance(speed, (int, float)):
                r.set_speed(float(speed))
        elif kind == "replay_loop":
            r.set_loop(bool(msg.get("loop")))
        await self.broadcast(r.status())

    # ----------------------------------------------------------- recording

    def _recordings_message(self) -> dict[str, Any]:
        return {
            "type": "recordings",
            "directory": str(self.recorder.root.resolve()),
            "items": self.recorder.list_recordings(),
        }

    async def start_recording(self, label: str, notes: str, duration_s: float | None) -> None:
        if self.recorder.active:
            self.log("warn", "A recording is already in progress.")
            return
        if self.state != "connected" or self.device is None:
            self.log("error", "Connect to a device before recording.")
            return
        try:
            session_id = self.recorder.start(
                label, notes, duration_s, device=self.device_info, collecting=self.collecting
            )
        except Exception as exc:
            self.log("error", f"Cannot start recording: {exc}")
            return
        self.log("success", f"Recording started: {session_id}")
        await self.broadcast(self.recorder.status())

    async def stop_recording(self, reason: str = "user") -> None:
        meta = self.recorder.stop(reason)
        if meta is None:
            return
        counts = {k: v["samples"] for k, v in meta["streams"].items()}
        self.log(
            "success" if meta["status"] == "complete" else "warn",
            f"Recording saved ({reason}): {meta['id']} | {meta['durationS']:.1f} s | {counts}",
        )
        await self.broadcast(self.recorder.status())
        await self.broadcast(self._recordings_message())

    # ------------------------------------------------------------ commands

    async def handle_client(self, ws: ServerConnection) -> None:
        self.clients.add(ws)
        try:
            await ws.send(json.dumps(self.status_message()))
            if self.scan_results:
                await ws.send(json.dumps(self._devices_message()))
            await ws.send(json.dumps(self.recorder.status()))
            await ws.send(json.dumps(self._recordings_message()))
            await ws.send(json.dumps(self.replayer.status()))
            async for raw in ws:
                try:
                    msg = json.loads(raw)
                except (TypeError, ValueError):
                    continue
                kind = msg.get("type")
                if kind == "scan":
                    asyncio.create_task(self.scan())
                elif kind == "connect":
                    asyncio.create_task(
                        self.connect(str(msg.get("address", "")), extended=bool(msg.get("extended")))
                    )
                elif kind == "disconnect":
                    asyncio.create_task(self.disconnect())
                elif kind == "record_start":
                    duration = msg.get("durationS")
                    asyncio.create_task(
                        self.start_recording(
                            str(msg.get("label", "")),
                            str(msg.get("notes", "")),
                            float(duration) if isinstance(duration, (int, float)) else None,
                        )
                    )
                elif kind == "record_stop":
                    asyncio.create_task(self.stop_recording("user"))
                elif kind == "record_marker":
                    text = str(msg.get("text", "")).strip()
                    if text and self.recorder.active:
                        self.recorder.event("marker", text)
                        self.log("info", f"Marker: {text}")
                elif kind == "list_recordings":
                    await ws.send(json.dumps(self._recordings_message()))
                elif isinstance(kind, str) and kind.startswith("replay_"):
                    asyncio.create_task(self.handle_replay(kind, msg))
        except Exception as exc:  # connection closed etc.
            log.debug("client closed: %s", exc)
        finally:
            self.clients.discard(ws)

    def _devices_message(self) -> dict[str, Any]:
        return {
            "type": "devices",
            "devices": [
                {"address": addr, "name": info["name"], "rssi": info["rssi"]}
                for addr, info in self.scan_results.items()
            ],
        }

    async def scan(self, timeout: float = 6.0) -> None:
        if self._op_lock.locked() or self.state == "connected":
            self.log("warn", "Busy - disconnect first before scanning.")
            return
        async with self._op_lock:
            await self.set_state("scanning")
            self.log("info", f"Scanning for Aidlab / Aidmed devices ({timeout:.0f} s)...")
            self.scan_results = {}
            try:
                found = await BleakScanner.discover(timeout=timeout, return_adv=True)
                for ble_device, adv in found.values():
                    name = ble_device.name or adv.local_name or ""
                    uuids = [u.lower() for u in (adv.service_uuids or [])]
                    if name.lower().startswith(NAME_PREFIXES) or AIDLAB_USER_SERVICE in uuids:
                        self.scan_results[ble_device.address] = {
                            "device": ble_device,
                            "name": name or "Aidlab device",
                            "rssi": adv.rssi,
                        }
                n = len(self.scan_results)
                self.log("success" if n else "warn", f"Scan finished: {n} compatible device(s) found.")
            except Exception as exc:
                self.log("error", f"Bluetooth scan failed: {exc}")
            finally:
                await self.broadcast(self._devices_message())
                await self.set_state("idle")

    async def connect(self, address: str, extended: bool = False) -> None:
        if self._op_lock.locked() or self.state == "connected":
            self.log("warn", "Busy - already connecting or connected.")
            return
        entry = self.scan_results.get(address)
        if entry is None:
            self.log("error", f"Unknown device {address!r}. Scan first.")
            return

        async with self._op_lock:
            await self.set_state("connecting")
            self.log("info", f"Connecting to {entry['name']} ({address})...")
            # Device instances are single-use in the SDK, so create a new one per attempt.
            device = Device(address=address, name=entry["name"], transport=BleakTransport(entry["device"]))
            try:
                await device.connect(self)
            except Exception as exc:
                self.log("error", f"Connection failed: {exc}")
                await self.set_state("idle")
                return

            self.device = device
            self.extended = extended
            self.device_info = {
                "address": address,
                "name": device.name,
                "firmwareRevision": device.firmware_revision,
                "hardwareRevision": device.hardware_revision,
                "serialNumber": device.serial_number,
                "manufacturer": device.manufacturer_name,
            }
            await self.set_state("connected")
            self.log(
                "success",
                f"Connected: {device.name} | FW {device.firmware_revision} | HW {device.hardware_revision}",
            )
            await self._collect_supported(device)

    async def _collect_supported(self, device: Device) -> None:
        """Start live collection. Retries without types the firmware rejects."""
        wanted = list(LIVE_DATA_TYPES) + (EXTENDED_DATA_TYPES if self.extended else [])
        events = list(LIVE_EVENTS)
        for _ in range(len(wanted) + 1):
            try:
                await device.collect(wanted, [], events)
                self.collecting = [t.name for t in wanted]
                await self.broadcast(self.status_message())
                self.log("success", "Live collection started: " + ", ".join(t.name for t in wanted))
                return
            except ValueError as exc:
                # The SDK rejects unsupported types before sending anything, e.g.
                # "Firmware 3.6.0 does not support: HEART_RATE, RR"
                unsupported = set(re.findall(r"[A-Z_]{2,}", str(exc).split(":", 1)[-1]))
                reduced_events = [e for e in events if e.name not in unsupported]
                reduced = [t for t in wanted if t.name not in unsupported]
                if reduced_events == events and (reduced == wanted or not reduced):
                    if wanted == [DataType.ECG] and not events:
                        self.log("error", f"Collect failed: {exc}")
                        return
                    reduced, reduced_events = [DataType.ECG], []
                self.log("warn", f"{exc} - retrying without them.")
                wanted, events = reduced or [DataType.ECG], reduced_events
            except Exception as exc:
                self.log("error", f"Collect failed: {exc}")
                return

    async def disconnect(self) -> None:
        device = self.device
        if device is None:
            return
        self.log("info", "Disconnecting...")
        try:
            await device.disconnect()
        except Exception as exc:
            self.log("warn", f"Disconnect error: {exc}")

    # ------------------------------------------------- SDK delegate callbacks

    def did_connect(self, device: Device) -> None:  # collect is started after connect() returns
        pass

    def did_disconnect(self, device: Device, reason: DisconnectReason) -> None:
        if device is not self.device:
            return
        self.device = None
        self.device_info = None
        self.extended = False
        self.collecting = []
        self._ecg_t, self._ecg_v = [], []
        self.state = "idle"
        if self.recorder.active:
            asyncio.get_running_loop().create_task(self.stop_recording("disconnected"))
        self.emit(self.status_message())
        self.log("warn", f"Device disconnected ({reason.name}).")

    def did_receive_error(self, device: Device, error: Any) -> None:
        self.log("error", f"SDK error: {error}")

    def did_receive_ecg(self, device: Device, timestamp: int, value: float) -> None:
        # The SDK reports ECG in volts. The UI works in millivolts.
        self._ecg_t.append(int(timestamp))
        self._ecg_v.append(round(value * 1000.0, 5))
        self.recorder.write("ecg", int(timestamp), value * 1000.0)

    def did_receive_heart_rate(self, device: Device, timestamp: int, heart_rate: int) -> None:
        self.recorder.write("heart_rate", int(timestamp), heart_rate)
        self.emit({"type": "heart_rate", "value": heart_rate})

    def did_receive_rr(self, device: Device, timestamp: int, rr: int) -> None:
        self.recorder.write("rr", int(timestamp), rr)
        self.emit({"type": "rr", "value": rr, "t": int(timestamp)})

    def did_receive_skin_temperature(self, device: Device, timestamp: int, value: float) -> None:
        self.recorder.write("skin_temperature", int(timestamp), float(value))
        self.emit({"type": "skin_temperature", "value": round(value, 2)})

    def did_receive_respiration_rate(self, device: Device, timestamp: int, value: int) -> None:
        self.recorder.write("respiration_rate", int(timestamp), value)
        self.emit({"type": "respiration_rate", "value": value})

    def did_receive_battery_level(self, device: Device, state_of_charge: int) -> None:
        self.emit({"type": "battery", "value": state_of_charge})

    def did_receive_steps(self, device: Device, timestamp: int, steps: int) -> None:
        self.recorder.write("steps", int(timestamp), steps)
        self.emit({"type": "steps", "value": steps})

    def did_receive_signal_quality(self, device: Device, timestamp: int, value: int) -> None:
        self.recorder.write("signal_quality", int(timestamp), value)
        self.emit({"type": "signal_quality", "value": value})

    # Extended streams: recorded only, the live monitor does not display them.

    def did_receive_respiration(self, device: Device, timestamp: int, value: float) -> None:
        self.recorder.write("respiration", int(timestamp), float(value))

    def did_receive_accelerometer(self, device: Device, timestamp: int, ax: float, ay: float, az: float) -> None:
        self.recorder.write("accelerometer", int(timestamp), float(ax), float(ay), float(az))

    def did_receive_gyroscope(self, device: Device, timestamp: int, gx: float, gy: float, gz: float) -> None:
        self.recorder.write("gyroscope", int(timestamp), float(gx), float(gy), float(gz))

    def did_receive_magnetometer(self, device: Device, timestamp: int, mx: float, my: float, mz: float) -> None:
        self.recorder.write("magnetometer", int(timestamp), float(mx), float(my), float(mz))

    def did_receive_quaternion(
        self, device: Device, timestamp: int, qw: float, qx: float, qy: float, qz: float
    ) -> None:
        self.recorder.write("quaternion", int(timestamp), float(qw), float(qx), float(qy), float(qz))

    def did_receive_orientation(self, device: Device, timestamp: int, roll: float, pitch: float, yaw: float) -> None:
        self.recorder.write("orientation", int(timestamp), float(roll), float(pitch), float(yaw))

    def did_receive_body_position(self, device: Device, timestamp: int, body_position: Any) -> None:
        self.recorder.write("body_position", int(timestamp), getattr(body_position, "name", str(body_position)))

    def did_receive_event(self, device: Device, event: Any) -> None:
        if isinstance(event, WearStateEvent) and not event.is_past:
            name = WEAR_STATE_NAMES.get(event.wear_state, "unknown")
            self.recorder.event("wear_state", name)
            self.emit({"type": "wear_state", "value": name})
            self.log("info", f"Wear state: {name}")


async def main() -> None:
    parser = argparse.ArgumentParser(description="Aidlab / Aidmed One WebSocket bridge")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument(
        "--recordings-dir",
        type=Path,
        default=DEFAULT_RECORDINGS_DIR,
        help="where raw recordings are saved (default: app/recordings)",
    )
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()

    logging.basicConfig(
        level=logging.DEBUG if args.verbose else logging.INFO,
        format="%(asctime)s %(levelname)-7s %(message)s",
        datefmt="%H:%M:%S",
    )

    bridge = Bridge(args.recordings_dir)
    flusher = asyncio.create_task(bridge.ecg_flush_loop())
    replayer = asyncio.create_task(bridge.replay_loop())
    async with serve(bridge.handle_client, args.host, args.port, max_size=2**20):
        log.info("Aidlab bridge listening on ws://%s:%d", args.host, args.port)
        log.info("Recordings directory: %s", args.recordings_dir.resolve())
        try:
            await asyncio.Future()
        finally:
            flusher.cancel()
            replayer.cancel()
            await bridge.stop_recording("bridge_shutdown")
            await bridge.disconnect()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        pass
