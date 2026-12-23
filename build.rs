//! Puts the picture into the programs, so that files and shortcuts show it. `icon.res` was made
//! from `icon.rc` with `rc /fo icon.res icon.rc`, so that building does not need that tool.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.res");
    println!("cargo:rustc-link-arg-bins={}/assets/icon.res", std::env::var("CARGO_MANIFEST_DIR").unwrap());
}
