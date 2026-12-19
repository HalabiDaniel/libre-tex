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
        extra_layers: Vec::new(),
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

#[test]
fn layers_provide_extra_packages() {
    if !(ENGINE_AVAILABLE && BUNDLE_EMBEDDED) {
        eprintln!("skipped: no embedded bundle");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("doc").join("main.tex");
    std::fs::create_dir_all(main.parent().unwrap()).unwrap();
    std::fs::write(
        &main,
        "\\documentclass{article}\n\\usepackage{libretextestpkg}\n\\begin{document}\n\\testmacro\n\\end{document}\n",
    )
    .unwrap();
    let req = |layers: Vec<std::path::PathBuf>| CompileRequest {
        main_file: main.clone(),
        output_dir: None,
        write_outputs: false,
        synctex: false,
        format_cache_dir: dir.path().join("formats"),
        extra_layers: layers,
    };

    // Without the layer the package is missing.
    let out = compile(&req(Vec::new()));
    assert!(!out.success);
    assert!(
        out.log.contains("libretextestpkg.sty' not found"),
        "log:\n{}",
        out.log
    );

    // With a folder of imported files it compiles.
    let imported = dir.path().join("imported");
    std::fs::create_dir_all(&imported).unwrap();
    std::fs::write(
        imported.join("libretextestpkg.sty"),
        "\\ProvidesPackage{libretextestpkg}\n\\newcommand\\testmacro{Imported!}\n",
    )
    .unwrap();
    let out = compile(&req(vec![imported]));
    assert!(out.success, "messages: {:?}", out.messages);
}

/// Exercises the ICU data the engine uses: character set converters
/// (`\XeTeXdefaultencoding`) and line breaking (`\XeTeXlinebreaklocale`).
/// Builds with trimmed ICU data (see build.rs) must keep these working.
#[test]
fn icu_converters_and_line_breaking() {
    if !(ENGINE_AVAILABLE && BUNDLE_EMBEDDED) {
        eprintln!("skipped: no embedded bundle");
        return;
    }
    eprintln!(
        "trimmed ICU data: {:?} bytes",
        libretex_tex::trimmed_icu_data_len()
    );
    let dir = tempfile::tempdir().unwrap();
    // 0x80 is the euro sign in windows-1252 but a control character when
    // read as raw bytes; 0x93 0xFA 0x96 0x7B is 日本 in Shift_JIS.
    std::fs::write(dir.path().join("cp1252.tex"), b"\\typeout{CP1252:[\x80]}\n").unwrap();
    std::fs::write(
        dir.path().join("sjis.tex"),
        b"\\typeout{SJIS:[\x93\xfa\x96\x7b]}\n",
    )
    .unwrap();
    let main = dir.path().join("main.tex");
    std::fs::write(
        &main,
        "\\documentclass{article}\n\
         \\XeTeXdefaultencoding \"windows-1252\"\\input{cp1252}\n\
         \\XeTeXdefaultencoding \"shift_jis\"\\input{sjis}\n\
         \\XeTeXdefaultencoding \"utf8\"\n\
         \\begin{document}\n\
         \\XeTeXlinebreaklocale \"th\" Line breaking with a locale.\n\
         \\XeTeXlinebreaklocale \"ja\" And another one.\n\
         \\end{document}\n",
    )
    .unwrap();
    let out = compile(&CompileRequest {
        main_file: main,
        output_dir: None,
        write_outputs: false,
        synctex: false,
        format_cache_dir: dir.path().join("formats"),
        extra_layers: Vec::new(),
    });
    assert!(
        out.success,
        "messages: {:?}\nlog:\n{}",
        out.messages, out.log
    );
    assert!(out.log.contains("CP1252:[€]"), "log:\n{}", out.log);
    assert!(out.log.contains("SJIS:[日本]"), "log:\n{}", out.log);
    assert!(!out.log.contains("nknown encoding"), "log:\n{}", out.log);
    assert!(
        !out.log.contains("creating linebreak iterator"),
        "log:\n{}",
        out.log
    );
}
