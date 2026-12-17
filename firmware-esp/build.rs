//! Links with esp-hal's `linkall.x` and refuses to build if the X4 flash layout is inconsistent
//! (the firmware asserts the same at compile time).

use syncmark_core::layout;

fn main() {
    if let Err(why) = layout::X4.check() {
        panic!("Xteink X4 flash layout: {why}");
    }
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=../crates/syncmark-core/src/layout.rs");
    println!("cargo::rustc-link-arg-bins=-Tlinkall.x");
}
