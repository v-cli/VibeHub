fn main() {
    // Tauri embeds the native window/Dock icon at Rust build time. Explicitly
    // watch the generated icon files so `pnpm tauri dev` rebuilds after an icon
    // regeneration instead of continuing to use the previously embedded icon.
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=icons/icon.icns");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    // Embedded Atlas assets can be added or removed between candidate builds.
    if cfg!(all(
        feature = "atlas-candidate",
        feature = "custom-protocol"
    )) {
        println!("cargo:rerun-if-changed=../crates/vibehub-ui/dist");
    }
    tauri_build::build()
}
