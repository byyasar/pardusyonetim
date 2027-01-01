//! Popup sürecini çalıştırma ve FIFO duyuru kuyruğu yönetimi.

use crate::session::SessionInfo;
use chrono::Utc;
use protocol::{AgentToServer, DeliveryStatus, PopupInput, PopupOutput};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tracing::{debug, warn};

/// Duyuru penceresi çalıştırıcı soyutlaması (testlerde mocklanabilir).
pub trait PopupRunner: Send + Sync {
    fn run(
        &self,
        input: PopupInput,
        session: SessionInfo,
    ) -> Pin<Box<dyn Future<Output = PopupOutput> + Send + '_>>;
}

/// Harici `popup` ikili dosyasını stdin/stdout JSON ile çalıştıran gerçek uygulayıcı.
#[derive(Debug, Clone)]
pub struct ProcessPopupRunner {
    popup_bin: PathBuf,
}

impl ProcessPopupRunner {
    pub fn new(popup_bin: PathBuf) -> Self {
        Self { popup_bin }
    }

    /// Popup sürecini dışarıdan iptal edilebilir (`oneshot`) şekilde çalıştırır.
    /// İptal sinyali gelirse çocuk süreç sonlandırılır ve `None` döner;
    /// kullanıcı kendi kapatırsa `Some(PopupOutput)` döner.
    pub async fn run_cancellable(
        &self,
        input: PopupInput,
        session: SessionInfo,
        cancel_rx: tokio::sync::oneshot::Receiver<()>,
    ) -> Option<PopupOutput> {
        let mut cmd = Command::new(&self.popup_bin);
        cmd.env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        for key in ALLOWED_POPUP_ENV_VARS {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }

        #[cfg(target_os = "linux")]
        {
            if let Some(ref display) = session.display {
                cmd.env("DISPLAY", display);
            }
            if let Some(ref xauth) = session.xauthority {
                cmd.env("XAUTHORITY", xauth);
            }
            if let Some(ref runtime_dir) = session.xdg_runtime_dir {
                cmd.env("XDG_RUNTIME_DIR", runtime_dir);
                let pulse_sock = format!("{runtime_dir}/pulse/native");
                if std::path::Path::new(&pulse_sock).exists() {
                    cmd.env("PULSE_SERVER", format!("unix:{pulse_sock}"));
                }
            }
            if is_running_as_root() {
                if let (Some(uid), Some(gid)) = (session.uid, session.gid) {
                    cmd.uid(uid);
                    cmd.gid(gid);
                    if let Some(ref home) = session.home_dir {
                        cmd.env("HOME", home);
                    }
                    if let Some(ref user) = session.active_user {
                        cmd.env("USER", user);
                    }
                }
            }
        }

        #[cfg(not(target_os = "linux"))]
        let _ = &session;

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                warn!(popup_bin = %self.popup_bin.display(), "Canlı anons popup başlatılamadı: {err}");
                return None;
            }
        };

        if let Some(mut stdin) = child.stdin.take() {
            if let Ok(payload) = serde_json::to_vec(&input) {
                let _ = stdin.write_all(&payload).await;
                let _ = stdin.shutdown().await;
            }
            drop(stdin);
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let io_and_wait = async {
            let read_stdout = async {
                let mut buf = Vec::new();
                if let Some(mut out) = stdout {
                    let _ = out.read_to_end(&mut buf).await;
                }
                buf
            };
            let read_stderr = async {
                let mut buf = Vec::new();
                if let Some(mut err) = stderr {
                    let _ = err.read_to_end(&mut buf).await;
                }
                buf
            };
            let (stdout_buf, stderr_buf) = tokio::join!(read_stdout, read_stderr);
            let status = child.wait().await;
            (status, stdout_buf, stderr_buf)
        };

        tokio::select! {
            _ = cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                None
            }
            (status, stdout_buf, stderr_buf) = io_and_wait => {
                let stderr_text = String::from_utf8_lossy(&stderr_buf);
                if let Ok(exit_status) = status {
                    if !exit_status.success() {
                        warn!(
                            exit = %exit_status,
                            stderr = %stderr_text.trim(),
                            "Canlı anons popup hata ile kapandı"
                        );
                    }
                }
                let output = serde_json::from_slice::<PopupOutput>(&stdout_buf).unwrap_or(PopupOutput {
                    status: DeliveryStatus::Dismissed,
                    reply_text: None,
                });
                Some(output)
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn is_running_as_root() -> bool {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(euid_str) = rest.split_whitespace().nth(1) {
                    return euid_str == "0";
                }
            }
        }
    }
    false
}

/// Popup sürecine mevcut ortamdan güvenli şekilde aktarılabilecek ortam değişkenleri.
const ALLOWED_POPUP_ENV_VARS: &[&str] = &[
    "PATH",
    "LANG",
    "LC_ALL",
    "HOME",
    "USER",
    "LOGNAME",
    "DISPLAY",
    "XAUTHORITY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    // Windows GUI / OpenGL / sistem DLL yükleyici için gerekli güvenli değişkenler
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "USERNAME",
    "TEMP",
    "TMP",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "OS",
];

impl PopupRunner for ProcessPopupRunner {
    fn run(
        &self,
        input: PopupInput,
        session: SessionInfo,
    ) -> Pin<Box<dyn Future<Output = PopupOutput> + Send + '_>> {
        Box::pin(async move {
            let mut cmd = Command::new(&self.popup_bin);
            cmd.env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            for key in ALLOWED_POPUP_ENV_VARS {
                if let Ok(val) = std::env::var(key) {
                    cmd.env(key, val);
                }
            }

            #[cfg(target_os = "linux")]
            {
                if let Some(ref display) = session.display {
                    cmd.env("DISPLAY", display);
                }
                if let Some(ref xauth) = session.xauthority {
                    cmd.env("XAUTHORITY", xauth);
                }
                if let Some(ref runtime_dir) = session.xdg_runtime_dir {
                    cmd.env("XDG_RUNTIME_DIR", runtime_dir);
                    let pulse_sock = format!("{runtime_dir}/pulse/native");
                    if std::path::Path::new(&pulse_sock).exists() {
                        cmd.env("PULSE_SERVER", format!("unix:{pulse_sock}"));
                    }
                }
                if is_running_as_root() {
                    if let (Some(uid), Some(gid)) = (session.uid, session.gid) {
                        cmd.uid(uid);
                        cmd.gid(gid);
                        if let Some(ref home) = session.home_dir {
                            cmd.env("HOME", home);
                        }
                        if let Some(ref user) = session.active_user {
                            cmd.env("USER", user);
                        }
                    }
                }
            }

            #[cfg(not(target_os = "linux"))]
            let _ = &session;

            let mut child = match cmd.spawn() {
                Ok(child) => child,
                Err(err) => {
                    warn!(
                        popup_bin = %self.popup_bin.display(),
                        "Popup süreci başlatılamadı: {err}"
                    );
                    return PopupOutput {
                        status: DeliveryStatus::Dismissed,
                        reply_text: None,
                    };
                }
            };

            if let Some(mut stdin) = child.stdin.take() {
                match serde_json::to_vec(&input) {
                    Ok(payload) => {
                        if let Err(err) = stdin.write_all(&payload).await {
                            warn!("Popup stdin yazma hatası: {err}");
                        }
                        let _ = stdin.shutdown().await;
                    }
                    Err(err) => {
                        warn!("PopupInput serileştirme hatası: {err}");
                    }
                }
                drop(stdin);
            }

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let io_and_wait = async {
                let read_stdout = async {
                    let mut buf = Vec::new();
                    if let Some(mut out) = stdout {
                        let _ = out.read_to_end(&mut buf).await;
                    }
                    buf
                };
                let read_stderr = async {
                    let mut buf = Vec::new();
                    if let Some(mut err) = stderr {
                        let _ = err.read_to_end(&mut buf).await;
                    }
                    buf
                };
                let (stdout_buf, stderr_buf) = tokio::join!(read_stdout, read_stderr);
                let status = child.wait().await;
                (status, stdout_buf, stderr_buf)
            };

            // Süresiz (timeout_secs == 0) duyurularda güvenlik zaman aşımı uygulanmaz.
            let wait_result = if input.timeout_secs == 0 {
                Ok(io_and_wait.await)
            } else {
                let safety_timeout = Duration::from_secs(input.timeout_secs as u64 + 10);
                tokio::time::timeout(safety_timeout, io_and_wait).await
            };

            match wait_result {
                Ok((Ok(exit_status), stdout_buf, stderr_buf)) => {
                    let stderr_text = String::from_utf8_lossy(&stderr_buf);
                    if !stderr_text.trim().is_empty() {
                        debug!(
                            stderr = %stderr_text.trim(),
                            "Popup stderr çıktısı"
                        );
                    }
                    match serde_json::from_slice::<PopupOutput>(&stdout_buf) {
                        Ok(output) => output,
                        Err(err) => {
                            warn!(
                                exit = %exit_status,
                                raw = %String::from_utf8_lossy(&stdout_buf).trim(),
                                stderr = %stderr_text.trim(),
                                "Popup çıktısı ayrıştırılamadı: {err}"
                            );
                            PopupOutput {
                                status: DeliveryStatus::Dismissed,
                                reply_text: None,
                            }
                        }
                    }
                }
                Ok((Err(err), _, _)) => {
                    warn!("Popup süreci bekleme hatası: {err}");
                    PopupOutput {
                        status: DeliveryStatus::Dismissed,
                        reply_text: None,
                    }
                }
                Err(_) => {
                    warn!(
                        announcement_id = %input.announcement_id,
                        "Popup güvenlik zaman aşımına uğradı, süreç sonlandırılıyor"
                    );
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    PopupOutput {
                        status: DeliveryStatus::TimedOut,
                        reply_text: None,
                    }
                }
            }
        })
    }
}

/// Eşzamanlı gelen duyuruları FIFO sırayla tek tek işleyen kuyruk.
pub struct AnnouncementQueue {
    tx: mpsc::UnboundedSender<PopupInput>,
}

impl AnnouncementQueue {
    /// Arka planda çalışan tek bir FIFO işçi göreviyle yeni kuyruk oluşturur.
    pub fn new<R, F>(
        runner: Arc<R>,
        session_detector: F,
        result_tx: mpsc::UnboundedSender<AgentToServer>,
    ) -> Self
    where
        R: PopupRunner + 'static,
        F: Fn() -> SessionInfo + Send + Sync + 'static,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<PopupInput>();

        tokio::spawn(async move {
            while let Some(input) = rx.recv().await {
                let announcement_id = input.announcement_id.clone();
                let session = session_detector();

                let result = if session.active_user.is_none() {
                    AgentToServer::AnnouncementResult {
                        announcement_id,
                        status: DeliveryStatus::NoActiveSession,
                        reply_text: None,
                        teacher_name: None,
                        responded_at: Utc::now().to_rfc3339(),
                    }
                } else if session.is_locked {
                    AgentToServer::AnnouncementResult {
                        announcement_id,
                        status: DeliveryStatus::ScreenLocked,
                        reply_text: None,
                        teacher_name: session.teacher_name.clone(),
                        responded_at: Utc::now().to_rfc3339(),
                    }
                } else {
                    let teacher_name = session.teacher_name.clone();
                    let output = runner.run(input, session).await;
                    AgentToServer::AnnouncementResult {
                        announcement_id,
                        status: output.status,
                        reply_text: output.reply_text,
                        teacher_name,
                        responded_at: Utc::now().to_rfc3339(),
                    }
                };

                if result_tx.send(result).is_err() {
                    debug!("Sonuç kanalı kapandı, duyuru kuyruğu işçisi sonlandırılıyor");
                    break;
                }
            }
        });

        Self { tx }
    }

    /// Yeni bir duyuruyu FIFO kuyruğunun sonuna ekler.
    pub fn enqueue(&self, input: PopupInput) {
        if self.tx.send(input).is_err() {
            warn!("Duyuru kuyruğu işçisi kapalı, duyuru eklenemedi");
        }
    }
}
