//! Platforma özgü hafif JPEG ekran görüntüsü yakalama ve sunucuya yükleme modülü.
//!
//! - Windows: Saf Win32 GDI (`BitBlt` + `GetDIBits`) — sıfır GPU bağımlılığı.
//! - Linux (Pardus ETAP 23): Kullanıcı oturumu (`uid/gid`, `DISPLAY`, `XAUTHORITY`) içinde
//!   saf Rust `x11rb` X11 yakalama (Wayland için `grim` yedeği).

use crate::session::SessionInfo;
use crate::updater::ws_url_to_http_base;
use jpeg_encoder::{ColorType, Encoder};
use std::io::Write;
use tracing::{debug, warn};

/// RGB24 piksel tamponunu en-boy oranını koruyarak `max_width` genişliğine küçültür.
pub fn resize_rgb_bilinear(
    rgb: &[u8],
    src_w: u32,
    src_h: u32,
    max_width: u32,
) -> (Vec<u8>, u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (Vec::new(), 0, 0);
    }
    if src_w <= max_width || max_width == 0 {
        return (rgb.to_vec(), src_w, src_h);
    }

    let dst_w = max_width;
    let dst_h = (((src_h as u64) * (dst_w as u64)) / (src_w as u64)).max(1) as u32;
    let mut dst = vec![0u8; (dst_w as usize) * (dst_h as usize) * 3];

    let x_scale = (src_w as f32) / (dst_w as f32);
    let y_scale = (src_h as f32) / (dst_h as f32);

    for dy in 0..dst_h {
        let sy = ((dy as f32 + 0.5) * y_scale - 0.5).clamp(0.0, (src_h - 1) as f32);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = sy - y0 as f32;

        for dx in 0..dst_w {
            let sx = ((dx as f32 + 0.5) * x_scale - 0.5).clamp(0.0, (src_w - 1) as f32);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = sx - x0 as f32;

            let i00 = ((y0 * src_w + x0) * 3) as usize;
            let i10 = ((y0 * src_w + x1) * 3) as usize;
            let i01 = ((y1 * src_w + x0) * 3) as usize;
            let i11 = ((y1 * src_w + x1) * 3) as usize;
            let out_idx = ((dy * dst_w + dx) * 3) as usize;

            for c in 0..3 {
                let top = rgb[i00 + c] as f32 * (1.0 - wx) + rgb[i10 + c] as f32 * wx;
                let bot = rgb[i01 + c] as f32 * (1.0 - wx) + rgb[i11 + c] as f32 * wx;
                let val = top * (1.0 - wy) + bot * wy;
                dst[out_idx + c] = val.clamp(0.0, 255.0) as u8;
            }
        }
    }

    (dst, dst_w, dst_h)
}

/// RGB24 tamponunu belirtilen kalitede JPEG bayt dizisine kodlar.
pub fn encode_rgb_to_jpeg(
    rgb: &[u8],
    width: u32,
    height: u32,
    quality: u8,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > u16::MAX as u32 || height > u16::MAX as u32 {
        return Err("Geçersiz ekran görüntüsü boyutu".to_string());
    }
    let mut out = Vec::with_capacity((width * height / 6) as usize);
    let encoder = Encoder::new(&mut out, quality.clamp(30, 92));
    encoder
        .encode(rgb, width as u16, height as u16, ColorType::Rgb)
        .map_err(|e| format!("JPEG kodlama hatası: {e}"))?;
    Ok(out)
}

/// `etap-mys-agent --capture-screen` modu: ekranı çekip stdout'a `[w:u32 LE][h:u32 LE][jpeg...]` yazar.
pub fn run_capture_screen_to_stdout(max_width: u32, quality: u8) -> i32 {
    match capture_local_jpeg(max_width, quality) {
        Ok((jpeg, w, h)) => {
            let mut stdout = std::io::stdout().lock();
            if stdout.write_all(&w.to_le_bytes()).is_err()
                || stdout.write_all(&h.to_le_bytes()).is_err()
                || stdout.write_all(&jpeg).is_err()
            {
                return 1;
            }
            let _ = stdout.flush();
            0
        }
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

fn capture_local_jpeg(max_width: u32, quality: u8) -> Result<(Vec<u8>, u32, u32), String> {
    #[cfg(target_os = "windows")]
    {
        let (rgb, sw, sh) = capture_windows_rgb()?;
        let (resized, dw, dh) = resize_rgb_bilinear(&rgb, sw, sh, max_width);
        let jpeg = encode_rgb_to_jpeg(&resized, dw, dh, quality)?;
        return Ok((jpeg, dw, dh));
    }

    #[cfg(target_os = "linux")]
    {
        match capture_linux_x11_rgb() {
            Ok((rgb, sw, sh)) => {
                let (resized, dw, dh) = resize_rgb_bilinear(&rgb, sw, sh, max_width);
                let jpeg = encode_rgb_to_jpeg(&resized, dw, dh, quality)?;
                Ok((jpeg, dw, dh))
            }
            Err(x11_err) => {
                // Wayland ortamı için `grim` yedeğini dene
                if let Ok(out) = std::process::Command::new("grim")
                    .args(["-t", "jpeg", "-q", &quality.clamp(30, 92).to_string(), "-"])
                    .output()
                {
                    if out.status.success() && !out.stdout.is_empty() {
                        return Ok((out.stdout, max_width, 0));
                    }
                }
                Err(x11_err)
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (max_width, quality);
        Err("Bu platformda ekran görüntüsü yakalama desteklenmiyor".to_string())
    }
}

#[cfg(target_os = "windows")]
#[allow(clippy::chunks_exact_to_as_chunks)]
fn capture_windows_rgb() -> Result<(Vec<u8>, u32, u32), String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    unsafe {
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        if width <= 0 || height <= 0 {
            return Err("Ekran çözünürlüğü alınamadı".to_string());
        }

        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err("Ekran DC açılamadı".to_string());
        }

        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return Err("Uyumlu DC oluşturulamadı".to_string());
        }

        let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
        if bitmap.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err("Bitmap oluşturulamadı".to_string());
        }

        let old_obj = SelectObject(mem_dc, bitmap as _);
        let blt_ok = BitBlt(mem_dc, 0, 0, width, height, screen_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_obj);

        if blt_ok == 0 {
            DeleteObject(bitmap as _);
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err("BitBlt başarısız oldu".to_string());
        }

        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = width;
        bi.bmiHeader.biHeight = -height; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        let pixel_count = (width as usize) * (height as usize);
        let mut bgra = vec![0u8; pixel_count * 4];
        let lines = GetDIBits(
            mem_dc,
            bitmap,
            0,
            height as u32,
            bgra.as_mut_ptr() as _,
            &mut bi,
            DIB_RGB_COLORS,
        );

        DeleteObject(bitmap as _);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);

        if lines == 0 {
            return Err("GetDIBits başarısız oldu".to_string());
        }

        let mut rgb = Vec::with_capacity(pixel_count * 3);
        for px in bgra.chunks_exact(4) {
            rgb.push(px[2]); // R
            rgb.push(px[1]); // G
            rgb.push(px[0]); // B
        }

        Ok((rgb, width as u32, height as u32))
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::chunks_exact_to_as_chunks)]
fn capture_linux_x11_rgb() -> Result<(Vec<u8>, u32, u32), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};

    let (conn, screen_num) =
        x11rb::connect(None).map_err(|e| format!("X11 ekranına bağlanılamadı: {e}"))?;
    let screen = &conn.setup().roots[screen_num];
    let width = screen.width_in_pixels;
    let height = screen.height_in_pixels;
    if width == 0 || height == 0 {
        return Err("X11 ekran boyutu sıfır".to_string());
    }

    let reply = conn
        .get_image(
            ImageFormat::Z_PIXMAP,
            screen.root,
            0,
            0,
            width,
            height,
            !0u32,
        )
        .map_err(|e| format!("X11 GetImage isteği başarısız: {e}"))?
        .reply()
        .map_err(|e| format!("X11 GetImage yanıtı alınamadı: {e}"))?;

    let pixel_count = (width as usize) * (height as usize);
    let data = &reply.data;
    if data.len() < pixel_count * 4 {
        return Err("Beklenmeyen X11 piksel formatı".to_string());
    }

    let mut rgb = Vec::with_capacity(pixel_count * 3);
    // Standart little-endian X11 24/32-bit ZPixmap: B, G, R, X
    for px in data[..pixel_count * 4].chunks_exact(4) {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }

    Ok((rgb, width as u32, height as u32))
}

/// Ekran görüntüsünü çekip merkezi sunucuya `POST /api/agent/screenshot` ile yükler.
pub async fn capture_and_upload_screenshot(
    server_ws_url: String,
    token: String,
    board_id: String,
    max_width: u32,
    quality: u8,
    session: SessionInfo,
) {
    let Some(base) = ws_url_to_http_base(&server_ws_url) else {
        return;
    };

    let capture_res: Result<(Vec<u8>, u32, u32), String> = if session.active_user.is_none() {
        Err("Aktif oturum yok".to_string())
    } else {
        #[cfg(target_os = "linux")]
        {
            capture_linux_via_subprocess(max_width, quality, &session).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            tokio::task::spawn_blocking(move || capture_local_jpeg(max_width, quality))
                .await
                .unwrap_or_else(|e| Err(format!("Yakalama görevi hatası: {e}")))
        }
    };

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(_) => return,
    };

    let url = match capture_res {
        Ok((jpeg, w, h)) => {
            debug!(%board_id, width = w, height = h, bytes = jpeg.len(), "Ekran görüntüsü yüklüyor");
            let u = format!(
                "{base}/api/agent/screenshot?board_id={}&width={w}&height={h}&is_locked={}",
                urlencoded(&board_id),
                session.is_locked
            );
            let _ = client
                .post(&u)
                .bearer_auth(&token)
                .header("Content-Type", "image/jpeg")
                .body(jpeg)
                .send()
                .await;
            return;
        }
        Err(err) => {
            warn!(%board_id, "Ekran görüntüsü alınamadı: {err}");
            format!(
                "{base}/api/agent/screenshot?board_id={}&is_locked={}&error={}",
                urlencoded(&board_id),
                session.is_locked,
                urlencoded(&err)
            )
        }
    };

    let _ = client.post(&url).bearer_auth(&token).send().await;
}

#[cfg(target_os = "linux")]
async fn capture_linux_via_subprocess(
    max_width: u32,
    quality: u8,
    session: &SessionInfo,
) -> Result<(Vec<u8>, u32, u32), String> {
    use std::process::Stdio;

    let exe = std::env::current_exe().map_err(|e| format!("current_exe hatası: {e}"))?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--capture-screen")
        .arg("--max-width")
        .arg(max_width.to_string())
        .arg("--quality")
        .arg(quality.to_string())
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(ref display) = session.display {
        cmd.env("DISPLAY", display);
    } else {
        cmd.env("DISPLAY", ":0");
    }
    if let Some(ref xauth) = session.xauthority {
        cmd.env("XAUTHORITY", xauth);
    }
    if let Some(ref rt) = session.xdg_runtime_dir {
        cmd.env("XDG_RUNTIME_DIR", rt);
    }
    if let Some(ref home) = session.home_dir {
        cmd.env("HOME", home);
    }
    if let Some(ref user) = session.active_user {
        cmd.env("USER", user);
    }
    if let (Some(uid), Some(gid)) = (session.uid, session.gid) {
        cmd.uid(uid).gid(gid);
    }

    let output = tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output())
        .await
        .map_err(|_| "Ekran görüntüsü yakalama zaman aşımına uğradı".to_string())?
        .map_err(|e| format!("Ekran yakalama alt süreci başlatılamadı: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "Ekran görüntüsü alınamadı".to_string()
        } else {
            stderr
        });
    }

    if output.stdout.len() < 12 {
        return Err("Boş ekran görüntüsü çıktısı".to_string());
    }
    let w = u32::from_le_bytes([
        output.stdout[0],
        output.stdout[1],
        output.stdout[2],
        output.stdout[3],
    ]);
    let h = u32::from_le_bytes([
        output.stdout[4],
        output.stdout[5],
        output.stdout[6],
        output.stdout[7],
    ]);
    Ok((output.stdout[8..].to_vec(), w, h))
}

fn urlencoded(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::chunks_exact_to_as_chunks)]
    fn test_resize_and_encode_jpeg() {
        // 8x4 kırmızı-mavi test görüntüsü -> 4x2 küçültüp JPEG kodla
        let mut rgb = vec![0u8; 8 * 4 * 3];
        for px in rgb.chunks_exact_mut(3) {
            px[0] = 200;
            px[1] = 80;
            px[2] = 40;
        }
        let (resized, dw, dh) = resize_rgb_bilinear(&rgb, 8, 4, 4);
        assert_eq!((dw, dh), (4, 2));
        assert_eq!(resized.len(), 4 * 2 * 3);

        let jpeg = encode_rgb_to_jpeg(&resized, dw, dh, 70).unwrap();
        assert!(jpeg.len() > 20);
        assert_eq!(&jpeg[0..2], &[0xFF, 0xD8]); // JPEG SOI
    }
}
