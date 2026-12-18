//! Optionally embeds a PDFium shared library into the executable.
//!
//! Set `LIBRETEX_EMBED_PDFIUM` to the path of `pdfium.dll` (or
//! `libpdfium.so` / `libpdfium.dylib`) when building with the `pdf-dynamic`
//! feature. The library is unpacked to the cache folder on first use, so the
//! shipped program is still one file.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(libretex_embedded_pdfium)");
    println!("cargo::rerun-if-env-changed=LIBRETEX_EMBED_PDFIUM");
    let Some(path) = std::env::var_os("LIBRETEX_EMBED_PDFIUM").filter(|p| !p.is_empty()) else {
        return;
    };
    // Relative paths are taken from the workspace root (build scripts run
    // in the crate directory).
    let given = std::path::PathBuf::from(path);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = [given.clone(), root.join(&given)]
        .into_iter()
        .find_map(|p| p.canonicalize().ok())
        .unwrap_or_else(|| panic!("LIBRETEX_EMBED_PDFIUM={}: file not found", given.display()));
    println!("cargo::rerun-if-changed={}", path.display());
    if std::env::var_os("CARGO_FEATURE_PDF_DYNAMIC").is_some()
        && std::env::var_os("CARGO_FEATURE_PDF_STATIC").is_none()
    {
        println!("cargo::rustc-env=LIBRETEX_PDFIUM_PATH={}", path.display());
        println!("cargo::rustc-cfg=libretex_embedded_pdfium");
    }
}
