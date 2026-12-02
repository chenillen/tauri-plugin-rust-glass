//! Tauri command wrappers over the process machinery.

use tauri::{AppHandle, Manager, Runtime};

use crate::error::Result;
use crate::state::GlassState;
use rust_glass_ipc::HostInput;

#[tauri::command]
pub(crate) async fn open<R: Runtime>(
    app: AppHandle<R>,
    scene: String,
    payload: Option<serde_json::Value>,
) -> Result<String> {
    let state = app.state::<GlassState<R>>();
    state
        .open(&app, &scene, payload.unwrap_or(serde_json::Value::Null))
        .await
}

fn send<R: Runtime>(app: &AppHandle<R>, id: &str, msg: HostInput) -> Result<()> {
    app.state::<GlassState<R>>().send(id, &msg)
}

#[tauri::command]
pub(crate) fn post<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    data: serde_json::Value,
) -> Result<()> {
    send(&app, &id, HostInput::message(data))
}

#[tauri::command]
pub(crate) fn close<R: Runtime>(app: AppHandle<R>, id: String) -> Result<()> {
    send(&app, &id, HostInput::close())
}

#[tauri::command]
pub(crate) fn show<R: Runtime>(app: AppHandle<R>, id: String) -> Result<()> {
    send(&app, &id, HostInput::show())
}

#[tauri::command]
pub(crate) fn hide<R: Runtime>(app: AppHandle<R>, id: String) -> Result<()> {
    send(&app, &id, HostInput::hide())
}
