"""Tests for session replay (no Aidlab SDK or device needed).

    cd app && python3 -m unittest discover -s bridge -p "test_*.py"
"""

import tempfile
import unittest
from pathlib import Path

from recorder import Recorder
from replay import Replayer, ReplayError

T0 = 1_700_000_000_000


def make_session(root: Path, seconds: int = 4) -> str:
    rec = Recorder(root)
    sid = rec.start("walking", "notes")
    for i in range(seconds * 250):
        rec.write("ecg", T0 + i * 4, 0.001 * (i % 10))
    for s in range(seconds):
        rec.write("heart_rate", T0 + s * 1000, 60 + s)
        rec.write("skin_temperature", T0 + s * 1000, 33.456)
    rec.write("accelerometer", T0, 0.0, 0.0, 1.0)  # extended: must be ignored
    rec.event("marker", "go faster")
    rec.stop("user")
    return sid


class ReplayTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.sid = make_session(self.root)
        self.r = Replayer(self.root)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def collect(self, until: float, step: float = 0.04) -> list:
        frames, now = [], 100.0
        while now < 100.0 + until:
            now += step
            frames += self.r.tick(now)
        return frames

    def test_load_errors(self) -> None:
        with self.assertRaises(ReplayError):
            self.r.load("nope")
        with self.assertRaises(ReplayError):
            self.r.load("../" + self.root.name)

    def test_status_after_load(self) -> None:
        self.r.load(self.sid)
        st = self.r.status()
        self.assertEqual(st["state"], "paused")
        self.assertEqual(st["label"], "walking")
        self.assertAlmostEqual(st["durationS"], 3.996, places=1)
        self.assertEqual(st["counts"]["ecg"], 1000)
        self.assertNotIn("accelerometer", st["counts"])

    def test_paused_emits_nothing(self) -> None:
        self.r.load(self.sid)
        self.assertEqual(self.r.tick(100.0), [])
        self.assertEqual(self.r.tick(105.0), [])

    def test_realtime_playback_emits_everything_once(self) -> None:
        self.r.load(self.sid)
        self.r.play(100.0)
        frames = self.collect(5)
        ecg = [f for f in frames if f["type"] == "ecg"]
        ts = [t for f in ecg for t in f["t"]]
        self.assertEqual(len(ts), 1000)
        self.assertEqual(ts, [T0 + i * 4 for i in range(1000)])  # original device timestamps, in order
        self.assertEqual([f["value"] for f in frames if f["type"] == "heart_rate"], [60, 61, 62, 63])
        self.assertEqual({f["value"] for f in frames if f["type"] == "skin_temperature"}, {33.46})
        self.assertEqual([f["text"] for f in frames if f["type"] == "marker"], ["go faster"])
        self.assertEqual(self.r.state, "ended")

    def test_playback_respects_clock(self) -> None:
        self.r.load(self.sid)
        self.r.play(100.0)
        frames = self.collect(1.0)
        n = sum(len(f["t"]) for f in frames if f["type"] == "ecg")
        self.assertTrue(240 <= n <= 252, n)  # ~1 s of 250 Hz

    def test_speed(self) -> None:
        self.r.load(self.sid)
        self.r.set_speed(2.0)
        self.r.play(100.0)
        frames = self.collect(1.0)
        n = sum(len(f["t"]) for f in frames if f["type"] == "ecg")
        self.assertTrue(490 <= n <= 505, n)

    def test_seek_pause_and_epoch(self) -> None:
        self.r.load(self.sid)
        epoch = self.r.epoch
        self.r.seek(2.0)
        self.assertGreater(self.r.epoch, epoch)
        self.r.play(100.0)
        frames = self.collect(0.5)
        first = next(f for f in frames if f["type"] == "ecg")["t"][0]
        self.assertTrue(T0 + 1990 <= first <= T0 + 2010, first - T0)
        self.r.pause()
        self.assertEqual(self.collect(1.0), [])

    def test_loop_restarts_and_bumps_epoch(self) -> None:
        self.r.load(self.sid)
        self.r.set_loop(True)
        self.r.play(100.0)
        epoch = self.r.epoch
        self.collect(4.5)
        self.assertEqual(self.r.state, "playing")
        self.assertGreater(self.r.epoch, epoch)

    def test_replay_after_end_restarts(self) -> None:
        self.r.load(self.sid)
        self.r.play(100.0)
        self.collect(5)
        self.assertEqual(self.r.state, "ended")
        self.r.play(200.0)
        self.assertEqual(self.r.state, "playing")
        self.assertEqual(self.r.position_ms, 0)

    def test_truncated_last_line_is_skipped(self) -> None:
        with (self.root / self.sid / "ecg.csv").open("a") as f:
            f.write("170000")  # interrupted write
        self.r.load(self.sid)
        self.assertEqual(self.r.status()["counts"]["ecg"], 1000)


if __name__ == "__main__":
    unittest.main()
