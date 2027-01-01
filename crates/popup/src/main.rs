#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! ETAP MYS dokunmatik bildirim penceresi (`eframe`/`egui`).
//!
//! `stdin` üzerinden tek bir `PopupInput` JSON nesnesi okur, ekran ortasında
//! her zaman üstte duran Türkçe bildirim penceresi açar ve kullanıcı etkileşimi
//! veya zaman aşımı sonucunda `stdout`'a tek satır `PopupOutput` JSON yazar.

mod audio;
mod layout;
mod player;
mod state;
#[cfg(target_os = "windows")]
mod win32_ui;

use std::io::{self, Read, Write};
use protocol::{PopupInput, PopupOutput};

#[cfg(not(target_os = "windows"))]
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "windows"))]
use std::time::{Duration, Instant};

#[cfg(not(target_os = "windows"))]
use eframe::egui::{
    self,
    scroll_area::ScrollBarVisibility,
    text::{LayoutJob, TextFormat},
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, ProgressBar, RichText,
    ScrollArea, Stroke, TextEdit, Vec2, ViewportBuilder, ViewportCommand, WindowLevel,
};
#[cfg(not(target_os = "windows"))]
use protocol::{AudioPlayerKind, AudioPlayerSpec, DeliveryStatus, ReplyType, MAX_ANNOUNCEMENT_CHARS};

#[cfg(not(target_os = "windows"))]
use crate::layout::{compute_layout, PopupLayoutSpec, ScreenSize};
#[cfg(not(target_os = "windows"))]
use crate::player::{format_mmss, ClipPlayer};
#[cfg(not(target_os = "windows"))]
use crate::state::PopupState;

#[cfg(not(target_os = "windows"))]
const COLOR_BG: Color32 = Color32::from_rgb(245, 248, 252);
#[cfg(not(target_os = "windows"))]
const COLOR_CARD: Color32 = Color32::WHITE;
#[cfg(not(target_os = "windows"))]
const COLOR_TEXT: Color32 = Color32::from_rgb(20, 27, 38);
#[cfg(not(target_os = "windows"))]
const COLOR_MUTED: Color32 = Color32::from_rgb(86, 99, 117);
#[cfg(not(target_os = "windows"))]
const COLOR_BORDER: Color32 = Color32::from_rgb(218, 226, 236);
#[cfg(not(target_os = "windows"))]
const COLOR_PRIMARY: Color32 = Color32::from_rgb(24, 90, 157);
#[cfg(not(target_os = "windows"))]
const COLOR_PRIMARY_BG: Color32 = Color32::from_rgb(235, 243, 252);
#[cfg(not(target_os = "windows"))]
const COLOR_IMPORTANT: Color32 = Color32::from_rgb(217, 56, 36);
#[cfg(not(target_os = "windows"))]
const COLOR_IMPORTANT_BG: Color32 = Color32::from_rgb(254, 242, 240);
#[cfg(not(target_os = "windows"))]
const COLOR_IMPORTANT_BORDER: Color32 = Color32::from_rgb(245, 183, 177);
#[cfg(not(target_os = "windows"))]
const COLOR_SUCCESS: Color32 = Color32::from_rgb(26, 135, 84);
#[cfg(not(target_os = "windows"))]
const COLOR_DANGER: Color32 = Color32::from_rgb(192, 57, 43);
#[cfg(not(target_os = "windows"))]
const COLOR_NEUTRAL_BTN: Color32 = Color32::from_rgb(232, 238, 245);

fn main() {
    let input = match read_popup_input() {
        Ok(input) => input,
        Err(err) => {
            eprintln!("ETAP MYS popup giriş hatası: {err}");
            std::process::exit(1);
        }
    };

    // Canlı anons oynatıcı penceresinde sesi zaten ajan çaldığı için ek uyarı zili çalma.
    let should_play_alert = match input.audio_player.as_ref().map(|p| &p.mode) {
        Some(protocol::AudioPlayerKind::Live { .. }) => false,
        Some(protocol::AudioPlayerKind::Clip { chime, .. }) => *chime,
        None => true,
    };
    if should_play_alert {
        audio::play_alert_sound(input.important);
    }

    #[cfg(target_os = "windows")]
    let final_output = match win32_ui::run_windows_popup(input) {
        Ok(out) => out,
        Err(err) => {
            eprintln!("ETAP MYS popup pencere hatası: {err}");
            std::process::exit(1);
        }
    };

    #[cfg(not(target_os = "windows"))]
    let final_output = run_egui_popup(input);

    if let Err(err) = write_popup_output(&final_output) {
        eprintln!("ETAP MYS popup çıkış yazma hatası: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "windows"))]
fn run_egui_popup(input: PopupInput) -> PopupOutput {
    if let Some(audio_spec) = input.audio_player.clone() {
        return run_egui_audio_player(audio_spec);
    }

    let window_title = if input.important {
        "⚠ ÖNEMLİ DUYURU — ETAP MYS"
    } else {
        "ETAP MYS — Duyuru"
    };

    let initial_layout = compute_layout(
        &input,
        ScreenSize {
            width: 1366.0,
            height: 768.0,
        },
    );

    let output_slot: Arc<Mutex<Option<PopupOutput>>> = Arc::new(Mutex::new(None));
    let output_for_app = Arc::clone(&output_slot);

    let native_options = eframe::NativeOptions {
        centered: true,
        viewport: ViewportBuilder::default()
            .with_title(window_title)
            .with_inner_size(Vec2::new(initial_layout.window_w, initial_layout.window_h))
            .with_min_inner_size(Vec2::new(initial_layout.min_w, initial_layout.min_h))
            .with_resizable(true)
            .with_window_level(WindowLevel::AlwaysOnTop),
        ..Default::default()
    };

    let run_result = eframe::run_native(
        window_title,
        native_options,
        Box::new(move |cc| {
            configure_visuals(&cc.egui_ctx);
            Ok(Box::new(PopupApp::new(
                input,
                initial_layout,
                output_for_app,
            )))
        }),
    );

    if let Err(err) = run_result {
        eprintln!("ETAP MYS popup pencere hatası: {err}");
        std::process::exit(1);
    }

    output_slot
        .lock()
        .ok()
        .and_then(|mut guard| guard.take())
        .unwrap_or(PopupOutput {
            status: DeliveryStatus::Dismissed,
            reply_text: None,
        })
}

fn read_popup_input() -> Result<PopupInput, String> {
    let mut raw = String::new();
    io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| format!("stdin okunamadı: {e}"))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("stdin boş, PopupInput JSON bekleniyor".to_string());
    }
    serde_json::from_str::<PopupInput>(trimmed)
        .map_err(|e| format!("PopupInput JSON ayrıştırılamadı: {e}"))
}

fn write_popup_output(output: &PopupOutput) -> io::Result<()> {
    let json = serde_json::to_string(output).map_err(io::Error::other)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{json}")?;
    stdout.flush()
}

#[cfg(not(target_os = "windows"))]
fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = COLOR_BG;
    visuals.window_fill = COLOR_CARD;
    visuals.override_text_color = Some(COLOR_TEXT);
    ctx.set_visuals(visuals);
}

#[cfg(not(target_os = "windows"))]
struct PopupApp {
    state: PopupState,
    layout: PopupLayoutSpec,
    fitted_to_monitor: bool,
    started_at: Instant,
    reply_draft: String,
    output_slot: Arc<Mutex<Option<PopupOutput>>>,
    closing: bool,
}

#[cfg(not(target_os = "windows"))]
impl PopupApp {
    fn new(
        input: PopupInput,
        layout: PopupLayoutSpec,
        output_slot: Arc<Mutex<Option<PopupOutput>>>,
    ) -> Self {
        Self {
            state: PopupState::new(input),
            layout,
            fitted_to_monitor: false,
            started_at: Instant::now(),
            reply_draft: String::new(),
            output_slot,
            closing: false,
        }
    }

    fn fit_to_monitor_once(&mut self, ctx: &egui::Context) {
        if self.fitted_to_monitor {
            return;
        }
        if let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) {
            if monitor.x > 0.0 && monitor.y > 0.0 {
                let spec = compute_layout(
                    self.state.input(),
                    ScreenSize {
                        width: monitor.x,
                        height: monitor.y,
                    },
                );
                self.layout = spec;
                ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::new(
                    spec.min_w, spec.min_h,
                )));
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(
                    spec.window_w,
                    spec.window_h,
                )));
                let pos_x = ((monitor.x - spec.window_w) * 0.5).max(0.0);
                let pos_y = ((monitor.y - spec.window_h) * 0.5).max(0.0);
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(pos_x, pos_y)));
                self.fitted_to_monitor = true;
            }
        }
    }

    fn finish_with(&mut self, ctx: &egui::Context, output: PopupOutput) {
        if self.closing {
            return;
        }
        self.closing = true;
        if let Ok(mut guard) = self.output_slot.lock() {
            if guard.is_none() {
                *guard = Some(output);
            }
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn accent_color(&self) -> Color32 {
        if self.state.input().important {
            COLOR_IMPORTANT
        } else {
            COLOR_PRIMARY
        }
    }
}

#[cfg(not(target_os = "windows"))]
impl eframe::App for PopupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Pencere işletim sistemi kapatma düğmesiyle kapatılırsa Dismissed olarak kaydet.
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            let output = self.state.dismiss();
            self.finish_with(ctx, output);
            return;
        }

        // İlk karede gerçek monitör çözünürlüğüne göre pencereyi bir kez ölçekle ve ortala.
        self.fit_to_monitor_once(ctx);

        // Geri sayımı fare/dokunma hareketi olmasa da akıcı biçimde güncelle.
        let elapsed = self.started_at.elapsed().as_secs_f32();
        if let Some(timed_out) = self.state.tick(elapsed) {
            self.finish_with(ctx, timed_out);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));

        let important = self.state.input().important;
        let accent = self.accent_color();
        let banner_fill = if important {
            COLOR_IMPORTANT_BG
        } else {
            COLOR_PRIMARY_BG
        };

        // 1. ÜST PANEL (Sabit Başlık Şeridi)
        let header_frame = Frame::NONE
            .fill(banner_fill)
            .inner_margin(Margin {
                left: 20,
                right: 20,
                top: 14,
                bottom: 14,
            });

        egui::TopBottomPanel::top("popup_header")
            .frame(header_frame)
            .show_separator_line(false)
            .show(ctx, |ui| {
                // Üst vurgu şeridi
                let rect = ui.max_rect();
                let bar_h = if important { 4.0 } else { 3.0 };
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left() - 20.0, rect.top() - 14.0),
                        egui::pos2(rect.right() + 20.0, rect.top() - 14.0 + bar_h),
                    ),
                    0.0,
                    accent,
                );
                self.render_header(ui, ctx, important, accent);
            });

        // 2. ALT PANEL (Sabit Aksiyonlar + Geri Sayım Çubuğu)
        let footer_frame = Frame::NONE
            .fill(COLOR_BG)
            .inner_margin(Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 16,
            });

        egui::TopBottomPanel::bottom("popup_footer")
            .frame(footer_frame)
            .show_separator_line(true)
            .show(ctx, |ui| {
                self.render_actions(ui, ctx);
                ui.add_space(10.0);
                self.render_footer(ui, accent);
            });

        // 3. ORTA ALAN (Esnek Mesaj Kartı + Tek Dikey Kaydırma)
        let body_outer_frame = Frame::NONE
            .fill(COLOR_BG)
            .inner_margin(Margin {
                left: 20,
                right: 20,
                top: 14,
                bottom: 14,
            });

        egui::CentralPanel::default()
            .frame(body_outer_frame)
            .show(ctx, |ui| {
                self.render_body_card(ui, important);
            });
    }
}

#[cfg(not(target_os = "windows"))]
impl PopupApp {
    fn render_header(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        important: bool,
        accent: Color32,
    ) {
        ui.horizontal(|ui| {
            if important {
                Frame::NONE
                    .fill(COLOR_IMPORTANT)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("⚠ ÖNEMLİ")
                                .font(FontId::proportional(self.layout.meta_font_size + 1.0))
                                .strong()
                                .color(Color32::WHITE),
                        );
                    });
                ui.add_space(10.0);
            }

            ui.label(
                RichText::new("ETAP MYS — Okul Duyurusu")
                    .font(FontId::proportional(self.layout.header_font_size))
                    .strong()
                    .color(accent),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close_btn = egui::Button::new(
                    RichText::new("✕")
                        .font(FontId::proportional(19.0))
                        .strong()
                        .color(COLOR_TEXT),
                )
                .min_size(Vec2::new(42.0, 38.0))
                .fill(COLOR_CARD)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .corner_radius(CornerRadius::same(8));

                if ui.add(close_btn).on_hover_text("Kapat").clicked() {
                    let output = self.state.dismiss();
                    self.finish_with(ctx, output);
                }
            });
        });
    }

    fn render_body_card(&self, ui: &mut egui::Ui, important: bool) {
        let border = if important {
            COLOR_IMPORTANT_BORDER
        } else {
            COLOR_BORDER
        };

        let avail_size = ui.available_size();
        Frame::NONE
            .fill(COLOR_CARD)
            .corner_radius(CornerRadius::same(12))
            .stroke(Stroke::new(1.25_f32, border))
            .inner_margin(Margin::symmetric(22, 18))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(
                    (avail_size.x - 44.0).max(120.0),
                    (avail_size.y - 36.0).max(80.0),
                ));

                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        let normalized = self
                            .state
                            .input()
                            .body
                            .replace("\r\n", "\n")
                            .replace('\r', "\n");
                        let paragraphs: Vec<&str> = normalized.split('\n').collect();
                        let para_gap = (self.layout.body_line_height * 0.42).round();

                        for (idx, para) in paragraphs.iter().enumerate() {
                            if para.is_empty() {
                                ui.add_space(para_gap);
                                continue;
                            }
                            let mut job = LayoutJob::default();
                            job.wrap.max_width = ui.available_width();
                            job.append(
                                para,
                                0.0,
                                TextFormat {
                                    font_id: FontId::proportional(self.layout.body_font_size),
                                    color: COLOR_TEXT,
                                    line_height: Some(self.layout.body_line_height),
                                    ..Default::default()
                                },
                            );
                            ui.add(egui::Label::new(job).wrap());
                            if idx + 1 < paragraphs.len() {
                                ui.add_space(para_gap);
                            }
                        }
                    });
            });
    }

    fn render_actions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let btn_font = self.layout.button_font_size;
        match self.state.input().reply_type {
            ReplyType::AckOnly => {
                let ack_btn = egui::Button::new(
                    RichText::new("Tamam, okudum")
                        .font(FontId::proportional(btn_font))
                        .strong()
                        .color(Color32::WHITE),
                )
                .min_size(Vec2::new(ui.available_width(), 52.0))
                .fill(self.accent_color())
                .corner_radius(CornerRadius::same(10));

                if ui.add(ack_btn).clicked() {
                    let output = self.state.acknowledge();
                    self.finish_with(ctx, output);
                }
            }
            ReplyType::YesNo => {
                let spacing = 14.0;
                let half_width = ((ui.available_width() - spacing) / 2.0).max(140.0);
                ui.horizontal(|ui| {
                    let yes_btn = egui::Button::new(
                        RichText::new("Evet")
                            .font(FontId::proportional(btn_font))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(half_width, 52.0))
                    .fill(COLOR_SUCCESS)
                    .corner_radius(CornerRadius::same(10));

                    if ui.add(yes_btn).clicked() {
                        let output = self.state.answer_yes_no(true);
                        self.finish_with(ctx, output);
                    }

                    ui.add_space(spacing);

                    let no_btn = egui::Button::new(
                        RichText::new("Hayır")
                            .font(FontId::proportional(btn_font))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(half_width, 52.0))
                    .fill(COLOR_DANGER)
                    .corner_radius(CornerRadius::same(10));

                    if ui.add(no_btn).clicked() {
                        let output = self.state.answer_yes_no(false);
                        self.finish_with(ctx, output);
                    }
                });
            }
            ReplyType::FreeText => {
                let quick_replies = self.state.input().quick_replies.clone();
                if !quick_replies.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        for quick in quick_replies {
                            let btn = egui::Button::new(
                                RichText::new(&quick)
                                    .font(FontId::proportional(btn_font - 2.0))
                                    .strong()
                                    .color(COLOR_TEXT),
                            )
                            .min_size(Vec2::new(110.0, 44.0))
                            .fill(COLOR_NEUTRAL_BTN)
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(196, 208, 222)))
                            .corner_radius(CornerRadius::same(10));

                            if ui.add(btn).clicked() {
                                if let Some(output) = self.state.submit_reply(quick) {
                                    self.finish_with(ctx, output);
                                }
                            }
                        }
                    });
                    ui.add_space(10.0);
                }

                let send_width = 136.0;
                let gap = 10.0;
                let input_width = (ui.available_width() - send_width - gap).max(160.0);
                let can_send = !self.reply_draft.trim().is_empty();

                ui.horizontal(|ui| {
                    let response = ui.add_sized(
                        Vec2::new(input_width, 48.0),
                        TextEdit::singleline(&mut self.reply_draft)
                            .char_limit(MAX_ANNOUNCEMENT_CHARS)
                            .font(FontId::proportional(btn_font - 1.0))
                            .hint_text("Cevabınızı yazın...")
                            .margin(Margin::symmetric(12, 11)),
                    );

                    let enter_pressed =
                        response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                    ui.add_space(gap);

                    let send_btn = egui::Button::new(
                        RichText::new("Gönder")
                            .font(FontId::proportional(btn_font - 1.0))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(send_width, 48.0))
                    .fill(if can_send {
                        self.accent_color()
                    } else {
                        Color32::from_rgb(160, 174, 192)
                    })
                    .corner_radius(CornerRadius::same(10));

                    let clicked = ui.add_enabled(can_send, send_btn).clicked();
                    if (clicked || enter_pressed) && can_send {
                        let text = std::mem::take(&mut self.reply_draft);
                        if let Some(output) = self.state.submit_reply(text) {
                            self.finish_with(ctx, output);
                        }
                    }
                });
            }
        }
    }

    fn render_footer(&self, ui: &mut egui::Ui, accent: Color32) {
        let meta_font = self.layout.meta_font_size;
        if self.state.is_unlimited() {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("Süresiz duyuru")
                            .font(FontId::proportional(meta_font))
                            .color(COLOR_MUTED),
                    );
                });
            });
            return;
        }

        let remaining = self.state.remaining_secs().ceil() as u32;
        let progress = self.state.progress();

        ui.add(
            ProgressBar::new(progress)
                .desired_height(8.0)
                .fill(accent)
                .corner_radius(CornerRadius::same(4)),
        );
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("Kalan süre: {remaining} sn"))
                        .font(FontId::proportional(meta_font))
                        .color(COLOR_MUTED),
                );
            });
        });
    }
}

#[cfg(not(target_os = "windows"))]
fn run_egui_audio_player(spec: AudioPlayerSpec) -> PopupOutput {
    let is_live = matches!(spec.mode, AudioPlayerKind::Live { .. });
    let window_title = if is_live {
        "🔴 CANLI ANONS — ETAP MYS"
    } else {
        "🔊 Sesli Mesaj — ETAP MYS"
    };
    let initial_size = if is_live {
        Vec2::new(500.0, 245.0)
    } else {
        Vec2::new(560.0, 305.0)
    };

    let output_slot: Arc<Mutex<Option<PopupOutput>>> = Arc::new(Mutex::new(None));
    let output_for_app = Arc::clone(&output_slot);

    let native_options = eframe::NativeOptions {
        centered: true,
        viewport: ViewportBuilder::default()
            .with_title(window_title)
            .with_inner_size(initial_size)
            .with_min_inner_size(Vec2::new(420.0, 220.0))
            .with_resizable(true)
            .with_window_level(WindowLevel::AlwaysOnTop),
        ..Default::default()
    };

    let run_result = eframe::run_native(
        window_title,
        native_options,
        Box::new(move |cc| {
            configure_visuals(&cc.egui_ctx);
            Ok(Box::new(AudioPlayerApp::new(spec, output_for_app)))
        }),
    );

    if let Err(err) = run_result {
        eprintln!("ETAP MYS ses oynatıcı pencere hatası: {err}");
        std::process::exit(1);
    }

    output_slot
        .lock()
        .ok()
        .and_then(|mut guard| guard.take())
        .unwrap_or(PopupOutput {
            status: DeliveryStatus::Dismissed,
            reply_text: None,
        })
}

#[cfg(not(target_os = "windows"))]
struct AudioPlayerApp {
    spec: AudioPlayerSpec,
    player: Option<ClipPlayer>,
    load_error: Option<String>,
    started_at: Instant,
    output_slot: Arc<Mutex<Option<PopupOutput>>>,
    closing: bool,
}

#[cfg(not(target_os = "windows"))]
impl AudioPlayerApp {
    fn new(spec: AudioPlayerSpec, output_slot: Arc<Mutex<Option<PopupOutput>>>) -> Self {
        let (player, load_error) = match &spec.mode {
            AudioPlayerKind::Clip { wav_path, .. } => match ClipPlayer::from_file(wav_path) {
                Ok(p) => (Some(p), None),
                Err(e) => (None, Some(e)),
            },
            AudioPlayerKind::Live { .. } => (None, None),
        };
        Self {
            spec,
            player,
            load_error,
            started_at: Instant::now(),
            output_slot,
            closing: false,
        }
    }

    fn finish_with(&mut self, ctx: &egui::Context, status: DeliveryStatus) {
        if self.closing {
            return;
        }
        self.closing = true;
        if let Some(ref mut p) = self.player {
            p.stop();
        }
        if let Ok(mut guard) = self.output_slot.lock() {
            if guard.is_none() {
                *guard = Some(PopupOutput {
                    status,
                    reply_text: None,
                });
            }
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

#[cfg(not(target_os = "windows"))]
impl eframe::App for AudioPlayerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            self.finish_with(ctx, DeliveryStatus::Dismissed);
            return;
        }

        ctx.request_repaint_after(Duration::from_millis(120));

        let is_live = matches!(self.spec.mode, AudioPlayerKind::Live { .. });
        let accent = if is_live { COLOR_IMPORTANT } else { COLOR_PRIMARY };
        let banner_bg = if is_live {
            COLOR_IMPORTANT_BG
        } else {
            COLOR_PRIMARY_BG
        };

        egui::TopBottomPanel::top("audio_player_header")
            .frame(Frame::NONE.fill(banner_bg).inner_margin(Margin::symmetric(18, 12)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Frame::NONE
                        .fill(accent)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(if is_live { "● CANLI ANONS" } else { "🔊 SESLİ MESAJ" })
                                    .font(FontId::proportional(14.0))
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                        });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("ETAP MYS")
                            .font(FontId::proportional(18.0))
                            .strong()
                            .color(accent),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close_btn = egui::Button::new(
                            RichText::new("✕").font(FontId::proportional(18.0)).strong(),
                        )
                        .min_size(Vec2::new(38.0, 34.0))
                        .fill(COLOR_CARD)
                        .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                        .corner_radius(CornerRadius::same(8));
                        if ui.add(close_btn).clicked() {
                            self.finish_with(ctx, DeliveryStatus::Dismissed);
                        }
                    });
                });
            });

        egui::TopBottomPanel::bottom("audio_player_actions")
            .frame(Frame::NONE.fill(COLOR_BG).inner_margin(Margin::symmetric(18, 14)))
            .show_separator_line(true)
            .show(ctx, |ui| {
                if is_live {
                    let mute_btn = egui::Button::new(
                        RichText::new("🔇 Sesi Kapat")
                            .font(FontId::proportional(19.0))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(ui.available_width(), 48.0))
                    .fill(COLOR_DANGER)
                    .corner_radius(CornerRadius::same(10));
                    if ui.add(mute_btn).clicked() {
                        self.finish_with(ctx, DeliveryStatus::Dismissed);
                    }
                } else {
                    let is_playing = self
                        .player
                        .as_mut()
                        .map(|p| p.is_playing())
                        .unwrap_or(false);
                    let has_player = self.player.is_some();
                    let spacing = 10.0;
                    let w = ui.available_width();
                    let play_w = (w - spacing * 2.0) * 0.48;
                    let other_w = (w - spacing * 2.0) * 0.26;

                    ui.horizontal(|ui| {
                        let play_label = if is_playing { "⏸ Duraklat" } else { "▶ Oynat" };
                        let play_btn = egui::Button::new(
                            RichText::new(play_label)
                                .font(FontId::proportional(18.0))
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .min_size(Vec2::new(play_w.max(120.0), 48.0))
                        .fill(if is_playing { COLOR_SUCCESS } else { COLOR_PRIMARY })
                        .corner_radius(CornerRadius::same(10));

                        if ui.add_enabled(has_player, play_btn).clicked() {
                            if let Some(ref mut p) = self.player {
                                p.toggle();
                            }
                        }

                        ui.add_space(spacing);

                        let restart_btn = egui::Button::new(
                            RichText::new("↺ Baştan")
                                .font(FontId::proportional(16.0))
                                .strong()
                                .color(COLOR_TEXT),
                        )
                        .min_size(Vec2::new(other_w.max(90.0), 48.0))
                        .fill(COLOR_NEUTRAL_BTN)
                        .corner_radius(CornerRadius::same(10));

                        if ui.add_enabled(has_player, restart_btn).clicked() {
                            if let Some(ref mut p) = self.player {
                                p.restart();
                            }
                        }

                        ui.add_space(spacing);

                        let close_btn = egui::Button::new(
                            RichText::new("Kapat")
                                .font(FontId::proportional(16.0))
                                .strong()
                                .color(COLOR_TEXT),
                        )
                        .min_size(Vec2::new(other_w.max(80.0), 48.0))
                        .fill(COLOR_CARD)
                        .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                        .corner_radius(CornerRadius::same(10));

                        if ui.add(close_btn).clicked() {
                            self.finish_with(ctx, DeliveryStatus::Read);
                        }
                    });
                }
            });

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(COLOR_BG).inner_margin(Margin::symmetric(18, 14)))
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(COLOR_CARD)
                    .corner_radius(CornerRadius::same(12))
                    .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(
                            (ui.available_width() - 36.0).max(120.0),
                            (ui.available_height() - 36.0).max(70.0),
                        ));

                        ui.label(
                            RichText::new(&self.spec.title)
                                .font(FontId::proportional(20.0))
                                .strong()
                                .color(COLOR_TEXT),
                        );

                        if let Some(ref sub) = self.spec.subtitle {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(sub)
                                    .font(FontId::proportional(14.5))
                                    .color(COLOR_MUTED),
                            );
                        }

                        ui.add_space(14.0);

                        if is_live {
                            let elapsed = self.started_at.elapsed().as_secs_f32();
                            ui.label(
                                RichText::new("Hoparlörden canlı sesli anons yayınlanıyor...")
                                    .font(FontId::proportional(15.5))
                                    .color(COLOR_TEXT),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!("Geçen süre: {}", format_mmss(elapsed)))
                                    .font(FontId::proportional(15.0))
                                    .strong()
                                    .color(COLOR_IMPORTANT),
                            );
                        } else if let Some(ref err) = self.load_error {
                            ui.label(
                                RichText::new(format!("Ses yüklenemedi: {err}"))
                                    .font(FontId::proportional(15.0))
                                    .color(COLOR_DANGER),
                            );
                        } else if let Some(ref mut player) = self.player {
                            let progress = player.progress();
                            let elapsed = player.elapsed_secs();
                            let total = player.duration_secs();

                            ui.add(
                                ProgressBar::new(progress)
                                    .desired_height(12.0)
                                    .fill(COLOR_PRIMARY)
                                    .corner_radius(CornerRadius::same(6)),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format_mmss(elapsed))
                                        .font(FontId::proportional(14.5))
                                        .color(COLOR_MUTED),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format_mmss(total))
                                            .font(FontId::proportional(14.5))
                                            .color(COLOR_MUTED),
                                    );
                                });
                            });

                            if let Some(err) = player.audio_error() {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(err)
                                        .font(FontId::proportional(13.0))
                                        .color(COLOR_DANGER),
                                );
                            }
                        }
                    });
            });
    }
}
