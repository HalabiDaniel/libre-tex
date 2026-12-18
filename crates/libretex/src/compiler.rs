//! Background compilation. One worker thread owns the TeX engine; requests
//! that pile up while a compile is running collapse into the newest one, so
//! fast typing never queues stale builds.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use libretex_core::log::{Diagnostic, Severity, parse_log};
use libretex_tex::{CompileOutput, CompileRequest, MessageLevel};

pub struct Job {
    pub id: u64,
    pub request: CompileRequest,
}

pub struct Finished {
    pub id: u64,
    pub main_file: PathBuf,
    pub output: CompileOutput,
    pub diagnostics: Vec<Diagnostic>,
}

pub struct Compiler {
    tx: Sender<Job>,
    rx: Receiver<Finished>,
    next_id: u64,
    running: Option<u64>,
}

impl Compiler {
    pub fn new(ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = channel::<Job>();
        let (done_tx, done_rx) = channel::<Finished>();
        thread::Builder::new()
            .name("tex-engine".into())
            // XeTeX and friends recurse deeply on some inputs.
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // Latest wins.
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let output = libretex_tex::compile(&job.request);
                    let diagnostics = diagnostics_for(&output);
                    let _ = done_tx.send(Finished {
                        id: job.id,
                        main_file: job.request.main_file.clone(),
                        output,
                        diagnostics,
                    });
                    ctx.request_repaint();
                }
            })
            .expect("failed to start the compiler thread");
        Compiler {
            tx: job_tx,
            rx: done_rx,
            next_id: 1,
            running: None,
        }
    }

    pub fn submit(&mut self, request: CompileRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.running = Some(id);
        let _ = self.tx.send(Job { id, request });
        id
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Returns the newest finished compile, if any arrived.
    pub fn poll(&mut self) -> Option<Finished> {
        let mut last = None;
        while let Ok(f) = self.rx.try_recv() {
            if Some(f.id) == self.running {
                self.running = None;
            }
            last = Some(f);
        }
        last
    }
}

/// TeX log diagnostics plus engine-level errors (missing bundle files...).
fn diagnostics_for(out: &CompileOutput) -> Vec<Diagnostic> {
    let mut diags = parse_log(&out.log);
    let has_tex_error = diags.iter().any(|d| d.severity == Severity::Error);
    for m in &out.messages {
        let severity = match m.level {
            MessageLevel::Error => Severity::Error,
            MessageLevel::Warning => Severity::Warning,
            MessageLevel::Note => continue,
        };
        // "compilation failed: halted on error" just repeats the TeX error.
        if has_tex_error && severity == Severity::Error && m.text.contains("compilation failed") {
            continue;
        }
        // Tectonic also reports TeX errors as "file:line: message"; skip
        // those already found in the log.
        if let Some((file, line, _)) = libretex_core::log::parse_file_line_error(&m.text) {
            let name = file.trim_start_matches("./");
            if diags.iter().any(|d| {
                d.line == Some(line) && d.file.as_deref().is_some_and(|f| f.ends_with(name))
            }) {
                continue;
            }
        }
        diags.push(Diagnostic {
            severity,
            message: m.text.clone(),
            file: None,
            line: None,
        });
    }
    diags.sort_by_key(|d| d.severity);
    diags
}
