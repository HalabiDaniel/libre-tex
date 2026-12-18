# LibreTeX

A free, open source LaTeX editor and compiler for Windows, written in Rust.
One executable, no installation, no TeX distribution and no internet
connection needed. It is a lightweight offline alternative to Overleaf and
to the big desktop LaTeX setups.

- **Smart editor:** syntax highlighting, autocompletion for commands,
  environments, `\ref`/`\cite` keys, packages and image paths,
  `\begin{…}` → `\end{…}` completion, auto-closing brackets and `$`,
  comment toggling, find and replace, line numbers.
- **Instant preview:** documents are recompiled as you type, with an
  embedded TeX engine, and the PDF is shown next to the source. Errors and
  warnings go to a Problems list you can click to jump to the line.
- **Projects:** open a folder and work with subfolders, many `.tex` files,
  bibliographies and images. Create, rename, move (drag and drop), import
  and delete files from the sidebar. The main document is detected
  automatically (`% !TEX root = …` is honoured) and can be changed.

LibreTeX deliberately has **no** AI features, **no** accounts or sign-up and
**no** backup or sync service. Your files stay where you put them.

## Getting started

1. Download `LibreTeX.exe` and run it. There is nothing to install.
2. **File → Open project folder…** (Ctrl+O) and pick the folder of your
   project, or **File → New project…** to start from a template.
3. Edit. The preview updates a moment after you stop typing; press
   Ctrl+Enter or F5 to compile right away.

The first compile takes a few seconds longer, because the LaTeX format is
built once and cached.

### Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+O | Open project folder |
| Ctrl+N | New file |
| Ctrl+S / Ctrl+Shift+S | Save / save all |
| Ctrl+W | Close tab |
| Ctrl+Tab | Next tab |
| Ctrl+F | Find and replace |
| Ctrl+Enter, F5 | Compile |
| Ctrl+Space | Show completions |
| Ctrl+/ | Toggle comment |
| Ctrl+B / Ctrl+I | Wrap the selection in `\textbf{}` / `\textit{}` |
| Tab / Shift+Tab | Indent / outdent |
| Ctrl + / Ctrl − | Editor font size |

### Settings and portable mode

Settings are stored in `%APPDATA%\LibreTeX\settings.toml` and the format
cache in `%LOCALAPPDATA%\LibreTeX`. To run LibreTeX from a USB stick
without touching the user profile, put an empty file named
`libretex.portable` next to `LibreTeX.exe`: settings and cache then live
next to the executable.

## What is included

LibreTeX embeds [Tectonic](https://tectonic-typesetting.github.io/), a
self-contained XeTeX-based engine, and a curated **offline package bundle**
of about 3,500 files (48 MB compressed) taken from TeX Live. It covers:

- classes: `article`, `report`, `book`, `letter`, `beamer` (with its
  themes), KOMA-Script, `memoir`, `IEEEtran`, `standalone`
- `amsmath`, `amssymb`, `amsthm`, `mathtools`, `graphicx`, `geometry`,
  `hyperref`, `xcolor`, `booktabs`, `tabularx`, `enumitem`, `caption`,
  `subcaption`, `float`, `listings`, `siunitx`, `cleveref`, `microtype`, …
- `fontspec` with Latin Modern and the TeX Gyre font families, and classic
  Computer Modern / Latin Modern Type 1 fonts
- `babel` and `polyglossia` for the major European languages
- BibTeX with the standard and `natbib` styles
- TikZ, PGF and `pgfplots`, with their libraries

Missing a package? See [Extending the bundle](#extending-the-bundle).

### Known limitations

- **BibTeX only.** `biblatex` with the `biber` back end is not supported
  yet; use `\bibliography{…}` with a `.bst` style, or `biblatex` with
  `backend=bibtex`.
- **Fonts are loaded by file name.** Only the fonts in the bundle are
  available, and `fontspec` must name the file, for example
  `\setmainfont{texgyretermes}[Extension=.otf, UprightFont=*-regular,
  BoldFont=*-bold, ItalicFont=*-italic, BoldItalicFont=*-bolditalic]`.
  Font names such as `\setmainfont{TeX Gyre Termes}` are looked up among
  the fonts installed on the computer.
- **No shell escape**, so packages such as `minted` that run external
  programs do not work.
- Packages outside the bundle cannot be downloaded on demand; this is
  what keeps LibreTeX fully offline.

## Building from source

LibreTeX is a Cargo workspace:

| Crate | Purpose |
| --- | --- |
| `crates/libretex` | The application (egui/eframe UI, editor, preview) |
| `crates/libretex-core` | Projects, log parsing, completion, editing helpers, settings |
| `crates/libretex-tex` | The embedded Tectonic engine and the offline bundle |
| `crates/libretex-bundler` | Developer tool that builds the offline bundle |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how they fit together.

### 1. Build the offline bundle

```bash
cargo run --release -p libretex-bundler
```

This downloads the files the documents in `bundle/corpus/` need, plus the
patterns in `bundle/extra-files.txt`, from Tectonic's TeX Live bundle,
writes `bundle/libretex-bundle.zip` and checks that every corpus document
compiles offline against it. The zip is compiled into the executable. It
is the only step that needs the internet.

### 2. Build the app

**Windows** (what CI does, see `.github/workflows/ci.yml`): install the
native libraries statically with [vcpkg](https://vcpkg.io), get a PDFium
build such as one from
[pdfium-binaries](https://github.com/bblanchon/pdfium-binaries), then:

```powershell
vcpkg install --triplet x64-windows-static-release fontconfig freetype "harfbuzz[graphite2]" icu
$env:TECTONIC_DEP_BACKEND = "vcpkg"
$env:VCPKGRS_TRIPLET = "x64-windows-static-release"
$env:LIBRETEX_EMBED_PDFIUM = "C:\path\to\pdfium\bin\pdfium.dll"
cargo build --release -p libretex
```

The result, `target\release\libretex.exe`, is self-contained: the TeX
engine, the package bundle and PDFium are all inside it. PDFium is
unpacked to the cache folder the first time a PDF is shown. If you have a
static PDFium library, build with
`--no-default-features --features engine,pdf-static` and
`PDFIUM_STATIC_LIB_PATH` set instead.

**Linux** (development):

```bash
sudo apt-get install libharfbuzz-dev libicu-dev libgraphite2-dev libfontconfig1-dev libfreetype-dev libgtk-3-dev libxkbcommon-dev pkg-config
```

```bash
cargo run --release -p libretex
```

Without `LIBRETEX_EMBED_PDFIUM`, the preview looks for `libpdfium.so`
(`pdfium.dll` on Windows) next to the executable.

Always build the app with `-p libretex`: building the whole workspace
also builds the bundler, whose network features would otherwise be
compiled into the app.

### Tests

```bash
cargo test --workspace --release
```

The `libretex-tex` test compiles real documents with the embedded bundle,
which is very slow without `--release`.

### Extending the bundle

Add a document that uses the package to `bundle/corpus/` (preferred: the
bundler records exactly the files it needs and verifies it compiles), or
add a file name pattern to `bundle/extra-files.txt`, then rebuild the
bundle.

## License

LibreTeX is dual-licensed under MIT or Apache-2.0. The executable also
contains Tectonic (MIT), PDFium (BSD-3-Clause / Apache-2.0) and TeX Live
packages and fonts under their own free licenses (mostly LPPL, GPL, OFL
and public domain).
