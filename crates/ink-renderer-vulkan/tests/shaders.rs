//! The Light Phone's driver refuses a module with two entry points for one stage, and then no app draws
//! anything. The emulator's driver takes such a module.

const MODULES: [&[u32]; 3] = [
    include!(concat!(env!("OUT_DIR"), "/quad.rs")),
    include!(concat!(env!("OUT_DIR"), "/text.rs")),
    include!(concat!(env!("OUT_DIR"), "/line.rs")),
];

#[test]
fn a_shader_module_has_one_entry_point_for_each_stage() {
    const HEADER: usize = 5;
    const ENTRY_POINT: u32 = 15;
    const VERTEX: u32 = 0;
    const FRAGMENT: u32 = 4;
    for module in MODULES {
        let mut stages = Vec::new();
        let mut at = HEADER;
        while at < module.len() {
            if module[at] & 0xffff == ENTRY_POINT {
                stages.push(module[at + 1]);
            }
            at += (module[at] >> 16) as usize;
        }
        assert_eq!(stages, [VERTEX, FRAGMENT]);
    }
}
