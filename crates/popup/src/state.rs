//! GUI-bağımsız bildirim penceresi durum makinesi.

use protocol::{DeliveryStatus, PopupInput, PopupOutput, MAX_ANNOUNCEMENT_CHARS};

/// Bildirim penceresinin zaman aşımı ve kullanıcı etkileşimi durumunu yönetir.
pub struct PopupState {
    input: PopupInput,
    elapsed_secs: f32,
}

impl PopupState {
    /// Verilen duyuru girdisiyle yeni bir pencere durumu oluşturur.
    pub fn new(input: PopupInput) -> Self {
        Self {
            input,
            elapsed_secs: 0.0,
        }
    }

    /// Başlangıç duyuru girdisine salt okunur erişim sağlar.
    pub fn input(&self) -> &PopupInput {
        &self.input
    }

    /// Duyurunun süresiz (`timeout_secs == 0`) olup olmadığını döndürür.
    pub fn is_unlimited(&self) -> bool {
        self.input.timeout_secs == 0
    }

    /// Geçen toplam süreyi günceller; zaman aşımı dolduysa `TimedOut` sonucunu döndürür.
    /// Süresiz (`timeout_secs == 0`) duyurularda asla zaman aşımı oluşmaz.
    pub fn tick(&mut self, elapsed_secs: f32) -> Option<PopupOutput> {
        self.elapsed_secs = elapsed_secs.max(0.0);
        if self.is_unlimited() {
            return None;
        }
        if self.remaining_secs() <= 0.0 {
            Some(PopupOutput {
                status: DeliveryStatus::TimedOut,
                reply_text: None,
            })
        } else {
            None
        }
    }

    /// Öğretmenin duyuruyu okuduğunu onayladığı (`Read`) sonucu üretir.
    pub fn acknowledge(&mut self) -> PopupOutput {
        PopupOutput {
            status: DeliveryStatus::Read,
            reply_text: None,
        }
    }

    /// Evet/Hayır sorusu için `Replied` sonucunu üretir.
    pub fn answer_yes_no(&mut self, yes: bool) -> PopupOutput {
        let reply = if yes { "Evet" } else { "Hayır" };
        PopupOutput {
            status: DeliveryStatus::Replied,
            reply_text: Some(reply.to_string()),
        }
    }

    /// Hızlı cevap veya serbest metin yanıtını doğrular; boşsa `None`, geçerliyse `Replied` döndürür.
    pub fn submit_reply(&mut self, text: String) -> Option<PopupOutput> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let capped: String = trimmed.chars().take(MAX_ANNOUNCEMENT_CHARS).collect();
        Some(PopupOutput {
            status: DeliveryStatus::Replied,
            reply_text: Some(capped),
        })
    }

    /// Pencerenin `✕` veya işletim sistemi kapatma düğmesiyle kapatıldığını (`Dismissed`) üretir.
    pub fn dismiss(&mut self) -> PopupOutput {
        PopupOutput {
            status: DeliveryStatus::Dismissed,
            reply_text: None,
        }
    }

    /// Zaman aşımına kalan saniye miktarını döndürür (en az `0.0`).
    pub fn remaining_secs(&self) -> f32 {
        (self.input.timeout_secs as f32 - self.elapsed_secs).max(0.0)
    }

    /// Geri sayım çubuğu için `[0.0, 1.0]` aralığında kalan süre oranını döndürür.
    pub fn progress(&self) -> f32 {
        if self.is_unlimited() {
            return 1.0;
        }
        let total = self.input.timeout_secs as f32;
        (self.remaining_secs() / total).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::ReplyType;

    fn sample_input(reply_type: ReplyType, timeout_secs: u32) -> PopupInput {
        PopupInput {
            announcement_id: "ann-1".to_string(),
            body: "Öğretmenler odasında kısa toplantı var.".to_string(),
            reply_type,
            important: false,
            quick_replies: vec!["Tamam".to_string(), "Geliyorum".to_string()],
            timeout_secs,
            audio_player: None,
        }
    }

    #[test]
    fn test_unlimited_popup_never_times_out() {
        let mut state = PopupState::new(sample_input(ReplyType::AckOnly, 0));
        assert!(state.is_unlimited());
        assert_eq!(state.progress(), 1.0);
        assert!(state.tick(0.0).is_none());
        assert!(state.tick(99999.0).is_none());
    }

    #[test]
    fn test_ack_only_read_and_timeout() {
        let mut state = PopupState::new(sample_input(ReplyType::AckOnly, 30));
        assert_eq!(state.remaining_secs(), 30.0);
        assert!((state.progress() - 1.0).abs() < 1e-5);

        let ack = state.acknowledge();
        assert_eq!(
            ack,
            PopupOutput {
                status: DeliveryStatus::Read,
                reply_text: None,
            }
        );

        let mut timeout_state = PopupState::new(sample_input(ReplyType::AckOnly, 30));
        assert_eq!(timeout_state.tick(10.0), None);
        assert!((timeout_state.remaining_secs() - 20.0).abs() < 1e-5);
        assert!((timeout_state.progress() - (20.0 / 30.0)).abs() < 1e-4);

        assert_eq!(timeout_state.tick(29.9), None);
        let timed_out = timeout_state.tick(30.0);
        assert_eq!(
            timed_out,
            Some(PopupOutput {
                status: DeliveryStatus::TimedOut,
                reply_text: None,
            })
        );
        assert_eq!(timeout_state.remaining_secs(), 0.0);
        assert_eq!(timeout_state.progress(), 0.0);
    }

    #[test]
    fn test_yes_no_and_dismiss() {
        let mut yes_state = PopupState::new(sample_input(ReplyType::YesNo, 300));
        assert_eq!(
            yes_state.answer_yes_no(true),
            PopupOutput {
                status: DeliveryStatus::Replied,
                reply_text: Some("Evet".to_string()),
            }
        );

        let mut no_state = PopupState::new(sample_input(ReplyType::YesNo, 300));
        assert_eq!(
            no_state.answer_yes_no(false),
            PopupOutput {
                status: DeliveryStatus::Replied,
                reply_text: Some("Hayır".to_string()),
            }
        );

        let mut dismiss_state = PopupState::new(sample_input(ReplyType::YesNo, 300));
        assert_eq!(
            dismiss_state.dismiss(),
            PopupOutput {
                status: DeliveryStatus::Dismissed,
                reply_text: None,
            }
        );
    }

    #[test]
    fn test_free_text_quick_reply_and_empty_guard() {
        let mut state = PopupState::new(sample_input(ReplyType::FreeText, 300));

        assert_eq!(state.submit_reply(String::new()), None);
        assert_eq!(state.submit_reply("   \t\n  ".to_string()), None);

        let quick = state.submit_reply("  Geliyorum  ".to_string());
        assert_eq!(
            quick,
            Some(PopupOutput {
                status: DeliveryStatus::Replied,
                reply_text: Some("Geliyorum".to_string()),
            })
        );
    }

    #[test]
    fn test_free_text_reply_capped_to_max_chars() {
        let mut state = PopupState::new(sample_input(ReplyType::FreeText, 300));
        let oversized = "ş".repeat(protocol::MAX_ANNOUNCEMENT_CHARS + 250);
        let result = state
            .submit_reply(oversized)
            .expect("dolu yanıt Replied üretmeli");
        assert_eq!(result.status, DeliveryStatus::Replied);
        let reply = result.reply_text.expect("reply_text dolu olmalı");
        assert_eq!(reply.chars().count(), protocol::MAX_ANNOUNCEMENT_CHARS);
    }
}
