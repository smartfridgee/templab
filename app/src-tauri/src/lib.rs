mod aidlab;
mod messages;
mod recorder;
mod replay;
mod session;

use std::path::PathBuf;
use std::sync::Arc;

use messages::{Command, Outbound};
use session::SessionHandle;
use tauri::ipc::Channel;
use tauri::{Manager, RunEvent, State};

/// The UI hands over a channel; the engine pushes every message through it.
#[tauri::command]
fn native_attach(session: State<'_, SessionHandle>, on_message: Channel<Outbound>) {
    session.attach(Arc::new(move |message| {
        let _ = on_message.send(message);
    }));
}

#[tauri::command]
fn native_command(session: State<'_, SessionHandle>, cmd: Command) {
    session.send(cmd);
}

fn resolve_recordings_dir(app: &tauri::App) -> PathBuf {
    // In desktop dev builds, save right inside `app/recordings` so sessions are shared
    // with offline Python / Pandas scripts and any recordings already on disk.
    #[cfg(all(debug_assertions, not(mobile)))]
    {
        if let Some(app_dir) = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent() {
            return app_dir.join("recordings");
        }
    }
    app.path()
        .app_data_dir()
        .map(|d| d.join("recordings"))
        .unwrap_or_else(|_| PathBuf::from("recordings"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let recordings_dir = resolve_recordings_dir(app);
            app.manage(SessionHandle::spawn(recordings_dir));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![native_attach, native_command])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            app_handle.state::<SessionHandle>().shutdown();
        }
    });
}
