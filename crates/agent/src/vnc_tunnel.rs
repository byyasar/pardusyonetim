//! Ajan tarafı VNC ters WebSocket tüneli yöneticisi.
//!
//! - Linux (Pardus ETAP): Oturuma özel geçici `x11vnc -localhost -nopw -once` başlatır ve
//!   yerel TCP soketini sunucunun `/ws/vnc-agent/{session_id}` uç noktasına köprüler.
//! - Windows: Yapılandırılabilir yerel VNC sunucusuna (`VNC_ADDR`, varsayılan `127.0.0.1:5900`)
//!   bağlanıp aynı ters tüneli kurar.

use crate::session::SessionInfo;
use futures_util::{SinkExt, StreamExt};
use protocol::AgentToServer;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use tracing::debug;
use tracing::{info, warn};

/// Ajanın merkezi WebSocket adresinden `/ws/vnc-agent/{session_id}` adresini üretir.
pub fn ws_url_to_vnc_agent_url(server_ws_url: &str, session_id: &str) -> Result<String, String> {
    let trimmed = server_ws_url.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        ("wss://", r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        ("ws://", r)
    } else {
        return Err(format!("Geçersiz WebSocket sunucu adresi: {server_ws_url}"));
    };
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.is_empty() {
        return Err(format!("Sunucu adresi boş: {server_ws_url}"));
    }
    Ok(format!("{scheme}{host_port}/ws/vnc-agent/{session_id}"))
}

/// Yerel TCP akışı ile sunucu WebSocket bağlantısı arasında çift yönlü ikili köprü kurar.
pub async fn bridge_tcp_and_ws<T, W>(tcp: T, ws: W)
where
    T: AsyncRead + AsyncWrite + Unpin,
    W: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (mut tcp_r, mut tcp_w) = tokio::io::split(tcp);
    let (mut ws_tx, mut ws_rx) = ws.split();
    let mut buf = vec![0u8; 32 * 1024];

    loop {
        tokio::select! {
            read_res = tcp_r.read(&mut buf) => {
                match read_res {
                    Ok(0) => break,
                    Ok(n) => {
                        if ws_tx.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            ws_msg = ws_rx.next() => {
                match ws_msg {
                    Some(Ok(Message::Binary(data))) => {
                        if tcp_w.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = ws_tx.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }

    let _ = ws_tx.send(Message::Close(None)).await;
    let _ = tcp_w.shutdown().await;
}

/// Aktif VNC ters tünel oturumlarını yönetir ve bağlantı kopuşunda temizler.
#[derive(Clone, Default)]
pub struct VncTunnelManager {
    sessions: Arc<Mutex<HashMap<String, JoinHandle<()>>>>,
}

impl VncTunnelManager {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_session(
        &self,
        session_id: String,
        view_only: bool,
        server_ws_url: String,
        token: String,
        vnc_addr: String,
        session_info: SessionInfo,
        outgoing_tx: mpsc::UnboundedSender<AgentToServer>,
    ) {
        self.stop_session(&session_id);

        let sessions_ref = Arc::clone(&self.sessions);
        let sid_key = session_id.clone();
        let handle = tokio::spawn(async move {
            if let Err(err) = run_single_vnc_tunnel(
                &session_id,
                view_only,
                &server_ws_url,
                &token,
                &vnc_addr,
                &session_info,
            )
            .await
            {
                warn!(%session_id, "VNC ters tünel hatası: {err}");
                let _ = outgoing_tx.send(AgentToServer::VncError {
                    session_id: session_id.clone(),
                    error: err,
                });
            }
            if let Ok(mut map) = sessions_ref.lock() {
                map.remove(&session_id);
            }
        });

        if let Ok(mut map) = self.sessions.lock() {
            map.insert(sid_key, handle);
        }
    }

    pub fn stop_session(&self, session_id: &str) {
        if let Ok(mut map) = self.sessions.lock() {
            if let Some(handle) = map.remove(session_id) {
                handle.abort();
            }
        }
    }

    pub fn stop_all(&self) {
        if let Ok(mut map) = self.sessions.lock() {
            for (_, handle) in map.drain() {
                handle.abort();
            }
        }
    }
}

async fn run_single_vnc_tunnel(
    session_id: &str,
    view_only: bool,
    server_ws_url: &str,
    token: &str,
    vnc_addr: &str,
    session_info: &SessionInfo,
) -> Result<(), String> {
    let target_ws_url = ws_url_to_vnc_agent_url(server_ws_url, session_id)?;

    let mut request = target_ws_url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("VNC WebSocket adresi oluşturulamadı: {e}"))?;
    let auth_val = HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|e| format!("Authorization başlığı geçersiz: {e}"))?;
    request.headers_mut().insert("Authorization", auth_val);

    #[cfg(target_os = "linux")]
    {
        let _ = vnc_addr;
        let (tcp, mut spawned_child) = connect_or_spawn_linux_vnc(view_only, session_info).await?;
        let (ws_stream, _) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(|e| format!("Sunucu VNC tünel bağlantısı açılamadı: {e}"))?;

        info!(%session_id, "VNC ters tüneli kuruldu (x11vnc)");
        bridge_tcp_and_ws(tcp, ws_stream).await;
        debug!(%session_id, "VNC ters tüneli sonlandı");

        if let Some(ref mut child) = spawned_child {
            let _ = child.kill().await;
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let _ = session_info;
        // Önce yerel harici VNC sunucusu (ör. TightVNC) çalışıyor mu diye hızlıca kontrol et (300ms);
        // yoksa sıfır kurulum gömülü RFB 3.8 sunucusunu kullan!
        let local_tcp = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            TcpStream::connect(vnc_addr),
        )
        .await
        .ok()
        .and_then(Result::ok);

        let (ws_stream, _) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(|e| format!("Sunucu VNC tünel bağlantısı açılamadı: {e}"))?;

        if let Some(tcp) = local_tcp {
            info!(%session_id, %vnc_addr, "VNC ters tüneli kuruldu (harici VNC)");
            bridge_tcp_and_ws(tcp, ws_stream).await;
        } else {
            info!(%session_id, "VNC ters tüneli kuruldu (gömülü Windows RFB 3.8)");
            crate::embedded_vnc::serve_embedded_windows_vnc(ws_stream, "ETAP Windows", view_only)
                .await?;
        }
        debug!(%session_id, "VNC ters tüneli sonlandı");
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (view_only, session_info);
        let tcp = TcpStream::connect(vnc_addr)
            .await
            .map_err(|e| format!("Yerel VNC sunucusuna ({vnc_addr}) bağlanılamadı: {e}"))?;
        let (ws_stream, _) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(|e| format!("Sunucu VNC tünel bağlantısı açılamadı: {e}"))?;
        info!(%session_id, "VNC ters tüneli kuruldu");
        bridge_tcp_and_ws(tcp, ws_stream).await;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
async fn connect_or_spawn_linux_vnc(
    view_only: bool,
    session: &SessionInfo,
) -> Result<(TcpStream, Option<tokio::process::Child>), String> {
    use tokio::process::Command;

    let display = session.display.as_deref().unwrap_or(":0");
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Geçici VNC portu ayrılamadı: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Geçici VNC portu okunamadı: {e}"))?
        .port();
    drop(listener);

    let mut cmd = Command::new("x11vnc");
    cmd.args([
        "-localhost",
        "-nopw",
        "-once",
        "-noxdamage",
        "-shared",
        "-rfbport",
        &port.to_string(),
        "-display",
        display,
    ]);
    if let Some(ref xauth) = session.xauthority {
        cmd.args(["-auth", xauth]);
    } else {
        cmd.args(["-auth", "guess"]);
    }
    if view_only {
        cmd.arg("-viewonly");
    }
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "x11vnc başlatılamadı ({e}). Tahtada 'sudo apt install x11vnc' kurulu olduğundan emin olun."
        )
    })?;

    let addr = format!("127.0.0.1:{port}");
    for _ in 0..25 {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "x11vnc beklenmedik şekilde sonlandı (kod: {status}). Aktif X11 oturumu açık mı?"
            ));
        }
        if let Ok(stream) = TcpStream::connect(&addr).await {
            return Ok((stream, Some(child)));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let _ = child.kill().await;
    Err("x11vnc yerel bağlantı zaman aşımına uğradı.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ws_url_to_vnc_agent_url() {
        assert_eq!(
            ws_url_to_vnc_agent_url("ws://192.168.1.10:8080/ws/agent", "sess-1").unwrap(),
            "ws://192.168.1.10:8080/ws/vnc-agent/sess-1"
        );
        assert_eq!(
            ws_url_to_vnc_agent_url("wss://mys.okul.local/ws/agent", "abc").unwrap(),
            "wss://mys.okul.local/ws/vnc-agent/abc"
        );
        assert!(ws_url_to_vnc_agent_url("http://invalid", "abc").is_err());
    }
}
