# Ink's Porffor copy

Source: https://github.com/CanadaHonk/porffor at `728a70c372c220cd3ec22f6e274879825e5198c5`, licensed under MIT.

Only `compiler/` is kept. Ink supplies its own runtime modules and C entry points
from `crates/ink-runtime/program`, so Porffor's Node.js runtime, its command line,
and its uWebSockets and Ada integrations are left out.

After changing a file in `compiler/builtins`, regenerate `builtins_precompiled.js`
with `compiler/precompile.js`.

## Changes

None.
