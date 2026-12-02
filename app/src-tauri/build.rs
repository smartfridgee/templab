use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    tauri_build::build();
    link_aidlab_sdk();
}

/// Configures the official Aidlab SDK core (MIT licensed, C ABI, see vendor/aidlab/shared.h)
/// across all supported platforms:
///   macOS / iOS: static `.a` from AidlabSDK.xcframework (linked directly)
///   Android:     shared `.so` from com.aidlab:sdk:2.9.1 AAR (linked dynamically)
///   Windows:     `aidlabsdk.dll` from aidlabsdk 2.8.0 wheel (loaded dynamically at runtime via dlopen2)
///   Linux:       `libaidlab_sdk.so` from aidlabsdk 2.8.0 wheel (loaded dynamically at runtime via dlopen2)
fn link_aidlab_sdk() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest.join("vendor").join("aidlab");
    println!("cargo:rerun-if-changed={}", vendor.display());

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let abi = env::var("CARGO_CFG_TARGET_ABI").unwrap_or_default();

    match os.as_str() {
        "macos" => {
            println!("cargo:rustc-link-search=native={}", vendor.join("macos").display());
            println!("cargo:rustc-link-lib=static=aidlab_sdk");
            println!("cargo:rustc-link-lib=c++");
        }
        "ios" => {
            let dir = if abi == "sim" || arch == "x86_64" { "ios-sim" } else { "ios-arm64" };
            println!("cargo:rustc-link-search=native={}", vendor.join(dir).display());
            println!("cargo:rustc-link-lib=static=aidlab_sdk");
            println!("cargo:rustc-link-lib=c++");
        }
        "android" => {
            let dir = match arch.as_str() {
                "aarch64" => "arm64-v8a",
                "arm" => "armeabi-v7a",
                "x86_64" => "x86_64",
                "x86" => "x86",
                other => panic!("Unsupported Android architecture for the Aidlab SDK: {other}"),
            };
            println!("cargo:rustc-link-search=native={}", vendor.join("android").join(dir).display());
            println!("cargo:rustc-link-lib=dylib=aidlab_sdk");
        }
        "windows" => {
            let lib = match arch.as_str() {
                "x86_64" => vendor.join("windows").join("x86_64").join("aidlabsdk.dll"),
                other => panic!("Unsupported Windows architecture for the Aidlab SDK: {other} (x86_64 is vendored)"),
            };
            stage_runtime_library(&lib, "aidlabsdk.dll");
        }
        "linux" => {
            let dir = match arch.as_str() {
                "x86_64" => "x86_64",
                "aarch64" => "aarch64",
                other => panic!("Unsupported Linux architecture for the Aidlab SDK: {other} (x86_64 and aarch64 are vendored)"),
            };
            let lib = vendor.join("linux").join(dir).join("libaidlab_sdk.so");
            stage_runtime_library(&lib, "libaidlab_sdk.so");
        }
        other => panic!("Unsupported target OS for the Aidlab SDK: {other}"),
    }
}

/// Exposes the vendored runtime library path at compile time (for `cargo test` & `tauri dev`)
/// and copies it into `target/<profile>/` so built executables find it next to themselves.
fn stage_runtime_library(src: &Path, filename: &str) {
    assert!(src.is_file(), "Vendored Aidlab SDK library missing at {}", src.display());
    println!("cargo:rustc-env=AIDLAB_SDK_LIB_PATH={}", src.display());

    // OUT_DIR is typically `<target>/<profile>/build/<crate>-<hash>/out` -> 3 parents up is `<target>/<profile>`.
    if let Ok(out_dir) = env::var("OUT_DIR") {
        let out_path = PathBuf::from(out_dir);
        if let Some(profile_dir) = out_path.ancestors().nth(3) {
            let dest = profile_dir.join(filename);
            let _ = fs::copy(src, dest);
        }
    }
}
