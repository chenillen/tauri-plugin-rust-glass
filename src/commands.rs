//! Tauri command wrappers over the process machinery.

use tauri::{AppHandle, Runtime};

use crate::process::GlassState;
use rust_glass_ipc::HostInput;

#[tauri::command]
pub(crate) async fn open<R: Runtime>(
    app: AppHandle<R>,
    scene: String,
    payload: Option<serde_json::Value>,
) -> Result<String, String> {
    use tauri::Manager;
    let state = app.state::<GlassState<R>>();
    state.open(&app, &scene, payload.unwrap_or(serde_json::Value::Null)).await
}

#[tauri::command]
pub(crate) fn post<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    data: serde_json::Value,
) -> Result<(), String> {
    use tauri::Manager;
    app.state::<GlassState<R>>().send(&id, &HostInput::message(data))
}

#[tauri::command]
pub(crate) fn close<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    use tauri::Manager;
    app.state::<GlassState<R>>().send(&id, &HostInput::close())
}

#[tauri::command]
pub(crate) fn show<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    use tauri::Manager;
    app.state::<GlassState<R>>().send(&id, &HostInput::show())
}

#[tauri::command]
pub(crate) fn hide<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    use tauri::Manager;
    app.state::<GlassState<R>>().send(&id, &HostInput::hide())
}
