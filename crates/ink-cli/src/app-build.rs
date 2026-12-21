// Release builds link the app, compiled to C, into the native library.
fn main() {
    if std::env::var_os("CARGO_FEATURE_COMPILED").is_none() {
        return;
    }
    let source = "../../program/app.c";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new()
        .file(source)
        .opt_level_str("z")
        .debug(false)
        .warnings(false)
        .flags([
            "-w",
            "-fPIC",
            "-fvisibility=hidden",
            "-ffunction-sections",
            "-fdata-sections",
            "-fno-unwind-tables",
            "-fno-asynchronous-unwind-tables",
            "-ffp-contract=off",
            "-fno-ident",
        ])
        .compile("ink_program_app");
}
