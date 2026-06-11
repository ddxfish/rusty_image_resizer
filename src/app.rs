use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;

use crate::pipeline::{self, Msg, OutFormat, Settings};

pub struct App {
    src: Option<PathBuf>,
    dst: Option<PathBuf>,
    recursive: bool,
    keep_structure: bool,
    rename: bool,
    rename_word: String,
    limit_w: bool,
    max_w: u32,
    limit_h: bool,
    max_h: u32,
    format: OutFormat,
    jpeg_quality: u8,
    webp_quality: u8,
    // run state
    rx: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    total: usize,
    done: usize,
    errors: Vec<(PathBuf, String)>,
    summary: Option<String>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            src: None,
            dst: None,
            recursive: true,
            keep_structure: true,
            rename: false,
            rename_word: String::new(),
            limit_w: true,
            max_w: 1920,
            limit_h: false,
            max_h: 1080,
            format: OutFormat::Keep,
            jpeg_quality: 85,
            webp_quality: 85,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            total: 0,
            done: 0,
            errors: Vec::new(),
            summary: None,
        }
    }
}

impl App {
    fn running(&self) -> bool {
        self.rx.is_some()
    }

    fn dst_inside_src(&self) -> bool {
        match (&self.src, &self.dst) {
            (Some(s), Some(d)) => d.starts_with(s),
            _ => false,
        }
    }

    fn start(&mut self) {
        let settings = Settings {
            src: self.src.clone().unwrap(),
            dst: self.dst.clone().unwrap(),
            recursive: self.recursive,
            collapse: !self.recursive || !self.keep_structure,
            rename_word: if self.rename {
                let w = self.rename_word.trim();
                Some(if w.is_empty() { "image" } else { w }.to_string())
            } else {
                None
            },
            max_w: self.limit_w.then_some(self.max_w),
            max_h: self.limit_h.then_some(self.max_h),
            format: self.format,
            jpeg_quality: self.jpeg_quality,
            webp_quality: self.webp_quality,
        };
        let (tx, rx) = channel();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.rx = Some(rx);
        self.total = 0;
        self.done = 0;
        self.errors.clear();
        self.summary = None;
        std::thread::spawn(move || pipeline::run(settings, tx, cancel));
    }

    fn drain_messages(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut finished = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Total(n) => self.total = n,
                Msg::Done { src, result } => {
                    self.done += 1;
                    if let Err(e) = result {
                        self.errors.push((src, e));
                    }
                }
                Msg::Finished => finished = true,
            }
        }
        if finished {
            self.rx = None;
            let cancelled = self.cancel.load(Ordering::Relaxed);
            self.summary = Some(if cancelled {
                format!("Cancelled — {} of {} processed", self.done, self.total)
            } else if self.errors.is_empty() {
                format!("Done — {} images processed", self.done)
            } else {
                format!(
                    "Done — {} processed, {} failed",
                    self.done - self.errors.len(),
                    self.errors.len()
                )
            });
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages();
        if self.running() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Frame::central_panel(ui.style()).show(ui, |ui| {
            ui.heading("Rusty Image Resizer");
            ui.add_space(8.0);

            let busy = self.running();

            ui.add_enabled_ui(!busy, |ui| {
                // --- folders ---
                ui.horizontal(|ui| {
                    if ui.button("Source folder…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            self.src = Some(p);
                        }
                    }
                    ui.label(
                        self.src
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "—".into()),
                    );
                });
                ui.checkbox(&mut self.recursive, "Include subfolders");

                ui.horizontal(|ui| {
                    if ui.button("Output folder…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            self.dst = Some(p);
                        }
                    }
                    ui.label(
                        self.dst
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "—".into()),
                    );
                });
                if self.recursive {
                    ui.checkbox(&mut self.keep_structure, "Keep folder structure");
                }
                if self.dst_inside_src() {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        "Output folder is inside the source folder — pick another.",
                    );
                }

                ui.separator();

                // --- naming ---
                ui.label("Naming");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.rename, false, "Keep original names");
                    ui.radio_value(&mut self.rename, true, "Rename:");
                    if self.rename {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.rename_word)
                                .hint_text("sailing")
                                .desired_width(120.0),
                        );
                        let w = self.rename_word.trim();
                        ui.weak(format!(
                            "→ {}_001.jpg",
                            if w.is_empty() { "image" } else { w }
                        ));
                    }
                });

                ui.separator();

                // --- resize ---
                ui.label("Resize (images are never upscaled)");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.limit_w, "Max width");
                    ui.add_enabled(
                        self.limit_w,
                        egui::DragValue::new(&mut self.max_w).range(16..=20000),
                    );
                    ui.add_space(16.0);
                    ui.checkbox(&mut self.limit_h, "Max height");
                    ui.add_enabled(
                        self.limit_h,
                        egui::DragValue::new(&mut self.max_h).range(16..=20000),
                    );
                });

                ui.separator();

                // --- format ---
                ui.label("Output format");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.format, OutFormat::Keep, "Keep original");
                    ui.radio_value(&mut self.format, OutFormat::Jpeg, "JPEG");
                    ui.radio_value(&mut self.format, OutFormat::Png, "PNG");
                    ui.radio_value(&mut self.format, OutFormat::WebP, "WebP");
                });
                if matches!(self.format, OutFormat::Jpeg | OutFormat::Keep) {
                    ui.add(
                        egui::Slider::new(&mut self.jpeg_quality, 1..=100).text("JPEG quality"),
                    );
                }
                if self.format == OutFormat::WebP {
                    ui.add(
                        egui::Slider::new(&mut self.webp_quality, 1..=100).text("WebP quality"),
                    );
                }
                ui.weak("Metadata is stripped; orientation and color profile are preserved.");
            });

            ui.separator();

            // --- run ---
            ui.horizontal(|ui| {
                let ready = self.src.is_some()
                    && self.dst.is_some()
                    && !self.dst_inside_src()
                    && !busy;
                if ui
                    .add_enabled(ready, egui::Button::new("Start"))
                    .clicked()
                {
                    self.start();
                }
                if busy && ui.button("Cancel").clicked() {
                    self.cancel.store(true, Ordering::Relaxed);
                }
            });

            if busy || self.summary.is_some() {
                ui.add_space(6.0);
                let frac = if self.total > 0 {
                    self.done as f32 / self.total as f32
                } else {
                    0.0
                };
                ui.add(egui::ProgressBar::new(frac).text(format!(
                    "{} / {}",
                    self.done, self.total
                )));
            }
            if let Some(s) = &self.summary {
                ui.label(s.clone());
            }

            if !self.errors.is_empty() {
                ui.add_space(6.0);
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    format!("{} failed:", self.errors.len()),
                );
                egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                    for (path, e) in &self.errors {
                        ui.label(format!("{} — {}", path.display(), e));
                    }
                });
            }
        });
    }
}
