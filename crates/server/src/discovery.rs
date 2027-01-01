//! Yerel ağda otomatik sunucu keşfi (UDP Broadcast Discovery) yanıtlayıcısı.

use crate::config::Config;
use protocol::{
    discovery_proof_payload, DiscoveryRequest, DiscoveryResponse, DISCOVERY_REQ_MAGIC,
    DISCOVERY_RESP_MAGIC, DISCOVERY_UDP_PORT,
};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use tracing::{debug, info, warn};

/// SHA-256 hex özetini üretir (sunucu kimlik kanıtı).
pub fn compute_discovery_proof(nonce: &str, token: &str) -> String {
    let payload = discovery_proof_payload(nonce, token);
    let digest = Sha256::digest(payload.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn extract_ws_port(bind_addr: &str) -> u16 {
    bind_addr
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .unwrap_or(8080)
}

/// Arka planda UDP `DISCOVERY_UDP_PORT` (varsayılan 8081) üzerinde keşif isteklerini dinler.
pub fn spawn_discovery_responder(config: Config) {
    let udp_port = std::env::var("DISCOVERY_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or(DISCOVERY_UDP_PORT);
    let ws_port = extract_ws_port(&config.bind_addr);
    let token = config.agent_token;

    tokio::spawn(async move {
        let bind_udp = format!("0.0.0.0:{udp_port}");
        let socket = match UdpSocket::bind(&bind_udp).await {
            Ok(s) => s,
            Err(err) => {
                warn!("Otomatik keşif UDP portu ({bind_udp}) açılamadı: {err}");
                return;
            }
        };
        let _ = socket.set_broadcast(true);
        info!("Otomatik sunucu keşfi (UDP Discovery) {bind_udp} üzerinde aktif");

        let mut buf = [0u8; 2048];
        loop {
            let Ok((len, peer)) = socket.recv_from(&mut buf).await else {
                continue;
            };
            let Ok(req) = serde_json::from_slice::<DiscoveryRequest>(&buf[..len]) else {
                continue;
            };
            if req.magic != DISCOVERY_REQ_MAGIC || req.nonce.trim().is_empty() || req.nonce.len() > 128
            {
                continue;
            }

            let resp = DiscoveryResponse {
                magic: DISCOVERY_RESP_MAGIC.to_string(),
                nonce: req.nonce.clone(),
                ws_port,
                ws_path: "/ws/agent".to_string(),
                use_tls: false,
                token_proof: compute_discovery_proof(&req.nonce, &token),
            };
            if let Ok(bytes) = serde_json::to_vec(&resp) {
                if let Err(err) = socket.send_to(&bytes, peer).await {
                    debug!(%peer, "Keşif yanıtı gönderilemedi: {err}");
                } else {
                    debug!(%peer, ws_port, "Keşif isteğine sunucu adresi yanıtlandı");
                }
            }
        }
    });
}
