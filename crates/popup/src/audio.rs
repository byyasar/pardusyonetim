//! Bildirim penceresi için platform-güvenli sesli uyarı modülü.

use std::time::Duration;

use rodio::source::{SineWave, Source, Zero};
use rodio::{OutputStream, Sink};

/// Arka plan iş parçacığında kısa bir uyarı sesi çalar.
/// Ses cihazı yoksa veya erişilemiyorsa hata vermeden sessizce döner.
pub fn play_alert_sound(important: bool) {
    let _ = std::thread::Builder::new()
        .name("etap-popup-audio".to_string())
        .spawn(move || {
            play_chime_blocking(important);
        });
}

fn play_chime_blocking(important: bool) {
    let Ok((_stream, stream_handle)) = OutputStream::try_default() else {
        return;
    };
    let Ok(sink) = Sink::try_new(&stream_handle) else {
        return;
    };

    if important {
        let first = SineWave::new(880.0)
            .take_duration(Duration::from_millis(160))
            .fade_in(Duration::from_millis(10))
            .amplify(0.20);
        let gap = Zero::<f32>::new(1, 48_000).take_duration(Duration::from_millis(90));
        let second = SineWave::new(1046.5)
            .take_duration(Duration::from_millis(200))
            .fade_in(Duration::from_millis(10))
            .amplify(0.22);

        sink.append(first);
        sink.append(gap);
        sink.append(second);
    } else {
        let chime = SineWave::new(880.0)
            .take_duration(Duration::from_millis(180))
            .fade_in(Duration::from_millis(10))
            .amplify(0.18);

        sink.append(chime);
    }

    sink.sleep_until_end();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_audio_alert_does_not_panic_without_device() {
        play_alert_sound(false);
        play_alert_sound(true);
    }
}
