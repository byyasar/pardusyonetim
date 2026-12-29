//! ETAP MYS dokunmatik bildirim penceresi (`eframe`/`egui`).
//!
//! `stdin` üzerinden tek bir `PopupInput` JSON nesnesi okur, ekran ortasında
//! her zaman üstte duran Türkçe bildirim penceresi açar ve kullanıcı etkileşimi
//! veya zaman aşımı sonucunda `stdout`'a tek satır `PopupOutput` JSON yazar.

mod audio;
mod state;

use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, ProgressBar, RichText,
    ScrollArea, Stroke, TextEdit, Vec2, ViewportBuilder, ViewportCommand, WindowLevel,
};
use protocol::{DeliveryStatus, PopupInput, PopupOutput, ReplyType, MAX_ANNOUNCEMENT_CHARS};

use crate::state::PopupState;

const COLOR_BG: Color32 = Color32::from_rgb(248, 250, 252);
const COLOR_CARD: Color32 = Color32::WHITE;
const COLOR_TEXT: Color32 = Color32::from_rgb(22, 28, 38);
const COLOR_MUTED: Color32 = Color32::from_rgb(90, 102, 118);
const COLOR_PRIMARY: Color32 = Color32::from_rgb(24, 90, 157);
const COLOR_IMPORTANT: Color32 = Color32::from_rgb(217, 56, 36);
const COLOR_IMPORTANT_BG: Color32 = Color32::from_rgb(254, 242, 240);
const COLOR_SUCCESS: Color32 = Color32::from_rgb(26, 135, 84);
const COLOR_DANGER: Color32 = Color32::from_rgb(192, 57, 43);
const COLOR_NEUTRAL_BTN: Color32 = Color32::from_rgb(232, 238, 245);

fn main() {
    let input = match read_popup_input() {
        Ok(input) => input,
        Err(err) => {
            eprintln!("ETAP MYS popup giriş hatası: {err}");
            std::process::exit(1);
        }
    };

    audio::play_alert_sound(input.important);

    let window_title = if input.important {
        "⚠ ÖNEMLİ DUYURU — ETAP MYS"
    } else {
        "ETAP MYS — Duyuru"
    };

    let initial_size = match input.reply_type {
        ReplyType::FreeText => Vec2::new(680.0, 460.0),
        ReplyType::AckOnly | ReplyType::YesNo => Vec2::new(640.0, 340.0),
    };

    let output_slot: Arc<Mutex<Option<PopupOutput>>> = Arc::new(Mutex::new(None));
    let output_for_app = Arc::clone(&output_slot);

    #[cfg(target_os = "windows")]
    let wgpu_options = {
        use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
        use eframe::wgpu;
        let mut setup = WgpuSetupCreateNew::default();
        setup.instance_descriptor.backends = wgpu::Backends::DX12 | wgpu::Backends::VULKAN | wgpu::Backends::GL;
        setup.native_adapter_selector = Some(Arc::new(|adapters, surface| {
            let compatible: Vec<&wgpu::Adapter> = adapters
                .iter()
                .filter(|a| surface.map_or(true, |s| a.is_surface_supported(s)))
                .collect();
            let pick: Option<&wgpu::Adapter> = compatible
                .iter()
                .copied()
                .find(|a| {
                    matches!(
                        a.get_info().device_type,
                        wgpu::DeviceType::DiscreteGpu
                            | wgpu::DeviceType::IntegratedGpu
                            | wgpu::DeviceType::VirtualGpu
                    )
                })
                .or_else(|| {
                    compatible
                        .iter()
                        .copied()
                        .find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
                })
                .or_else(|| compatible.first().copied())
                .or_else(|| adapters.first());
            pick.cloned()
                .ok_or_else(|| "Uygun wgpu adaptörü bulunamadı (WARP dahil)".to_string())
        }));
        WgpuConfiguration {
            wgpu_setup: WgpuSetup::CreateNew(setup),
            ..Default::default()
        }
    };

    let native_options = eframe::NativeOptions {
        centered: true,
        #[cfg(target_os = "windows")]
        renderer: eframe::Renderer::Wgpu,
        #[cfg(target_os = "windows")]
        wgpu_options,
        viewport: ViewportBuilder::default()
            .with_title(window_title)
            .with_inner_size(initial_size)
            .with_min_inner_size(Vec2::new(480.0, 280.0))
            .with_window_level(WindowLevel::AlwaysOnTop),
        ..Default::default()
    };

    let run_result = eframe::run_native(
        window_title,
        native_options,
        Box::new(move |cc| {
            configure_visuals(&cc.egui_ctx);
            Ok(Box::new(PopupApp::new(input, output_for_app)))
        }),
    );

    if let Err(err) = run_result {
        eprintln!("ETAP MYS popup pencere hatası: {err}");
        std::process::exit(1);
    }

    let final_output = output_slot
        .lock()
        .ok()
        .and_then(|mut guard| guard.take())
        .unwrap_or(PopupOutput {
            status: DeliveryStatus::Dismissed,
            reply_text: None,
        });

    if let Err(err) = write_popup_output(&final_output) {
        eprintln!("ETAP MYS popup çıkış yazma hatası: {err}");
        std::process::exit(1);
    }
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

fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = COLOR_BG;
    visuals.window_fill = COLOR_CARD;
    visuals.override_text_color = Some(COLOR_TEXT);
    ctx.set_visuals(visuals);
}

struct PopupApp {
    state: PopupState,
    started_at: Instant,
    reply_draft: String,
    output_slot: Arc<Mutex<Option<PopupOutput>>>,
    closing: bool,
}

impl PopupApp {
    fn new(input: PopupInput, output_slot: Arc<Mutex<Option<PopupOutput>>>) -> Self {
        Self {
            state: PopupState::new(input),
            started_at: Instant::now(),
            reply_draft: String::new(),
            output_slot,
            closing: false,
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

impl eframe::App for PopupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Pencere işletim sistemi kapatma düğmesiyle kapatılırsa Dismissed olarak kaydet.
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            let output = self.state.dismiss();
            self.finish_with(ctx, output);
            return;
        }

        // Geri sayımı fare/dokunma hareketi olmasa da akıcı biçimde güncelle.
        let elapsed = self.started_at.elapsed().as_secs_f32();
        if let Some(timed_out) = self.state.tick(elapsed) {
            self.finish_with(ctx, timed_out);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));

        let important = self.state.input().important;
        let accent = self.accent_color();
        let border_width = if important { 4.0_f32 } else { 2.0_f32 };

        let footer_frame = Frame::NONE
            .fill(COLOR_BG)
            .stroke(Stroke::new(border_width, accent))
            .inner_margin(Margin {
                left: 18,
                right: 18,
                top: 10,
                bottom: 14,
            });

        egui::TopBottomPanel::bottom("countdown_bar")
            .frame(footer_frame)
            .show(ctx, |ui| {
                self.render_footer(ui, accent);
            });

        let outer_frame = Frame::NONE
            .fill(COLOR_BG)
            .stroke(Stroke::new(border_width, accent))
            .inner_margin(Margin::same(18));

        egui::CentralPanel::default()
            .frame(outer_frame)
            .show(ctx, |ui| {
                self.render_header(ui, ctx, important, accent);
                ui.add_space(14.0);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.render_body_card(ui, important);
                        ui.add_space(16.0);
                        self.render_actions(ui, ctx);
                    });
            });
    }
}

impl PopupApp {
    fn render_header(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        important: bool,
        accent: Color32,
    ) {
        let banner_fill = if important {
            COLOR_IMPORTANT_BG
        } else {
            Color32::from_rgb(235, 243, 252)
        };

        Frame::NONE
            .fill(banner_fill)
            .corner_radius(CornerRadius::same(10))
            .stroke(Stroke::new(1.5_f32, accent))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if important {
                        Frame::NONE
                            .fill(COLOR_IMPORTANT)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("⚠ ÖNEMLİ")
                                        .font(FontId::proportional(16.0))
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                            });
                        ui.add_space(8.0);
                    }

                    ui.label(
                        RichText::new("ETAP MYS — Okul Duyurusu")
                            .font(FontId::proportional(19.0))
                            .strong()
                            .color(accent),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close_btn = egui::Button::new(
                            RichText::new("✕")
                                .font(FontId::proportional(20.0))
                                .strong()
                                .color(COLOR_TEXT),
                        )
                        .min_size(Vec2::new(44.0, 40.0))
                        .fill(COLOR_CARD)
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(203, 213, 225)))
                        .corner_radius(CornerRadius::same(8));

                        if ui.add(close_btn).on_hover_text("Kapat").clicked() {
                            let output = self.state.dismiss();
                            self.finish_with(ctx, output);
                        }
                    });
                });
            });
    }

    fn render_body_card(&self, ui: &mut egui::Ui, important: bool) {
        let border = if important {
            Color32::from_rgb(245, 183, 177)
        } else {
            Color32::from_rgb(218, 226, 236)
        };

        let body_max_height = match self.state.input().reply_type {
            ReplyType::FreeText => 145.0,
            ReplyType::AckOnly | ReplyType::YesNo => 150.0,
        };

        Frame::NONE
            .fill(COLOR_CARD)
            .corner_radius(CornerRadius::same(12))
            .stroke(Stroke::new(1.0_f32, border))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(96.0);
                ScrollArea::vertical()
                    .max_height(body_max_height)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&self.state.input().body)
                                    .font(FontId::proportional(23.0))
                                    .color(COLOR_TEXT),
                            )
                            .wrap(),
                        );
                    });
            });
    }

    fn render_actions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        match self.state.input().reply_type {
            ReplyType::AckOnly => {
                let ack_btn = egui::Button::new(
                    RichText::new("Tamam, okudum")
                        .font(FontId::proportional(20.0))
                        .strong()
                        .color(Color32::WHITE),
                )
                .min_size(Vec2::new(ui.available_width(), 54.0))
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
                            .font(FontId::proportional(21.0))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(half_width, 56.0))
                    .fill(COLOR_SUCCESS)
                    .corner_radius(CornerRadius::same(10));

                    if ui.add(yes_btn).clicked() {
                        let output = self.state.answer_yes_no(true);
                        self.finish_with(ctx, output);
                    }

                    ui.add_space(spacing);

                    let no_btn = egui::Button::new(
                        RichText::new("Hayır")
                            .font(FontId::proportional(21.0))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(half_width, 56.0))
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
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                        for quick in quick_replies {
                            let btn = egui::Button::new(
                                RichText::new(&quick)
                                    .font(FontId::proportional(18.0))
                                    .strong()
                                    .color(COLOR_TEXT),
                            )
                            .min_size(Vec2::new(110.0, 48.0))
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
                    ui.add_space(12.0);
                }

                let send_width = 136.0;
                let gap = 10.0;
                let input_width = (ui.available_width() - send_width - gap).max(180.0);
                let can_send = !self.reply_draft.trim().is_empty();

                ui.horizontal(|ui| {
                    let response = ui.add_sized(
                        Vec2::new(input_width, 50.0),
                        TextEdit::singleline(&mut self.reply_draft)
                            .char_limit(MAX_ANNOUNCEMENT_CHARS)
                            .font(FontId::proportional(19.0))
                            .hint_text("Cevabınızı yazın...")
                            .margin(Margin::symmetric(12, 12)),
                    );

                    let enter_pressed =
                        response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                    ui.add_space(gap);

                    let send_btn = egui::Button::new(
                        RichText::new("Gönder")
                            .font(FontId::proportional(19.0))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(send_width, 50.0))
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
        let remaining = self.state.remaining_secs().ceil() as u32;
        let progress = self.state.progress();

        ui.add(
            ProgressBar::new(progress)
                .desired_height(10.0)
                .fill(accent)
                .corner_radius(CornerRadius::same(5)),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("Kalan süre: {remaining} sn"))
                        .font(FontId::proportional(15.0))
                        .color(COLOR_MUTED),
                );
            });
        });
    }
}
