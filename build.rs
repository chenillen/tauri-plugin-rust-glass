const COMMANDS: &[&str] = &["open", "post", "close", "show", "hide"];

fn main() {
    let target = std::env::var("TARGET").expect("TARGET is set for build scripts");
    println!("cargo:rustc-env=HOST_TARGET_TRIPLE={target}");
    tauri_plugin::Builder::new(COMMANDS).build();
}
