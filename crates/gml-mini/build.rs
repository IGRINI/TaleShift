fn main() {
    let manifest =
        tauri_build::AppManifest::new().commands(&["connect", "server_hint", "mini_window"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("TaleShift Mini configuration");
}
