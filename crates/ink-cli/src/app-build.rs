// Release builds link the app's program, compiled to C, into the native library.
use std::{env, path::PathBuf};

fn main() {
    // `scripts/app-size.ts` reads this to say where the library's bytes come from.
    println!("cargo:rerun-if-env-changed=INK_LINK_MAP");
    if let Some(map) = env::var_os("INK_LINK_MAP") {
        println!("cargo:rustc-link-arg=-Wl,-Map={}", map.display());
    }
    if env::var_os("CARGO_FEATURE_COMPILED").is_none() {
        return;
    }
    // Android's unwinder reads `.eh_frame` without the index, which only speeds lookups up.
    println!("cargo:rustc-link-arg=-Wl,--no-eh-frame-hdr");
    // Says which symbols belong to a crash.
    println!("cargo:rustc-link-arg=-Wl,--build-id=fast");
    // Lets strings share their tails.
    println!("cargo:rustc-link-arg=-Wl,-O2");
    let program = PathBuf::from("../../program/app.c");
    println!("cargo:rerun-if-changed={}", program.display());
    let mut build = cc::Build::new();
    // A program keeps its instance and heap in these, so no C of the library may use them.
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
        build.flags(["-ffixed-x27", "-ffixed-x28"]);
    }
    build
        .file(program)
        .opt_level_str("s")
        .flags([
            "-w",
            "-fvisibility=hidden",
            "-fno-unwind-tables",
            "-fno-asynchronous-unwind-tables",
            "-ffp-contract=off",
            // Casts of numbers that no integer can hold are otherwise undefined.
            "-fno-strict-float-cast-overflow",
            // The runtime says itself what is worth copying into its callers.
            "-mllvm",
            "-inline-threshold=10",
            // Shared fragments barely compress and slow every call down.
            "-mno-outline",
            "-fno-ident",
            "-gline-tables-only",
        ])
        .compile("ink_program");
    println!("cargo:rustc-link-lib=icu");
}
