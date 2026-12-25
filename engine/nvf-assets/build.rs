//! `apple_metal` on macOS and iOS, as in nvforever's build.rs (docs/design/apple-platforms.md):
//! the bindless slab limits of the materials follow Bevy's Apple limit.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(apple_metal)");
    if matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("macos" | "ios")) {
        println!("cargo::rustc-cfg=apple_metal");
    }
}
