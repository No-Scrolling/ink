## Rules

- Tests must protect an observable contract, catch a realistic defect and use independent expected results. Exercise the relevant production path; do not duplicate the implementation or mock the behaviour being tested.
- In a worktree, test with `bun run test changed`, which runs only the suites that the branch can break. Run it once, when the work is finished, and single tests until then.
- Do not add `conformance`, `test/random/run.ts` or whole suites with `INK_CHECK=1` to that unless asked. If a change affects how the language behaves, run `bun test/conformance/run.ts --every 20` as a sample. Whoever merges runs the full versions once, on the merged branch, so say in your report what you did not run.
- Start every other heavy command with `bun run turn`, such as `bun run turn cargo build` or `bun run turn bun test ./test/compiler/x.test.ts`. That covers builds, single tests and long scripts. It waits for a share of the processors, reuses Rust that other worktrees compiled, and stops a command after 15 minutes unless `--minutes` allows more. Run one at a time, and never load the computer on purpose. If tests time out while the load average is above the number of processors, wait and repeat only those tests.
- Use `emulator -avd Light_Phone_III -writable-system` for the emulator
- Before reporting a visual defect or changing rendering code, verify the saved screenshot by comparing pixels in the affected region. An image preview alone is not sufficient evidence. If the preview and file evidence disagree, investigate the inspection tooling first.
- When updating docs use the Cloudflare Style guide (https://developers.cloudflare.com/style-guide/)
- Use [ink export](docs/design-export.md) for actual routes or Ink compositions with repeatable fixtures. Freeze changing state and keep frames at 1080 × 1240 without scaling, added padding or borders.
- Use conventional commit prefixes (feat:, fix:, perf:, docs:, refactor:, test:, chore:) with an optional scope for the area, e.g. feat(cli):, fix(audio):. Common scopes: cli, compiler, runtime, renderer, android, template, or a package name (audio, lightos, files, …). Focus the message on why, not what.

If the user uses the tldraw plugin:

- Work on the user's open board and current page unless requested otherwise. Reuse frame names when updating images and preserve surrounding drawings.
- Keep flows to named frames and bound arrows unless additional text is requested. Use each arrow's own label and keep paths and labels clear of frames and other labels.
- Batch imports and layout changes, then fit the flow in the viewport. Verify the page and contents in a fresh board view and take a screenshot before reporting success.
- Return concise summaries without image data or full board snapshots.
