#[cfg(any(target_arch = "wasm32", test))]
mod route;

#[cfg(any(target_arch = "wasm32", test))]
mod brief;

#[cfg(any(target_arch = "wasm32", test))]
mod read_slot;

#[cfg(target_arch = "wasm32")]
mod atlas;

#[cfg(target_arch = "wasm32")]
mod browser;

#[cfg(target_arch = "wasm32")]
mod catalog;

#[cfg(target_arch = "wasm32")]
mod directory;
#[cfg(target_arch = "wasm32")]
mod overview;

#[cfg(target_arch = "wasm32")]
mod registration;

#[cfg(target_arch = "wasm32")]
mod hub_create;
#[cfg(target_arch = "wasm32")]
mod hub_profiles;
#[cfg(target_arch = "wasm32")]
mod hub_unlink;
#[cfg(target_arch = "wasm32")]
mod metadata;
#[cfg(target_arch = "wasm32")]
mod pair_details;
#[cfg(target_arch = "wasm32")]
mod profile_create;
#[cfg(target_arch = "wasm32")]
mod relocation;

#[cfg(target_arch = "wasm32")]
mod visibility;

#[cfg(target_arch = "wasm32")]
mod handoff;

#[cfg(target_arch = "wasm32")]
mod exclude;

#[cfg(any(target_arch = "wasm32", test))]
mod handoff_flow;

#[cfg(target_arch = "wasm32")]
fn main() {
    leptos::mount::mount_to_body(browser::App);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("Build the Atlas UI for wasm32-unknown-unknown with Trunk.");
}
