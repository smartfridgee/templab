//! Replay of recorded sessions (produced by either `recorder.rs` or `bridge/recorder.py`).
//!
//! Loads one recording folder and, on each `tick`, returns the frames (`ecg`, `heart_rate`,
//! `wear_state`, `marker`, ...) whose timestamps have been reached by the playback clock.
//! Frames are wrapped in `Outbound::ReplayFrame` so live views never confuse them with live data.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::Value;

use crate::messages::{Outbound, ReplayMarker, ReplayPlayState, ReplayStatus};

const ECG_FS: u32 = 250;
const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

enum SeriesData {
    Ecg(Vec<f64>),
    HeartRate(Vec<i32>),
    Rr(Vec<i32>),
    RespirationRate(Vec<u32>),
    SkinTemperature(Vec<f32>),
    Steps(Vec<u64>),
    SignalQuality(Vec<u8>),
}

struct Series {
    t: Vec<i64>, // ms relative to session origin
    data: SeriesData,
    cursor: usize,
}

impl Series {
    fn len(&self) -> usize {
        self.t.len()
    }
}

struct RecordedEvent {
    pos_ms: i64,
    kind: String,
    text: String,
}

struct LoadedSession {
    id: String,
    label: Option<String>,
    notes: Option<String>,
    started_at: Option<String>,
    origin_ts: i64,
    duration_ms: i64,
    position_ms: f64,
    series: BTreeMap<String, Series>,
    events: Vec<RecordedEvent>,
    event_cursor: usize,
}

pub struct Replayer {
    root: PathBuf,
    session: Option<LoadedSession>,
    state: ReplayPlayState,
    speed: f64,
    looping: bool,
    epoch: u64,
    last_tick: Option<Instant>,
}

impl Replayer {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            session: None,
            state: ReplayPlayState::Idle,
            speed: 1.0,
            looping: false,
            epoch: 0,
            last_tick: None,
        }
    }

    pub fn state(&self) -> ReplayPlayState {
        self.state
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.id.as_str())
    }

    pub fn duration_s(&self) -> f64 {
        self.session.as_ref().map(|s| s.duration_ms as f64 / 1000.0).unwrap_or(0.0)
    }

    pub fn load(&mut self, session_id: &str) -> Result<(), String> {
        let root_canon = fs::canonicalize(&self.root).map_err(|_| format!("Unknown recording {session_id:?}"))?;
        let folder = fs::canonicalize(self.root.join(session_id))
            .map_err(|_| format!("Unknown recording {session_id:?}"))?;
        if folder.parent() != Some(root_canon.as_path()) || !folder.join("meta.json").is_file() {
            return Err(format!("Unknown recording {session_id:?}"));
        }

        let meta_text = fs::read_to_string(folder.join("meta.json")).map_err(|e| format!("Cannot read meta.json: {e}"))?;
        let meta: Value = serde_json::from_str(&meta_text).map_err(|e| format!("Cannot read meta.json: {e}"))?;

        let mut series: BTreeMap<String, Series> = BTreeMap::new();
        let mut host_minus_dev: Option<i64> = None;

        if let Some(streams) = meta.get("streams").and_then(Value::as_object) {
            for (name, info) in streams {
                if !matches!(
                    name.as_str(),
                    "ecg" | "heart_rate" | "rr" | "respiration_rate" | "skin_temperature" | "steps" | "signal_quality"
                ) {
                    continue; // extended streams are not replayed live
                }
                let file_name = info.get("file").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("{name}.csv"));
                let path = folder.join(file_name);
                if !path.is_file() {
                    continue;
                }
                if let Some(s) = read_stream_csv(name, &path, &mut host_minus_dev) {
                    series.insert(name.clone(), s);
                }
            }
        }

        if !series.contains_key("ecg") {
            return Err("This recording has no ECG data".into());
        }

        let origin = series.values().filter_map(|s| s.t.first().copied()).min().unwrap_or(0);
        let mut end = series.values().filter_map(|s| s.t.last().copied()).max().unwrap_or(origin);
        for s in series.values_mut() {
            for ts in &mut s.t {
                *ts -= origin;
            }
        }

        let events = read_events_csv(&folder.join("events.csv"), origin, host_minus_dev);
        end -= origin;
        if let Some(max_ev) = events.iter().map(|e| e.pos_ms).max() {
            end = end.max(max_ev);
        }
        end = end.max(0);

        self.session = Some(LoadedSession {
            id: meta.get("id").and_then(Value::as_str).unwrap_or(session_id).to_string(),
            label: meta.get("label").and_then(Value::as_str).map(String::from),
            notes: meta.get("notes").and_then(Value::as_str).map(String::from),
            started_at: meta.get("startedAt").and_then(Value::as_str).map(String::from),
            origin_ts: origin,
            duration_ms: end,
            position_ms: 0.0,
            series,
            events,
            event_cursor: 0,
        });
        self.state = ReplayPlayState::Paused;
        self.last_tick = None;
        self.epoch += 1;
        Ok(())
    }

    pub fn unload(&mut self) {
        self.session = None;
        self.state = ReplayPlayState::Idle;
        self.last_tick = None;
        self.epoch += 1;
    }

    pub fn play(&mut self, now: Instant) {
        if self.session.is_none() {
            return;
        }
        if self.state == ReplayPlayState::Ended {
            self.seek(0.0);
        }
        self.state = ReplayPlayState::Playing;
        self.last_tick = Some(now);
    }

    pub fn pause(&mut self) {
        if self.state == ReplayPlayState::Playing {
            self.state = ReplayPlayState::Paused;
            self.last_tick = None;
        }
    }

    pub fn stop(&mut self) {
        if self.session.is_some() {
            self.seek(0.0);
            self.state = ReplayPlayState::Paused;
            self.last_tick = None;
        }
    }

    pub fn seek(&mut self, position_s: f64) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let pos = (position_s * 1000.0).clamp(0.0, s.duration_ms as f64);
        s.position_ms = pos;
        let pos_floor = pos.floor() as i64;
        for series in s.series.values_mut() {
            series.cursor = series.t.partition_point(|&t| t <= pos_floor);
        }
        s.event_cursor = s.events.partition_point(|e| e.pos_ms <= pos_floor);
        if self.state == ReplayPlayState::Ended && pos < s.duration_ms as f64 {
            self.state = ReplayPlayState::Paused;
        }
        self.epoch += 1;
    }

    pub fn set_speed(&mut self, speed: f64) {
        if SPEEDS.iter().any(|&s| (s - speed).abs() < 1e-6) {
            self.speed = speed;
        }
    }

    pub fn set_loop(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn tick(&mut self, now: Instant) -> Vec<Outbound> {
        if self.state != ReplayPlayState::Playing {
            return vec![];
        }
        let Some(prev) = self.last_tick else {
            return vec![];
        };
        let dt_s = now.saturating_duration_since(prev).as_secs_f64();
        self.last_tick = Some(now);

        let (frames, reached_end) = {
            let Some(s) = self.session.as_mut() else {
                return vec![];
            };
            s.position_ms = (s.position_ms + dt_s * 1000.0 * self.speed).min(s.duration_ms as f64);
            let pos = s.position_ms;
            let frames = collect_frames_until(s, pos);
            (frames, pos >= s.duration_ms as f64)
        };

        if reached_end {
            if self.looping {
                self.seek(0.0);
            } else {
                self.state = ReplayPlayState::Ended;
                self.last_tick = None;
            }
        }
        frames
    }

    pub fn status(&self) -> ReplayStatus {
        let Some(s) = &self.session else {
            return ReplayStatus::idle(self.speed, self.looping, self.epoch);
        };
        let counts = s.series.iter().map(|(k, v)| (k.clone(), v.len())).collect();
        let markers = s
            .events
            .iter()
            .filter(|e| e.kind == "marker")
            .map(|e| ReplayMarker { t_s: ((e.pos_ms as f64 / 1000.0) * 100.0).round() / 100.0, text: e.text.clone() })
            .collect();
        ReplayStatus {
            state: self.state,
            speed: self.speed,
            looping: self.looping,
            epoch: self.epoch,
            id: Some(s.id.clone()),
            label: s.label.clone(),
            notes: s.notes.clone(),
            started_at: s.started_at.clone(),
            duration_s: Some(((s.duration_ms as f64 / 1000.0) * 100.0).round() / 100.0),
            position_s: Some(((s.position_ms / 1000.0) * 100.0).round() / 100.0),
            counts: Some(counts),
            markers: Some(markers),
        }
    }
}

fn collect_frames_until(s: &mut LoadedSession, pos: f64) -> Vec<Outbound> {
    let pos_floor = pos.floor() as i64;
    let mut frames = Vec::new();

    for series in s.series.values_mut() {
        let end = series.t.partition_point(|&t| t <= pos_floor);
        if end <= series.cursor {
            continue;
        }
        let lo = series.cursor;
        let hi = end;
        series.cursor = end;
        match &series.data {
            SeriesData::Ecg(vals) => {
                let t = series.t[lo..hi].iter().map(|&dt| (dt + s.origin_ts).max(0) as u64).collect();
                let v = vals[lo..hi].iter().map(|&x| (x * 1e5).round() / 1e5).collect();
                frames.push(Outbound::Ecg { fs: ECG_FS, t, v });
            }
            SeriesData::HeartRate(vals) => {
                frames.extend(vals[lo..hi].iter().map(|&value| Outbound::HeartRate { value }));
            }
            SeriesData::Rr(vals) => {
                frames.extend(
                    series.t[lo..hi]
                        .iter()
                        .zip(&vals[lo..hi])
                        .map(|(&dt, &value)| Outbound::Rr { value, t: Some((dt + s.origin_ts).max(0) as u64) }),
                );
            }
            SeriesData::RespirationRate(vals) => {
                frames.extend(vals[lo..hi].iter().map(|&value| Outbound::RespirationRate { value }));
            }
            SeriesData::SkinTemperature(vals) => {
                frames.extend(vals[lo..hi].iter().map(|&value| Outbound::SkinTemperature { value }));
            }
            SeriesData::Steps(vals) => {
                frames.extend(vals[lo..hi].iter().map(|&value| Outbound::Steps { value }));
            }
            SeriesData::SignalQuality(vals) => {
                frames.extend(vals[lo..hi].iter().map(|&value| Outbound::SignalQuality { value }));
            }
        }
    }

    while s.event_cursor < s.events.len() && s.events[s.event_cursor].pos_ms <= pos_floor {
        let ev = &s.events[s.event_cursor];
        s.event_cursor += 1;
        if ev.kind == "marker" {
            frames.push(Outbound::Marker { text: ev.text.clone() });
        } else if let Some(ws) = parse_wear_state(&ev.text) {
            frames.push(Outbound::WearState { value: ws });
        }
    }
    frames
}

fn parse_wear_state(name: &str) -> Option<&'static str> {
    match name {
        "proper" => Some("proper"),
        "upside_down" => Some("upside_down"),
        "loose" => Some("loose"),
        "detached" => Some("detached"),
        "unknown" => Some("unknown"),
        "unsettled" => Some("unsettled"),
        _ => None,
    }
}

fn read_stream_csv(name: &str, path: &Path, host_minus_dev: &mut Option<i64>) -> Option<Series> {
    let file = File::open(path).ok()?;
    let reader = BufReader::new(file);
    let mut t = Vec::new();

    match name {
        "ecg" => {
            let mut v = Vec::new();
            for line in reader.lines().skip(1).flatten() {
                let mut cols = line.split(',');
                let (Some(c0), Some(c1), Some(c2)) = (cols.next(), cols.next(), cols.next()) else { continue };
                let (Ok(dev), Ok(host), Ok(val)) = (c0.trim().parse::<i64>(), c1.trim().parse::<i64>(), c2.trim().parse::<f64>()) else {
                    continue;
                };
                let lag = host - dev;
                if host_minus_dev.is_none_or(|prev| lag < prev) {
                    *host_minus_dev = Some(lag);
                }
                t.push(dev);
                v.push(val);
            }
            (!t.is_empty()).then_some(Series { t, data: SeriesData::Ecg(v), cursor: 0 })
        }
        "heart_rate" => {
            let mut v = Vec::new();
            read_scalar_rows(reader, |dev, raw| {
                if let Ok(x) = raw.parse::<f64>() {
                    t.push(dev);
                    v.push(x as i32);
                }
            });
            (!t.is_empty()).then_some(Series { t, data: SeriesData::HeartRate(v), cursor: 0 })
        }
        "rr" => {
            let mut v = Vec::new();
            read_scalar_rows(reader, |dev, raw| {
                if let Ok(x) = raw.parse::<f64>() {
                    t.push(dev);
                    v.push(x as i32);
                }
            });
            (!t.is_empty()).then_some(Series { t, data: SeriesData::Rr(v), cursor: 0 })
        }
        "respiration_rate" => {
            let mut v = Vec::new();
            read_scalar_rows(reader, |dev, raw| {
                if let Ok(x) = raw.parse::<f64>() {
                    t.push(dev);
                    v.push(x.max(0.0) as u32);
                }
            });
            (!t.is_empty()).then_some(Series { t, data: SeriesData::RespirationRate(v), cursor: 0 })
        }
        "skin_temperature" => {
            let mut v = Vec::new();
            read_scalar_rows(reader, |dev, raw| {
                if let Ok(x) = raw.parse::<f64>() {
                    t.push(dev);
                    v.push(((x * 100.0).round() / 100.0) as f32);
                }
            });
            (!t.is_empty()).then_some(Series { t, data: SeriesData::SkinTemperature(v), cursor: 0 })
        }
        "steps" => {
            let mut v = Vec::new();
            read_scalar_rows(reader, |dev, raw| {
                if let Ok(x) = raw.parse::<f64>() {
                    t.push(dev);
                    v.push(x.max(0.0) as u64);
                }
            });
            (!t.is_empty()).then_some(Series { t, data: SeriesData::Steps(v), cursor: 0 })
        }
        "signal_quality" => {
            let mut v = Vec::new();
            read_scalar_rows(reader, |dev, raw| {
                if let Ok(x) = raw.parse::<f64>() {
                    t.push(dev);
                    v.push(x.clamp(0.0, 255.0) as u8);
                }
            });
            (!t.is_empty()).then_some(Series { t, data: SeriesData::SignalQuality(v), cursor: 0 })
        }
        _ => None,
    }
}

fn read_scalar_rows(reader: BufReader<File>, mut push: impl FnMut(i64, &str)) {
    for line in reader.lines().skip(1).flatten() {
        let mut cols = line.split(',');
        let (Some(c0), Some(_c1), Some(c2)) = (cols.next(), cols.next(), cols.next()) else { continue };
        if let Ok(dev) = c0.trim().parse::<i64>() {
            push(dev, c2.trim());
        }
    }
}

/// Parses one RFC-4180 CSV line (handles quoted fields containing commas and doubled quotes).
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                ',' => {
                    fields.push(std::mem::take(&mut cur));
                }
                '"' if cur.is_empty() => in_quotes = true,
                _ => cur.push(c),
            }
        }
    }
    fields.push(cur);
    fields
}

fn read_events_csv(path: &Path, origin: i64, host_minus_dev: Option<i64>) -> Vec<RecordedEvent> {
    let Ok(file) = File::open(path) else { return vec![] };
    let mut rows: Vec<(i64, String, String)> = Vec::new();
    for line in BufReader::new(file).lines().skip(1).flatten() {
        let cols = parse_csv_line(&line);
        if cols.len() < 2 {
            continue;
        }
        let Ok(host) = cols[0].trim().parse::<i64>() else { continue };
        let kind = cols[1].clone();
        let text = cols.get(2).cloned().unwrap_or_default();
        rows.push((host, kind, text));
    }
    if rows.is_empty() {
        return vec![];
    }
    let shift = host_minus_dev.map(|lag| lag + origin).unwrap_or(rows[0].0);
    let mut out: Vec<RecordedEvent> = rows
        .into_iter()
        .filter(|(_, kind, _)| kind == "marker" || kind == "wear_state")
        .map(|(host, kind, text)| RecordedEvent { pos_ms: (host - shift).max(0), kind, text })
        .collect();
    out.sort_by_key(|e| e.pos_ms);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::Recorder;
    use std::time::Duration;

    #[test]
    fn replays_recorded_session_with_seek_speed_and_loop() {
        let root = std::env::temp_dir().join(format!(
            "aidlab_rep_test_{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let mut rec = Recorder::new(root.clone());
        let id = rec.start("sitting", "unit test", None, None, vec!["ECG".into()]).unwrap();
        // 1 second of ECG at 250 Hz (251 samples: 0..=1000 ms)
        for i in 0..=250u64 {
            rec.write_f64("ecg", 1_700_000_000_000 + i * 4, &[(i as f64 * 0.01).sin()]);
        }
        rec.write_i64("heart_rate", 1_700_000_000_400, 68);
        rec.event("marker", "stress, start");
        rec.stop("user");

        let mut rep = Replayer::new(root.clone());
        rep.load(&id).unwrap();
        assert_eq!(rep.state(), ReplayPlayState::Paused);
        assert!((rep.duration_s() - 1.0).abs() < 0.01);

        let t0 = Instant::now();
        rep.play(t0);
        let frames = rep.tick(t0 + Duration::from_millis(500));
        assert!(frames.iter().any(|f| matches!(f, Outbound::Ecg { v, .. } if v.len() >= 100)));
        assert!(frames.iter().any(|f| matches!(f, Outbound::HeartRate { value: 68 })));

        // Seek back to 0 increments epoch
        let ep_before = rep.epoch();
        rep.seek(0.0);
        assert_eq!(rep.epoch(), ep_before + 1);

        // Speed 2x finishes 1 s recording in 500 ms
        rep.set_speed(2.0);
        rep.set_loop(false);
        let t1 = t0 + Duration::from_secs(1);
        rep.play(t1);
        let _ = rep.tick(t1 + Duration::from_millis(600));
        assert_eq!(rep.state(), ReplayPlayState::Ended);

        // Path traversal rejected
        assert!(rep.load("../etc").is_err());

        let _ = fs::remove_dir_all(&root);
    }
}
