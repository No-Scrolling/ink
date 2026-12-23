// Share the CLI's compiler so built-ins use the same format and debug information.
#[cfg(feature = "quickjs")]
#[path = "src/quickjs/bytecode/compiler.rs"]
mod compiler;

fn main() -> ink_error::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "quickjs")]
    {
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        for name in ["encoding", "host", "events", "data_views"] {
            let path = format!("src/{name}.js");
            println!("cargo:rerun-if-changed={path}");
            let source = std::fs::read_to_string(path)?;
            let bytecode = compiler::compile(&source, &format!("ink/{name}.js"))?;
            std::fs::write(output.join(format!("{name}.jsbc")), bytecode)?;
        }
        println!("cargo:rerun-if-changed=src/quickjs/bytecode/compiler.rs");
        println!("cargo:rerun-if-changed=src/magic.rs");
    }
    Ok(())
}
