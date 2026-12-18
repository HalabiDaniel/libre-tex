//! End-to-end check: compile documents fully offline with the embedded
//! bundle. Skipped when the crate was built without a bundle.

use libretex_tex::{BUNDLE_EMBEDDED, CompileRequest, ENGINE_AVAILABLE, compile};

fn compile_source(src: &str) -> (tempfile::TempDir, libretex_tex::CompileOutput) {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.tex");
    std::fs::write(&main, src).unwrap();
    let out = compile(&CompileRequest {
        main_file: main,
        output_dir: None,
        write_outputs: true,
        synctex: false,
        format_cache_dir: dir.path().join("formats"),
    });
    (dir, out)
}

#[test]
fn compiles_offline_and_reports_errors() {
    if !(ENGINE_AVAILABLE && BUNDLE_EMBEDDED) {
        eprintln!("skipped: no embedded bundle");
        return;
    }
    let (_dir, ok) = compile_source(
        "\\documentclass{article}\n\\usepackage{amsmath,graphicx,booktabs,xcolor,hyperref}\n\
         \\begin{document}\nHello $\\sum_{i=1}^n i$\n\\end{document}\n",
    );
    assert!(ok.success, "messages: {:?}", ok.messages);
    let pdf = ok.pdf.expect("pdf bytes");
    assert!(pdf.starts_with(b"%PDF"));
    assert!(ok.pdf_path.is_some_and(|p| p.exists()));

    let (_dir2, bad) = compile_source(
        "\\documentclass{article}\n\\begin{document}\n\\nosuchmacro\n\\end{document}\n",
    );
    assert!(!bad.success);
    assert!(
        bad.log.contains("Undefined control sequence"),
        "log:\n{}",
        bad.log
    );
}
