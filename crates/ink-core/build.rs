// A release names the groups of `ink-compiler/src/elements.json` which its app cannot use.
fn main() {
    println!("cargo::rerun-if-env-changed=INK_WITHOUT");
    println!("cargo::rustc-check-cfg=cfg(ink_without, values(any()))");
    for group in std::env::var("INK_WITHOUT").unwrap_or_default().split(',').filter(|group| !group.is_empty()) {
        println!("cargo::rustc-cfg=ink_without=\"{group}\"");
    }
}
