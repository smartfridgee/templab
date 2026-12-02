//! Raw bindings to the Aidlab SDK core. Kept 1:1 with `vendor/aidlab/shared.h`.
//! Use [`super::core::Core`] instead of calling these directly.

#![allow(non_snake_case, dead_code)]

use std::ffi::{c_char, c_int, c_void};

/// `AidlabEvent`. Later SDK versions may append fields, so it is only ever read
/// through the pointer the SDK passes to the event callback.
#[repr(C)]
pub struct AidlabEvent {
    pub type_: u32,
    pub code: i32,
    pub timestamp: u64,
    pub end_timestamp: u64,
    pub confidence: f32,
    pub model_version: u32,
    pub aux: *const c_char,
    pub subtyp: i8,
}

pub type CbSample = unsafe extern "C" fn(*mut c_void, bool, u64, f32);
pub type CbUint32 = unsafe extern "C" fn(*mut c_void, bool, u64, u32);
pub type CbSteps = unsafe extern "C" fn(*mut c_void, bool, u64, u64);
pub type CbBattery = unsafe extern "C" fn(*mut c_void, u8);
pub type CbVec3 = unsafe extern "C" fn(*mut c_void, bool, u64, f32, f32, f32);
pub type CbQuaternion = unsafe extern "C" fn(*mut c_void, bool, u64, f32, f32, f32, f32);
pub type CbInt = unsafe extern "C" fn(*mut c_void, bool, u64, c_int);
pub type CbUint16 = unsafe extern "C" fn(*mut c_void, bool, u64, u16);
pub type CbUint8 = unsafe extern "C" fn(*mut c_void, bool, u64, u8);
pub type CbGps = unsafe extern "C" fn(*mut c_void, bool, u64, f32, f32, f32, f32, f32, f32);
pub type CbEvent = unsafe extern "C" fn(*mut c_void, bool, *const AidlabEvent);
pub type CbSyncState = unsafe extern "C" fn(*mut c_void, c_int);
pub type CbUnsyncSize = unsafe extern "C" fn(*mut c_void, u32, f32);
pub type CbPayload = unsafe extern "C" fn(*mut c_void, u16, *const u8, usize, u64);
pub type CbError = unsafe extern "C" fn(*mut c_void, c_int, *const c_char);
pub type CbBleSend = unsafe extern "C" fn(*mut c_void, *const u8, c_int);
pub type CbBleReady = unsafe extern "C" fn(*mut c_void);
pub type CbBleFrameResult = unsafe extern "C" fn(*mut c_void, u8);

unsafe extern "C" {
    pub fn AidlabSDK_create(fw_revision: *const u8, size: c_int) -> *mut c_void;
    pub fn AidlabSDK_destroy(sdk: *mut c_void);
    pub fn AidlabSDK_set_context(context: *mut c_void, sdk: *mut c_void);

    pub fn AidlabSDK_init_callbacks(
        ecg: CbSample,
        respiration: CbSample,
        temperature: CbSample,
        accelerometer: CbVec3,
        gyroscope: CbVec3,
        magnetometer: CbVec3,
        battery: CbBattery,
        steps: CbSteps,
        orientation: CbVec3,
        quaternion: CbQuaternion,
        respiration_rate: CbUint32,
        heart_rate: CbInt,
        rr: CbInt,
        sound_volume: CbUint16,
        pressure: CbInt,
        body_position: CbInt,
        signal_quality: CbUint8,
        eda: CbSample,
        gps: CbGps,
        event: CbEvent,
        sdk: *mut c_void,
    );
    pub fn AidlabSDK_init_synchronization_callbacks(
        sync_state: CbSyncState,
        unsynchronized_size: CbUnsyncSize,
        sdk: *mut c_void,
    );
    pub fn AidlabSDK_set_payload_callback(cb: CbPayload, sdk: *mut c_void);
    pub fn AidlabSDK_set_process_error_callback(cb: CbPayload, sdk: *mut c_void);
    pub fn AidlabSDK_set_error_callback(cb: CbError, context: *mut c_void, sdk: *mut c_void);

    pub fn AidlabSDK_set_ble_send_callback(cb: CbBleSend, sdk: *mut c_void);
    pub fn AidlabSDK_set_ble_ready_callback(cb: CbBleReady, sdk: *mut c_void);
    pub fn AidlabSDK_set_ble_frame_result_callback(cb: CbBleFrameResult, sdk: *mut c_void);

    pub fn AidlabSDK_process_ble_chunk(data: *const u8, size: c_int, sdk: *mut c_void);
    pub fn AidlabSDK_process_battery_package(data: *const u8, size: c_int, sdk: *mut c_void);
    pub fn AidlabSDK_send(payload: *const u8, size: c_int, destination_pid: c_int, sdk: *mut c_void);

    pub fn AidlabSDK_collect_flags(live: *mut u64, store: *mut u64, events: *mut u64, sdk: *const c_void);
    pub fn AidlabSDK_set_events(events: u64, sdk: *mut c_void) -> u64;
    pub fn AidlabSDK_unsupported_data_types(data_types: u64, sdk: *const c_void) -> u64;
    pub fn AidlabSDK_unsupported_events(events: u64, sdk: *const c_void) -> u64;
}
