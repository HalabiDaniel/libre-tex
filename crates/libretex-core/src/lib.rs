//! Engine-independent core of LibreTeX.
//!
//! Nothing in this crate touches the GUI or the TeX engine, so everything here
//! is fast to build and covered by plain unit tests:
//!
//! * [`project`] – scanning a project folder, classifying files, finding the
//!   main document and doing file operations.
//! * [`log`] – turning a TeX log into clickable diagnostics.
//! * [`structure`] – document outline, labels and bibliography keys.
//! * [`completion`] – context-aware LaTeX autocompletion.
//! * [`editing`] – "smart editor" text transformations (auto-closing pairs,
//!   `\begin`/`\end` completion, indentation, comment toggling).
//! * [`packs`] – optional package packs, kits and imported packages.
//! * [`settings`] – persisted user preferences (portable or per-user).

pub mod completion;
pub mod editing;
pub mod log;
pub mod packs;
pub mod project;
pub mod settings;
pub mod structure;
pub mod text;
