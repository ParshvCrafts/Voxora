//! Voxora desktop app: tray, overlay, settings window, and the OS integration (Win32 or
//! macOS) around the platform-neutral `voxora-core` pipeline.
//!
//! The four OS modules share one API; macOS builds swap in the files under `src/mac/`.

mod audio;
mod commands;
mod engine;
#[cfg_attr(target_os = "macos", path = "mac/hotkey.rs")]
mod hotkey;
#[cfg_attr(target_os = "macos", path = "mac/inject.rs")]
mod inject;
mod package;
#[cfg(windows)]
mod parakeet;
mod secrets;
#[cfg_attr(target_os = "macos", path = "mac/target.rs")]
mod target;
mod tray;
mod trial;
#[cfg_attr(target_os = "macos", path = "mac/winutil.rs")]
mod winutil;

use std::sync::Arc;

use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

use crate::engine::{Engine, Paths};
use voxora_core::settings::Settings;

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn autostart_sync(app: &AppHandle, s: &Settings) {
    let enabled = s.autostart;
    #[cfg(windows)]
    if package::is_store() {
        // The setup page shows this switch; until setup is done nobody has agreed to it.
        return package::set_autostart(enabled && s.onboarded);
    }
    let al = app.autolaunch();
    let current = al.is_enabled().unwrap_or(false);
    let res = match (enabled, current) {
        (true, false) => al.enable(),
        (false, true) => al.disable(),
        _ => Ok(()),
    };
    if let Err(e) = res {
        tracing::warn!("autostart update failed: {e}");
    }
}

fn init_logging(paths: &Paths) -> tracing_appender::non_blocking::WorkerGuard {
    let _ = std::fs::create_dir_all(&paths.logs);
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .max_log_files(7)
        .filename_prefix("voxora")
        .filename_suffix("log")
        .build(&paths.logs)
        .expect("log directory is writable");
    let (writer, guard) = tracing_appender::non_blocking(file);
    let filter = tracing_subscriber::EnvFilter::try_from_env("VOXORA_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(writer).with_ansi(false).init();
    guard
}

/// Before the Store version starts: the installer version must not run beside it, and what it saved
/// comes along once. Returns false if this version should not start.
#[cfg(windows)]
fn prepare_store_version(paths: &Paths, at_login: bool) -> bool {
    // Set once the user moved here from the installer version.
    let moved = paths.root.join("moved-here");
    if !package::replace_running_installer_version(at_login, &moved) {
        tracing::info!("the installer version keeps running; not starting");
        return false;
    }
    let Some(old) = engine::installer_folder() else { return true };
    match voxora_core::takeover::take_over(&old, &paths.root) {
        Ok(None) => true,
        Ok(Some(missed)) => {
            let _ = std::fs::write(&moved, "");
            tracing::info!(?missed, "took over history, settings and models from the installer version");
            true
        }
        Err(e) => {
            // Starting anyway would begin an empty history, and the old one would never come along.
            tracing::error!("takeover from the installer version: {e}");
            package::tell(&format!(
                "Voxora could not copy your history and settings from the version you had before. Nothing is lost: \
                 they are still in\n{}\n\nStart Voxora again to retry. If it keeps failing, please report it.\n\n({e})",
                old.display()
            ));
            false
        }
    }
}

pub fn run() {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().is_some_and(|a| a == parakeet::ROLE) {
            std::process::exit(parakeet::main(&args));
        }
    }
    let paths = Paths::new();
    let _log_guard = init_logging(&paths);
    tracing::info!("Voxora {} starting", env!("CARGO_PKG_VERSION"));
    let minimized = std::env::args().any(|a| a == "--minimized");
    #[cfg(windows)]
    let minimized = minimized || (package::is_store() && package::started_at_login());
    // The installer brings this part of Windows along, the Store cannot. Without it there is no window.
    #[cfg(windows)]
    if let Err(e) = tauri::webview_version() {
        tracing::error!("no WebView2: {e}");
        if minimized {
            return; // not at every login
        }
        package::tell(
            "Voxora needs Microsoft Edge WebView2 to show its window, and this PC does not have it. Microsoft's free \
             download opens now. Install it, then start Voxora again.",
        );
        let _ = commands::open_link("webview2".into());
        return;
    }
    #[cfg(windows)]
    if package::is_store() && !prepare_store_version(&paths, minimized) {
        return;
    }

    tauri::Builder::default()
        // Voxora uses no raw device events. With tao's default (raw keyboard input registered
        // while a Voxora window has focus), Windows skips our low-level hook for key-downs aimed
        // at our own windows, so the dictation key did nothing inside Voxora.
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Two versions installed, both started by Windows at login: no reason for a window.
            if !args.iter().any(|a| a == "--minimized") {
                show_main(app);
            }
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .setup(move |app| {
            // Menu bar app: no Dock icon, and showing the HUD never activates Voxora.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            winutil::reap_orphans();
            let handle = app.handle().clone();
            let (engine, rx) = Engine::new(handle.clone());
            app.manage(engine.clone());
            // Windows are declared with `create: false` and built only now: a fast WebView would
            // otherwise call commands before the engine state above is managed (seen in release).
            for cfg in app.config().app.windows.clone() {
                tauri::WebviewWindowBuilder::from_config(&handle, &cfg)?.build()?;
            }

            if let Some(ov) = app.get_webview_window("overlay") {
                winutil::make_overlay(&ov);
            }
            let s = engine.settings();
            hotkey::install(engine.hotkey_sink(), &s.hotkey);
            engine.spawn_loop(rx);
            tray::create(&handle)?;
            autostart_sync(&handle, &s);
            #[cfg(windows)]
            if package::is_store() {
                package::ask_for_microphone();
            }
            engine.watch_for_updates();
            engine.connect_cloud();
            engine.start_engines();
            let lost_history = engine.status().history_problem.is_some();
            if !minimized || !s.onboarded || !engine.missing_assets().is_empty() || lost_history {
                show_main(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the settings window keeps Voxora running in the tray.
            if window.label() == "main"
                && let WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::get_status,
            commands::close_preview,
            commands::list_devices,
            commands::list_keys,
            commands::history,
            commands::history_delete,
            commands::history_clear,
            commands::stats,
            commands::copy_text,
            commands::reprocess,
            commands::catalog,
            commands::install,
            commands::restart_engines,
            commands::try_graphics_card,
            commands::save_api_key,
            commands::remove_api_key,
            commands::check_api,
            commands::set_paused,
            commands::open_folder,
            commands::request_permission,
            commands::quit,
            commands::setup_plan,
            commands::open_link,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Voxora")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                inject::finish();
                app.state::<Arc<Engine>>().stop_engines();
            }
        });
}
