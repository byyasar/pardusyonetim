//! Ajan tarafında aktif ağ arayüzü (MAC, alt ağ CIDR, broadcast IP) tespiti ve yerel WoL gönderimi.

use protocol::build_wol_magic_packet;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use protocol::normalize_mac_address;
use std::net::Ipv4Addr;
use tokio::net::UdpSocket;

/// Tahtanın varsayılan ağ arayüzüne ait tespit edilen ağ kimliği.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkInfo {
    pub mac_address: Option<String>,
    pub broadcast_ip: Option<String>,
    pub subnet_cidr: Option<String>,
}

/// `/proc/net/route` çıktısından varsayılan rota (`Destination == 00000000`) arayüz adını ayıklar.
pub fn parse_linux_default_iface(route_table: &str) -> Option<String> {
    for line in route_table.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 && cols[1] == "00000000" {
            let iface = cols[0].trim();
            if !iface.is_empty() && iface != "lo" {
                return Some(iface.to_string());
            }
        }
    }
    None
}

/// IPv4 adresi ve önek uzunluğundan `(subnet_cidr, broadcast_ip)` hesaplar.
pub fn ipv4_cidr_to_subnet_and_broadcast(ip: Ipv4Addr, prefix: u8) -> Option<(String, String)> {
    if prefix == 0 || prefix > 32 {
        return None;
    }
    let ip_u32 = u32::from(ip);
    let mask = if prefix == 32 {
        u32::MAX
    } else {
        u32::MAX << (32 - prefix)
    };
    let network = Ipv4Addr::from(ip_u32 & mask);
    let broadcast = Ipv4Addr::from((ip_u32 & mask) | !mask);
    Some((format!("{network}/{prefix}"), broadcast.to_string()))
}

/// `ip -4 -o addr show dev <iface>` çıktısından `(subnet_cidr, broadcast_ip)` ayrıştırır.
pub fn parse_linux_ip_addr_output(output: &str) -> Option<(String, String)> {
    for line in output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        for i in 0..tokens.len() {
            if tokens[i] == "inet" {
                if let Some(cidr_str) = tokens.get(i + 1) {
                    if let Some((ip_part, prefix_part)) = cidr_str.split_once('/') {
                        if let (Ok(ip), Ok(prefix)) =
                            (ip_part.parse::<Ipv4Addr>(), prefix_part.parse::<u8>())
                        {
                            if !ip.is_loopback() {
                                return ipv4_cidr_to_subnet_and_broadcast(ip, prefix);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// Çalışma zamanında varsayılan ağ kartının MAC, alt ağ ve broadcast bilgisini tespit eder.
pub fn detect_primary_network() -> NetworkInfo {
    #[cfg(target_os = "linux")]
    {
        detect_linux_network()
    }

    #[cfg(target_os = "windows")]
    {
        detect_windows_network()
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        NetworkInfo::default()
    }
}

#[cfg(target_os = "linux")]
fn detect_linux_network() -> NetworkInfo {
    use std::fs;
    use std::process::Command;

    let route = fs::read_to_string("/proc/net/route").unwrap_or_default();
    let iface = parse_linux_default_iface(&route).or_else(|| {
        fs::read_dir("/sys/class/net")
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .find(|name| name != "lo" && !name.starts_with("docker") && !name.starts_with("veth"))
    });

    let Some(iface) = iface else {
        return NetworkInfo::default();
    };

    let mac_address = fs::read_to_string(format!("/sys/class/net/{iface}/address"))
        .ok()
        .and_then(|raw| normalize_mac_address(&raw).ok())
        .filter(|m| m != "00:00:00:00:00:00");

    let (subnet_cidr, broadcast_ip) = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "dev", &iface])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_linux_ip_addr_output(&String::from_utf8_lossy(&o.stdout)))
        .map(|(s, b)| (Some(s), Some(b)))
        .unwrap_or((None, None));

    NetworkInfo {
        mac_address,
        broadcast_ip,
        subnet_cidr,
    }
}

#[cfg(target_os = "windows")]
fn detect_windows_network() -> NetworkInfo {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // PowerShell ile aktif varsayılan ağ geçidine sahip arayüzün MAC ve IPv4 önekini al
    let ps_script = r#"
        $cfg = Get-NetIPConfiguration | Where-Object { $_.IPv4DefaultGateway -ne $null -and $_.NetAdapter.Status -eq 'Up' } | Select-Object -First 1
        if ($cfg) {
            $mac = $cfg.NetAdapter.MacAddress
            $ipObj = $cfg.IPv4Address | Select-Object -First 1
            if ($ipObj) {
                Write-Output "$mac|$($ipObj.IPAddress)|$($ipObj.PrefixLength)"
            }
        }
    "#;

    let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return NetworkInfo::default();
    };

    if !out.status.success() {
        return NetworkInfo::default();
    }

    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() != 3 {
        return NetworkInfo::default();
    }

    let mac_address = normalize_mac_address(parts[0]).ok();
    let (subnet_cidr, broadcast_ip) = match (
        parts[1].trim().parse::<Ipv4Addr>(),
        parts[2].trim().parse::<u8>(),
    ) {
        (Ok(ip), Ok(prefix)) => ipv4_cidr_to_subnet_and_broadcast(ip, prefix)
            .map(|(s, b)| (Some(s), Some(b)))
            .unwrap_or((None, None)),
        _ => (None, None),
    };

    NetworkInfo {
        mac_address,
        broadcast_ip,
        subnet_cidr,
    }
}

/// VLAN rölesi olarak yerel alt ağa UDP port 9 üzerinden 102 baytlık WoL sihirli paketi yollar.
pub async fn send_local_wol(mac: &str, broadcast_ip: Option<&str>) -> Result<(), String> {
    let packet = build_wol_magic_packet(mac).map_err(|e| e.to_string())?;
    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("Yerel UDP soketi açılamadı: {e}"))?;
    socket
        .set_broadcast(true)
        .map_err(|e| format!("UDP broadcast etkinleştirilemedi: {e}"))?;

    let mut targets = vec!["255.255.255.255:9".to_string()];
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
        Err(last_err.unwrap_or_else(|| "Yerel WoL paketi gönderilemedi.".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_linux_default_iface_and_ipv4_cidr() {
        let route = "\
Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT
enp3s0\t00000000\t01140A0A\t0003\t0\t0\t100\t00000000\t0\t0\t0
enp3s0\t00140A0A\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0
";
        assert_eq!(parse_linux_default_iface(route).as_deref(), Some("enp3s0"));

        let ip_out = "2: enp3s0    inet 10.20.30.45/24 brd 10.20.30.255 scope global dynamic enp3s0";
        let (subnet, bcast) = parse_linux_ip_addr_output(ip_out).unwrap();
        assert_eq!(subnet, "10.20.30.0/24");
        assert_eq!(bcast, "10.20.30.255");
    }
}
