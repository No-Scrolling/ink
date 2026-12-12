# Public Sans

Ink draws text in the device's default sans-serif font. Public Sans is the fallback where that font is unavailable or variable: the Android emulator, `ink web`, `ink export` and host tests.

Source: [Google Fonts Public Sans](https://github.com/google/fonts/tree/main/ofl/publicsans), version 2.001.

- `PublicSans-Regular.ttf`: SHA-256 `c90eb75f0501c311d8ca73725c741bf1262bd99d3fcef444f49aa98bb4118674`
- `PublicSans-Light.ttf`: SHA-256 `0851991586c26d7e076c0fc8002fbe27c34f686558f4cf7118d3fc01fc3281da`. Instanced from `PublicSans[wght].ttf` (commit `37caf657942042c2de8f5f11d9d6866a1b689b84`) with fontTools: `instantiateVariableFont(font, {"wght": 300}, updateFontNames=True, overlap=OverlapMode.REMOVE)`.

Both are distributed under the SIL Open Font Licence in `../licenses/Public-Sans-OFL.txt`.

## Android subsets

For standalone screens that only display ASCII text, Ink bundles the printable ASCII characters and the ellipsis used to truncate labels. To regenerate both subsets, run this command from the repository root.

```sh
for weight in Regular Light; do
  uv run --no-project --with fonttools==4.69.1 pyftsubset "assets/fonts/PublicSans-$weight.ttf" \
    --output-file="assets/fonts/PublicSans-$weight-ASCII.ttf" \
    --unicodes=U+0020-007E,U+2026 --no-hinting --layout-features='' --legacy-kern --notdef-outline
done
```
