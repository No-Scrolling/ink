# Ink's ttf-parser patch

Source: ttf-parser 0.25.1 from crates.io, licensed under MIT or Apache-2.0.

`parse_float` in `src/tables/cff/dict.rs` reads a CFF real itself instead of
calling `str::parse`, which was the only thing keeping core's decimal parser and
its 10 KB table in release apps. Its tests are in the same file. The manifest
drops the examples, tests and development dependencies, which are not vendored.
It also allows upstream's warnings, which a registry crate would hide.
