//! Wire format between the native engine and the React UI.
//!
//! Identical to the JSON the Python bridge speaks (see `BridgeMessage` / `BridgeCommand`
//! in `src/types/telemetry.ts`), so the frontend has one code path for both sources.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Scanning,
    Connecting,
    Connected,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub address: String,
    pub name: Option<String>,
    pub firmware_revision: Option<String>,
    pub hardware_revision: Option<String>,
    pub serial_number: Option<String>,
    pub manufacturer: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Discovered {
    pub address: String,
    pub name: String,
    pub rssi: Option<i16>,
}

#[derive(Serialize, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<BTreeMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecg_rate_hz: Option<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecg_gaps: Option<usize>,
}

impl RecordingStatus {
    pub fn inactive() -> Self {
        Self {
            active: false,
            id: None,
            label: None,
            started_at: None,
            elapsed_s: None,
            duration_s: None,
            counts: None,
            ecg_rate_hz: None,
            ecg_gaps: None,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RecordingSummary {
    pub id: String,
    pub label: String,
    pub notes: String,
    pub started_at: Option<String>,
    pub duration_s: Option<f64>,
    pub status: String,
    pub stop_reason: Option<String>,
    pub counts: BTreeMap<String, usize>,
    pub ecg_gaps: Option<usize>,
    pub path: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReplayPlayState {
    Idle,
    Paused,
    Playing,
    Ended,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ReplayMarker {
    #[serde(rename = "tS")]
    pub t_s: f64,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ReplayStatus {
    pub state: ReplayPlayState,
    pub speed: f64,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub epoch: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<BTreeMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<ReplayMarker>>,
}

impl ReplayStatus {
    pub fn idle(speed: f64, looping: bool, epoch: u64) -> Self {
        Self {
            state: ReplayPlayState::Idle,
            speed,
            looping,
            epoch,
            id: None,
            label: None,
            notes: None,
            started_at: None,
            duration_s: None,
            position_s: None,
            counts: None,
            markers: None,
        }
    }
}

/// Engine -> UI.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outbound {
    Status {
        state: State,
        device: Option<DeviceInfo>,
        extended: bool,
        collecting: Vec<String>,
    },
    Devices {
        devices: Vec<Discovered>,
    },
    /// `t` Unix ms (device clock), `v` millivolts.
    Ecg {
        fs: u32,
        t: Vec<u64>,
        v: Vec<f64>,
    },
    HeartRate {
        value: i32,
    },
    Rr {
        value: i32,
        #[serde(skip_serializing_if = "Option::is_none")]
        t: Option<u64>,
    },
    SkinTemperature {
        value: f32,
    },
    RespirationRate {
        value: u32,
    },
    Battery {
        value: u8,
    },
    Steps {
        value: u64,
    },
    SignalQuality {
        value: u8,
    },
    WearState {
        value: &'static str,
    },
    Log {
        level: Level,
        message: String,
    },
    Recording(RecordingStatus),
    Recordings {
        directory: String,
        items: Vec<RecordingSummary>,
    },
    ReplayState(ReplayStatus),
    ReplayFrame {
        frame: Box<Outbound>,
    },
    Marker {
        text: String,
    },
}

/// UI -> engine.
#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Scan,
    Connect {
        address: String,
        #[serde(default)]
        extended: bool,
    },
    Disconnect,
    RecordStart {
        label: String,
        #[serde(default)]
        notes: String,
        #[serde(default, rename = "durationS")]
        duration_s: Option<f64>,
    },
    RecordStop,
    RecordMarker {
        text: String,
    },
    ListRecordings,
    ReplayLoad {
        id: String,
    },
    ReplayPlay,
    ReplayPause,
    ReplayStop,
    ReplayUnload,
    ReplaySeek {
        #[serde(rename = "positionS")]
        position_s: f64,
    },
    ReplaySpeed {
        speed: f64,
    },
    ReplayLoop {
        #[serde(rename = "loop")]
        looping: bool,
    },
}

pub fn wear_state_name(code: i32) -> &'static str {
    match code {
        0 => "proper",
        1 => "upside_down",
        2 => "loose",
        3 => "detached",
        5 => "unsettled",
        _ => "unknown",
    }
}

pub fn body_position_name(code: i32) -> &'static str {
    match code {
        1 => "PRONE",
        2 => "SUPINE",
        3 => "LEFT_SIDE",
        4 => "RIGHT_SIDE",
        _ => "UNKNOWN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_like_the_python_bridge() {
        let ecg = serde_json::to_value(Outbound::Ecg { fs: 250, t: vec![1], v: vec![0.5] }).unwrap();
        assert_eq!(ecg["type"], "ecg");
        assert_eq!(ecg["fs"], 250);

        let hr = serde_json::to_value(Outbound::HeartRate { value: 61 }).unwrap();
        assert_eq!(hr["type"], "heart_rate");

        let status = serde_json::to_value(Outbound::Status {
            state: State::Connected,
            device: Some(DeviceInfo {
                address: "A".into(),
                name: Some("Aidlab".into()),
                firmware_revision: Some("3.8.120".into()),
                hardware_revision: None,
                serial_number: None,
                manufacturer: None,
            }),
            extended: true,
            collecting: vec!["ECG".into()],
        })
        .unwrap();
        assert_eq!(status["type"], "status");
        assert_eq!(status["state"], "connected");
        assert_eq!(status["extended"], true);
        assert_eq!(status["device"]["firmwareRevision"], "3.8.120");

        let wear = serde_json::to_value(Outbound::WearState { value: wear_state_name(1) }).unwrap();
        assert_eq!(wear["type"], "wear_state");
        assert_eq!(wear["value"], "upside_down");

        let rec = serde_json::to_value(Outbound::Recording(RecordingStatus::inactive())).unwrap();
        assert_eq!(rec["type"], "recording");
        assert_eq!(rec["active"], false);

        let rep = serde_json::to_value(Outbound::ReplayState(ReplayStatus::idle(1.0, false, 3))).unwrap();
        assert_eq!(rep["type"], "replay_state");
        assert_eq!(rep["state"], "idle");
        assert_eq!(rep["loop"], false);
        assert_eq!(rep["epoch"], 3);

        let frame = serde_json::to_value(Outbound::ReplayFrame {
            frame: Box::new(Outbound::Marker { text: "stress".into() }),
        })
        .unwrap();
        assert_eq!(frame["type"], "replay_frame");
        assert_eq!(frame["frame"]["type"], "marker");
        assert_eq!(frame["frame"]["text"], "stress");
    }

    #[test]
    fn parses_ui_commands() {
        let c: Command = serde_json::from_str(r#"{"type":"connect","address":"X","extended":true}"#).unwrap();
        assert!(matches!(c, Command::Connect { ref address, extended: true } if address == "X"));
        let c2: Command = serde_json::from_str(r#"{"type":"connect","address":"X"}"#).unwrap();
        assert!(matches!(c2, Command::Connect { ref address, extended: false } if address == "X"));
        assert!(matches!(serde_json::from_str::<Command>(r#"{"type":"scan"}"#).unwrap(), Command::Scan));
        assert!(matches!(serde_json::from_str::<Command>(r#"{"type":"disconnect"}"#).unwrap(), Command::Disconnect));

        let rs: Command =
            serde_json::from_str(r#"{"type":"record_start","label":"sitting","notes":"test","durationS":120}"#)
                .unwrap();
        assert!(matches!(rs, Command::RecordStart { duration_s: Some(120.0), .. }));

        let seek: Command = serde_json::from_str(r#"{"type":"replay_seek","positionS":12.5}"#).unwrap();
        assert!(matches!(seek, Command::ReplaySeek { position_s } if (position_s - 12.5).abs() < 1e-9));

        let lp: Command = serde_json::from_str(r#"{"type":"replay_loop","loop":true}"#).unwrap();
        assert!(matches!(lp, Command::ReplayLoop { looping: true }));
    }
}
