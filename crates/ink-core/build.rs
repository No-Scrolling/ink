// A release names the groups of `ink-compiler/src/elements.json` which its app cannot use, and behind a dot the
// properties which no element of it can have.
fn main() {
    println!("cargo::rerun-if-env-changed=INK_WITHOUT");
    println!("cargo::rustc-check-cfg=cfg(ink_without, values(any()))");
    println!("cargo::rustc-check-cfg=cfg(ink_without_prop, values(any()))");
    for group in std::env::var("INK_WITHOUT").unwrap_or_default().split(',').filter(|group| !group.is_empty()) {
        match group.strip_prefix('.') {
            Some(prop) => println!("cargo::rustc-cfg=ink_without_prop=\"{prop}\""),
            None => println!("cargo::rustc-cfg=ink_without=\"{group}\""),
        }
    }
}
