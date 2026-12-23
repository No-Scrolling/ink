// Release builds link the app's program, compiled to C, into the native library.
use std::{env, path::PathBuf, process::Command};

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
    // Packs the relocations RELR cannot express, which Android reads from API 23.
    println!("cargo:rustc-link-arg=-Wl,--pack-dyn-relocs=android+relr");
    // Lets strings share their tails.
    println!("cargo:rustc-link-arg=-Wl,-O2");
    // Rust's linker puts functions which are alike next to each other, where they compress better,
    // and keeps one of those which are the same. The NDK's is too old to.
    if let Some(linker) = rust_linker() {
        println!("cargo:rustc-link-arg=--ld-path={}", linker.display());
        println!("cargo:rustc-link-arg=-Wl,--bp-compression-sort=both,--icf=all");
    }
    let program = PathBuf::from("../../program/app.c");
    println!("cargo:rerun-if-changed={}", program.display());
    let mut build = cc::Build::new();
    // A program keeps its instance and heap in these, so no C of the library may use them.
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
        build.flags(["-ffixed-x27", "-ffixed-x28", "-mtune=cortex-a78"]);
    }
    build
        .file(program)
        .opt_level_str("s")
        .flags([
            "-w",
            "-fvisibility=hidden",
            "-fno-unwind-tables",
            "-fno-asynchronous-unwind-tables",
            "-fomit-frame-pointer",
            // The Light Phone's fast cores reorder instructions themselves. Left as they are
            // chosen, the same steps come out as the same bytes.
            "-mllvm",
            "-enable-post-misched=0",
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
    // Named before Rust's own copies of these functions, which are larger and slower.
    println!("cargo:rustc-link-lib=m");
}

/// The linker which comes with `rustc`, unless whoever packaged it left that out.
fn rust_linker() -> Option<PathBuf> {
    let output = Command::new(env::var_os("RUSTC")?).args(["--print", "sysroot"]).output().ok()?;
    let sysroot = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
    let linker = sysroot.join("lib/rustlib").join(env::var_os("HOST")?).join("bin/gcc-ld/ld.lld");
    linker.is_file().then_some(linker)
}
