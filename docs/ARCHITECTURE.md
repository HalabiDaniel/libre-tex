# Architecture

LibreTeX is one native executable made of four crates.

```
libretex (app) ──► libretex-core      projects, log parser, completion, editing, settings
       │
       └────────► libretex-tex       Tectonic engine + embedded offline bundle
                       ▲
libretex-bundler ──────┘              dev tool: builds bundle/libretex-bundle.zip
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

## libretex-tex

Wraps Tectonic (`default-features = false`, so it has no network code):

- `build.rs` embeds `bundle/libretex-bundle.zip` with `include_bytes!`
  when it exists (or `LIBRETEX_EMBED_BUNDLE` names another file).
- `bundle` picks the bundle at run time: `LIBRETEX_BUNDLE`, then
  `libretex-bundle.zip` next to the executable, then the embedded one.
  The zip is read straight from memory.
- `engine` runs a compile in memory (`ProcessingSessionBuilder` with
  output files kept in memory), captures the log and status messages,
  and writes the PDF and SyncTeX output atomically. Tectonic's C engines
  are not re-entrant, so compiles are serialised by a global lock, and
  panics are caught so a bad document cannot take the editor down. The
  compiled LaTeX format is cached on disk, keyed by the bundle's digest.

## libretex-bundler

Builds the curated bundle. It compiles every document in
`bundle/corpus/` against Tectonic's full TeX Live bundle (fetched over
HTTP and cached), records every file the engine opens, adds the
patterns in `bundle/extra-files.txt`, writes a deflated zip with a
`SHA256SUM` digest, then compiles the corpus again against the zip
alone to prove it is complete.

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
