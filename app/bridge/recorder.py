"""
Raw-signal recorder used by the Aidlab bridge.

Writes everything the device sends during a session to disk so the data can be
replayed later to test filters and algorithms on real signals instead of the
synthetic simulator.

Layout (one folder per session, under the recordings directory):

    recordings/20261125_103000_sitting/
        meta.json              label, notes, device, timing, per-stream stats
        ecg.csv                device_ts_ms,host_ts_ms,ecg_mV        (250 Hz)
        heart_rate.csv         device_ts_ms,host_ts_ms,bpm
        rr.csv                 device_ts_ms,host_ts_ms,rr_ms
        respiration_rate.csv   device_ts_ms,host_ts_ms,breaths_per_min
        skin_temperature.csv   device_ts_ms,host_ts_ms,temp_C
        steps.csv              device_ts_ms,host_ts_ms,steps
        signal_quality.csv     device_ts_ms,host_ts_ms,quality
        respiration.csv        device_ts_ms,host_ts_ms,value          (raw wave, extended)
        accelerometer.csv      device_ts_ms,host_ts_ms,ax,ay,az       (extended)
        gyroscope.csv          device_ts_ms,host_ts_ms,gx,gy,gz       (extended)
        magnetometer.csv       device_ts_ms,host_ts_ms,mx,my,mz       (extended)
        quaternion.csv         device_ts_ms,host_ts_ms,qw,qx,qy,qz    (extended)
        orientation.csv        device_ts_ms,host_ts_ms,roll,pitch,yaw (extended)
        body_position.csv      device_ts_ms,host_ts_ms,position       (extended)
        events.csv             host_ts_ms,kind,text                   (markers, wear state, ...)

Only streams that actually delivered data are created. ``device_ts_ms`` is the
timestamp reported by the device (unix ms), ``host_ts_ms`` is when this computer
received the sample. This module has no dependency on the Aidlab SDK.
"""

from __future__ import annotations

import csv
import json
import re
import time
from datetime import datetime
from pathlib import Path
from typing import IO, Any

SCHEMA_VERSION = 1

STREAM_COLUMNS: dict[str, tuple[str, ...]] = {
    "ecg": ("ecg_mV",),
    "heart_rate": ("bpm",),
    "rr": ("rr_ms",),
    "respiration_rate": ("breaths_per_min",),
    "skin_temperature": ("temp_C",),
    "steps": ("steps",),
    "signal_quality": ("quality",),
    "respiration": ("value",),
    "accelerometer": ("ax", "ay", "az"),
    "gyroscope": ("gx", "gy", "gz"),
    "magnetometer": ("mx", "my", "mz"),
    "quaternion": ("qw", "qx", "qy", "qz"),
    "orientation": ("roll", "pitch", "yaw"),
    "body_position": ("position",),
}

# An ECG gap is a jump between consecutive samples much larger than the 4 ms period.
ECG_GAP_THRESHOLD_MS = 50
FLUSH_META_EVERY_S = 5.0


def slugify(text: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "_", text.strip().lower()).strip("_")
    return slug[:40] or "recording"


def _fmt(value: Any) -> str:
    if isinstance(value, float):
        return format(value, ".6f")
    return str(value)


class _Stream:
    def __init__(self, name: str, path: Path) -> None:
        self.name = name
        self.path = path
        self.file: IO[str] = path.open("w", newline="", buffering=1 << 16)
        columns = ("device_ts_ms", "host_ts_ms", *STREAM_COLUMNS[name])
        self.file.write(",".join(columns) + "\n")
        self.samples = 0
        self.first_ts: int | None = None
        self.last_ts: int | None = None

    def close(self) -> None:
        if not self.file.closed:
            self.file.close()


class Recorder:
    def __init__(self, root: Path) -> None:
        self.root = Path(root)
        self._reset()

    def _reset(self) -> None:
        self.session_id: str | None = None
        self.dir: Path | None = None
        self.meta: dict[str, Any] = {}
        self._streams: dict[str, _Stream] = {}
        self._events: IO[str] | None = None
        self._events_writer: Any = None
        self._started_mono = 0.0
        self._duration_s: float | None = None
        self._last_meta_write = 0.0
        # ECG continuity statistics.
        self._ecg_gaps = 0
        self._ecg_max_gap_ms = 0
        self._ecg_missing_ms = 0

    # ------------------------------------------------------------- state

    @property
    def active(self) -> bool:
        return self.session_id is not None

    @property
    def elapsed_s(self) -> float:
        return time.monotonic() - self._started_mono if self.active else 0.0

    @property
    def expired(self) -> bool:
        return self.active and self._duration_s is not None and self.elapsed_s >= self._duration_s

    def status(self) -> dict[str, Any]:
        if not self.active:
            return {"type": "recording", "active": False}
        elapsed = self.elapsed_s
        ecg = self._streams.get("ecg")
        return {
            "type": "recording",
            "active": True,
            "id": self.session_id,
            "label": self.meta.get("label"),
            "startedAt": self.meta.get("startedAt"),
            "elapsedS": round(elapsed, 1),
            "durationS": self._duration_s,
            "counts": {name: s.samples for name, s in self._streams.items()},
            "ecgRateHz": round(ecg.samples / elapsed, 1) if ecg and elapsed > 2 else None,
            "ecgGaps": self._ecg_gaps,
        }

    # ------------------------------------------------------------ session

    def start(
        self,
        label: str,
        notes: str = "",
        duration_s: float | None = None,
        device: dict[str, Any] | None = None,
        collecting: list[str] | None = None,
    ) -> str:
        if self.active:
            raise RuntimeError("A recording is already in progress")
        label = label.strip() or "recording"
        now = datetime.now().astimezone()
        base = f"{now.strftime('%Y%m%d_%H%M%S')}_{slugify(label)}"
        session_id, n = base, 1
        while (self.root / session_id).exists():
            n += 1
            session_id = f"{base}_{n}"
        directory = self.root / session_id
        directory.mkdir(parents=True)

        self._reset()
        self.session_id = session_id
        self.dir = directory
        self._started_mono = time.monotonic()
        self._duration_s = duration_s if duration_s and duration_s > 0 else None
        self.meta = {
            "schemaVersion": SCHEMA_VERSION,
            "id": session_id,
            "label": label,
            "notes": notes.strip(),
            "status": "recording",
            "startedAt": now.isoformat(timespec="milliseconds"),
            "startedAtUnixMs": int(now.timestamp() * 1000),
            "endedAt": None,
            "durationS": None,
            "requestedDurationS": self._duration_s,
            "stopReason": None,
            "device": device,
            "collecting": collecting or [],
            "ecg": {"nominalSampleRateHz": 250, "unit": "mV"},
            "streams": {},
        }
        self._events = (directory / "events.csv").open("w", newline="", buffering=1 << 12)
        self._events_writer = csv.writer(self._events)
        self._events_writer.writerow(("host_ts_ms", "kind", "text"))
        self.event("start", label)
        self._write_meta()
        return session_id

    def write(self, stream: str, device_ts: int, *values: Any) -> None:
        if not self.active:
            return
        s = self._streams.get(stream)
        if s is None:
            assert self.dir is not None
            s = self._streams[stream] = _Stream(stream, self.dir / f"{stream}.csv")
        host_ts = int(time.time() * 1000)
        s.file.write(f"{device_ts},{host_ts},{','.join(_fmt(v) for v in values)}\n")
        s.samples += 1
        if s.first_ts is None:
            s.first_ts = device_ts
        if stream == "ecg" and s.last_ts is not None:
            delta = device_ts - s.last_ts
            if delta > ECG_GAP_THRESHOLD_MS:
                self._ecg_gaps += 1
                self._ecg_max_gap_ms = max(self._ecg_max_gap_ms, delta)
                self._ecg_missing_ms += delta
        s.last_ts = device_ts

    def event(self, kind: str, text: str = "") -> None:
        if not self.active or self._events_writer is None:
            return
        self._events_writer.writerow((int(time.time() * 1000), kind, text))

    def flush(self) -> None:
        if not self.active:
            return
        for s in self._streams.values():
            s.file.flush()
        if self._events:
            self._events.flush()
        if time.monotonic() - self._last_meta_write >= FLUSH_META_EVERY_S:
            self._write_meta()

    def stop(self, reason: str = "user") -> dict[str, Any] | None:
        if not self.active:
            return None
        self.event("stop", reason)
        duration = self.elapsed_s
        for s in self._streams.values():
            s.close()
        if self._events:
            self._events.close()
        self.meta.update(
            status="complete" if reason in ("user", "duration") else "interrupted",
            endedAt=datetime.now().astimezone().isoformat(timespec="milliseconds"),
            durationS=round(duration, 3),
            stopReason=reason,
        )
        self._write_meta()
        meta = self.meta
        self._reset()
        return meta

    # --------------------------------------------------------------- meta

    def _write_meta(self) -> None:
        if not self.dir:
            return
        streams: dict[str, Any] = {}
        elapsed = self.elapsed_s
        for name, s in self._streams.items():
            streams[name] = {
                "file": s.path.name,
                "columns": ["device_ts_ms", "host_ts_ms", *STREAM_COLUMNS[name]],
                "samples": s.samples,
                "firstDeviceTsMs": s.first_ts,
                "lastDeviceTsMs": s.last_ts,
            }
        ecg = self._streams.get("ecg")
        ecg_meta = self.meta.setdefault("ecg", {})
        if ecg and ecg.first_ts is not None and ecg.last_ts is not None and ecg.last_ts > ecg.first_ts:
            span_s = (ecg.last_ts - ecg.first_ts) / 1000.0
            ecg_meta["measuredSampleRateHz"] = round((ecg.samples - 1) / span_s, 2)
        ecg_meta["gaps"] = self._ecg_gaps
        ecg_meta["maxGapMs"] = self._ecg_max_gap_ms
        ecg_meta["missingMs"] = self._ecg_missing_ms
        self.meta["streams"] = streams
        if self.meta.get("status") == "recording":
            self.meta["durationS"] = round(elapsed, 3)
        tmp = self.dir / "meta.json.tmp"
        tmp.write_text(json.dumps(self.meta, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        tmp.replace(self.dir / "meta.json")
        self._last_meta_write = time.monotonic()

    # ------------------------------------------------------------ listing

    def list_recordings(self) -> list[dict[str, Any]]:
        items: list[dict[str, Any]] = []
        if not self.root.exists():
            return items
        for d in sorted(self.root.iterdir(), reverse=True):
            meta_file = d / "meta.json"
            if not meta_file.is_file():
                continue
            try:
                meta = json.loads(meta_file.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            streams = meta.get("streams", {})
            items.append(
                {
                    "id": meta.get("id", d.name),
                    "label": meta.get("label", ""),
                    "notes": meta.get("notes", ""),
                    "startedAt": meta.get("startedAt"),
                    "durationS": meta.get("durationS"),
                    "status": "interrupted"
                    if meta.get("status") == "recording" and meta.get("id") != self.session_id
                    else meta.get("status", "unknown"),
                    "stopReason": meta.get("stopReason"),
                    "counts": {k: v.get("samples", 0) for k, v in streams.items()},
                    "ecgGaps": meta.get("ecg", {}).get("gaps"),
                    "path": str(d.resolve()),
                }
            )
        return items
