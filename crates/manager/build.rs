fn main() {
    // Both desktop programs put workerd and esbuild in the same folder, so they take turns.
    let turn = std::fs::File::create("../../binaries/.lock").expect("run scripts/prepare.mjs first");
    turn.lock().expect("wait for the other build script");
    // Listing the commands puts them behind capabilities/main.json, so no app window can call them.
    let commands = tauri_build::AppManifest::new().commands(&[
        "core", "stop", "forget", "move_storage", "open_window", "windows", "show_window", "picture", "place_window", "who_asks", "answer_microphone", "pick", "reveal", "browse", "visit",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands)).expect("build the manager");
}
