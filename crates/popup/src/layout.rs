//! Platform-bağımsız duyuru penceresi yerleşim ve uyarlanabilir tipografi hesaplayıcısı.

use protocol::{PopupInput, ReplyType};

/// Ekran veya çalışma alanı mantıksal piksel boyutları.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSize {
    pub width: f32,
    pub height: f32,
}

/// Hesaplanan pencere boyutları ve uyarlanabilir tipografi değerleri.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupLayoutSpec {
    pub window_w: f32,
    pub window_h: f32,
    pub min_w: f32,
    pub min_h: f32,
    pub body_font_size: f32,
    pub body_line_height: f32,
    pub header_font_size: f32,
    pub button_font_size: f32,
    pub meta_font_size: f32,
    pub estimated_body_height: f32,
    pub needs_scroll: bool,
}

const DEFAULT_SCREEN_W: f32 = 1366.0;
const DEFAULT_SCREEN_H: f32 = 768.0;
const MAX_READING_WINDOW_W: f32 = 960.0;

#[allow(dead_code)]
pub fn compute_layout(input: &PopupInput, screen: ScreenSize) -> PopupLayoutSpec {
    let screen_w = if screen.width.is_finite() && screen.width > 0.0 {
        screen.width
    } else {
        DEFAULT_SCREEN_W
    };
    let screen_h = if screen.height.is_finite() && screen.height > 0.0 {
        screen.height
    } else {
        DEFAULT_SCREEN_H
    };

    let char_count = input.body.chars().count();
    let is_compact_screen = screen_h <= 800.0 || screen_w <= 1150.0;

    let body_font_size: f32 = match char_count {
        0..=140 => 26.0,
        141..=360 => 22.0,
        361..=700 => 19.5,
        _ => {
            if screen_h <= 800.0 {
                16.5
            } else {
                18.0
            }
        }
    };
    let body_line_height = (body_font_size * 1.42).round();

    let header_font_size = if is_compact_screen { 18.0 } else { 20.0 };
    let button_font_size = if is_compact_screen { 18.0 } else { 20.0 };
    let meta_font_size = if is_compact_screen { 14.0 } else { 15.0 };

    let target_w: f32 = match char_count {
        0..=140 => 680.0,
        141..=360 => 760.0,
        361..=700 => 860.0,
        _ => 940.0,
    };

    let max_w_ratio = if is_compact_screen { 0.92 } else { 0.72 };
    let max_window_w = (screen_w * max_w_ratio).min(MAX_READING_WINDOW_W);
    let min_w = 480.0_f32.min((screen_w * 0.95).max(300.0));
    let window_w = target_w
        .min(max_window_w.max(300.0))
        .max(min_w)
        .round();

    let inner_text_w = (window_w - 84.0).max(200.0);
    let avg_char_w = body_font_size * 0.60;
    let chars_per_line = (inner_text_w / avg_char_w).floor().max(12.0);

    let mut total_lines = 0.0_f32;
    let normalized = input.body.replace("\r\n", "\n").replace('\r', "\n");
    let paragraphs: Vec<&str> = normalized.split('\n').collect();
    for (idx, para) in paragraphs.iter().enumerate() {
        let trimmed_len = para.chars().count();
        if trimmed_len == 0 {
            total_lines += 1.0;
        } else {
            total_lines += (trimmed_len as f32 / chars_per_line).ceil().max(1.0);
        }
        if idx + 1 < paragraphs.len() {
            total_lines += 0.35;
        }
    }
    if total_lines < 2.0 {
        total_lines = 2.0;
    }

    // Kart içi üst/alt dolgu (44 px) + güvenlik payı (16 px)
    let estimated_body_height = (total_lines * body_line_height + 60.0).ceil();

    let header_h = 76.0;
    let footer_countdown_h = 48.0;
    let outer_padding_h = 68.0;
    let actions_h = match input.reply_type {
        ReplyType::AckOnly | ReplyType::YesNo => 76.0,
        ReplyType::FreeText => {
            let quick_count = input.quick_replies.len();
            let quick_rows = if quick_count == 0 {
                0
            } else {
                quick_count.div_ceil(3)
            };
            72.0 + (quick_rows as f32 * 52.0)
        }
    };
    let chrome_h = header_h + actions_h + footer_countdown_h + outer_padding_h;

    let max_h_ratio = if screen_h <= 800.0 { 0.90 } else { 0.85 };
    let max_window_h = (screen_h * max_h_ratio).max(220.0);
    let min_h = (chrome_h + 120.0).min(max_window_h).max(220.0);

    let desired_h = chrome_h + estimated_body_height.max(120.0);
    let needs_scroll = desired_h > max_window_h;
    let window_h = desired_h.min(max_window_h).max(min_h).round();

    PopupLayoutSpec {
        window_w,
        window_h,
        min_w: min_w.min(window_w).round(),
        min_h: min_h.min(window_h).round(),
        body_font_size,
        body_line_height,
        header_font_size,
        button_font_size,
        meta_font_size,
        estimated_body_height,
        needs_scroll,
    }
}

/// Win32 çok satırlı `EDIT` kontrolü için tüm satır sonlarını `\r\n` biçimine normalize eder.
#[allow(dead_code)]
pub fn normalize_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE_915_CHAR_BODY: &str = concat!(
        "1. dönem 2. yazılı sınavları kapsamında \"Okul Geneli Ortak Yazılı Sınavlar\" için eba üzerinde OYSS, ",
        "zümre başkanlarımızın erişimine açılmıştır. Zümre başkanlarımız sınav gününe kadar kurumlarındaki zümre ",
        "öğretmenleriyle kendi sorularını hazırlayarak sisteme kaydedebilirler. Sınav tarihinden 4 gün önce ise ",
        "Bakanlık Soru Havuzundaki soruları görebilecek ve sınav kağıdı oluşturabileceklerdir. (Yılbaşı tatili ",
        "nedeniyle 4 Ocak tarihindeki sınavlar için Soru Havuzu erişimi 30 Aralık'ta, 5 Ocak'taki sınavlar için ",
        "ise 31 Aralık'ta gerçekleşecektir.)\n",
        "Yazılı sınavların sorunsuz yürütülmesi için destekleriniz ve koordinasyonunuz çok önemlidir. İyi akşamlar...",
        "Yazılı Sınavlar\" için eba üzerinde OYSS, zümre başkanlarımızın erişimine açılmıştır. Zümre başkanlarımız ",
        "sınav gününe kadar kurumlarındaki zümre öğretmenleriyle kendi sorularını hazırlayarak sisteme kaydedebilirler. ",
        "Sınav tarihinden 4 gün önce ise Bakanlık Soru Havuzundaki soruları görebilecek ve sınav kağıdı oluşturabileceklerdir. ",
        "(Yılbaşı tatili nedeniyle 4 Ocak tarihindeki sınavlar için Soru Havuzu erişimi 30 Aralık'ta, 5 Ocak'taki sınavlar için ise 31 Aralık'ta gerçekleşecektir.)"
    );

    fn make_input(body: &str, reply_type: ReplyType, quick_replies: Vec<String>) -> PopupInput {
        PopupInput {
            announcement_id: "ann-layout-1".to_string(),
            body: body.to_string(),
            reply_type,
            important: false,
            quick_replies,
            timeout_secs: 60,
            audio_player: None,
        }
    }

    #[test]
    fn test_short_message_uses_large_font_and_compact_window() {
        let input = make_input("Öğretmenler odasında 10 dakika sonra toplantı var.", ReplyType::AckOnly, vec![]);
        let spec = compute_layout(&input, ScreenSize { width: 1920.0, height: 1080.0 });
        assert_eq!(spec.body_font_size, 26.0);
        assert!((640.0..=760.0).contains(&spec.window_w), "window_w={}", spec.window_w);
        assert!(!spec.needs_scroll);
    }

    #[test]
    fn test_example_915_char_message_readable_across_screens() {
        let input = make_input(EXAMPLE_915_CHAR_BODY, ReplyType::AckOnly, vec![]);
        let screens = [
            (1024.0_f32, 768.0_f32, false),
            (1366.0_f32, 768.0_f32, false),
            (1920.0_f32, 1080.0_f32, true),
            (3840.0_f32, 2160.0_f32, true),
        ];

        for (w, h, expect_no_scroll) in screens {
            let spec = compute_layout(&input, ScreenSize { width: w, height: h });
            assert!(spec.window_w <= 960.0, "{w}x{h}: window_w={}", spec.window_w);
            assert!(spec.window_w <= w * 0.92, "{w}x{h}: window_w={}", spec.window_w);
            let max_h_ratio = if h <= 800.0 { 0.90 } else { 0.85 };
            assert!(spec.window_h <= h * max_h_ratio + 0.5, "{w}x{h}: window_h={}", spec.window_h);
            if h <= 800.0 {
                assert!((16.5..=18.0).contains(&spec.body_font_size), "{w}x{h}: font={}", spec.body_font_size);
            } else {
                assert_eq!(spec.body_font_size, 18.0, "{w}x{h}: font={}", spec.body_font_size);
            }
            if expect_no_scroll {
                assert!(!spec.needs_scroll, "{w}x{h}: expected no scroll, spec={spec:?}");
            }
        }
    }

    #[test]
    fn test_small_screen_freetext_six_quick_replies_preserves_body_space() {
        let body = "ğ".repeat(1000);
        let quick = (1..=6).map(|i| format!("Seçenek {i}")).collect();
        let input = make_input(&body, ReplyType::FreeText, quick);
        let spec = compute_layout(&input, ScreenSize { width: 1024.0, height: 768.0 });
        assert!(spec.window_h <= 768.0 * 0.90 + 0.5);
        assert!(spec.needs_scroll);
        assert!(spec.estimated_body_height >= 120.0);
        // chrome_h (368 px) + en az 120 px gövde alanı = 488 px; min_h kromdan küçük olamaz
        assert!(spec.min_h >= 488.0, "min_h={} < 488.0", spec.min_h);
        assert!(spec.window_h - 368.0 >= 120.0, "actual body={}", spec.window_h - 368.0);
    }

    #[test]
    fn test_zero_or_tiny_screen_size_is_safe() {
        let input = make_input(EXAMPLE_915_CHAR_BODY, ReplyType::AckOnly, vec![]);
        for screen in [
            ScreenSize { width: 0.0, height: 0.0 },
            ScreenSize { width: -100.0, height: 500.0 },
            ScreenSize { width: 320.0, height: 240.0 },
        ] {
            let spec = compute_layout(&input, screen);
            assert!(spec.window_w >= 300.0, "screen={screen:?}, spec={spec:?}");
            assert!(spec.window_h >= 220.0, "screen={screen:?}, spec={spec:?}");
            assert!(spec.min_w <= spec.window_w);
            assert!(spec.min_h <= spec.window_h);
        }
    }

    #[test]
    fn test_typography_tiers_use_unicode_char_count() {
        let screen = ScreenSize { width: 1920.0, height: 1080.0 };
        let cases = [
            (140, 26.0),
            (141, 22.0),
            (360, 22.0),
            (361, 19.5),
            (700, 19.5),
            (701, 18.0),
        ];
        for (len, expected_font) in cases {
            let body = "ş".repeat(len);
            let input = make_input(&body, ReplyType::AckOnly, vec![]);
            let spec = compute_layout(&input, screen);
            assert_eq!(spec.body_font_size, expected_font, "len={len}");
        }
    }

    #[test]
    fn test_normalize_crlf_handles_mixed_line_endings() {
        assert_eq!(normalize_crlf("a\nb\r\nc\rd"), "a\r\nb\r\nc\r\nd");
        assert_eq!(normalize_crlf("tek satır"), "tek satır");
        assert_eq!(normalize_crlf(""), "");
    }
}
