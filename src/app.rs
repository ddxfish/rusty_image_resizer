use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;

use crate::naming;
use crate::pipeline::{self, FileReport, Msg, OutFormat, Settings};

const INPUT_ACCENT: egui::Color32 = egui::Color32::from_rgb(110, 175, 255);
const PROCESS_ACCENT: egui::Color32 = egui::Color32::from_rgb(247, 130, 70); // rust orange
const OUTPUT_ACCENT: egui::Color32 = egui::Color32::from_rgb(140, 210, 130);
const GO_GREEN: egui::Color32 = egui::Color32::from_rgb(56, 142, 60);
const STOP_RED: egui::Color32 = egui::Color32::from_rgb(140, 50, 50);
const TERM_BG: egui::Color32 = egui::Color32::from_gray(10);
const TERM_OK: egui::Color32 = egui::Color32::from_rgb(120, 180, 110);
const TERM_ERR: egui::Color32 = egui::Color32::from_rgb(230, 110, 110);

const FEED_CAP: usize = 5000;

enum LineKind {
    Ok,
    Err,
    Info,
}

struct FeedLine {
    kind: LineKind,
    text: String,
}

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
    failed: usize,
    bytes_in: u64,
    bytes_out: u64,
    finished: bool,
    feed: VecDeque<FeedLine>,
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
            failed: 0,
            bytes_in: 0,
            bytes_out: 0,
            finished: false,
            feed: VecDeque::new(),
        }
    }
}

fn fmt_bytes(b: u64) -> String {
    if b >= 1_048_576 {
        format!("{:.1} MB", b as f64 / 1_048_576.0)
    } else {
        format!("{} KB", b / 1024)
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

    fn push_line(&mut self, kind: LineKind, text: String) {
        if self.feed.len() >= FEED_CAP {
            self.feed.pop_front();
        }
        self.feed.push_back(FeedLine { kind, text });
    }

    fn start(&mut self) {
        let settings = Settings {
            src: self.src.clone().unwrap(),
            dst: self.dst.clone().unwrap(),
            recursive: self.recursive,
            collapse: !self.recursive || !self.keep_structure,
            rename_word: self.rename.then(|| naming::clean_word(&self.rename_word)),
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
        self.failed = 0;
        self.bytes_in = 0;
        self.bytes_out = 0;
        self.finished = false;
        self.feed.clear();
        self.push_line(
            LineKind::Info,
            format!("Scanning {} …", settings.src.display()),
        );
        std::thread::spawn(move || pipeline::run(settings, tx, cancel));
    }

    fn report_line(&mut self, r: FileReport) {
        self.done += 1;
        match r.result {
            Ok(st) => {
                self.bytes_in += st.in_bytes;
                self.bytes_out += st.out_bytes;
                let sname = r.src.file_name().unwrap_or_default().to_string_lossy();
                let oname = r.out.file_name().unwrap_or_default().to_string_lossy();
                let name = if sname == oname {
                    sname.into_owned()
                } else {
                    format!("{sname} → {oname}")
                };
                let dims = if st.in_dims == st.out_dims {
                    format!("{}×{}", st.in_dims.0, st.in_dims.1)
                } else {
                    format!(
                        "{}×{} → {}×{}",
                        st.in_dims.0, st.in_dims.1, st.out_dims.0, st.out_dims.1
                    )
                };
                self.push_line(
                    LineKind::Ok,
                    format!(
                        "✓ {name}   {dims}   {} → {}",
                        fmt_bytes(st.in_bytes),
                        fmt_bytes(st.out_bytes)
                    ),
                );
            }
            Err(e) => {
                self.failed += 1;
                self.push_line(LineKind::Err, format!("✗ {} — {e}", r.src.display()));
            }
        }
    }

    fn finish_summary(&mut self, elapsed: Duration) {
        self.finished = true;
        let cancelled = self.cancel.load(Ordering::Relaxed);
        let mut s = if cancelled {
            format!("Cancelled — {} of {} processed", self.done, self.total)
        } else {
            format!("Done — {} ok, {} failed", self.done - self.failed, self.failed)
        };
        if self.bytes_in > 0 {
            let diff = self.bytes_out as i64 - self.bytes_in as i64;
            let pct = diff * 100 / self.bytes_in as i64;
            s += &format!(
                " · {} → {} ({}{}%)",
                fmt_bytes(self.bytes_in),
                fmt_bytes(self.bytes_out),
                if pct > 0 { "+" } else { "" },
                pct
            );
        }
        s += &format!(" · {:.1}s", elapsed.as_secs_f64());
        let kind = if self.failed > 0 || cancelled {
            LineKind::Err
        } else {
            LineKind::Info
        };
        self.push_line(kind, format!("── {s} ──"));
    }

    fn drain_messages(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut msgs = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            msgs.push(msg);
        }
        for msg in msgs {
            match msg {
                Msg::Total(n) => {
                    self.total = n;
                    self.push_line(LineKind::Info, format!("{n} images found"));
                }
                Msg::Done(r) => self.report_line(r),
                Msg::Finished { elapsed } => {
                    self.rx = None;
                    self.finish_summary(elapsed);
                }
            }
        }
    }

    fn out_ext_label(&self) -> &'static str {
        match self.format {
            OutFormat::Keep | OutFormat::Jpeg => "jpg",
            OutFormat::Png => "png",
            OutFormat::WebP => "webp",
        }
    }
}

fn section(ui: &mut egui::Ui, title: &str, accent: egui::Color32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(title).color(accent).strong().size(13.0));
            ui.add_space(6.0);
            add(ui);
        });
    ui.add_space(8.0);
}

fn folder_row(ui: &mut egui::Ui, label: &str, accent: egui::Color32, path: &mut Option<PathBuf>) {
    ui.horizontal(|ui| {
        if ui
            .button(egui::RichText::new(format!("🗁 {label}")).color(accent))
            .clicked()
        {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                *path = Some(p);
            }
        }
        let text = path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "— not set —".into());
        ui.add(egui::Label::new(egui::RichText::new(text).weak()).truncate());
    });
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
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("Rusty Image Resizer").color(PROCESS_ACCENT));
                ui.weak("batch resize without the bloat");
            });
            ui.add_space(10.0);

            let busy = self.running();

            ui.add_enabled_ui(!busy, |ui| {
                section(ui, "INPUT", INPUT_ACCENT, |ui| {
                    folder_row(ui, "Source folder…", INPUT_ACCENT, &mut self.src);
                    ui.checkbox(&mut self.recursive, "Include subfolders");
                });

                section(ui, "PROCESSING", PROCESS_ACCENT, |ui| {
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
                        ui.weak("(never upscaled)");
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Format:");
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
                    ui.weak("Metadata stripped · orientation & color profile preserved");
                });

                section(ui, "OUTPUT", OUTPUT_ACCENT, |ui| {
                    folder_row(ui, "Output folder…", OUTPUT_ACCENT, &mut self.dst);
                    if self.recursive {
                        ui.checkbox(&mut self.keep_structure, "Keep folder structure");
                    }
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.rename, false, "Keep original names");
                        ui.radio_value(&mut self.rename, true, "Rename:");
                        if self.rename {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.rename_word)
                                    .hint_text("sailing")
                                    .desired_width(110.0),
                            );
                            ui.weak(format!(
                                "→ {}_001.{}",
                                naming::clean_word(&self.rename_word),
                                self.out_ext_label()
                            ));
                        }
                    });
                    if self.dst_inside_src() {
                        ui.colored_label(
                            egui::Color32::LIGHT_RED,
                            "⚠ Output folder is inside the source folder — pick another.",
                        );
                    }
                });
            });

            // --- run controls ---
            ui.horizontal(|ui| {
                let ready =
                    self.src.is_some() && self.dst.is_some() && !self.dst_inside_src() && !busy;
                let start = egui::Button::new(
                    egui::RichText::new("▶  Start")
                        .size(15.0)
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(GO_GREEN)
                .min_size(egui::vec2(120.0, 32.0));
                if ui.add_enabled(ready, start).clicked() {
                    self.start();
                }
                if busy {
                    let cancel = egui::Button::new(
                        egui::RichText::new("✖  Cancel").color(egui::Color32::WHITE),
                    )
                    .fill(STOP_RED)
                    .min_size(egui::vec2(100.0, 32.0));
                    if ui.add(cancel).clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                    }
                }
                if self.finished && !busy && ui.button("🗁 Open output folder").clicked() {
                    if let Some(d) = &self.dst {
                        let _ = open::that_detached(d);
                    }
                }
                if busy {
                    let frac = if self.total > 0 {
                        self.done as f32 / self.total as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .fill(PROCESS_ACCENT)
                            .text(format!("{} / {}", self.done, self.total)),
                    );
                }
            });
            ui.add_space(8.0);

            // --- terminal feed: fills all remaining space ---
            let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
            egui::Frame::new()
                .fill(TERM_BG)
                .corner_radius(4)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    if self.feed.is_empty() {
                        ui.weak("Ready — pick folders and press Start.");
                        return;
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .stick_to_bottom(true)
                        .show_rows(ui, row_h, self.feed.len(), |ui, range| {
                            for i in range {
                                let line = &self.feed[i];
                                let color = match line.kind {
                                    LineKind::Ok => TERM_OK,
                                    LineKind::Err => TERM_ERR,
                                    LineKind::Info => ui.visuals().weak_text_color(),
                                };
                                ui.label(
                                    egui::RichText::new(&line.text).monospace().color(color),
                                );
                            }
                        });
                });
        });
    }
}
