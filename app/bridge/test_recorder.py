"""Tests for the raw-signal recorder (no Aidlab SDK or device needed).

    cd app && python3 -m unittest discover -s bridge -p "test_*.py"
"""

import csv
import json
import tempfile
import unittest
from pathlib import Path

from recorder import Recorder, slugify


class RecorderTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name) / "recordings"
        self.rec = Recorder(self.root)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_slugify(self) -> None:
        self.assertEqual(slugify("Siedzenie w stresie!"), "siedzenie_w_stresie")
        self.assertEqual(slugify("   "), "recording")

    def test_full_session(self) -> None:
        sid = self.rec.start("Sitting stress", "mental arithmetic", device={"name": "Aidmed One"})
        self.assertTrue(self.rec.active)
        self.assertTrue(sid.endswith("_sitting_stress"))

        # 1 s of ECG at 250 Hz, with a 200 ms hole in the middle.
        t0 = 1_700_000_000_000
        for i in range(250):
            ts = t0 + i * 4 + (200 if i >= 125 else 0)
            self.rec.write("ecg", ts, 0.001 * i)
        self.rec.write("accelerometer", t0, 0.01, -0.02, 0.98)
        self.rec.write("heart_rate", t0, 72)
        self.rec.event("marker", "started counting")
        self.rec.flush()
        self.assertEqual(self.rec.status()["counts"]["ecg"], 250)

        meta = self.rec.stop("user")
        self.assertFalse(self.rec.active)
        assert meta is not None
        self.assertEqual(meta["status"], "complete")
        self.assertEqual(meta["ecg"]["gaps"], 1)
        self.assertEqual(meta["ecg"]["maxGapMs"], 204)
        self.assertEqual(meta["streams"]["ecg"]["samples"], 250)

        folder = self.root / sid
        with (folder / "ecg.csv").open() as f:
            rows = list(csv.reader(f))
        self.assertEqual(rows[0], ["device_ts_ms", "host_ts_ms", "ecg_mV"])
        self.assertEqual(len(rows), 251)
        self.assertEqual(rows[1][0], str(t0))
        self.assertEqual(rows[2][2], "0.001000")
        with (folder / "accelerometer.csv").open() as f:
            self.assertEqual(next(csv.reader(f))[-3:], ["ax", "ay", "az"])
        with (folder / "events.csv").open() as f:
            kinds = [r[1] for r in list(csv.reader(f))[1:]]
        self.assertEqual(kinds, ["start", "marker", "stop"])
        saved = json.loads((folder / "meta.json").read_text())
        self.assertEqual(saved["notes"], "mental arithmetic")
        self.assertEqual(saved["device"]["name"], "Aidmed One")

        items = self.rec.list_recordings()
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0]["counts"]["ecg"], 250)

    def test_writes_ignored_when_idle(self) -> None:
        self.rec.write("ecg", 1, 0.0)
        self.assertIsNone(self.rec.stop())
        self.assertFalse(self.root.exists())

    def test_duplicate_label_gets_unique_folder(self) -> None:
        a = self.rec.start("walk")
        self.rec.stop("duration")
        # Same second, same label.
        self.rec = Recorder(self.root)
        b = self.rec.start("walk")
        self.rec.stop("disconnected")
        self.assertEqual(len({a, b}), 2)
        statuses = {i["id"]: i["status"] for i in self.rec.list_recordings()}
        self.assertEqual(statuses[a], "complete")
        self.assertEqual(statuses[b], "interrupted")

    def test_stale_recording_is_listed_as_interrupted(self) -> None:
        sid = self.rec.start("crash")
        self.rec.write("ecg", 1, 0.0)
        self.rec.flush()
        # Simulate a crash: new process, session never stopped.
        fresh = Recorder(self.root)
        item = next(i for i in fresh.list_recordings() if i["id"] == sid)
        self.assertEqual(item["status"], "interrupted")
        self.rec.stop()

    def test_duration_expiry(self) -> None:
        self.rec.start("short", duration_s=0.05)
        self.assertFalse(self.rec.expired)
        import time

        time.sleep(0.06)
        self.assertTrue(self.rec.expired)
        self.rec.stop("duration")


if __name__ == "__main__":
    unittest.main()
