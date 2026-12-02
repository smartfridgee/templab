//! Raw bindings to the Aidlab SDK core. Kept 1:1 with `vendor/aidlab/shared.h`.
//! Use [`super::core::Core`] instead of calling these directly.
//!
//! Linking strategy:
//!   - macOS / iOS / Android: direct `extern "C"` link (static `.a` on Apple, `jniLibs` `.so` on Android).
//!   - Windows / Linux: runtime loading via `dlopen2` of the vendored `aidlabsdk.dll` / `libaidlab_sdk.so`,
//!     which avoids MSVC `.lib` import libraries and Linux `rpath` fragility across `cargo test`,
//!     `tauri dev`, and release installers.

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

/// Dynamic loader compiled on every OS so `rustc` always type-checks every symbol signature,
/// even when developing on macOS. Used at runtime on Windows & Linux.
pub(crate) mod dynamic {
    use super::*;
    use dlopen2::raw::Library;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    pub struct Api {
        _lib: Library,
        pub create: unsafe extern "C" fn(*const u8, c_int) -> *mut c_void,
        pub destroy: unsafe extern "C" fn(*mut c_void),
        pub set_context: unsafe extern "C" fn(*mut c_void, *mut c_void),
        pub init_callbacks: unsafe extern "C" fn(
            CbSample,
            CbSample,
            CbSample,
            CbVec3,
            CbVec3,
            CbVec3,
            CbBattery,
            CbSteps,
            CbVec3,
            CbQuaternion,
            CbUint32,
            CbInt,
            CbInt,
            CbUint16,
            CbInt,
            CbInt,
            CbUint8,
            CbSample,
            CbGps,
            CbEvent,
            *mut c_void,
        ),
        pub init_synchronization_callbacks: unsafe extern "C" fn(CbSyncState, CbUnsyncSize, *mut c_void),
        pub set_payload_callback: unsafe extern "C" fn(CbPayload, *mut c_void),
        pub set_process_error_callback: unsafe extern "C" fn(CbPayload, *mut c_void),
        pub set_error_callback: unsafe extern "C" fn(CbError, *mut c_void, *mut c_void),
        pub set_ble_send_callback: unsafe extern "C" fn(CbBleSend, *mut c_void),
        pub set_ble_ready_callback: unsafe extern "C" fn(CbBleReady, *mut c_void),
        pub set_ble_frame_result_callback: unsafe extern "C" fn(CbBleFrameResult, *mut c_void),
        pub process_ble_chunk: unsafe extern "C" fn(*const u8, c_int, *mut c_void),
        pub process_battery_package: unsafe extern "C" fn(*const u8, c_int, *mut c_void),
        pub send: unsafe extern "C" fn(*const u8, c_int, c_int, *mut c_void),
        pub collect_flags: unsafe extern "C" fn(*mut u64, *mut u64, *mut u64, *const c_void),
        pub set_events: unsafe extern "C" fn(u64, *mut c_void) -> u64,
        pub unsupported_data_types: unsafe extern "C" fn(u64, *const c_void) -> u64,
        pub unsupported_events: unsafe extern "C" fn(u64, *const c_void) -> u64,
    }

    static INSTANCE: OnceLock<Result<Api, String>> = OnceLock::new();

    impl Api {
        pub fn load_from_path(path: &Path) -> Result<Self, String> {
            let lib = Library::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
            unsafe {
                Ok(Self {
                    create: lib.symbol("AidlabSDK_create").map_err(|e| e.to_string())?,
                    destroy: lib.symbol("AidlabSDK_destroy").map_err(|e| e.to_string())?,
                    set_context: lib.symbol("AidlabSDK_set_context").map_err(|e| e.to_string())?,
                    init_callbacks: lib.symbol("AidlabSDK_init_callbacks").map_err(|e| e.to_string())?,
                    init_synchronization_callbacks: lib
                        .symbol("AidlabSDK_init_synchronization_callbacks")
                        .map_err(|e| e.to_string())?,
                    set_payload_callback: lib.symbol("AidlabSDK_set_payload_callback").map_err(|e| e.to_string())?,
                    set_process_error_callback: lib
                        .symbol("AidlabSDK_set_process_error_callback")
                        .map_err(|e| e.to_string())?,
                    set_error_callback: lib.symbol("AidlabSDK_set_error_callback").map_err(|e| e.to_string())?,
                    set_ble_send_callback: lib.symbol("AidlabSDK_set_ble_send_callback").map_err(|e| e.to_string())?,
                    set_ble_ready_callback: lib.symbol("AidlabSDK_set_ble_ready_callback").map_err(|e| e.to_string())?,
                    set_ble_frame_result_callback: lib
                        .symbol("AidlabSDK_set_ble_frame_result_callback")
                        .map_err(|e| e.to_string())?,
                    process_ble_chunk: lib.symbol("AidlabSDK_process_ble_chunk").map_err(|e| e.to_string())?,
                    process_battery_package: lib
                        .symbol("AidlabSDK_process_battery_package")
                        .map_err(|e| e.to_string())?,
                    send: lib.symbol("AidlabSDK_send").map_err(|e| e.to_string())?,
                    collect_flags: lib.symbol("AidlabSDK_collect_flags").map_err(|e| e.to_string())?,
                    set_events: lib.symbol("AidlabSDK_set_events").map_err(|e| e.to_string())?,
                    unsupported_data_types: lib
                        .symbol("AidlabSDK_unsupported_data_types")
                        .map_err(|e| e.to_string())?,
                    unsupported_events: lib.symbol("AidlabSDK_unsupported_events").map_err(|e| e.to_string())?,
                    _lib: lib,
                })
            }
        }

        pub fn candidate_paths() -> Vec<PathBuf> {
            let filename = if cfg!(target_os = "windows") {
                "aidlabsdk.dll"
            } else if cfg!(target_os = "macos") {
                "aidlabsdk.dylib"
            } else {
                "libaidlab_sdk.so"
            };
            let rel_vendor = PathBuf::from("vendor")
                .join("aidlab")
                .join(std::env::consts::OS)
                .join(std::env::consts::ARCH)
                .join(filename);

            let mut paths = Vec::new();
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    paths.push(dir.join(filename));
                    paths.push(dir.join("resources").join(filename));
                    paths.push(dir.join(&rel_vendor));
                    paths.push(dir.join("resources").join(&rel_vendor));
                    if let Some(prefix) = dir.parent() {
                        // Linux installed bundle layout: /usr/bin/<bin> + /usr/lib/<app>/...
                        paths.push(prefix.join("lib").join("app").join(&rel_vendor));
                        paths.push(prefix.join("lib").join("app").join(filename));
                    }
                }
            }
            if let Some(compiled) = option_env!("AIDLAB_SDK_LIB_PATH") {
                paths.push(PathBuf::from(compiled));
            }
            paths.push(PathBuf::from(filename));
            paths
        }

        pub fn get() -> Result<&'static Self, String> {
            INSTANCE
                .get_or_init(|| {
                    let mut errors = Vec::new();
                    for path in Self::candidate_paths() {
                        match Self::load_from_path(&path) {
                            Ok(api) => return Ok(api),
                            Err(err) => errors.push(err),
                        }
                    }
                    Err(format!("Failed to load Aidlab SDK runtime library. Tried: {}", errors.join(" | ")))
                })
                .as_ref()
                .map_err(Clone::clone)
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
pub fn ensure_loaded() -> Result<(), String> {
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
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

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "android")))]
mod runtime_wrappers {
    use super::dynamic::Api;
    use super::*;

    pub fn ensure_loaded() -> Result<(), String> {
        Api::get().map(|_| ())
    }

    #[inline]
    fn api() -> &'static Api {
        Api::get().expect("Aidlab SDK runtime library must be loaded via ensure_loaded()")
    }

    pub unsafe fn AidlabSDK_create(fw_revision: *const u8, size: c_int) -> *mut c_void {
        unsafe { (api().create)(fw_revision, size) }
    }
    pub unsafe fn AidlabSDK_destroy(sdk: *mut c_void) {
        unsafe { (api().destroy)(sdk) }
    }
    pub unsafe fn AidlabSDK_set_context(context: *mut c_void, sdk: *mut c_void) {
        unsafe { (api().set_context)(context, sdk) }
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn AidlabSDK_init_callbacks(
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
    ) {
        unsafe {
            (api().init_callbacks)(
                ecg,
                respiration,
                temperature,
                accelerometer,
                gyroscope,
                magnetometer,
                battery,
                steps,
                orientation,
                quaternion,
                respiration_rate,
                heart_rate,
                rr,
                sound_volume,
                pressure,
                body_position,
                signal_quality,
                eda,
                gps,
                event,
                sdk,
            )
        }
    }
    pub unsafe fn AidlabSDK_init_synchronization_callbacks(
        sync_state: CbSyncState,
        unsynchronized_size: CbUnsyncSize,
        sdk: *mut c_void,
    ) {
        unsafe { (api().init_synchronization_callbacks)(sync_state, unsynchronized_size, sdk) }
    }
    pub unsafe fn AidlabSDK_set_payload_callback(cb: CbPayload, sdk: *mut c_void) {
        unsafe { (api().set_payload_callback)(cb, sdk) }
    }
    pub unsafe fn AidlabSDK_set_process_error_callback(cb: CbPayload, sdk: *mut c_void) {
        unsafe { (api().set_process_error_callback)(cb, sdk) }
    }
    pub unsafe fn AidlabSDK_set_error_callback(cb: CbError, context: *mut c_void, sdk: *mut c_void) {
        unsafe { (api().set_error_callback)(cb, context, sdk) }
    }
    pub unsafe fn AidlabSDK_set_ble_send_callback(cb: CbBleSend, sdk: *mut c_void) {
        unsafe { (api().set_ble_send_callback)(cb, sdk) }
    }
    pub unsafe fn AidlabSDK_set_ble_ready_callback(cb: CbBleReady, sdk: *mut c_void) {
        unsafe { (api().set_ble_ready_callback)(cb, sdk) }
    }
    pub unsafe fn AidlabSDK_set_ble_frame_result_callback(cb: CbBleFrameResult, sdk: *mut c_void) {
        unsafe { (api().set_ble_frame_result_callback)(cb, sdk) }
    }
    pub unsafe fn AidlabSDK_process_ble_chunk(data: *const u8, size: c_int, sdk: *mut c_void) {
        unsafe { (api().process_ble_chunk)(data, size, sdk) }
    }
    pub unsafe fn AidlabSDK_process_battery_package(data: *const u8, size: c_int, sdk: *mut c_void) {
        unsafe { (api().process_battery_package)(data, size, sdk) }
    }
    pub unsafe fn AidlabSDK_send(payload: *const u8, size: c_int, destination_pid: c_int, sdk: *mut c_void) {
        unsafe { (api().send)(payload, size, destination_pid, sdk) }
    }
    pub unsafe fn AidlabSDK_collect_flags(live: *mut u64, store: *mut u64, events: *mut u64, sdk: *const c_void) {
        unsafe { (api().collect_flags)(live, store, events, sdk) }
    }
    pub unsafe fn AidlabSDK_set_events(events: u64, sdk: *mut c_void) -> u64 {
        unsafe { (api().set_events)(events, sdk) }
    }
    pub unsafe fn AidlabSDK_unsupported_data_types(data_types: u64, sdk: *const c_void) -> u64 {
        unsafe { (api().unsupported_data_types)(data_types, sdk) }
    }
    pub unsafe fn AidlabSDK_unsupported_events(events: u64, sdk: *const c_void) -> u64 {
        unsafe { (api().unsupported_events)(events, sdk) }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "android")))]
pub use runtime_wrappers::*;

#[cfg(test)]
mod tests {
    use super::dynamic::Api;
    use std::ffi::c_int;
    use std::path::Path;

    #[test]
    fn dynamic_candidate_paths_are_populated() {
        let paths = Api::candidate_paths();
        assert!(!paths.is_empty());
    }

    #[test]
    fn dynamic_loader_resolves_all_symbols_when_dylib_present() {
        // Exercises the exact dlopen2 loader used on Windows/Linux against the installed macOS dylib if present.
        let candidates = [
            "/Library/Frameworks/Python.framework/Versions/3.14/lib/python3.14/site-packages/aidlab/aidlabsdk.dylib",
        ];
        for path in candidates.into_iter().map(Path::new).filter(|p| p.is_file()) {
            let api = Api::load_from_path(path).expect("all AidlabSDK_* symbols resolve dynamically");
            let fw = b"3.8.120";
            unsafe {
                let sdk = (api.create)(fw.as_ptr(), fw.len() as c_int);
                assert!(!sdk.is_null());
                (api.destroy)(sdk);
            }
        }
    }
}
