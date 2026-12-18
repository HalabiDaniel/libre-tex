//! Embeds the curated offline package bundle into the binary.
//!
//! The bundle is a zip file produced by `libretex-bundler`. It is looked up
//! in this order:
//!   1. the path in the `LIBRETEX_EMBED_BUNDLE` environment variable,
//!   2. `bundle/libretex-bundle.zip` at the workspace root.
//!
//! If neither exists the build still succeeds; the app then looks for a
//! bundle next to the executable at run time (handy during development).

use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(libretex_embedded_bundle)");
    println!("cargo::rerun-if-env-changed=LIBRETEX_EMBED_BUNDLE");

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let default = manifest.join("../../bundle/libretex-bundle.zip");
    println!("cargo::rerun-if-changed={}", default.display());

    let candidate = std::env::var_os("LIBRETEX_EMBED_BUNDLE")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| default.exists().then_some(default));

    if let Some(path) = candidate {
        let path = path
            .canonicalize()
            .unwrap_or_else(|e| panic!("LIBRETEX_EMBED_BUNDLE {}: {e}", path.display()));
        println!("cargo::rerun-if-changed={}", path.display());
        println!("cargo::rustc-env=LIBRETEX_BUNDLE_PATH={}", path.display());
        println!("cargo::rustc-cfg=libretex_embedded_bundle");
    }
}
