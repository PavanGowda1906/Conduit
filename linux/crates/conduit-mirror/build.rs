//! Takes the mouse helper in when `helper/build.sh` has made it (that needs an Android SDK). Without it
//! everything builds the same and the mouse goes through scrcpy's server.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(mouse_helper)");
    println!("cargo::rerun-if-changed=build.rs");
    let files = ["helper/conduit-mouse.jar", "helper/conduit-mouse.jar.sha256"];
    for f in files {
        println!("cargo::rerun-if-changed={f}");
    }
    if files.iter().all(|f| std::path::Path::new(f).is_file()) {
        println!("cargo::rustc-cfg=mouse_helper");
    }
}
