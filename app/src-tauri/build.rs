use std::env;
use std::path::PathBuf;

fn main() {
    tauri_build::build();
    link_aidlab_sdk();
}

/// Links the official Aidlab SDK core (MIT licensed, C ABI, see vendor/aidlab/shared.h).
///
/// Binaries come from the official packages:
///   macOS / iOS: AidlabSDK.xcframework (github.com/Aidlab/aidlab-apple-sdk), static
///   Android:     com.aidlab:sdk:2.9.1 AAR, jni/<abi>/libaidlab_sdk.so, shared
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
        other => panic!(
            "The native Aidlab SDK is only vendored for macOS, iOS and Android so far (target OS: {other}). \
             Windows/Linux binaries ship in the `aidlabsdk` Python wheel and can be added to vendor/aidlab."
        ),
    }
}
