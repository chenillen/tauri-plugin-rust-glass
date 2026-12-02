fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_rust_glass::Builder::new().build())
        .run(tauri::generate_context!())
        .expect("error while running demo application");
}
