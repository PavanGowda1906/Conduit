# Bundled fonts (Linux)

The Linux app loads these fonts for its own process only (fontconfig app fonts,
`linux/conduit-gtk/src/design/fonts.rs`); nothing is installed system-wide. Three live here, two are
shared with the macOS and Android apps in `macos/Conduit/Resources/Fonts/`. No Apple font (SF Pro,
SF Mono, New York) is bundled, downloaded or referenced; Inter gives the neutral, SF-like look.

| File | Where | Family | Licence | Notice |
|---|---|---|---|---|
| `InterVariable.ttf` | here | Inter Variable (variable: opsz 14-32, wght 100-900), the default UI face | OFL-1.1 | `OFL-Inter.txt` |
| `GoogleSansFlex.ttf` | here | Google Sans Flex (variable: ROND, opsz, slnt, wdth, wght), a UI choice | OFL-1.1 | `OFL-GoogleSansFlex.txt` |
| `GoogleSansCode.ttf` | here | Google Sans Code (variable: wght), numerals, codes and paths | OFL-1.1 | `OFL-GoogleSansCode.txt` |
| `MaterialSymbolsRounded.ttf` | macOS resources | Material Symbols Rounded (variable: FILL, wght, GRAD, opsz) | Apache-2.0 | `LICENSE-MaterialSymbols-Apache-2.0.txt` |
| `PlusJakartaSans.ttf` | macOS resources | Plus Jakarta Sans, a UI choice | OFL-1.1 | `OFL-PlusJakartaSans.txt` |

`InterVariable.ttf` and `OFL-Inter.txt` (the release's `LICENSE.txt`) are unmodified from the
official Inter 4.1 release, `https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip`
(zip sha256 `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`; font sha256
`4989b125924991b90d05b2d16e0e388c48f7d5bb8b30539bbf9c755278d0ccaf`). `fc-scan` reports family
"Inter Variable", font version 4.1 (262210), variable. Inter has no Reserved Font Name.

The Google Sans files are the unmodified variable fonts from the `google/fonts` repository
(`ofl/googlesansflex/GoogleSansFlex[ROND,opsz,slnt,wdth,wght].ttf`,
`ofl/googlesanscode/GoogleSansCode[wght].ttf`), renamed without the axis suffix. "Google Sans" is a
reserved font name: see `TRADEMARKS-GoogleSans.md`. Do not modify or subset them under that name.

Lookup order at runtime: each directory in `$CONDUIT_FONT_DIR` (colon-separated),
`/usr/share/conduit/fonts`, `/usr/local/share/conduit/fonts`, then (debug builds) this directory and
the macOS resource directory. Packages install the five `.ttf` files to `/usr/share/conduit/fonts/`
and the licence files to the package's licence directory. The interface face is a setting
(Settings > Interface font, `Settings.extra["ui_font"]`: `inter`, `google-sans-flex`,
`plus-jakarta-sans` or `system:<family>`). Missing fonts fall back per role: the chosen face to
Inter to Cantarell to `sans-serif`; Google Sans Code to the system monospace; Material Symbols to
Adwaita symbolic icons.
