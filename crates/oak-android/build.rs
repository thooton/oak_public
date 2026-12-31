//! The version stamp, made as the desktop binaries' is.
#[path = "../oak-app/build/version.rs"]
mod version;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    version::set();
}
