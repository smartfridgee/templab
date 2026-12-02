"""
Replay of recorded sessions (see recorder.py) as if the data were arriving live.

The replayer loads one session folder and, on every ``tick``, returns the frames
(in the same JSON shape the live bridge sends: ``ecg``, ``heart_rate``, ...) whose
recorded timestamps have been reached by the playback clock. It does no I/O of its
own after loading and does not depend on the Aidlab SDK or asyncio, so it can be
unit tested. The bridge wraps the frames in ``replay_frame`` messages so a replay
can never be mistaken for live data by the UI.
"""

from __future__ import annotations

import bisect
import csv
import json
from pathlib import Path
from typing import Any

ECG_FS = 250
SPEEDS = (0.25, 0.5, 1.0, 2.0, 4.0)

# stream -> (frame type, converter) for streams the monitor understands.
_SCALAR_FRAMES: dict[str, tuple[str, Any]] = {
    "heart_rate": ("heart_rate", lambda v: int(float(v))),
    "rr": ("rr", lambda v: int(float(v))),
    "respiration_rate": ("respiration_rate", lambda v: int(float(v))),
    "skin_temperature": ("skin_temperature", lambda v: round(float(v), 2)),
    "steps": ("steps", lambda v: int(float(v))),
    "signal_quality": ("signal_quality", lambda v: int(float(v))),
}
WEAR_STATES = {"proper", "upside_down", "loose", "detached", "unknown", "unsettled"}


class ReplayError(Exception):
    pass


class _Series:
    """One recorded stream: timestamps relative to the session origin (ms) and values."""

    def __init__(self) -> None:
        self.t: list[int] = []
        self.v: list[Any] = []
        self.cursor = 0


class Replayer:
    def __init__(self, root: Path) -> None:
        self.root = Path(root)
        self._clear()
        self.speed = 1.0
        self.loop = False
        self.epoch = 0

    def _clear(self) -> None:
        self.session_id: str | None = None
        self.meta: dict[str, Any] = {}
        self.state = "idle"  # idle | paused | playing | ended
        self.position_ms = 0.0
        self.duration_ms = 0
        self._origin_ts = 0
        self._series: dict[str, _Series] = {}
        self._events: list[tuple[int, str, str]] = []  # (pos_ms, kind, text), sorted
        self._event_cursor = 0
        self._last_tick: float | None = None

    # ------------------------------------------------------------ loading

    def load(self, session_id: str) -> None:
        """Read a session from disk (blocking). Replaces any loaded session."""
        folder = (self.root / session_id).resolve()
        if folder.parent != self.root.resolve() or not (folder / "meta.json").is_file():
            raise ReplayError(f"Unknown recording {session_id!r}")
        try:
            meta = json.loads((folder / "meta.json").read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            raise ReplayError(f"Cannot read meta.json: {exc}") from exc

        series: dict[str, _Series] = {}
        host_minus_dev: int | None = None
        for name, info in meta.get("streams", {}).items():
            path = folder / info.get("file", f"{name}.csv")
            if not path.is_file():
                continue
            s = _Series()
            with path.open(newline="", encoding="utf-8") as f:
                reader = csv.reader(f)
                next(reader, None)  # header
                for row in reader:
                    if len(row) < 3:
                        continue  # truncated last line of an interrupted recording
                    try:
                        dev = int(row[0])
                        if name == "ecg":
                            value: Any = float(row[2])
                            lag = int(row[1]) - dev
                            if host_minus_dev is None or lag < host_minus_dev:
                                host_minus_dev = lag
                        elif name in _SCALAR_FRAMES:
                            value = _SCALAR_FRAMES[name][1](row[2])
                        else:
                            continue  # extended streams are not replayed live
                    except ValueError:
                        continue
                    s.t.append(dev)
                    s.v.append(value)
            if s.t:
                series[name] = s
        if "ecg" not in series:
            raise ReplayError("This recording has no ECG data")

        origin = min(s.t[0] for s in series.values())
        end = max(s.t[-1] for s in series.values())
        for s in series.values():
            s.t = [t - origin for t in s.t]

        events = self._read_events(folder / "events.csv", origin, host_minus_dev)
        end = max(end - origin, *(e[0] for e in events), 0) if events else end - origin

        self._clear()
        self.session_id = meta.get("id", session_id)
        self.meta = meta
        self.state = "paused"
        self.duration_ms = int(end)
        self._origin_ts = origin
        self._series = series
        self._events = events
        self.epoch += 1

    @staticmethod
    def _read_events(path: Path, origin: int, host_minus_dev: int | None) -> list[tuple[int, str, str]]:
        if not path.is_file():
            return []
        rows: list[tuple[int, str, str]] = []
        with path.open(newline="", encoding="utf-8") as f:
            reader = csv.reader(f)
            next(reader, None)
            for row in reader:
                if len(row) < 2:
                    continue
                try:
                    host = int(row[0])
                except ValueError:
                    continue
                rows.append((host, row[1], row[2] if len(row) > 2 else ""))
        if not rows:
            return []
        if host_minus_dev is not None:
            shift = host_minus_dev + origin  # host_ts - shift = position in ms
        else:
            shift = rows[0][0]  # fall back to the "start" event
        out = [(max(0, host - shift), kind, text) for host, kind, text in rows if kind in ("marker", "wear_state")]
        out.sort(key=lambda e: e[0])
        return out

    def unload(self) -> None:
        self._clear()
        self.epoch += 1

    # ------------------------------------------------------------ control

    @property
    def loaded(self) -> bool:
        return self.session_id is not None

    def play(self, now: float) -> None:
        if not self.loaded:
            return
        if self.state == "ended":
            self.seek(0)
        self.state = "playing"
        self._last_tick = now

    def pause(self) -> None:
        if self.state == "playing":
            self.state = "paused"
            self._last_tick = None

    def stop(self) -> None:
        if self.loaded:
            self.seek(0)
            self.state = "paused"
            self._last_tick = None

    def seek(self, position_s: float) -> None:
        if not self.loaded:
            return
        pos = min(max(position_s * 1000.0, 0.0), float(self.duration_ms))
        self.position_ms = pos
        for s in self._series.values():
            s.cursor = bisect.bisect_right(s.t, pos)
        self._event_cursor = bisect.bisect_right([e[0] for e in self._events], pos)
        if self.state == "ended" and pos < self.duration_ms:
            self.state = "paused"
        self.epoch += 1  # tells the UI to clear its signal buffer

    def set_speed(self, speed: float) -> None:
        if speed in SPEEDS:
            self.speed = speed

    def set_loop(self, loop: bool) -> None:
        self.loop = bool(loop)

    # --------------------------------------------------------------- tick

    def tick(self, now: float) -> list[dict[str, Any]]:
        """Advance the playback clock to `now` (monotonic seconds) and return due frames."""
        if self.state != "playing" or self._last_tick is None:
            return []
        dt = max(0.0, now - self._last_tick)
        self._last_tick = now
        self.position_ms = min(self.position_ms + dt * 1000.0 * self.speed, float(self.duration_ms))
        frames = self._frames_until(self.position_ms)
        if self.position_ms >= self.duration_ms:
            if self.loop:
                self.seek(0)
            else:
                self.state = "ended"
                self._last_tick = None
        return frames

    def _frames_until(self, pos: float) -> list[dict[str, Any]]:
        frames: list[dict[str, Any]] = []
        for name, s in self._series.items():
            end = bisect.bisect_right(s.t, pos)
            if end <= s.cursor:
                continue
            lo, hi = s.cursor, end
            s.cursor = end
            if name == "ecg":
                frames.append(
                    {
                        "type": "ecg",
                        "fs": ECG_FS,
                        "t": [t + self._origin_ts for t in s.t[lo:hi]],
                        "v": [round(v, 5) for v in s.v[lo:hi]],
                    }
                )
            else:
                kind = _SCALAR_FRAMES[name][0]
                if name == "rr":
                    frames.extend(
                        {"type": kind, "value": v, "t": dt + self._origin_ts}
                        for dt, v in zip(s.t[lo:hi], s.v[lo:hi])
                    )
                else:
                    frames.extend({"type": kind, "value": v} for v in s.v[lo:hi])
        while self._event_cursor < len(self._events) and self._events[self._event_cursor][0] <= pos:
            _, kind, text = self._events[self._event_cursor]
            self._event_cursor += 1
            if kind == "marker":
                frames.append({"type": "marker", "text": text})
            elif text in WEAR_STATES:
                frames.append({"type": "wear_state", "value": text})
        return frames

    # ------------------------------------------------------------- status

    def status(self) -> dict[str, Any]:
        msg: dict[str, Any] = {
            "type": "replay_state",
            "state": self.state,
            "speed": self.speed,
            "loop": self.loop,
            "epoch": self.epoch,
        }
        if self.loaded:
            counts = {n: len(s.t) for n, s in self._series.items()}
            msg.update(
                id=self.session_id,
                label=self.meta.get("label"),
                notes=self.meta.get("notes"),
                startedAt=self.meta.get("startedAt"),
                durationS=round(self.duration_ms / 1000.0, 2),
                positionS=round(self.position_ms / 1000.0, 2),
                counts=counts,
                markers=[{"tS": round(p / 1000.0, 2), "text": t} for p, k, t in self._events if k == "marker"],
            )
        return msg
