//! Ajan tarafı otomatik sunucu keşfi (UDP Broadcast Discovery).
//!
//! Mevcut sunucu IP'sine erişilemediğinde yerel ağa UDP keşif isteği yayınlar,
//! aynı `AGENT_TOKEN` ile doğrulanmış yanıt veren sunucunun yeni WebSocket adresini döner.

use crate::network::detect_primary_network;
use crate::updater::sha256_hex;
use protocol::{
    discovery_proof_payload, DiscoveryRequest, DiscoveryResponse, DISCOVERY_REQ_MAGIC,
    DISCOVERY_RESP_MAGIC, DISCOVERY_UDP_PORT,
};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tracing::{debug, info};
use uuid::Uuid;

/// Sunucunun döndüğü `token_proof` değerini yerel `AGENT_TOKEN` ile doğrular.
pub fn verify_discovery_proof(nonce: &str, token: &str, provided_proof: &str) -> bool {
    let expected = sha256_hex(discovery_proof_payload(nonce, token).as_bytes());
    expected.eq_ignore_ascii_case(provided_proof.trim())
}

/// Yerel ağda UDP Broadcast ile geçerli ETAP MYS sunucusunu arar.
/// Bulursa `ws://<sunucu_ip>:<port>/ws/agent` (veya `wss://`) adresini döndürür.
pub async fn discover_server_ws_url(token: &str, timeout: Duration) -> Option<String> {
    let udp_port = std::env::var("DISCOVERY_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or(DISCOVERY_UDP_PORT);

    let socket = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    socket.set_broadcast(true).ok()?;

    let nonce = Uuid::new_v4().simple().to_string();
    let req = DiscoveryRequest {
        magic: DISCOVERY_REQ_MAGIC.to_string(),
        nonce: nonce.clone(),
    };
    let payload = serde_json::to_vec(&req).ok()?;

    let mut targets = vec![format!("255.255.255.255:{udp_port}")];
    let net = detect_primary_network();
    if let Some(bcast) = net.broadcast_ip {
        let target = format!("{bcast}:{udp_port}");
        if !targets.contains(&target) {
            targets.push(target);
        }
    }

    for target in &targets {
        let _ = socket.send_to(&payload, target).await;
    }
    debug!(?targets, "Otomatik sunucu keşif paketi yayınlandı");

    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 2048];

    loop {
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let remaining = deadline - now;
        let recv = tokio::time::timeout(remaining, socket.recv_from(&mut buf)).await;
        let Ok(Ok((len, peer))) = recv else {
            return None;
        };

        let Ok(resp) = serde_json::from_slice::<DiscoveryResponse>(&buf[..len]) else {
            continue;
        };
        if resp.magic != DISCOVERY_RESP_MAGIC || resp.nonce != nonce {
            continue;
        }
        if !verify_discovery_proof(&nonce, token, &resp.token_proof) {
            debug!(%peer, "Keşif yanıtı token kanıtı eşleşmedi, yok sayıldı");
            continue;
        }

        let scheme = if resp.use_tls { "wss" } else { "ws" };
        let path = if resp.ws_path.starts_with('/') {
            resp.ws_path
        } else {
            format!("/{}", resp.ws_path)
        };
        let discovered = format!("{scheme}://{}:{}{path}", peer.ip(), resp.ws_port);
        info!(server_url = %discovered, "Yeni ETAP MYS sunucu adresi otomatik keşfedildi");
        return Some(discovered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_verify_discovery_proof() {
        let proof = sha256_hex(discovery_proof_payload("n1", "secret-tok").as_bytes());
        assert!(verify_discovery_proof("n1", "secret-tok", &proof));
        assert!(!verify_discovery_proof("n1", "wrong-tok", &proof));
        assert!(!verify_discovery_proof("n2", "secret-tok", &proof));
    }
}
