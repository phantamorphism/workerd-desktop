fn main() {
    // Listing the commands puts them behind capabilities/main.json, so no app window can call them.
    let commands = tauri_build::AppManifest::new().commands(&[
        "apps", "look", "add", "create", "forget", "read", "check", "write", "start", "stop", "open_window", "logs", "memory",
        "secrets", "set_secret", "delete_secret", "storage", "generated", "pick_folder",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands)).expect("build the manager");
}
