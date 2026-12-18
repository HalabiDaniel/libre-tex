# Architecture

LibreTeX is one native executable made of four crates.

```
libretex (app) ──► libretex-core      projects, log parser, completion, editing,
       │                              settings, pack index and store
       └────────► libretex-tex       Tectonic engine, built-in bundle, layering
                       ▲
libretex-bundler ──────┘              dev tool: builds the built-in bundle and packs
```

## libretex-core

Pure Rust, no UI and no TeX: everything here is unit-tested.

- `project` scans a project folder into a tree, classifies files, detects
  the main document (`% !TEX root`, `\documentclass`, `main.tex`, the
  folder's name) and performs file operations with Windows-safe name
  validation.
- `log` turns a TeX log into diagnostics: it re-joins TeX's 79-column
  lines, tracks the open-file stack from parentheses to attribute each
  message to a file, and recognises errors (`! …` with `l.N`), LaTeX,
  package and class warnings, and over/underfull boxes.
- `structure` extracts the outline, labels, bibliography keys and
  user-defined commands and environments; `ProjectSymbols` collects them
  across the project for completion.
- `completion` decides the context at the caret (command, environment
  name, `\ref`, `\cite`, `\usepackage`, `\includegraphics`, …), ranks
  suggestions and expands snippets.
- `editing` holds the smart-editing operations (auto-pairs, Enter with
  `\end{…}` and `\item` continuation, indent, comment toggling, wrapping
  the selection), written as pure functions on a string and a selection.
- `settings` reads and atomically writes `settings.toml`, with portable
  mode.
- `packs` models the pack index (`index.json`: packs with their size,
  SHA-256, dependencies and file list, and kits), resolves dependencies,
  finds the pack that provides a file, keeps the installed packs and
  imported files in a store folder, imports files, folders and CTAN zips,
  and reads the missing files out of a failed compile's log.

## libretex-tex

Wraps Tectonic (`default-features = false`, so it has no network code):

- `build.rs` embeds `bundle/libretex-bundle.zip` with `include_bytes!`
  when it exists (or `LIBRETEX_EMBED_BUNDLE` names another file).
- With `LIBRETEX_ICU_DATA` set to ICU's data file (`icudt<NN>l.dat`, the
  same major version as the linked ICU), `build.rs` also keeps only the
  ICU data XeTeX uses (line breaking, character set converters,
  normalization and the locale fallback tables), about 9 of 30 MB. The
  result is compiled in as ICU's own data symbol `icudt<NN>_dat`, which
  replaces the full data library in a static build, and `engine` installs
  it with `udata_setCommonData` before the first compile. The
  `icu_converters_and_line_breaking` test covers it.
- `bundle` picks the bundle at run time: `LIBRETEX_BUNDLE`, then
  `libretex-bundle.zip` next to the executable, then the embedded one.
  The zip is read straight from memory. `LayeredBundle` puts the
  imported-files folder and the installed pack zips on top of it, first
  match wins. Its digest combines the base digest with a fingerprint of
  the layers, so the cached format is rebuilt when packs change. The
  engine keeps the format for the current layers and the two most recent
  others, and deletes older ones.
- `engine` runs a compile in memory (`ProcessingSessionBuilder` with
  output files kept in memory), captures the log and status messages,
  and writes the PDF and SyncTeX output atomically. Tectonic's C engines
  are not re-entrant, so compiles are serialised by a global lock, and
  panics are caught so a bad document cannot take the editor down. The
  compiled LaTeX format is cached on disk, keyed by the bundle's digest.

## libretex-bundler

Builds the built-in bundle (`bundle/base/`) and the packs
(`bundle/packs/<id>/`). For each, it compiles the documents in `corpus/`
against Tectonic's full TeX Live bundle (fetched over HTTP and cached),
records every file the engine opens, and adds the patterns in
`extra-files.txt`. A pack leaves out what the built-in bundle and its
dependencies provide. The bundler writes a deterministic zip (fixed
timestamps, so an unchanged pack keeps its checksum and name), then
compiles the corpus again against the result alone, layered over the
base and dependencies, to prove it is complete. Packs are named
`<id>-<content digest>.zip` and listed with the kits in `index.json`.
CI publishes them to the `packs` GitHub release on every version tag,
built from the same commit as the executable, so the packs always match
its built-in bundle.

## libretex (the app)

egui/eframe, rendering with wgpu.

- `app` is the window: menus, shortcuts, the project sidebar (file tree
  and outline), tabs, dialogs, the Problems panel and the status bar. It
  owns autosave-before-compile and the debounced auto-compile.
- `editor` is the code editor: an egui `TextEdit` with a syntax
  highlighting layouter, a line-number gutter, a find bar and a
  completion popup anchored at the caret. Keys the smart editor handles
  are taken out of the input queue before the `TextEdit` sees them.
- `highlight` uses syntect's LaTeX grammar with per-line parser state
  caching, so only lines after an edit are re-highlighted.
- `compiler` runs compiles on a worker thread with a large stack. Only
  the newest request matters; results carry an id so stale results are
  dropped.
- `preview` renders PDF pages with PDFium on its own thread, at the
  displayed width (in 32-pixel steps), keeps the previous textures
  until new ones arrive to avoid flicker, and frees pages far from the
  viewport. PDFium is linked statically, compiled into the executable
  and unpacked to the cache folder on first use, or loaded from next to
  the executable.
- `packs` is the Packages window and the download manager. The pack list
  is fetched only when the window opens (at most daily) or on request,
  and cached so it also works offline. Downloads run on a thread with
  progress and cancel; each zip is size-checked, SHA-256-verified and
  renamed into place only when complete. A pack zip picked in the
  importer is installed as a pack. After a failed compile, the Problems
  panel maps the missing files to packs and offers to install them, and
  recompiles when they are in.
- `tree` draws the file tree with context menus and drag-and-drop, and
  watches the project folder with `notify`.
- `document` is an open text file: it keeps line endings (CRLF files are
  edited as LF and saved back as CRLF), strips a UTF-8 BOM, saves
  atomically and notices changes made on disk by other programs.

## Roadmap

- SyncTeX forward and inverse search (click in the PDF to jump to the
  source and back); the engine already writes SyncTeX data.
- `biber` support for `biblatex`.
- Mapping font names to bundled font files for `fontspec`.
- Shipping a pre-built LaTeX format so even the first compile is fast.
- An outline that follows `\input`/`\include` across files.
- A spell checker with offline dictionaries.
