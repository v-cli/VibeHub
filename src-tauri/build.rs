fn main() {
    // Tauri embeds the native window/Dock icon at Rust build time. Explicitly
    // watch the generated icon files so `pnpm tauri dev` rebuilds after an icon
    // regeneration instead of continuing to use the previously embedded icon.
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=icons/icon.icns");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build()
}
