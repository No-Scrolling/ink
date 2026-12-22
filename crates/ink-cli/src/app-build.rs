// Release builds link the app's programs, compiled to C, into the native library.
use std::{env, fs, path::PathBuf};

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
    // Lets strings share their tails.
    println!("cargo:rustc-link-arg=-Wl,-O2");
    let directory = PathBuf::from("../../program");
    // Watching the directory notices a program which was added or removed.
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut build = cc::Build::new();
    let mut worker = "0";
    let mut table = String::from("typedef struct InkProgram InkProgram;\n");
    // An app may have no worker or overlay.
    for name in ["app", "worker", "overlay"] {
        let source = directory.join(format!("{name}.c"));
        if !source.is_file() {
            continue;
        }
        build.file(source);
        if name == "worker" {
            table.push_str("extern const InkProgram ink_program_worker;\n");
            worker = "&ink_program_worker";
        }
    }
    // The Android host reads this, so that it can report a missing worker.
    table.push_str(&format!("const InkProgram *const ink_worker = {worker};\n"));
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("programs.c");
    fs::write(&path, table).unwrap();
    // A program keeps its instance and heap in these, so no C of the library may use them.
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
        build.flags(["-ffixed-x27", "-ffixed-x28"]);
    }
    build
        .file(path)
        .opt_level_str("z")
        .flags([
            "-w",
            "-fvisibility=hidden",
            "-fno-unwind-tables",
            "-fno-asynchronous-unwind-tables",
            "-ffp-contract=off",
            // Shared fragments barely compress and slow every call down.
            "-mno-outline",
            "-fno-ident",
        ])
        .compile("ink_programs");
}
