fn main() {
    // Both desktop programs put workerd and esbuild in the same folder, so they take turns.
    let turn = std::fs::File::create("../../binaries/.lock").expect("run scripts/prepare.mjs first");
    turn.lock().expect("wait for the other build script");
    tauri_build::build()
}
