//! Takes the helpers for the phone in when their `build.sh` has made them (that needs an Android SDK). Without
//! them everything builds the same: the mouse goes through scrcpy's server, and calls keep to the phone.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    for (cfg, jar) in [("mouse_helper", "helper/conduit-mouse.jar"), ("call_helper", "call-helper/conduit-call.jar")] {
        println!("cargo::rustc-check-cfg=cfg({cfg})");
        let files = [jar.to_owned(), format!("{jar}.sha256")];
        for f in &files {
            println!("cargo::rerun-if-changed={f}");
        }
        if files.iter().all(|f| std::path::Path::new(f).is_file()) {
            println!("cargo::rustc-cfg={cfg}");
        }
    }
}
