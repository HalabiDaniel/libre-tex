# LibreTeX

[![Latest release](https://img.shields.io/github/v/release/HalabiDaniel/libre-tex?label=download)](https://github.com/HalabiDaniel/libre-tex/releases/latest/download/LibreTeX.exe)
[![CI](https://github.com/HalabiDaniel/libre-tex/actions/workflows/ci.yml/badge.svg)](https://github.com/HalabiDaniel/libre-tex/actions/workflows/ci.yml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue)](#license)

A free, open source LaTeX editor and compiler for Windows, written in Rust.
One executable, no installation and no TeX distribution. It is a
lightweight offline alternative to Overleaf and to the big desktop LaTeX
setups: the essentials are built in, and more packages are one click away.

**[⬇ Download LibreTeX.exe](https://github.com/HalabiDaniel/libre-tex/releases/latest/download/LibreTeX.exe)**
for Windows 10 and 11 (64-bit) · [All releases](https://github.com/HalabiDaniel/libre-tex/releases)

![LibreTeX: the project, the source and the live PDF preview side by side](docs/images/screenshot.png)

- **Smart editor:** syntax highlighting, autocompletion for commands,
  environments, `\ref`/`\cite` keys, packages and image paths,
  `\begin{…}` → `\end{…}` completion, auto-closing brackets and `$`,
  comment toggling, find and replace, line numbers.
- **Instant preview:** documents are recompiled as you type, with an
  embedded TeX engine, and the PDF is shown next to the source. Errors and
  warnings go to a Problems list you can click to jump to the line.
- **Packages on demand:** kits for students and researchers, beamer,
  TikZ, fonts and languages are one-click downloads. When a document needs
  a package you don't have, the Problems list offers the pack that has it.
  You can also import your own packages.
- **Projects:** open a folder and work with subfolders, many `.tex` files,
  bibliographies and images. Create, rename, move (drag and drop), import
  and delete files from the sidebar. The main document is detected
  automatically (`% !TEX root = …` is honoured) and can be changed.

LibreTeX deliberately has **no** AI features, **no** accounts or sign-up and
**no** backup or sync service. Your files stay where you put them. It only
goes online when you ask for packages (see [Privacy](#privacy)).

## Getting started

1. [Download `LibreTeX.exe`](https://github.com/HalabiDaniel/libre-tex/releases/latest/download/LibreTeX.exe)
   and run it. There is nothing to install. Put it anywhere, for example
   in a `LibreTeX` folder in your user folder, and pin it to the taskbar.
   Until releases are code signed, Windows SmartScreen may say "Windows
   protected your PC": click **More info → Run anyway**.
2. **File → Open project folder…** (Ctrl+O) and pick the folder of your
   project, or **File → New project…** to start a new document.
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

Settings are stored in `%APPDATA%\LibreTeX\settings.toml`, packs and
the format cache in `%LOCALAPPDATA%\LibreTeX`. To run LibreTeX from a USB
stick without touching the user profile, put an empty file named
`libretex.portable` next to `LibreTeX.exe`: settings, packs and cache then
live next to the executable.

### Uninstalling

Delete `LibreTeX.exe`. To remove its settings, packs and cache too, delete
the folders `%APPDATA%\LibreTeX` and `%LOCALAPPDATA%\LibreTeX` (in
portable mode, the `libretex-data` folder next to the executable).
LibreTeX makes no other changes to your system.

## Packages

LibreTeX embeds [Tectonic](https://tectonic-typesetting.github.io/), a
self-contained XeTeX-based engine, with a small **built-in bundle** (7 MB)
of TeX Live files: the `article`, `report`, `book` and `letter` classes,
`amsmath`, `amssymb`, `amsthm`, `mathtools`, `graphicx`, `geometry`,
`hyperref`, `xcolor`, `booktabs`, English `babel`, BibTeX with the standard
styles, and Computer Modern fonts for text and math.

Everything else comes in **packs**, downloaded from **Packages → Manage
packages…** (or the link in the status bar):

| Pack | Size | Contents |
| --- | --- | --- |
| Academic writing | 2.3 MB | KOMA-Script, memoir, natbib and more BibTeX styles, siunitx, listings, cleveref, enumitem, caption, microtype, algorithm2e, tcolorbox, … |
| Graphics | 1.3 MB | TikZ, PGF and pgfplots with all their libraries |
| Presentations | 0.5 MB | beamer with all its themes |
| Fonts | 16 MB | Latin Modern and TeX Gyre for `fontspec`/`unicode-math`, `lmodern` |
| Classic fonts | 22 MB | cm-super, for `\usepackage[T1]{fontenc}` without `lmodern` |
| Languages | 0.3 MB | babel and polyglossia for the major European languages |
| Science | 0.5 MB | algpseudocode, mhchem, chemfig, physics, tikz-cd, circuitikz, elsarticle, REVTeX, amsart, IEEEtran |

**Kits** install several packs at once: *Student* (academic writing,
graphics, presentations, fonts), *Researcher* (everything), *Presentations*
and *Multilingual writing*. Dependencies come along automatically.

- **Missing a package?** Compile anyway. If a pack provides the missing
  file, the Problems list says which one, with an *Install* button. The
  document is recompiled as soon as the download finishes.
- **Your own packages:** **Packages → Import…** takes `.sty`, `.cls`,
  `.bst` and font files, a package folder, or a CTAN `.zip` (documentation
  and sources are skipped), and every project can use them. For one
  project only, simply put the files next to its `.tex` file.
- **Offline computers:** pack zips can be imported like any other package
  (**Import package files or .zip…**). To serve packs to many computers,
  copy a pack folder (`index.json` and the zips) to a network drive and set
  **Preferences → Pack list address** to the path of its `index.json`.

Downloads are verified with SHA-256 and stored in
`%LOCALAPPDATA%\LibreTeX\packs` (no administrator rights needed), or in
`libretex-data` next to the executable in portable mode. Packs are
published with each release on the
[`packs` release](https://github.com/HalabiDaniel/libre-tex/releases/tag/packs)
of this repository; they are built from TeX Live by `libretex-bundler`.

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
- Packages that are in no pack must be imported by hand (see above);
  LibreTeX does not fetch arbitrary packages from CTAN.

## Building from source

LibreTeX is a Cargo workspace:

| Crate | Purpose |
| --- | --- |
| `crates/libretex` | The application (egui/eframe UI, editor, preview) |
| `crates/libretex-core` | Projects, log parsing, completion, editing helpers, settings |
| `crates/libretex-tex` | The embedded Tectonic engine, the built-in bundle and pack layering |
| `crates/libretex-bundler` | Developer tool that builds the built-in bundle and the packs |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how they fit together.

### 1. Build the bundle and packs

```bash
cargo run --release -p libretex-bundler -- all
```

Each collection is a folder with a `corpus/` of test documents and an
`extra-files.txt` of file name patterns: `bundle/base/` for the built-in
bundle, `bundle/packs/<id>/` (plus a `pack.toml`) for each pack, and
`bundle/kits.toml` for the kits. The bundler compiles every corpus
document against Tectonic's TeX Live bundle, records the files TeX reads,
adds the patterns, and leaves out of each pack what the built-in bundle
and the pack's dependencies already have. It then compiles the corpus
again against the result alone, to prove nothing is missing.

It writes `bundle/libretex-bundle.zip`, which is compiled into the
executable, and `bundle/dist/packs/` (zips plus `index.json`). Use `base`
or `packs` to build only one part, `--only ID,...` for some packs, and
`check FILE.tex` to compare a document's warnings between full TeX Live
and the built-in bundle plus packs. This is the only step that needs the
internet.

To try packs locally, serve the folder and point the app at it:

```bash
python3 -m http.server 8765 --directory bundle/dist/packs
```

and set **Preferences → Pack list address** to
`http://127.0.0.1:8765/index.json` (a plain path to `index.json` works
too).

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
# Optional, makes the exe about 20 MB smaller: ICU's data file for the ICU
# version vcpkg installed, from icu4c-<version>-data-bin-l.zip on ICU's
# GitHub releases. Only the parts TeX uses are kept.
$env:LIBRETEX_ICU_DATA = "C:\path\to\icudt79l.dat"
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
sudo apt-get install libharfbuzz-dev libicu-dev libgraphite2-dev libfontconfig1-dev libfreetype-dev libgtk-3-dev libxkbcommon-dev libssl-dev pkg-config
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

### Adding packages to a pack

Add a document that uses the package to the pack's `corpus/` (preferred:
the bundler records exactly the files it needs and verifies it compiles),
or add a file name pattern to its `extra-files.txt`. A new pack is a new
folder under `bundle/packs/` with a `pack.toml`:

```toml
name = "Chemistry"
description = "What it contains, in one sentence."
depends = ["graphics"]
```

Keep the built-in bundle (`bundle/base/`) small: it is in every download
of the program.

### Releasing

See [docs/RELEASING.md](docs/RELEASING.md) for testing a build on Windows
and publishing a release and its packs.

## Privacy

LibreTeX does not transfer any information to other networked systems
unless specifically requested by the user. It has no telemetry. The only
network access is downloading the pack list and packs from the address in
**Preferences → Pack list address** (by default this repository's GitHub
releases), when you open the Packages window or click a button to find or
install a pack. Those downloads are covered by
[GitHub's privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).

## Code signing policy

Windows releases are signed with free code signing provided by
[SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/). Signing is being set up:
releases published before that are unsigned.

- Committers and reviewers: [HalabiDaniel](https://github.com/HalabiDaniel).
  Changes from anyone else come in as pull requests and are reviewed by a
  committer before merging.
- Approvers: [HalabiDaniel](https://github.com/HalabiDaniel) (repository
  owner).

Only `LibreTeX.exe` built by this repository's GitHub Actions workflow from
a version tag is signed, and every release is approved by hand. See
[docs/RELEASING.md](docs/RELEASING.md#code-signing).

## License

LibreTeX is dual-licensed under the [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE) license, at your option. The executable also
contains Tectonic (MIT), PDFium (BSD-3-Clause / Apache-2.0) and TeX Live
packages and fonts under their own free licenses (mostly LPPL, GPL, OFL
and public domain).
