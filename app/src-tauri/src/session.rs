//! Native session engine: BLE (btleplug) + official Aidlab SDK core + Recorder + Replayer.
//!
//! Two decoupled actors share one [`Emitter`]:
//!   1. BLE + Recorder actor — owns the Bluetooth link, the Aidlab SDK instance, and raw
//!      session recording (`scan`, `connect`, `disconnect`, `record_*`).
//!   2. Replay actor — owns offline playback and recording listing (`replay_*`,
//!      `list_recordings`), so replay works even while BLE is idle or scanning.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use btleplug::api::{
    Central, CentralEvent, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use uuid::Uuid;

use crate::aidlab::core::{data_type, event_type, Core, CoreEvent, Firmware};
use crate::messages::{
    body_position_name, wear_state_name, Command, DeviceInfo, Discovered, Level, Outbound, RecordingStatus,
    ReplayPlayState, ReplayStatus, State,
};
use crate::recorder::{list_recordings_in, Recorder};
use crate::replay::Replayer;

// ----------------------------------------------------------------- constants

const fn short_uuid(id: u16) -> Uuid {
    Uuid::from_u128(((id as u128) << 96) | 0x0000_1000_8000_0080_5F9B_34FB_u128)
}

/// Aidlab user service (advertised by the devices).
const USER_SERVICE: Uuid = Uuid::from_u128(0x44366e80_cf3a_11e1_9ab4_0002a5d5c51b);
/// Command characteristic: all modern firmware (>= 3.6) streams data and takes commands here.
const COMMAND_CHAR: Uuid = Uuid::from_u128(0x51366e80_cf3a_11e1_9ab4_0002a5d5c51b);
/// Battery characteristic of firmware older than 3.6.
const LEGACY_BATTERY_CHAR: Uuid = Uuid::from_u128(0x47366e80_cf3a_11e1_9ab4_0002a5d5c51b);
const BATTERY_CHAR: Uuid = short_uuid(0x2A19);
const CURRENT_TIME_CHAR: Uuid = short_uuid(0x2A2B);
const FIRMWARE_CHAR: Uuid = short_uuid(0x2A26);
const HARDWARE_CHAR: Uuid = short_uuid(0x2A27);
const MANUFACTURER_CHAR: Uuid = short_uuid(0x2A29);
const SERIAL_CHAR: Uuid = short_uuid(0x2A25);

const SCAN_DURATION: Duration = Duration::from_secs(6);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
/// ECG samples (and replay frames) are pushed to the UI this often (25 messages per second).
const FLUSH_INTERVAL: Duration = Duration::from_millis(40);
const ECG_SAMPLE_RATE_HZ: u32 = 250;
/// Legal minimum chunk size (v1-v3 fix it at 20, v4 scales up to min(MTU-3, 512)).
const WRITE_CHUNK: usize = 20;
const NAME_PREFIXES: [&str; 2] = ["aidlab", "aidmed"];

// ------------------------------------------------------------------- emitter

pub type Sink = Arc<dyn Fn(Outbound) + Send + Sync>;

struct Shared {
    recordings_dir: PathBuf,
    sink: Mutex<Option<Sink>>,
    last_status: Mutex<Option<Outbound>>,
    last_devices: Mutex<Option<Outbound>>,
    last_recording: Mutex<Option<Outbound>>,
    last_replay: Mutex<Option<Outbound>>,
}

/// Fan-out to the UI. Remembers the latest state messages so switching routes (Monitor /
/// Recorder / Replay) or reloading the page immediately restores full UI state.
#[derive(Clone)]
pub struct Emitter(Arc<Shared>);

impl Emitter {
    fn new(recordings_dir: PathBuf) -> Self {
        Self(Arc::new(Shared {
            recordings_dir,
            sink: Mutex::new(None),
            last_status: Mutex::new(None),
            last_devices: Mutex::new(None),
            last_recording: Mutex::new(None),
            last_replay: Mutex::new(None),
        }))
    }

    pub fn emit(&self, message: Outbound) {
        match &message {
            Outbound::Status { .. } => {
                *self.0.last_status.lock().unwrap_or_else(PoisonError::into_inner) = Some(message.clone())
            }
            Outbound::Devices { .. } => {
                *self.0.last_devices.lock().unwrap_or_else(PoisonError::into_inner) = Some(message.clone())
            }
            Outbound::Recording(_) => {
                *self.0.last_recording.lock().unwrap_or_else(PoisonError::into_inner) = Some(message.clone())
            }
            Outbound::ReplayState(_) => {
                *self.0.last_replay.lock().unwrap_or_else(PoisonError::into_inner) = Some(message.clone())
            }
            _ => {}
        }
        let sink = self.0.sink.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(sink) = sink {
            sink(message);
        }
    }

    pub fn attach(&self, sink: Sink) {
        *self.0.sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(sink.clone());

        let status = self
            .0
            .last_status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or(Outbound::Status { state: State::Idle, device: None, extended: false, collecting: vec![] });
        sink(status);

        if let Some(devices) = self.0.last_devices.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            sink(devices);
        }

        let recording = self
            .0
            .last_recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| Outbound::Recording(RecordingStatus::inactive()));
        let active_id = match &recording {
            Outbound::Recording(r) if r.active => r.id.clone(),
            _ => None,
        };
        sink(recording);

        sink(recordings_outbound(&self.0.recordings_dir, active_id.as_deref()));

        let replay = self
            .0
            .last_replay
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| Outbound::ReplayState(ReplayStatus::idle(1.0, false, 0)));
        sink(replay);
    }

    fn status(&self, state: State, device: Option<DeviceInfo>, extended: bool, collecting: Vec<String>) {
        self.emit(Outbound::Status { state, device, extended, collecting });
    }

    fn recordings(&self, active_id: Option<&str>) {
        self.emit(recordings_outbound(&self.0.recordings_dir, active_id));
    }

    fn log(&self, level: Level, message: impl Into<String>) {
        let message = message.into();
        eprintln!("[aidlab:{level:?}] {message}");
        self.emit(Outbound::Log { level, message });
    }
}

fn recordings_outbound(dir: &Path, active_id: Option<&str>) -> Outbound {
    let resolved = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    Outbound::Recordings {
        directory: resolved.to_string_lossy().into_owned(),
        items: list_recordings_in(dir, active_id),
    }
}

// -------------------------------------------------------------------- handle

enum BleCmd {
    Scan,
    Connect { address: String, extended: bool },
    Disconnect,
    RecordStart { label: String, notes: String, duration_s: Option<f64> },
    RecordStop,
    RecordMarker { text: String },
    Shutdown,
}

enum ReplayCmd {
    ListRecordings,
    Load { id: String },
    Play,
    Pause,
    Stop,
    Unload,
    Seek { position_s: f64 },
    Speed { speed: f64 },
    Loop { looping: bool },
}

/// Cheap handle kept in Tauri state; actors run in the background.
pub struct SessionHandle {
    ble_tx: UnboundedSender<BleCmd>,
    replay_tx: UnboundedSender<ReplayCmd>,
    emitter: Emitter,
    recorder: Arc<Mutex<Recorder>>,
}

impl SessionHandle {
    pub fn spawn(recordings_dir: PathBuf) -> Self {
        let emitter = Emitter::new(recordings_dir.clone());
        let recorder = Arc::new(Mutex::new(Recorder::new(recordings_dir.clone())));
        let (ble_tx, ble_rx) = unbounded_channel();
        let (replay_tx, replay_rx) = unbounded_channel();

        tauri::async_runtime::spawn(run_ble(ble_rx, emitter.clone(), recorder.clone()));
        tauri::async_runtime::spawn(run_replay(replay_rx, emitter.clone(), recordings_dir, recorder.clone()));

        Self { ble_tx, replay_tx, emitter, recorder }
    }

    pub fn attach(&self, sink: Sink) {
        self.emitter.attach(sink);
    }

    pub fn send(&self, command: Command) {
        match command {
            Command::Scan => {
                let _ = self.ble_tx.send(BleCmd::Scan);
            }
            Command::Connect { address, extended } => {
                let _ = self.ble_tx.send(BleCmd::Connect { address, extended });
            }
            Command::Disconnect => {
                let _ = self.ble_tx.send(BleCmd::Disconnect);
            }
            Command::RecordStart { label, notes, duration_s } => {
                let _ = self.ble_tx.send(BleCmd::RecordStart { label, notes, duration_s });
            }
            Command::RecordStop => {
                let _ = self.ble_tx.send(BleCmd::RecordStop);
            }
            Command::RecordMarker { text } => {
                let _ = self.ble_tx.send(BleCmd::RecordMarker { text });
            }
            Command::ListRecordings => {
                let _ = self.replay_tx.send(ReplayCmd::ListRecordings);
            }
            Command::ReplayLoad { id } => {
                let _ = self.replay_tx.send(ReplayCmd::Load { id });
            }
            Command::ReplayPlay => {
                let _ = self.replay_tx.send(ReplayCmd::Play);
            }
            Command::ReplayPause => {
                let _ = self.replay_tx.send(ReplayCmd::Pause);
            }
            Command::ReplayStop => {
                let _ = self.replay_tx.send(ReplayCmd::Stop);
            }
            Command::ReplayUnload => {
                let _ = self.replay_tx.send(ReplayCmd::Unload);
            }
            Command::ReplaySeek { position_s } => {
                let _ = self.replay_tx.send(ReplayCmd::Seek { position_s });
            }
            Command::ReplaySpeed { speed } => {
                let _ = self.replay_tx.send(ReplayCmd::Speed { speed });
            }
            Command::ReplayLoop { looping } => {
                let _ = self.replay_tx.send(ReplayCmd::Loop { looping });
            }
        }
    }

    /// Finalizes any active recording cleanly on app exit.
    pub fn shutdown(&self) {
        let _ = self.ble_tx.send(BleCmd::Shutdown);
        let mut rec = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = rec.stop("app_shutdown");
    }
}

// -------------------------------------------------------------- replay actor

async fn run_replay(
    mut rx: UnboundedReceiver<ReplayCmd>,
    emit: Emitter,
    recordings_dir: PathBuf,
    recorder: Arc<Mutex<Recorder>>,
) {
    let mut replayer = Replayer::new(recordings_dir);
    let mut ticker = tokio::time::interval(FLUSH_INTERVAL);
    let mut last_status = Instant::now();

    loop {
        tokio::select! {
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { return };
                match cmd {
                    ReplayCmd::ListRecordings => {
                        let active_id = {
                            let rec = recorder.lock().unwrap_or_else(PoisonError::into_inner);
                            rec.status().id
                        };
                        emit.recordings(active_id.as_deref());
                    }
                    ReplayCmd::Load { id } => {
                        match replayer.load(&id) {
                            Ok(()) => emit.log(
                                Level::Success,
                                format!("Replay loaded: {} ({:.0} s)", replayer.session_id().unwrap_or(&id), replayer.duration_s()),
                            ),
                            Err(err) => emit.log(Level::Error, format!("Replay: {err}")),
                        }
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Play => {
                        replayer.play(Instant::now());
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Pause => {
                        replayer.pause();
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Stop => {
                        replayer.stop();
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Unload => {
                        replayer.unload();
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Seek { position_s } => {
                        replayer.seek(position_s);
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Speed { speed } => {
                        replayer.set_speed(speed);
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                    ReplayCmd::Loop { looping } => {
                        replayer.set_loop(looping);
                        emit.emit(Outbound::ReplayState(replayer.status()));
                    }
                }
            }
            _ = ticker.tick() => {
                if replayer.state() != ReplayPlayState::Playing {
                    continue;
                }
                let was_epoch = replayer.epoch();
                let now = Instant::now();
                let frames = replayer.tick(now);
                for frame in frames {
                    emit.emit(Outbound::ReplayFrame { frame: Box::new(frame) });
                }
                if replayer.state() != ReplayPlayState::Playing
                    || replayer.epoch() != was_epoch
                    || now.saturating_duration_since(last_status) >= Duration::from_millis(250)
                {
                    last_status = now;
                    emit.emit(Outbound::ReplayState(replayer.status()));
                    if replayer.state() == ReplayPlayState::Ended {
                        emit.log(Level::Info, "Replay finished.");
                    }
                }
            }
        }
    }
}

// ----------------------------------------------------------------- BLE actor

struct Engine {
    emit: Emitter,
    recorder: Arc<Mutex<Recorder>>,
    adapter: Option<Adapter>,
    found: HashMap<String, Peripheral>,
}

async fn run_ble(mut rx: UnboundedReceiver<BleCmd>, emit: Emitter, recorder: Arc<Mutex<Recorder>>) {
    let mut engine = Engine { emit, recorder, adapter: None, found: HashMap::new() };
    while let Some(command) = rx.recv().await {
        match command {
            BleCmd::Scan => {
                if let Err(error) = engine.scan().await {
                    engine.emit.log(Level::Error, format!("Scan failed: {error}"));
                }
                engine.emit.status(State::Idle, None, false, vec![]);
            }
            BleCmd::Connect { address, extended } => {
                let Some(peripheral) = engine.found.get(&address).cloned() else {
                    engine.emit.log(Level::Error, format!("Unknown device {address:?}. Scan first."));
                    continue;
                };
                engine.emit.status(State::Connecting, None, extended, vec![]);
                engine.emit.log(Level::Info, format!("Connecting to {address}..."));
                match engine.session(&peripheral, &address, extended, &mut rx).await {
                    Ok(()) => engine.emit.log(Level::Info, "Session closed."),
                    Err(error) => engine.emit.log(Level::Error, format!("Session failed: {error}")),
                }
                engine.stop_recording("disconnected");
                let _ = peripheral.disconnect().await;
                engine.emit.status(State::Idle, None, false, vec![]);
            }
            BleCmd::RecordStart { .. } => {
                engine.emit.log(Level::Error, "Connect to a device before recording.");
            }
            BleCmd::RecordStop => {
                engine.stop_recording("user");
            }
            BleCmd::RecordMarker { .. } | BleCmd::Disconnect => {}
            BleCmd::Shutdown => {
                engine.stop_recording("app_shutdown");
                return;
            }
        }
    }
}

impl Engine {
    fn start_recording(
        &self,
        label: &str,
        notes: &str,
        duration_s: Option<f64>,
        device: &DeviceInfo,
        collecting: &[String],
    ) {
        let mut rec = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
        if rec.is_active() {
            self.emit.log(Level::Warn, "A recording is already in progress.");
            return;
        }
        match rec.start(label, notes, duration_s, Some(device.clone()), collecting.to_vec()) {
            Ok(session_id) => {
                let status = rec.status();
                drop(rec);
                self.emit.log(Level::Success, format!("Recording started: {session_id}"));
                self.emit.emit(Outbound::Recording(status));
            }
            Err(err) => {
                drop(rec);
                self.emit.log(Level::Error, format!("Cannot start recording: {err}"));
            }
        }
    }

    fn stop_recording(&self, reason: &str) {
        let stopped = {
            let mut rec = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
            rec.stop(reason)
        };
        let Some(stopped) = stopped else { return };
        let level = if stopped.status == "complete" { Level::Success } else { Level::Warn };
        self.emit.log(
            level,
            format!(
                "Recording saved ({reason}): {} | {:.1} s | {:?}",
                stopped.id, stopped.duration_s, stopped.counts
            ),
        );
        self.emit.emit(Outbound::Recording(RecordingStatus::inactive()));
        self.emit.recordings(None);
    }

    async fn adapter(&mut self) -> Result<Adapter, String> {
        if let Some(adapter) = &self.adapter {
            return Ok(adapter.clone());
        }
        let manager = Manager::new().await.map_err(|e| format!("Bluetooth unavailable: {e}"))?;
        let adapter = manager
            .adapters()
            .await
            .map_err(|e| format!("Cannot list Bluetooth adapters: {e}"))?
            .into_iter()
            .next()
            .ok_or("No Bluetooth adapter found (is Bluetooth on and permitted for this app?)")?;
        self.adapter = Some(adapter.clone());
        Ok(adapter)
    }

    async fn scan(&mut self) -> Result<(), String> {
        let adapter = self.adapter().await?;
        self.emit.status(State::Scanning, None, false, vec![]);
        self.emit.log(Level::Info, format!("Scanning for Aidlab / Aidmed devices ({} s)...", SCAN_DURATION.as_secs()));

        adapter.start_scan(ScanFilter::default()).await.map_err(|e| e.to_string())?;
        tokio::time::sleep(SCAN_DURATION).await;
        let _ = adapter.stop_scan().await;

        self.found.clear();
        let mut devices = Vec::new();
        for peripheral in adapter.peripherals().await.map_err(|e| e.to_string())? {
            let Ok(Some(props)) = peripheral.properties().await else { continue };
            let name = props.local_name.or(props.advertisement_name).unwrap_or_default();
            let lower = name.to_lowercase();
            let is_aidlab =
                NAME_PREFIXES.iter().any(|p| lower.starts_with(p)) || props.services.contains(&USER_SERVICE);
            if !is_aidlab {
                continue;
            }
            let address = peripheral.id().to_string();
            devices.push(Discovered {
                address: address.clone(),
                name: if name.is_empty() { "Aidlab device".to_string() } else { name },
                rssi: props.rssi,
            });
            self.found.insert(address, peripheral);
        }

        let count = devices.len();
        self.emit.emit(Outbound::Devices { devices });
        if count == 0 {
            self.emit.log(
                Level::Warn,
                "Scan finished: no Aidlab / Aidmed device found. Is it on, awake and not connected elsewhere? \
                 Also check the Bluetooth permission of this app.",
            );
        } else {
            self.emit.log(Level::Success, format!("Scan finished: {count} compatible device(s) found."));
        }
        Ok(())
    }

    async fn session(
        &mut self,
        peripheral: &Peripheral,
        address: &str,
        extended: bool,
        rx: &mut UnboundedReceiver<BleCmd>,
    ) -> Result<(), String> {
        let emit = self.emit.clone();
        let adapter = self.adapter().await?;
        let mut adapter_events = adapter.events().await.map_err(|e| e.to_string())?;

        peripheral.connect_with_timeout(CONNECT_TIMEOUT).await.map_err(|e| format!("connect: {e}"))?;
        peripheral.discover_services().await.map_err(|e| format!("service discovery: {e}"))?;
        emit.log(Level::Success, "GATT connected, services discovered.");

        let chars = peripheral.characteristics();
        let find = |uuid: Uuid| chars.iter().find(|c| c.uuid == uuid).cloned();

        // Device Information
        let read_text = |uuid: Uuid| {
            let characteristic = find(uuid);
            async move {
                let characteristic = characteristic?;
                let bytes = peripheral.read(&characteristic).await.ok()?;
                let text = String::from_utf8_lossy(&bytes).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
                (!text.is_empty()).then_some(text)
            }
        };
        let firmware_text = read_text(FIRMWARE_CHAR).await.ok_or("Device did not report a firmware revision")?;
        let hardware = read_text(HARDWARE_CHAR).await;
        let manufacturer = read_text(MANUFACTURER_CHAR).await;
        let serial = read_text(SERIAL_CHAR).await;

        let mut core = Core::new(&firmware_text)?;
        let fw = core.firmware;
        if fw < Firmware(3, 6, 0) {
            return Err(format!(
                "Firmware {firmware_text} is older than 3.6.0 (legacy per-characteristic protocol). \
                 The native engine supports 3.6.0 and newer."
            ));
        }
        emit.log(
            Level::Info,
            format!("Firmware {firmware_text}, protocol v{}", if fw.uses_v4() { 4 } else { 3 }),
        );

        let command_char = find(COMMAND_CHAR).ok_or("Command characteristic 51366E80 not found")?;

        // Device clock (firmware >= 2.2.2), as the official SDKs do on connect.
        if let Some(time_char) = find(CURRENT_TIME_CHAR) {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
            if let Err(error) = peripheral.write(&time_char, &now.to_le_bytes(), WriteType::WithResponse).await {
                emit.log(Level::Warn, format!("Could not set device time: {error}"));
            }
        }

        // Notifications: take the stream before subscribing so nothing is missed.
        let mut notifications = peripheral.notifications().await.map_err(|e| format!("notifications: {e}"))?;
        peripheral.subscribe(&command_char).await.map_err(|e| format!("subscribe 51366E80: {e}"))?;
        let battery_uuid = if fw >= Firmware(3, 6, 0) { BATTERY_CHAR } else { LEGACY_BATTERY_CHAR };
        match find(battery_uuid) {
            Some(c) => {
                if c.properties.contains(CharPropFlags::READ) {
                    if let Ok(bytes) = peripheral.read(&c).await {
                        if !bytes.is_empty() {
                            core.process_battery(&bytes);
                        }
                    }
                }
                if let Err(error) = peripheral.subscribe(&c).await {
                    emit.log(Level::Warn, format!("Battery notifications unavailable: {error}"));
                }
            }
            None => emit.log(Level::Info, "Battery characteristic not exposed."),
        }

        let info = DeviceInfo {
            address: address.to_string(),
            name: peripheral.properties().await.ok().flatten().and_then(|p| p.local_name.or(p.advertisement_name)),
            firmware_revision: Some(firmware_text.clone()),
            hardware_revision: hardware,
            serial_number: serial,
            manufacturer,
        };

        // Start live streaming.
        let collecting = start_collect(&mut core, extended);
        emit.status(State::Connected, Some(info.clone()), extended, collecting.names.clone());
        emit.log(
            Level::Success,
            format!("Connected: {} | FW {firmware_text}", info.name.as_deref().unwrap_or("Aidlab")),
        );
        emit.log(Level::Info, format!("Collect: {} ({})", collecting.command_text, collecting.names.join(", ")));
        let mut batch = EcgBatch::default();
        pump(&mut core, peripheral, &command_char, &emit, &self.recorder, &mut batch).await?;

        let my_id = peripheral.id();
        let mut ticker = tokio::time::interval(FLUSH_INTERVAL);
        let mut last_rec_status = Instant::now();
        loop {
            tokio::select! {
                command = rx.recv() => match command {
                    Some(BleCmd::Disconnect) | None => {
                        emit.log(Level::Info, "Disconnecting...");
                        return Ok(());
                    }
                    Some(BleCmd::Shutdown) => {
                        self.stop_recording("app_shutdown");
                        return Ok(());
                    }
                    Some(BleCmd::RecordStart { label, notes, duration_s }) => {
                        self.start_recording(&label, &notes, duration_s, &info, &collecting.names);
                    }
                    Some(BleCmd::RecordStop) => {
                        self.stop_recording("user");
                    }
                    Some(BleCmd::RecordMarker { text }) => {
                        let text = text.trim();
                        if !text.is_empty() {
                            let mut rec = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
                            if rec.is_active() {
                                rec.event("marker", text);
                                drop(rec);
                                emit.log(Level::Info, format!("Marker: {text}"));
                            }
                        }
                    }
                    Some(BleCmd::Scan | BleCmd::Connect { .. }) => {
                        emit.log(Level::Warn, "Busy: disconnect first.");
                    }
                },
                notification = notifications.next() => {
                    let Some(n) = notification else {
                        return Err("notification stream closed (device disconnected)".into());
                    };
                    if n.uuid == COMMAND_CHAR {
                        core.process_chunk(&n.value);
                    } else if n.uuid == BATTERY_CHAR || n.uuid == LEGACY_BATTERY_CHAR {
                        core.process_battery(&n.value);
                    }
                    pump(&mut core, peripheral, &command_char, &emit, &self.recorder, &mut batch).await?;
                }
                event = adapter_events.next() => {
                    if let Some(CentralEvent::DeviceDisconnected(id)) = event {
                        if id == my_id {
                            return Err("device disconnected".into());
                        }
                    }
                }
                _ = ticker.tick() => {
                    batch.flush(&emit);
                    let (expired, status_due) = {
                        let mut rec = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
                        if rec.is_active() {
                            rec.flush();
                            if rec.expired() {
                                (true, None)
                            } else if last_rec_status.elapsed() >= Duration::from_secs(1) {
                                last_rec_status = Instant::now();
                                (false, Some(rec.status()))
                            } else {
                                (false, None)
                            }
                        } else {
                            (false, None)
                        }
                    };
                    if expired {
                        self.stop_recording("duration");
                    } else if let Some(st) = status_due {
                        emit.emit(Outbound::Recording(st));
                    }
                }
            }
        }
    }
}

// --------------------------------------------------------------------- collect

struct Collecting {
    names: Vec<String>,
    command_text: String,
}

/// Mirrors `Device.collect` of the official Python SDK for firmware >= 3.6.
fn start_collect(core: &mut Core, extended: bool) -> Collecting {
    let mut wanted: Vec<(u32, &str)> = vec![
        (data_type::ECG, "ECG"),
        (data_type::HEART_RATE, "HEART_RATE"),
        (data_type::RR, "RR"),
        (data_type::RESPIRATION_RATE, "RESPIRATION_RATE"),
        (data_type::SKIN_TEMPERATURE, "SKIN_TEMPERATURE"),
        (data_type::STEPS, "STEPS"),
    ];
    if extended {
        wanted.extend_from_slice(&[
            (data_type::RESPIRATION, "RESPIRATION"),
            (data_type::MOTION, "MOTION"),
            (data_type::ORIENTATION, "ORIENTATION"),
            (data_type::BODY_POSITION, "BODY_POSITION"),
        ]);
    }
    let mut live: u64 = wanted.iter().fold(0, |acc, (bit, _)| acc | 1 << bit);
    let mut events: u64 = 1 << event_type::WEAR_STATE;

    // Drop what this firmware does not support instead of failing the whole collect.
    live &= !core.unsupported_data_types(live);
    events &= !core.unsupported_events(events);
    let names = wanted.iter().filter(|(bit, _)| live >> bit & 1 == 1).map(|(_, n)| n.to_string()).collect();

    core.set_events(events);
    let mut store: u64 = 0;
    let mut detectors = events;
    core.collect_flags(&mut live, &mut store, &mut detectors);

    let fw = core.firmware;
    let (payload, text): (Vec<u8>, String) = if fw >= Firmware(3, 7, 80) {
        let mut text = format!("collect flags {:08X} {:08X}", live & 0xFFFF_FFFF, store & 0xFFFF_FFFF);
        if fw.uses_v4() {
            text.push_str(&format!(" {detectors:08X}"));
        }
        let mut bytes = text.clone().into_bytes();
        bytes.push(0);
        (bytes, text)
    } else {
        // 3.6.0 - 3.7.79: binary, big-endian words.
        let mut bytes = b"collect on ".to_vec();
        bytes.extend_from_slice(&(live as u32).to_be_bytes());
        bytes.extend_from_slice(&(store as u32).to_be_bytes());
        (bytes, format!("collect on (binary) live={live:#010x}"))
    };
    core.send(&payload, 0);
    Collecting { names, command_text: text }
}

// ------------------------------------------------------------------------ pump

#[derive(Default)]
struct EcgBatch {
    t: Vec<u64>,
    v: Vec<f64>,
}

impl EcgBatch {
    fn flush(&mut self, emit: &Emitter) {
        if self.v.is_empty() {
            return;
        }
        emit.emit(Outbound::Ecg {
            fs: ECG_SAMPLE_RATE_HZ,
            t: std::mem::take(&mut self.t),
            v: std::mem::take(&mut self.v),
        });
    }
}

/// Drains what the SDK produced during the last call: decoded data goes to the UI (and
/// to the recorder if active), frames go to the device.
async fn pump(
    core: &mut Core,
    peripheral: &Peripheral,
    command_char: &Characteristic,
    emit: &Emitter,
    recorder: &Arc<Mutex<Recorder>>,
    batch: &mut EcgBatch,
) -> Result<(), String> {
    let events = core.take_events();
    if !events.is_empty() {
        let mut rec = recorder.lock().unwrap_or_else(PoisonError::into_inner);
        let recording = rec.is_active();
        for event in events {
            match event {
                // The SDK reports volts, the UI & recorder work in millivolts.
                CoreEvent::Ecg { ts, volts } => {
                    let mv = volts as f64 * 1000.0;
                    if recording {
                        rec.write_f64("ecg", ts, &[mv]);
                    }
                    batch.t.push(ts);
                    batch.v.push((mv * 1e5).round() / 1e5);
                }
                CoreEvent::HeartRate { ts, value } => {
                    if recording {
                        rec.write_i64("heart_rate", ts, value as i64);
                    }
                    emit.emit(Outbound::HeartRate { value });
                }
                CoreEvent::Rr { ts, value } => {
                    if recording {
                        rec.write_i64("rr", ts, value as i64);
                    }
                    emit.emit(Outbound::Rr { value, t: Some(ts) });
                }
                CoreEvent::SkinTemperature { ts, value } => {
                    if recording {
                        rec.write_f64("skin_temperature", ts, &[value as f64]);
                    }
                    emit.emit(Outbound::SkinTemperature { value: (value * 100.0).round() / 100.0 });
                }
                CoreEvent::RespirationRate { ts, value } => {
                    if recording {
                        rec.write_u64("respiration_rate", ts, value as u64);
                    }
                    emit.emit(Outbound::RespirationRate { value });
                }
                CoreEvent::Steps { ts, value } => {
                    if recording {
                        rec.write_u64("steps", ts, value);
                    }
                    emit.emit(Outbound::Steps { value });
                }
                CoreEvent::Battery(value) => emit.emit(Outbound::Battery { value }),
                CoreEvent::SignalQuality { ts, value } => {
                    if recording {
                        rec.write_u64("signal_quality", ts, value as u64);
                    }
                    emit.emit(Outbound::SignalQuality { value });
                }
                CoreEvent::WearState(code) => {
                    let name = wear_state_name(code);
                    if recording {
                        rec.event("wear_state", name);
                    }
                    emit.emit(Outbound::WearState { value: name });
                    emit.log(Level::Info, format!("Wear state: {name}"));
                }
                // Extended streams (recorded to disk only)
                CoreEvent::Respiration { ts, value } => {
                    if recording {
                        rec.write_f64("respiration", ts, &[value as f64]);
                    }
                }
                CoreEvent::Accelerometer { ts, x, y, z } => {
                    if recording {
                        rec.write_f64("accelerometer", ts, &[x as f64, y as f64, z as f64]);
                    }
                }
                CoreEvent::Gyroscope { ts, x, y, z } => {
                    if recording {
                        rec.write_f64("gyroscope", ts, &[x as f64, y as f64, z as f64]);
                    }
                }
                CoreEvent::Magnetometer { ts, x, y, z } => {
                    if recording {
                        rec.write_f64("magnetometer", ts, &[x as f64, y as f64, z as f64]);
                    }
                }
                CoreEvent::Quaternion { ts, w, x, y, z } => {
                    if recording {
                        rec.write_f64("quaternion", ts, &[w as f64, x as f64, y as f64, z as f64]);
                    }
                }
                CoreEvent::Orientation { ts, roll, pitch, yaw } => {
                    if recording {
                        rec.write_f64("orientation", ts, &[roll as f64, pitch as f64, yaw as f64]);
                    }
                }
                CoreEvent::BodyPosition { ts, code } => {
                    if recording {
                        rec.write_str("body_position", ts, body_position_name(code));
                    }
                }
                CoreEvent::Payload { pid, text } => emit.log(Level::Info, format!("Device (pid {pid}): {text}")),
                CoreEvent::ProcessError { pid, text } => emit.log(Level::Warn, format!("Device stderr (pid {pid}): {text}")),
                CoreEvent::Error { code, message } => {
                    emit.log(Level::Error, format!("SDK error {code}: {message}"));
                    // AIDLAB_ERROR_PROTOCOL (2000): the session is unreliable and must be reset.
                    if code == 2000 {
                        return Err(format!("protocol error: {message}"));
                    }
                }
                CoreEvent::FrameResult(0) | CoreEvent::Ready => {}
                CoreEvent::FrameResult(code) => emit.log(Level::Error, format!("Device rejected a frame (NAK {code})")),
            }
        }
    }
    if batch.v.len() >= ECG_SAMPLE_RATE_HZ as usize {
        batch.flush(emit);
    }

    let frames = core.take_frames();
    if !frames.is_empty() {
        // v4 uses the negotiated ATT MTU and writes without response when supported;
        // v1-v3 use fixed 20-byte chunks written with response.
        let uses_v4 = core.firmware.uses_v4();
        let write_type = if uses_v4 && command_char.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE) {
            WriteType::WithoutResponse
        } else {
            WriteType::WithResponse
        };
        let chunk_size = if uses_v4 {
            (peripheral.mtu().saturating_sub(3) as usize).clamp(WRITE_CHUNK, 512)
        } else {
            WRITE_CHUNK
        };
        for frame in frames {
            for chunk in frame.chunks(chunk_size) {
                peripheral
                    .write(command_char, chunk, write_type)
                    .await
                    .map_err(|e| format!("BLE write failed: {e}"))?;
            }
        }
    }
    Ok(())
}
