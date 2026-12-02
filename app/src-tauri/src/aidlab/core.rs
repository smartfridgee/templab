//! Safe wrapper around one Aidlab SDK instance (one per connected device).
//!
//! Threading: the SDK is not thread-safe and runs its callbacks synchronously inside
//! the call that triggered them. A [`Core`] therefore has exactly one owner (the session
//! actor) and the callbacks only append to queues. After each SDK call the owner drains
//! them with [`Core::take_events`] / [`Core::take_frames`].

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::{Mutex, PoisonError};

use super::ffi;

/// Firmware revision `major.minor.patch`; tuple ordering gives version comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Firmware(pub u32, pub u32, pub u32);

impl Firmware {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        let text = text.trim_start_matches(['v', 'V']);
        let mut parts = text.split('.').map(|p| {
            let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u32>().ok()
        });
        Some(Firmware(parts.next()??, parts.next()??, parts.next()??))
    }

    /// Protocol v4 framing (Aidlab 2): negotiated-MTU chunks, ACK/NAK, writes without response.
    pub fn uses_v4(self) -> bool {
        self >= Firmware(4, 0, 0)
    }
}

/// Data type bit positions (`DataType` in the Python SDK; collect flags set bit n).
pub mod data_type {
    pub const ECG: u32 = 0;
    pub const RESPIRATION: u32 = 1;
    pub const SKIN_TEMPERATURE: u32 = 2;
    pub const MOTION: u32 = 3;
    pub const ORIENTATION: u32 = 6;
    pub const STEPS: u32 = 7;
    pub const HEART_RATE: u32 = 8;
    pub const RR: u32 = 11;
    pub const RESPIRATION_RATE: u32 = 14;
    pub const BODY_POSITION: u32 = 15;
}

/// Event type bit positions (`EventType` in shared.h).
pub mod event_type {
    pub const WEAR_STATE: u32 = 0;
}

/// Decoded live data and notices produced by SDK callbacks.
#[derive(Debug, Clone)]
pub enum CoreEvent {
    /// ECG sample in volts, `ts` = device Unix time in milliseconds.
    Ecg { ts: u64, volts: f32 },
    HeartRate { ts: u64, value: i32 },
    Rr { ts: u64, value: i32 },
    SkinTemperature { ts: u64, value: f32 },
    RespirationRate { ts: u64, value: u32 },
    Steps { ts: u64, value: u64 },
    Battery(u8),
    SignalQuality { ts: u64, value: u8 },
    /// WearState code: 0 proper, 1 upside down, 2 loose, 3 detached, 4 unknown, 5 unsettled.
    WearState(i32),
    // Extended streams (collected when connecting with `extended: true`, written to disk by the recorder)
    Respiration { ts: u64, value: f32 },
    Accelerometer { ts: u64, x: f32, y: f32, z: f32 },
    Gyroscope { ts: u64, x: f32, y: f32, z: f32 },
    Magnetometer { ts: u64, x: f32, y: f32, z: f32 },
    Quaternion { ts: u64, w: f32, x: f32, y: f32, z: f32 },
    Orientation { ts: u64, roll: f32, pitch: f32, yaw: f32 },
    BodyPosition { ts: u64, code: i32 },
    /// Text from a device process (shell responses, e.g. to `collect`).
    Payload { pid: u16, text: String },
    ProcessError { pid: u16, text: String },
    /// Typed SDK error (1000 transport, 2000 protocol, 9000 local SDK condition).
    Error { code: i32, message: String },
    /// V4 only: how the device resolved the frame awaiting ACK/NAK (0 = ACK).
    FrameResult(u8),
    /// V4 only: the transport may send the next payload.
    Ready,
}

#[derive(Default)]
struct Ctx {
    events: Mutex<Vec<CoreEvent>>,
    frames: Mutex<Vec<Vec<u8>>>,
}

impl Ctx {
    fn push(&self, event: CoreEvent) {
        self.events.lock().unwrap_or_else(PoisonError::into_inner).push(event);
    }
}

/// # Safety
/// `ptr` is either null or the `Ctx` registered in [`Core::new`], alive until `Core` drops.
unsafe fn ctx<'a>(ptr: *mut c_void) -> Option<&'a Ctx> {
    unsafe { (ptr as *const Ctx).as_ref() }
}

// ---------------------------------------------------------------- callbacks
// Never panic across the FFI boundary: these only lock a mutex and push.

unsafe extern "C" fn cb_ecg(c: *mut c_void, past: bool, ts: u64, v: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Ecg { ts, volts: v });
    }
}
unsafe extern "C" fn cb_respiration(c: *mut c_void, past: bool, ts: u64, v: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Respiration { ts, value: v });
    }
}
unsafe extern "C" fn cb_temperature(c: *mut c_void, past: bool, ts: u64, v: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::SkinTemperature { ts, value: v });
    }
}
unsafe extern "C" fn cb_accelerometer(c: *mut c_void, past: bool, ts: u64, x: f32, y: f32, z: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Accelerometer { ts, x, y, z });
    }
}
unsafe extern "C" fn cb_gyroscope(c: *mut c_void, past: bool, ts: u64, x: f32, y: f32, z: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Gyroscope { ts, x, y, z });
    }
}
unsafe extern "C" fn cb_magnetometer(c: *mut c_void, past: bool, ts: u64, x: f32, y: f32, z: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Magnetometer { ts, x, y, z });
    }
}
unsafe extern "C" fn cb_orientation(c: *mut c_void, past: bool, ts: u64, roll: f32, pitch: f32, yaw: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Orientation { ts, roll, pitch, yaw });
    }
}
unsafe extern "C" fn cb_quaternion(c: *mut c_void, past: bool, ts: u64, w: f32, x: f32, y: f32, z: f32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Quaternion { ts, w, x, y, z });
    }
}
unsafe extern "C" fn cb_body_position(c: *mut c_void, past: bool, ts: u64, code: c_int) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::BodyPosition { ts, code });
    }
}
unsafe extern "C" fn cb_respiration_rate(c: *mut c_void, past: bool, ts: u64, v: u32) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::RespirationRate { ts, value: v });
    }
}
unsafe extern "C" fn cb_steps(c: *mut c_void, past: bool, ts: u64, v: u64) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Steps { ts, value: v });
    }
}
unsafe extern "C" fn cb_battery(c: *mut c_void, v: u8) {
    if let Some(c) = unsafe { ctx(c) } {
        c.push(CoreEvent::Battery(v));
    }
}
unsafe extern "C" fn cb_heart_rate(c: *mut c_void, past: bool, ts: u64, v: c_int) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::HeartRate { ts, value: v });
    }
}
unsafe extern "C" fn cb_rr(c: *mut c_void, past: bool, ts: u64, v: c_int) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::Rr { ts, value: v });
    }
}
unsafe extern "C" fn cb_signal_quality(c: *mut c_void, past: bool, ts: u64, v: u8) {
    if let (false, Some(c)) = (past, unsafe { ctx(c) }) {
        c.push(CoreEvent::SignalQuality { ts, value: v });
    }
}
unsafe extern "C" fn cb_event(c: *mut c_void, past: bool, event: *const ffi::AidlabEvent) {
    // eventTypeWearState = 0
    if let (false, Some(c), Some(e)) = (past, unsafe { ctx(c) }, unsafe { event.as_ref() }) {
        if e.type_ == event_type::WEAR_STATE {
            c.push(CoreEvent::WearState(e.code));
        }
    }
}

// Streams we do not collect yet. The SDK requires every callback to be set.
unsafe extern "C" fn cb_noop_sample(_: *mut c_void, _: bool, _: u64, _: f32) {}
unsafe extern "C" fn cb_noop_int(_: *mut c_void, _: bool, _: u64, _: c_int) {}
unsafe extern "C" fn cb_noop_u16(_: *mut c_void, _: bool, _: u64, _: u16) {}
unsafe extern "C" fn cb_noop_gps(_: *mut c_void, _: bool, _: u64, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
unsafe extern "C" fn cb_noop_sync_state(_: *mut c_void, _: c_int) {}
unsafe extern "C" fn cb_noop_sync_size(_: *mut c_void, _: u32, _: f32) {}

fn printable(ptr: *const u8, len: usize) -> Option<String> {
    if ptr.is_null() || len == 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!text.is_empty() && text.chars().all(|c| !c.is_control() || c == '\n' || c == '\t')).then(|| text.to_string())
}

unsafe extern "C" fn cb_payload(c: *mut c_void, pid: u16, data: *const u8, len: usize, _options: u64) {
    if let (Some(c), Some(text)) = (unsafe { ctx(c) }, printable(data, len)) {
        c.push(CoreEvent::Payload { pid, text });
    }
}
unsafe extern "C" fn cb_process_error(c: *mut c_void, pid: u16, data: *const u8, len: usize, _options: u64) {
    if let (Some(c), Some(text)) = (unsafe { ctx(c) }, printable(data, len)) {
        c.push(CoreEvent::ProcessError { pid, text });
    }
}
unsafe extern "C" fn cb_error(c: *mut c_void, code: c_int, message: *const c_char) {
    if let Some(c) = unsafe { ctx(c) } {
        let message = if message.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned()
        };
        c.push(CoreEvent::Error { code, message });
    }
}
unsafe extern "C" fn cb_ble_send(c: *mut c_void, data: *const u8, size: c_int) {
    if let Some(c) = unsafe { ctx(c) } {
        if !data.is_null() && size > 0 {
            let frame = unsafe { std::slice::from_raw_parts(data, size as usize) }.to_vec();
            c.frames.lock().unwrap_or_else(PoisonError::into_inner).push(frame);
        }
    }
}
unsafe extern "C" fn cb_ble_ready(c: *mut c_void) {
    if let Some(c) = unsafe { ctx(c) } {
        c.push(CoreEvent::Ready);
    }
}
unsafe extern "C" fn cb_ble_frame_result(c: *mut c_void, result: u8) {
    if let Some(c) = unsafe { ctx(c) } {
        c.push(CoreEvent::FrameResult(result));
    }
}

// --------------------------------------------------------------------- Core

pub struct Core {
    sdk: *mut c_void,
    ctx: *mut Ctx,
    pub firmware: Firmware,
}

// Owned by a single actor; the raw pointers are never shared between threads.
unsafe impl Send for Core {}

impl Core {
    /// `firmware_text` is the raw Device Information firmware string, e.g. "3.8.120".
    pub fn new(firmware_text: &str) -> Result<Self, String> {
        ffi::ensure_loaded()?;
        let firmware = Firmware::parse(firmware_text)
            .ok_or_else(|| format!("Unrecognised firmware revision {firmware_text:?} (expected X.Y.Z)"))?;
        let normalized = format!("{}.{}.{}", firmware.0, firmware.1, firmware.2);
        let fw_bytes = normalized.as_bytes();

        let ctx_ptr = Box::into_raw(Box::new(Ctx::default()));
        let sdk = unsafe { ffi::AidlabSDK_create(fw_bytes.as_ptr(), fw_bytes.len() as c_int) };
        if sdk.is_null() {
            drop(unsafe { Box::from_raw(ctx_ptr) });
            return Err(format!("AidlabSDK_create rejected firmware revision {firmware_text:?}"));
        }
        let context = ctx_ptr as *mut c_void;
        unsafe {
            ffi::AidlabSDK_set_context(context, sdk);
            ffi::AidlabSDK_init_callbacks(
                cb_ecg,
                cb_respiration,
                cb_temperature,
                cb_accelerometer,
                cb_gyroscope,
                cb_magnetometer,
                cb_battery,
                cb_steps,
                cb_orientation,
                cb_quaternion,
                cb_respiration_rate,
                cb_heart_rate,
                cb_rr,
                cb_noop_u16, // sound volume
                cb_noop_int, // pressure
                cb_body_position,
                cb_signal_quality,
                cb_noop_sample, // eda
                cb_noop_gps,
                cb_event,
                sdk,
            );
            ffi::AidlabSDK_set_payload_callback(cb_payload, sdk);
            ffi::AidlabSDK_set_process_error_callback(cb_process_error, sdk);
            ffi::AidlabSDK_set_error_callback(cb_error, context, sdk);
            ffi::AidlabSDK_init_synchronization_callbacks(cb_noop_sync_state, cb_noop_sync_size, sdk);
            ffi::AidlabSDK_set_ble_send_callback(cb_ble_send, sdk);
            ffi::AidlabSDK_set_ble_ready_callback(cb_ble_ready, sdk);
            ffi::AidlabSDK_set_ble_frame_result_callback(cb_ble_frame_result, sdk);
        }
        Ok(Self { sdk, ctx: ctx_ptr, firmware })
    }

    fn ctx(&self) -> &Ctx {
        unsafe { &*self.ctx }
    }

    /// Feed one notification of the command characteristic (51366E80).
    pub fn process_chunk(&mut self, data: &[u8]) {
        unsafe { ffi::AidlabSDK_process_ble_chunk(data.as_ptr(), data.len() as c_int, self.sdk) }
    }

    /// Feed one battery level notification.
    pub fn process_battery(&mut self, data: &[u8]) {
        unsafe { ffi::AidlabSDK_process_battery_package(data.as_ptr(), data.len() as c_int, self.sdk) }
    }

    /// Hand a payload to the SDK, which frames it and emits it via the BLE send queue.
    pub fn send(&mut self, payload: &[u8], destination_pid: i32) {
        unsafe { ffi::AidlabSDK_send(payload.as_ptr(), payload.len() as c_int, destination_pid, self.sdk) }
    }

    pub fn unsupported_data_types(&self, mask: u64) -> u64 {
        unsafe { ffi::AidlabSDK_unsupported_data_types(mask, self.sdk) }
    }

    pub fn unsupported_events(&self, mask: u64) -> u64 {
        unsafe { ffi::AidlabSDK_unsupported_events(mask, self.sdk) }
    }

    pub fn set_events(&mut self, mask: u64) -> u64 {
        unsafe { ffi::AidlabSDK_set_events(mask, self.sdk) }
    }

    /// Expands the requested live/store/event masks with the data types the events need.
    pub fn collect_flags(&self, live: &mut u64, store: &mut u64, events: &mut u64) {
        unsafe { ffi::AidlabSDK_collect_flags(live, store, events, self.sdk) }
    }

    pub fn take_events(&mut self) -> Vec<CoreEvent> {
        std::mem::take(&mut *self.ctx().events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Complete frames the SDK wants written to the command characteristic.
    pub fn take_frames(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut *self.ctx().frames.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        unsafe {
            ffi::AidlabSDK_destroy(self.sdk);
            drop(Box::from_raw(self.ctx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn parses_firmware() {
        assert_eq!(Firmware::parse("3.8.120"), Some(Firmware(3, 8, 120)));
        assert_eq!(Firmware::parse(" v4.0.1\0"), Some(Firmware(4, 0, 1)));
        assert_eq!(Firmware::parse("3.8.120-beta"), Some(Firmware(3, 8, 120)));
        assert_eq!(Firmware::parse("garbage"), None);
        assert!(Firmware(3, 7, 80) > Firmware(3, 6, 99));
    }

    #[test]
    fn rejects_garbage_firmware() {
        assert!(Core::new("not-a-version").is_err());
    }

    #[test]
    fn collect_command_becomes_a_frame_v3() {
        let mut core = Core::new("3.8.120").expect("sdk instance");
        core.send(b"collect flags 00000101 00000000\0", 0);
        let frames = core.take_frames();
        assert_eq!(frames.len(), 1, "one frame expected");
        let f = &frames[0];
        eprintln!("v3 collect frame ({} bytes): {}", f.len(), hex(f));
        assert_eq!(f[0], 3, "protocol v3 marker");
        assert!(f.windows(7).any(|w| w == b"collect"), "payload present in frame");
    }

    #[test]
    fn collect_command_becomes_a_frame_v4() {
        let mut core = Core::new("4.0.1").expect("sdk instance");
        core.send(b"collect flags 00000101 00000000 00000001\0", 0);
        let frames = core.take_frames();
        assert!(!frames.is_empty());
        eprintln!("v4 collect frame ({} bytes): {}", frames[0].len(), hex(&frames[0]));
        assert_eq!(frames[0][0], 4, "protocol v4 marker");
    }

    #[test]
    fn collect_flags_keep_requested_bits() {
        let core = Core::new("3.8.120").expect("sdk instance");
        let (mut live, mut store, mut events) = (1u64 << data_type::ECG | 1 << data_type::HEART_RATE, 0u64, 0u64);
        core.collect_flags(&mut live, &mut store, &mut events);
        assert_eq!(live & 1, 1, "ECG stays requested");
        assert_ne!(live & (1 << data_type::HEART_RATE), 0, "HR stays requested");
    }

    #[test]
    fn old_firmware_reports_unsupported_types() {
        let core = Core::new("3.6.0").expect("sdk instance");
        let all = (1u64 << data_type::ECG) | (1 << data_type::HEART_RATE) | (1 << data_type::RR);
        let unsupported = core.unsupported_data_types(all);
        eprintln!("unsupported on 3.6.0 for {all:#x}: {unsupported:#x}");
        assert_eq!(unsupported & 1, 0, "ECG is supported everywhere");
    }

    #[test]
    fn accepts_prefixed_firmware_and_decodes_battery() {
        let mut core = Core::new(" v3.8.120\0").expect("normalized firmware accepted");
        core.process_battery(&[84]);
        let events = core.take_events();
        assert!(
            events.iter().any(|e| matches!(e, CoreEvent::Battery(84))),
            "expected Battery(84), got {events:?}"
        );
    }
}
