//! IPC surface for the settings/history window. Every command validates input and returns a
//! user-readable error string.

use std::sync::Arc;

use serde::Serialize;
use tauri::State;
use voxora_core::engines::download::CATALOG;
use voxora_core::mode::Mode;
use voxora_core::settings::Settings;
use voxora_core::store::{Dictation, LatencyStats};

use crate::engine::{Engine, EngineStatus};
use crate::{audio, hotkey, inject};

type E<'a> = State<'a, Arc<Engine>>;

#[tauri::command]
pub fn get_settings(engine: E<'_>) -> Settings {
    engine.settings()
}

#[tauri::command]
pub fn save_settings(engine: E<'_>, settings: Settings) -> Result<(), String> {
    engine.update_settings(settings)
}

/// The X on the live caption card (overlay window).
#[tauri::command]
pub fn close_preview(engine: E<'_>) {
    engine.close_preview();
}

#[tauri::command]
pub fn get_status(engine: E<'_>) -> EngineStatus {
    engine.status()
}

#[tauri::command]
pub fn list_devices() -> Vec<String> {
    audio::input_devices()
}

#[tauri::command]
pub fn list_keys() -> Vec<&'static str> {
    hotkey::KEYS.iter().map(|(n, _)| *n).collect()
}

#[tauri::command]
pub fn history(engine: E<'_>, query: String, limit: usize, offset: usize) -> Result<Vec<Dictation>, String> {
    engine.store(|s| s.search(query.trim(), limit.min(500), offset)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn history_delete(engine: E<'_>, id: i64) -> Result<(), String> {
    engine.store(|s| s.delete(id)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn history_clear(engine: E<'_>) -> Result<(), String> {
    engine.forget_unsaved();
    engine.store(|s| s.clear()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn stats(engine: E<'_>) -> Result<LatencyStats, String> {
    engine.store(|s| s.stats(500)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    inject::set_text(&text, false)
}

#[tauri::command]
pub async fn reprocess(engine: E<'_>, id: i64, mode: Mode) -> Result<String, String> {
    engine.reprocess(id, mode).await
}

#[derive(Serialize)]
pub struct AssetInfo {
    id: &'static str,
    label: &'static str,
    bytes: u64,
}

#[tauri::command]
pub fn catalog() -> Vec<AssetInfo> {
    CATALOG.iter().map(|a| AssetInfo { id: a.id, label: a.label, bytes: a.bytes }).collect()
}

#[tauri::command]
pub async fn install(engine: E<'_>) -> Result<(), String> {
    let e = engine.inner().clone();
    e.install().await
}

#[tauri::command]
pub fn setup_plan(engine: E<'_>) -> crate::engine::SetupPlan {
    engine.setup_plan()
}

#[tauri::command]
pub fn quit(app: tauri::AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn restart_engines(engine: E<'_>) {
    engine.stop_engines();
    engine.start_engines();
}

#[tauri::command]
pub async fn try_graphics_card(engine: E<'_>) -> Result<String, String> {
    let e = engine.inner().clone();
    e.try_graphics_card().await
}

/// `address`: what the window shows, so a key never goes to a server the user did not see.
#[tauri::command]
pub async fn save_api_key(engine: E<'_>, address: String, key: String) -> Result<String, String> {
    let e = engine.inner().clone();
    e.save_api_key(&address, key).await
}

#[tauri::command]
pub async fn remove_api_key(engine: E<'_>) -> Result<(), String> {
    let e = engine.inner().clone();
    e.remove_api_key().await
}

#[tauri::command]
pub async fn check_api(engine: E<'_>) -> Result<String, String> {
    let e = engine.inner().clone();
    e.check_api().await
}

#[tauri::command]
pub fn set_paused(app: tauri::AppHandle, paused: bool) {
    hotkey::set_paused(paused);
    crate::tray::refresh(&app);
}

#[tauri::command]
pub fn request_permission() {
    hotkey::request_permission();
}

/// Open one of Voxora's own pages in the browser. The window can only name them, never pass an address.
#[tauri::command]
pub fn open_link(which: String) -> Result<(), String> {
    let url = match which.as_str() {
        "update" => "https://github.com/ParshvCrafts/Voxora/releases/latest",
        "report" => "https://github.com/ParshvCrafts/Voxora/issues/new/choose",
        "privacy" => "https://github.com/ParshvCrafts/Voxora/blob/main/PRIVACY.md",
        "groq-keys" => "https://console.groq.com/keys",
        "openai-keys" => "https://platform.openai.com/api-keys",
        "apps" if cfg!(windows) => "ms-settings:appsfeatures",
        "webview2" => "https://go.microsoft.com/fwlink/p/?LinkId=2124703",
        "microphone" if cfg!(windows) => "ms-settings:privacy-microphone",
        _ => return Err("unknown link".into()),
    };
    let opener = if cfg!(windows) { "explorer.exe" } else { "open" };
    std::process::Command::new(opener).arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_folder(engine: E<'_>, which: String) -> Result<(), String> {
    let p = match which.as_str() {
        "logs" => &engine.paths.logs,
        "data" => &engine.paths.root,
        _ => return Err("unknown folder".into()),
    };
    let _ = std::fs::create_dir_all(p);
    let opener = if cfg!(windows) { "explorer.exe" } else { "open" };
    std::process::Command::new(opener).arg(p).spawn().map(|_| ()).map_err(|e| e.to_string())
}
