use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=src/shader.wgsl");

    let source = fs::read_to_string("src/shader.wgsl").expect("failed to read Ink shader");
    let module = naga::front::wgsl::parse_str(&source).expect("failed to parse Ink shader");
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator.validate(&module).expect("failed to validate Ink shader");
    let mut options = naga::back::spv::Options::default();
    options.flags.remove(
        naga::back::spv::WriterFlags::ADJUST_COORDINATE_SPACE | naga::back::spv::WriterFlags::DEBUG,
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is unavailable"));
    // SPIR-V emission alone retains helpers from unrelated entry points.
    for entry in &module.entry_points {
        let mut stage = module.clone();
        stage.entry_points.retain(|other| other.name == entry.name);
        naga::compact::compact(&mut stage, naga::compact::KeepUnused::No);
        let info = validator.validate(&stage).expect("invalid compacted Ink shader");
        let pipeline = naga::back::spv::PipelineOptions {
            shader_stage: entry.stage,
            entry_point: entry.name.clone(),
        };
        let words = naga::back::spv::write_vec(&stage, &info, &options, Some(&pipeline))
            .expect("failed to compile Ink shader to SPIR-V");
        let bytes: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
        fs::write(output.join(format!("{}.spv", entry.name)), bytes)
            .expect("failed to write Ink SPIR-V");
    }
}
