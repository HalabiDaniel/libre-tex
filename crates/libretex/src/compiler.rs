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
    let mut engine: Vec<Diagnostic> = Vec::new();
    for m in &out.messages {
        let severity = match m.level {
            MessageLevel::Error => Severity::Error,
            MessageLevel::Warning => Severity::Warning,
            MessageLevel::Note => continue,
        };
        // Messages may span lines; show each as one line.
        let text = m.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        // Indented lines continue the previous message (hints).
        if m.text.starts_with(char::is_whitespace)
            && let Some(last) = engine.last_mut()
        {
            last.message.push(' ');
            last.message.push_str(&text);
            continue;
        }
        // "compilation failed: halted on error" just repeats the TeX error.
        if has_tex_error && severity == Severity::Error && text.contains("compilation failed") {
            continue;
        }
        let mut d = Diagnostic {
            severity,
            message: text.clone(),
            file: None,
            line: None,
        };
        // Tectonic also reports TeX messages as "file:line: message"; skip
        // those already found in the log, make the others clickable.
        if let Some((file, line, msg)) = libretex_core::log::parse_file_line_error(&text) {
            let name = file.trim_start_matches("./").to_string();
            if diags.iter().any(|d| {
                d.line == Some(line) && d.file.as_deref().is_some_and(|f| f.ends_with(&name))
            }) {
                continue;
            }
            d = Diagnostic {
                severity,
                message: msg,
                file: Some(name),
                line: Some(line),
            };
        }
        // The engine repeats some warnings once per TeX pass.
        if engine
            .iter()
            .any(|e| e.message == d.message && e.line == d.line && e.file == d.file)
        {
            continue;
        }
        engine.push(d);
    }
    // Hints were appended after the duplicate check; check again.
    let mut seen = std::collections::HashSet::new();
    engine.retain(|d| seen.insert((d.message.clone(), d.file.clone(), d.line)));
    diags.extend(engine);
    diags.sort_by_key(|d| d.severity);
    diags
}
