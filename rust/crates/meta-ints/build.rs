//! Writes the kernels for two-electron integrals over s, p and d shells, with at most one f shell.

mod codegen;

use std::path::Path;
use std::{env, fs};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=codegen");
    let folder = env::var("OUT_DIR").expect("cargo sets OUT_DIR for build scripts");
    fs::write(Path::new(&folder).join("kernels.rs"), codegen::kernels())
        .expect("the build folder is writable");
}
