//! Releases link the Vulkan functions they call by name, and one that is missing from `linked.rs`
//! aborts the app when it is first called.

use std::collections::BTreeSet;

fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let name = |character: char| character.is_alphanumeric() || character == '_';
    text.split(move |character| !name(character)).filter(|word| !word.is_empty()).map(|word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
}

#[test]
fn every_vulkan_function_the_renderer_calls_is_linked() {
    let linked: BTreeSet<_> = include_str!("../src/gpu/linked.rs")
        .lines()
        .filter_map(|line| line.trim().split_once(" = vk")?.0.into())
        .collect();
    assert!(linked.contains("cmd_draw"), "the lists in linked.rs could not be read");
    // `ash` has a method for each function, on the device or the instance. Extensions are apart.
    let source = include_str!("../src/gpu.rs");
    let found: Vec<_> = words(source).collect();
    let called: BTreeSet<_> = found
        .windows(2)
        .filter(|pair| matches!(pair[0].1, "device" | "d" | "instance"))
        .filter(|pair| {
            let (before, after) = (pair[0].0 + pair[0].1.len(), pair[1].0 + pair[1].1.len());
            source[before..pair[1].0].trim() == "." && source[after..].starts_with('(')
        })
        .map(|pair| pair[1].1)
        // Vulkan's are all of more than one word, unlike the renderer's own.
        .filter(|method| method.contains('_'))
        .collect();
    assert!(called.len() > 40, "found only {called:?}");
    let missing: Vec<_> = called.difference(&linked).collect();
    assert!(missing.is_empty(), "add these to linked.rs: {missing:?}");
}
