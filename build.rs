//! Compiles the Objective-C in `src/native/` into the cargo build and links the
//! macOS frameworks it uses. OS interaction lives in those `.m` files; Rust
//! calls them through plain C functions.

use std::fs;

fn main() {
    println!("cargo:rerun-if-changed=src/native");

    let mut sources: Vec<_> = fs::read_dir("src/native")
        .expect("src/native exists")
        .map(|entry| entry.expect("readable dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "m"))
        .collect();
    sources.sort();

    cc::Build::new()
        .files(&sources)
        .include("src/native")
        .flag("-fobjc-arc")
        .flag("-fmodules")
        .flag("-Wno-deprecated-declarations")
        .flag("-Wno-unused-parameter")
        .warnings(true)
        .compile("native");

    // rustc drives the final link, so it won't add these automatically the way
    // clang does when it links .m files itself.
    println!("cargo:rustc-link-lib=objc");
    for framework in ["Cocoa", "ApplicationServices", "Carbon", "CoreGraphics", "IOKit"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
