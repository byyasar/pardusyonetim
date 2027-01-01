//! Wake-on-LAN (WoL) sihirli paket gönderimi ve çoklu VLAN röle seçimi.

use crate::api::ApiError;
use crate::auth::AuthenticatedAdmin;
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use chrono::Utc;
use protocol::{build_wol_magic_packet, BoardSummary, ServerToAgent, UiEvent, WolDispatchResult};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tracing::{info, warn};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct WolRequest {
    pub board_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct WolResponse {
    pub request_id: String,
    pub results: Vec<WolDispatchResult>,
}

/// Hedef tahta ile aynı VLAN/alt ağda bulunan çevrimiçi bir röle tahta seçer.
/// Önce `subnet_cidr`, yoksa `broadcast_ip` eşleşmesine bakar.
pub fn pick_vlan_relay_board<'a>(
    target: &BoardSummary,
    all_boards: &'a [BoardSummary],
    online_ids: &HashSet<String>,
) -> Option<&'a BoardSummary> {
    let target_subnet = target
        .subnet_cidr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target_bcast = target
        .broadcast_ip
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(sub) = target_subnet {
        if let Some(relay) = all_boards.iter().find(|b| {
            b.id != target.id
                && online_ids.contains(&b.id)
                && b.subnet_cidr.as_deref().map(str::trim) == Some(sub)
        }) {
            return Some(relay);
        }
    }

    if let Some(bcast) = target_bcast {
        if let Some(relay) = all_boards.iter().find(|b| {
            b.id != target.id
                && online_ids.contains(&b.id)
                && b.broadcast_ip.as_deref().map(str::trim) == Some(bcast)
        }) {
            return Some(relay);
        }
    }

    None
}

/// Sunucunun kendi ağ arayüzünden UDP port 9 üzerinden 102 baytlık WoL sihirli paketi gönderir.
pub async fn send_magic_packet_udp(mac: &str, broadcast_ip: Option<&str>) -> Result<(), String> {
    let packet = build_wol_magic_packet(mac).map_err(|e| e.to_string())?;
    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("UDP soketi açılamadı: {e}"))?;
    socket
        .set_broadcast(true)
        .map_err(|e| format!("UDP broadcast etkinleştirilemedi: {e}"))?;

    let mut targets: Vec<String> = vec!["255.255.255.255:9".to_string()];
    if let Some(bcast) = broadcast_ip
        .map(str::trim)
        .filter(|s| s.parse::<Ipv4Addr>().is_ok() && *s != "255.255.255.255")
    {
        targets.push(format!("{bcast}:9"));
    }

    let mut any_sent = false;
    let mut last_err = None;
    for target in &targets {
        match socket.send_to(&packet, target).await {
            Ok(_) => any_sent = true,
            Err(err) => last_err = Some(format!("{target}: {err}")),
        }
    }

    if any_sent {
        Ok(())
    } else {
        Err(last_err.unwrap_or_else(|| "WoL paketi gönderilemedi.".to_string()))
    }
}

/// `POST /api/boards/wol` — Tekil veya toplu Wake-on-LAN (sunucu + çoklu VLAN rölesi).
pub async fn send_wol_boards(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<WolRequest>,
) -> Result<Json<WolResponse>, ApiError> {
    if req.board_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "Uyandırmak için en az bir tahta seçilmelidir.".to_string(),
        ));
    }

    let all_boards = state.db.list_boards().await?;
    let online_ids: HashSet<String> = state.online_board_ids().await.into_iter().collect();
    let request_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    let mut seen = HashSet::new();
    let mut results = Vec::new();

    for board_id in req.board_ids {
        if !seen.insert(board_id.clone()) {
            continue;
        }

        let Some(board) = all_boards.iter().find(|b| b.id == board_id) else {
            results.push(WolDispatchResult {
                request_id: request_id.clone(),
                board_id,
                board_name: "Bilinmeyen Tahta".to_string(),
                mac_address: None,
                sent_from_server: false,
                relay_board_id: None,
                relay_board_name: None,
                relay_ok: None,
                error: Some("Tahta kaydı bulunamadı.".to_string()),
                updated_at: now.clone(),
            });
            continue;
        };

        let Some(mac) = board
            .mac_address
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            let res = WolDispatchResult {
                request_id: request_id.clone(),
                board_id: board.id.clone(),
                board_name: board.name.clone(),
                mac_address: None,
                sent_from_server: false,
                relay_board_id: None,
                relay_board_name: None,
                relay_ok: None,
                error: Some(
                    "MAC adresi tanımlı değil. Tahta bir kez bağlanmalı veya MAC elle girilmelidir."
                        .to_string(),
                ),
                updated_at: now.clone(),
            };
            state.broadcast_ui(UiEvent::WolResultUpdated(res.clone()));
            results.push(res);
            continue;
        };

        let server_res = send_magic_packet_udp(mac, board.broadcast_ip.as_deref()).await;
        let sent_from_server = server_res.is_ok();
        if let Err(ref err) = server_res {
            warn!(board_id = %board.id, %mac, "Sunucu doğrudan WoL UDP hatası: {err}");
        }

        let mut relay_board_id = None;
        let mut relay_board_name = None;
        let mut relay_ok = None;

        if let Some(relay) = pick_vlan_relay_board(board, &all_boards, &online_ids) {
            let sent = state
                .send_to_agent(
                    &relay.id,
                    ServerToAgent::SendWol {
                        request_id: request_id.clone(),
                        target_board_id: board.id.clone(),
                        mac_address: mac.to_string(),
                        broadcast_ip: board.broadcast_ip.clone(),
                    },
                )
                .await;
            if sent {
                info!(
                    target_board = %board.id,
                    relay_board = %relay.id,
                    %mac,
                    "WoL paketi VLAN röle ajanına iletildi"
                );
                relay_board_id = Some(relay.id.clone());
                relay_board_name = Some(relay.name.clone());
            } else {
                relay_ok = Some(false);
            }
        }

        let error = if !sent_from_server && relay_board_id.is_none() {
            Some(
                server_res
                    .err()
                    .unwrap_or_else(|| "WoL paketi gönderilemedi.".to_string()),
            )
        } else {
            None
        };

        let result = WolDispatchResult {
            request_id: request_id.clone(),
            board_id: board.id.clone(),
            board_name: board.name.clone(),
            mac_address: Some(mac.to_string()),
            sent_from_server,
            relay_board_id,
            relay_board_name,
            relay_ok,
            error,
            updated_at: now.clone(),
        };

        state.broadcast_ui(UiEvent::WolResultUpdated(result.clone()));
        results.push(result);
    }

    Ok(Json(WolResponse {
        request_id,
        results,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_board(
        id: &str,
        online: bool,
        mac: Option<&str>,
        subnet: Option<&str>,
        bcast: Option<&str>,
    ) -> BoardSummary {
        BoardSummary {
            id: id.to_string(),
            name: id.to_string(),
            hostname: id.to_string(),
            ip: "10.0.0.1".to_string(),
            active_user: None,
            is_locked: false,
            online,
            agent_version: "0.5.4".to_string(),
            group_id: None,
            group_name: None,
            group_color: None,
            mac_address: mac.map(str::to_string),
            broadcast_ip: bcast.map(str::to_string),
            subnet_cidr: subnet.map(str::to_string),
            last_seen_at: String::new(),
            created_at: String::new(),
        }
    }

    #[test]
    fn test_pick_vlan_relay_board_matches_subnet_then_broadcast() {
        let target = make_board(
            "b-target",
            false,
            Some("AA:BB:CC:DD:EE:FF"),
            Some("10.20.30.0/24"),
            Some("10.20.30.255"),
        );
        let other_vlan = make_board(
            "b-other",
            true,
            None,
            Some("10.20.40.0/24"),
            Some("10.20.40.255"),
        );
        let same_vlan = make_board(
            "b-relay",
            true,
            None,
            Some("10.20.30.0/24"),
            Some("10.20.30.255"),
        );
        let all = vec![target.clone(), other_vlan, same_vlan];
        let online: HashSet<String> = ["b-other", "b-relay"]
            .into_iter()
            .map(str::to_string)
            .collect();

        let picked = pick_vlan_relay_board(&target, &all, &online).unwrap();
        assert_eq!(picked.id, "b-relay");

        let only_other_online: HashSet<String> = ["b-other"].into_iter().map(str::to_string).collect();
        assert!(pick_vlan_relay_board(&target, &all, &only_other_online).is_none());
    }
}
