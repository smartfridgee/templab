//! Raw-signal recorder for the native Tauri engine.
//!
//! Writes the exact same folder layout, CSV schema, and `meta.json` format as
//! `bridge/recorder.py` so sessions are interchangeable between the native app,
//! the replay page, and offline Python / Pandas analysis scripts.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Local, SecondsFormat};
use serde_json::{json, Value};

use crate::messages::{DeviceInfo, RecordingStatus, RecordingSummary};

const SCHEMA_VERSION: u32 = 1;
/// An ECG gap is a jump between consecutive samples much larger than the 4 ms period.
const ECG_GAP_THRESHOLD_MS: i64 = 50;
const FLUSH_META_EVERY: Duration = Duration::from_secs(5);

fn stream_columns(name: &str) -> &'static [&'static str] {
    match name {
        "ecg" => &["ecg_mV"],
        "heart_rate" => &["bpm"],
        "rr" => &["rr_ms"],
        "respiration_rate" => &["breaths_per_min"],
        "skin_temperature" => &["temp_C"],
        "steps" => &["steps"],
        "signal_quality" => &["quality"],
        "respiration" => &["value"],
        "accelerometer" => &["ax", "ay", "az"],
        "gyroscope" => &["gx", "gy", "gz"],
        "magnetometer" => &["mx", "my", "mz"],
        "quaternion" => &["qw", "qx", "qy", "qz"],
        "orientation" => &["roll", "pitch", "yaw"],
        "body_position" => &["position"],
        _ => &["value"],
    }
}

pub fn slugify(text: &str) -> String {
    let mut slug = String::new();
    let mut prev_underscore = true;
    for ch in text.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_underscore = false;
        } else if !prev_underscore {
            slug.push('_');
            prev_underscore = true;
        }
    }
    while slug.ends_with('_') {
        slug.pop();
    }
    slug.truncate(40);
    while slug.ends_with('_') {
        slug.pop();
    }
    if slug.is_empty() {
        "recording".to_string()
    } else {
        slug
    }
}

fn unix_ms_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

struct StreamWriter {
    file_name: String,
    writer: BufWriter<File>,
    samples: usize,
    first_ts: Option<u64>,
    last_ts: Option<u64>,
}

impl StreamWriter {
    fn create(name: &str, dir: &Path) -> std::io::Result<Self> {
        let file_name = format!("{name}.csv");
        let file = File::create(dir.join(&file_name))?;
        let mut writer = BufWriter::with_capacity(1 << 16, file);
        writer.write_all(b"device_ts_ms,host_ts_ms")?;
        for col in stream_columns(name) {
            writer.write_all(b",")?;
            writer.write_all(col.as_bytes())?;
        }
        writer.write_all(b"\n")?;
        Ok(Self { file_name, writer, samples: 0, first_ts: None, last_ts: None })
    }
}

struct ActiveSession {
    id: String,
    dir: PathBuf,
    label: String,
    notes: String,
    started_at: String,
    started_at_unix_ms: i64,
    started_mono: Instant,
    duration_s: Option<f64>,
    device: Option<DeviceInfo>,
    collecting: Vec<String>,
    streams: BTreeMap<String, StreamWriter>,
    events: BufWriter<File>,
    last_meta_write: Instant,
    ecg_gaps: usize,
    ecg_max_gap_ms: u64,
    ecg_missing_ms: u64,
}

impl ActiveSession {
    fn elapsed_s(&self) -> f64 {
        self.started_mono.elapsed().as_secs_f64()
    }

    fn write_event(&mut self, kind: &str, text: &str) {
        let host_ts = unix_ms_now();
        let _ = writeln!(self.events, "{host_ts},{},{}", csv_escape(kind), csv_escape(text));
    }

    fn build_meta(&self, status: &str, ended_at: Option<&str>, duration_s: f64, stop_reason: Option<&str>) -> Value {
        let mut streams_obj = serde_json::Map::new();
        for (name, s) in &self.streams {
            let mut cols = vec!["device_ts_ms", "host_ts_ms"];
            cols.extend_from_slice(stream_columns(name));
            streams_obj.insert(
                name.clone(),
                json!({
                    "file": s.file_name,
                    "columns": cols,
                    "samples": s.samples,
                    "firstDeviceTsMs": s.first_ts,
                    "lastDeviceTsMs": s.last_ts,
                }),
            );
        }

        let mut ecg_obj = serde_json::Map::new();
        ecg_obj.insert("nominalSampleRateHz".into(), json!(250));
        ecg_obj.insert("unit".into(), json!("mV"));
        if let Some(ecg) = self.streams.get("ecg") {
            if let (Some(first), Some(last)) = (ecg.first_ts, ecg.last_ts) {
                if last > first && ecg.samples > 1 {
                    let span_s = (last - first) as f64 / 1000.0;
                    let rate = (((ecg.samples - 1) as f64 / span_s) * 100.0).round() / 100.0;
                    ecg_obj.insert("measuredSampleRateHz".into(), json!(rate));
                }
            }
        }
        ecg_obj.insert("gaps".into(), json!(self.ecg_gaps));
        ecg_obj.insert("maxGapMs".into(), json!(self.ecg_max_gap_ms));
        ecg_obj.insert("missingMs".into(), json!(self.ecg_missing_ms));

        json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": self.id,
            "label": self.label,
            "notes": self.notes,
            "status": status,
            "startedAt": self.started_at,
            "startedAtUnixMs": self.started_at_unix_ms,
            "endedAt": ended_at,
            "durationS": (duration_s * 1000.0).round() / 1000.0,
            "requestedDurationS": self.duration_s,
            "stopReason": stop_reason,
            "device": self.device,
            "collecting": self.collecting,
            "ecg": Value::Object(ecg_obj),
            "streams": Value::Object(streams_obj),
        })
    }

    fn write_meta_atomic(&mut self, meta: &Value) {
        let tmp = self.dir.join("meta.json.tmp");
        let dest = self.dir.join("meta.json");
        if let Ok(mut text) = serde_json::to_string_pretty(meta) {
            text.push('\n');
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(&tmp, &dest);
            }
        }
        self.last_meta_write = Instant::now();
    }
}

pub struct StoppedRecording {
    pub id: String,
    pub status: String,
    pub duration_s: f64,
    pub counts: BTreeMap<String, usize>,
}

pub struct Recorder {
    root: PathBuf,
    active: Option<ActiveSession>,
}

impl Recorder {
    pub fn new(root: PathBuf) -> Self {
        Self { root, active: None }
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn expired(&self) -> bool {
        self.active.as_ref().is_some_and(|s| s.duration_s.is_some_and(|d| s.elapsed_s() >= d))
    }

    pub fn status(&self) -> RecordingStatus {
        let Some(s) = &self.active else {
            return RecordingStatus::inactive();
        };
        let elapsed = s.elapsed_s();
        let counts: BTreeMap<String, usize> = s.streams.iter().map(|(k, v)| (k.clone(), v.samples)).collect();
        let ecg_rate = s.streams.get("ecg").and_then(|ecg| {
            (elapsed > 2.0).then(|| ((ecg.samples as f64 / elapsed) * 10.0).round() / 10.0)
        });
        RecordingStatus {
            active: true,
            id: Some(s.id.clone()),
            label: Some(s.label.clone()),
            started_at: Some(s.started_at.clone()),
            elapsed_s: Some((elapsed * 10.0).round() / 10.0),
            duration_s: Some(s.duration_s),
            counts: Some(counts),
            ecg_rate_hz: Some(ecg_rate),
            ecg_gaps: Some(s.ecg_gaps),
        }
    }

    pub fn start(
        &mut self,
        label: &str,
        notes: &str,
        duration_s: Option<f64>,
        device: Option<DeviceInfo>,
        collecting: Vec<String>,
    ) -> Result<String, String> {
        if self.active.is_some() {
            return Err("A recording is already in progress".into());
        }
        let label = {
            let trimmed = label.trim();
            if trimmed.is_empty() { "recording" } else { trimmed }.to_string()
        };
        let now = Local::now();
        let base = format!("{}_{}", now.format("%Y%m%d_%H%M%S"), slugify(&label));
        let mut session_id = base.clone();
        let mut n = 1usize;
        while self.root.join(&session_id).exists() {
            n += 1;
            session_id = format!("{base}_{n}");
        }
        let dir = self.root.join(&session_id);
        fs::create_dir_all(&dir).map_err(|e| format!("create dir: {e}"))?;

        let events_file = File::create(dir.join("events.csv")).map_err(|e| format!("create events.csv: {e}"))?;
        let mut events = BufWriter::with_capacity(1 << 12, events_file);
        writeln!(events, "host_ts_ms,kind,text").map_err(|e| format!("write events header: {e}"))?;

        let started_at = now.to_rfc3339_opts(SecondsFormat::Millis, false);
        let started_at_unix_ms = now.timestamp_millis();
        let duration_s = duration_s.filter(|d| d.is_finite() && *d > 0.0);

        let mut session = ActiveSession {
            id: session_id.clone(),
            dir,
            label: label.clone(),
            notes: notes.trim().to_string(),
            started_at,
            started_at_unix_ms,
            started_mono: Instant::now(),
            duration_s,
            device,
            collecting,
            streams: BTreeMap::new(),
            events,
            last_meta_write: Instant::now(),
            ecg_gaps: 0,
            ecg_max_gap_ms: 0,
            ecg_missing_ms: 0,
        };
        session.write_event("start", &label);
        let meta = session.build_meta("recording", None, 0.0, None);
        session.write_meta_atomic(&meta);
        self.active = Some(session);
        Ok(session_id)
    }

    pub fn write_f64(&mut self, stream: &str, device_ts: u64, values: &[f64]) {
        let formatted: Vec<String> = values.iter().map(|v| format!("{v:.6}")).collect();
        self.write_raw(stream, device_ts, &formatted.join(","));
    }

    pub fn write_i64(&mut self, stream: &str, device_ts: u64, value: i64) {
        self.write_raw(stream, device_ts, &value.to_string());
    }

    pub fn write_u64(&mut self, stream: &str, device_ts: u64, value: u64) {
        self.write_raw(stream, device_ts, &value.to_string());
    }

    pub fn write_str(&mut self, stream: &str, device_ts: u64, value: &str) {
        self.write_raw(stream, device_ts, value);
    }

    fn write_raw(&mut self, stream: &str, device_ts: u64, payload: &str) {
        let Some(s) = self.active.as_mut() else {
            return;
        };
        if !s.streams.contains_key(stream) {
            match StreamWriter::create(stream, &s.dir) {
                Ok(w) => {
                    s.streams.insert(stream.to_string(), w);
                }
                Err(_) => return,
            }
        }
        let writer = s.streams.get_mut(stream).unwrap();
        let host_ts = unix_ms_now();
        let _ = writeln!(writer.writer, "{device_ts},{host_ts},{payload}");
        writer.samples += 1;
        if writer.first_ts.is_none() {
            writer.first_ts = Some(device_ts);
        }
        if stream == "ecg" {
            if let Some(prev) = writer.last_ts {
                let delta = device_ts as i64 - prev as i64;
                if delta > ECG_GAP_THRESHOLD_MS {
                    let d = delta as u64;
                    s.ecg_gaps += 1;
                    s.ecg_max_gap_ms = s.ecg_max_gap_ms.max(d);
                    s.ecg_missing_ms += d;
                }
            }
        }
        writer.last_ts = Some(device_ts);
    }

    pub fn event(&mut self, kind: &str, text: &str) {
        if let Some(s) = self.active.as_mut() {
            s.write_event(kind, text);
        }
    }

    pub fn flush(&mut self) {
        let Some(s) = self.active.as_mut() else {
            return;
        };
        for w in s.streams.values_mut() {
            let _ = w.writer.flush();
        }
        let _ = s.events.flush();
        if s.last_meta_write.elapsed() >= FLUSH_META_EVERY {
            let meta = s.build_meta("recording", None, s.elapsed_s(), None);
            s.write_meta_atomic(&meta);
        }
    }

    pub fn stop(&mut self, reason: &str) -> Option<StoppedRecording> {
        let mut s = self.active.take()?;
        s.write_event("stop", reason);
        let duration = s.elapsed_s();
        for w in s.streams.values_mut() {
            let _ = w.writer.flush();
        }
        let _ = s.events.flush();

        let status = if matches!(reason, "user" | "duration") { "complete" } else { "interrupted" };
        let ended_at = Local::now().to_rfc3339_opts(SecondsFormat::Millis, false);
        let meta = s.build_meta(status, Some(&ended_at), duration, Some(reason));
        s.write_meta_atomic(&meta);

        let counts = s.streams.iter().map(|(k, v)| (k.clone(), v.samples)).collect();
        Some(StoppedRecording { id: s.id, status: status.to_string(), duration_s: duration, counts })
    }

    #[cfg(test)]
    pub fn list_recordings(&self) -> Vec<RecordingSummary> {
        list_recordings_in(&self.root, self.active.as_ref().map(|s| s.id.as_str()))
    }
}

pub fn list_recordings_in(root: &Path, active_session_id: Option<&str>) -> Vec<RecordingSummary> {
    let Ok(entries) = fs::read_dir(root) else {
        return vec![];
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));

    let mut items = Vec::new();
    for dir in dirs {
        let meta_file = dir.join("meta.json");
        let Ok(text) = fs::read_to_string(&meta_file) else { continue };
        let Ok(meta) = serde_json::from_str::<Value>(&text) else { continue };

        let fallback_id = dir.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let id = meta.get("id").and_then(Value::as_str).map(String::from).unwrap_or(fallback_id);
        let raw_status = meta.get("status").and_then(Value::as_str).unwrap_or("unknown");
        let status = if raw_status == "recording" && active_session_id != Some(id.as_str()) {
            "interrupted".to_string()
        } else {
            raw_status.to_string()
        };

        let mut counts = BTreeMap::new();
        if let Some(streams) = meta.get("streams").and_then(Value::as_object) {
            for (k, v) in streams {
                let n = v.get("samples").and_then(Value::as_u64).unwrap_or(0) as usize;
                counts.insert(k.clone(), n);
            }
        }
        let resolved = fs::canonicalize(&dir).unwrap_or(dir);
        items.push(RecordingSummary {
            id,
            label: meta.get("label").and_then(Value::as_str).unwrap_or("").to_string(),
            notes: meta.get("notes").and_then(Value::as_str).unwrap_or("").to_string(),
            started_at: meta.get("startedAt").and_then(Value::as_str).map(String::from),
            duration_s: meta.get("durationS").and_then(Value::as_f64),
            status,
            stop_reason: meta.get("stopReason").and_then(Value::as_str).map(String::from),
            counts,
            ecg_gaps: meta.get("ecg").and_then(|e| e.get("gaps")).and_then(Value::as_u64).map(|g| g as usize),
            path: resolved.to_string_lossy().into_owned(),
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aidlab_rec_test_{name}_{}", unix_ms_now()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slugify_matches_python() {
        assert_eq!(slugify("Sitting (stress)!"), "sitting_stress");
        assert_eq!(slugify("   "), "recording");
    }

    #[test]
    fn records_csv_meta_gaps_and_markers() {
        let root = temp_dir("basic");
        let mut rec = Recorder::new(root.clone());
        let id = rec.start("sitting", "quiet room", Some(60.0), None, vec!["ECG".into()]).unwrap();

        for i in 0..10u64 {
            rec.write_f64("ecg", 1_000_000 + i * 4, &[0.123456]);
        }
        // 200 ms gap
        rec.write_f64("ecg", 1_000_240, &[0.5]);
        rec.write_i64("heart_rate", 1_000_000, 72);
        rec.write_f64("accelerometer", 1_000_000, &[0.1, -0.2, 9.81]);
        rec.event("marker", "deep breath, slow");
        rec.event("wear_state", "proper");

        assert!(rec.is_active());
        let st = rec.status();
        assert!(st.active);
        assert_eq!(st.ecg_gaps, Some(1));

        let stopped = rec.stop("user").unwrap();
        assert_eq!(stopped.id, id);
        assert_eq!(stopped.status, "complete");
        assert_eq!(stopped.counts.get("ecg"), Some(&11));

        let listed = rec.list_recordings();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        assert_eq!(listed[0].status, "complete");
        assert_eq!(listed[0].ecg_gaps, Some(1));
        assert_eq!(listed[0].counts.get("accelerometer"), Some(&1));

        let ecg_csv = fs::read_to_string(root.join(&id).join("ecg.csv")).unwrap();
        assert!(ecg_csv.starts_with("device_ts_ms,host_ts_ms,ecg_mV\n"));
        assert!(ecg_csv.contains("0.123456"));

        let events_csv = fs::read_to_string(root.join(&id).join("events.csv")).unwrap();
        assert!(events_csv.contains("\"deep breath, slow\""));

        let _ = fs::remove_dir_all(&root);
    }
}
