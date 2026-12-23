use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=src/shader.wgsl");

    let source = fs::read_to_string("src/shader.wgsl").expect("failed to read Ink shader");
    let module = naga::front::wgsl::parse_str(&source).expect("failed to parse Ink shader");
    let mut options = naga::back::spv::Options::default();
    options.flags.remove(
        naga::back::spv::WriterFlags::ADJUST_COORDINATE_SPACE | naga::back::spv::WriterFlags::DEBUG,
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is unavailable"));
    // The Light Phone's driver refuses a module with two entry points for one stage, so each pipeline
    // has its own. They are written as words, which Vulkan takes as they are.
    for pipeline in ["quad", "text", "line"] {
        let mut module = module.clone();
        module.entry_points.retain(|entry| entry.name.starts_with(pipeline));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("failed to validate Ink shader");
        let words = naga::back::spv::write_vec(&module, &info, &options, None)
            .expect("failed to compile Ink shader to SPIR-V");
        fs::write(output.join(format!("{pipeline}.rs")), format!("&{words:?}"))
            .expect("failed to write Ink SPIR-V");
    }
}
