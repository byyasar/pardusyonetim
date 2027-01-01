//! Sıfır kurulum gömülü RFB 3.8 (VNC) sunucusu.
//!
//! Harici VNC programı (TightVNC/UltraVNC) kurulu olmayan Windows tahtalarda
//! doğrudan Win32 GDI ekran yakalama + `SendInput` klavye/fare enjeksiyonu ile
//! noVNC istemcisine ters WebSocket tüneli üzerinden görüntü ve kontrol sağlar.

use futures_util::{Sink, SinkExt, Stream, StreamExt};
use std::collections::VecDeque;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info};

const RFB_VERSION: &[u8; 12] = b"RFB 003.008\n";
const TILE_SIZE: u16 = 64;

/// RFB 3.8 istemcisinin (`SetPixelFormat`) veya varsayılanın piksel düzeni.
#[derive(Debug, Clone, Copy)]
pub struct PixelFormat {
    pub bpp: u8,
    pub depth: u8,
    pub big_endian: bool,
    pub true_color: bool,
    pub red_max: u16,
    pub green_max: u16,
    pub blue_max: u16,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

impl Default for PixelFormat {
    fn default() -> Self {
        // 32-bit BGRA (little-endian: B@0, G@8, R@16, padding@24) — Win32 GetDIBits ile birebir uyumlu!
        Self {
            bpp: 32,
            depth: 24,
            big_endian: false,
            true_color: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 16,
            green_shift: 8,
            blue_shift: 0,
        }
    }
}

impl PixelFormat {
    fn to_bytes(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0] = self.bpp;
        out[1] = self.depth;
        out[2] = u8::from(self.big_endian);
        out[3] = u8::from(self.true_color);
        out[4..6].copy_from_slice(&self.red_max.to_be_bytes());
        out[6..8].copy_from_slice(&self.green_max.to_be_bytes());
        out[8..10].copy_from_slice(&self.blue_max.to_be_bytes());
        out[10] = self.red_shift;
        out[11] = self.green_shift;
        out[12] = self.blue_shift;
        out
    }

    fn from_bytes(b: &[u8]) -> Self {
        Self {
            bpp: b[0],
            depth: b[1],
            big_endian: b[2] != 0,
            true_color: b[3] != 0,
            red_max: u16::from_be_bytes([b[4], b[5]]),
            green_max: u16::from_be_bytes([b[6], b[7]]),
            blue_max: u16::from_be_bytes([b[8], b[9]]),
            red_shift: b[10],
            green_shift: b[11],
            blue_shift: b[12],
        }
    }

    fn is_native_bgra(&self) -> bool {
        self.bpp == 32
            && !self.big_endian
            && self.true_color
            && self.red_max == 255
            && self.green_max == 255
            && self.blue_max == 255
            && self.red_shift == 16
            && self.green_shift == 8
            && self.blue_shift == 0
    }
}

/// Değişen 64×64 karoları (veya `incremental == false` ise tüm karoları) hesaplar.
pub fn compute_dirty_tiles(
    prev: Option<&[u8]>,
    curr: &[u8],
    width: u16,
    height: u16,
    incremental: bool,
) -> Vec<(u16, u16, u16, u16)> {
    let w = width as usize;
    let h = height as usize;
    let expected = w * h * 4;
    if curr.len() < expected {
        return Vec::new();
    }
    let prev_valid = if incremental {
        prev.filter(|p| p.len() == expected)
    } else {
        None
    };

    let mut rects = Vec::new();
    let mut ty: u16 = 0;
    while ty < height {
        let th = TILE_SIZE.min(height - ty);
        let mut tx: u16 = 0;
        while tx < width {
            let tw = TILE_SIZE.min(width - tx);
            let dirty = match prev_valid {
                None => true,
                Some(p) => {
                    let mut changed = false;
                    for row in 0..th as usize {
                        let start = ((ty as usize + row) * w + tx as usize) * 4;
                        let end = start + (tw as usize) * 4;
                        if curr[start..end] != p[start..end] {
                            changed = true;
                            break;
                        }
                    }
                    changed
                }
            };
            if dirty {
                rects.push((tx, ty, tw, th));
            }
            tx = tx.saturating_add(TILE_SIZE);
        }
        ty = ty.saturating_add(TILE_SIZE);
    }
    rects
}

/// Bir dikdörtgenin piksel verisini istemcinin `PixelFormat`'ına göre kodlar.
fn encode_rect_pixels(
    bgra: &[u8],
    screen_w: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    pf: &PixelFormat,
    out: &mut Vec<u8>,
) {
    let sw = screen_w as usize;
    if pf.is_native_bgra() {
        for row in 0..h as usize {
            let start = ((y as usize + row) * sw + x as usize) * 4;
            let end = start + (w as usize) * 4;
            out.extend_from_slice(&bgra[start..end]);
        }
        return;
    }

    let bytes_per_px = (pf.bpp / 8).max(1) as usize;
    for row in 0..h as usize {
        let row_start = ((y as usize + row) * sw + x as usize) * 4;
        for col in 0..w as usize {
            let idx = row_start + col * 4;
            let b = bgra[idx] as u32;
            let g = bgra[idx + 1] as u32;
            let r = bgra[idx + 2] as u32;
            let rv = (r * pf.red_max as u32 / 255) << pf.red_shift;
            let gv = (g * pf.green_max as u32 / 255) << pf.green_shift;
            let bv = (b * pf.blue_max as u32 / 255) << pf.blue_shift;
            let pixel = rv | gv | bv;
            let raw = if pf.big_endian {
                pixel.to_be_bytes()
            } else {
                pixel.to_le_bytes()
            };
            match bytes_per_px {
                4 => out.extend_from_slice(&raw),
                2 => {
                    if pf.big_endian {
                        out.extend_from_slice(&raw[2..4]);
                    } else {
                        out.extend_from_slice(&raw[0..2]);
                    }
                }
                _ => out.push((pixel & 0xFF) as u8),
            }
        }
    }
}

/// WebSocket ikili akışından tam olarak `n` bayt okumak için tamponlu yardımcı.
struct WsByteReader<S> {
    rx: S,
    buf: VecDeque<u8>,
}

impl<S> WsByteReader<S>
where
    S: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    fn new(rx: S) -> Self {
        Self {
            rx,
            buf: VecDeque::with_capacity(4096),
        }
    }

    async fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, String> {
        while self.buf.len() < n {
            match self.rx.next().await {
                Some(Ok(Message::Binary(data))) => self.buf.extend(data.iter().copied()),
                Some(Ok(Message::Close(_))) | None => {
                    return Err("VNC istemcisi bağlantıyı kapattı".to_string());
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(format!("WebSocket okuma hatası: {e}")),
            }
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            if let Some(b) = self.buf.pop_front() {
                out.push(b);
            }
        }
        Ok(out)
    }

    fn has_buffered(&self) -> bool {
        !self.buf.is_empty()
    }
}

/// Windows üzerinde gömülü RFB 3.8 sunucusunu doğrudan ters WebSocket üzerinde çalıştırır.
#[cfg(target_os = "windows")]
pub async fn serve_embedded_windows_vnc<W>(
    ws: W,
    desktop_name: &str,
    view_only: bool,
) -> Result<(), String>
where
    W: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    serve_rfb_over_ws(
        ws,
        desktop_name,
        view_only,
        win32_vnc::capture_screen_bgra,
        win32_vnc::inject_pointer,
        win32_vnc::inject_key,
    )
    .await
}

/// Test edilebilir genel RFB 3.8 sunucu döngüsü.
pub async fn serve_rfb_over_ws<W, FC, FP, FK>(
    ws: W,
    desktop_name: &str,
    view_only: bool,
    mut capture_fn: FC,
    mut pointer_fn: FP,
    mut key_fn: FK,
) -> Result<(), String>
where
    W: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
    FC: FnMut() -> Result<(Vec<u8>, u16, u16), String>,
    FP: FnMut(u8, u16, u16, u16, u16),
    FK: FnMut(bool, u32),
{
    let (mut ws_tx, ws_rx) = ws.split();
    let mut reader = WsByteReader::new(ws_rx);

    // 1. ProtocolVersion handshake
    ws_tx
        .send(Message::Binary(RFB_VERSION.to_vec().into()))
        .await
        .map_err(|e| format!("RFB sürüm gönderilemedi: {e}"))?;
    let _client_ver = reader.read_exact(12).await?;

    // 2. Security handshake: SecurityType = None (1)
    ws_tx
        .send(Message::Binary(vec![1u8, 1u8].into()))
        .await
        .map_err(|e| format!("RFB güvenlik tipleri gönderilemedi: {e}"))?;
    let chosen = reader.read_exact(1).await?;
    if chosen[0] != 1 {
        let _ = ws_tx
            .send(Message::Binary(vec![0, 0, 0, 1].into()))
            .await;
        return Err("Desteklenmeyen RFB güvenlik türü".to_string());
    }
    ws_tx
        .send(Message::Binary(vec![0, 0, 0, 0].into()))
        .await
        .map_err(|e| format!("RFB SecurityResult gönderilemedi: {e}"))?;

    // 3. ClientInit
    let _shared = reader.read_exact(1).await?;

    // 4. İlk ekran boyutunu al ve ServerInit gönder
    let (initial_frame, mut width, mut height) = capture_fn()?;
    let mut pixel_format = PixelFormat::default();
    let name_bytes = desktop_name.as_bytes();
    let mut init_msg = Vec::with_capacity(24 + name_bytes.len());
    init_msg.extend_from_slice(&width.to_be_bytes());
    init_msg.extend_from_slice(&height.to_be_bytes());
    init_msg.extend_from_slice(&pixel_format.to_bytes());
    init_msg.extend_from_slice(&(name_bytes.len() as u32).to_be_bytes());
    init_msg.extend_from_slice(name_bytes);

    ws_tx
        .send(Message::Binary(init_msg.into()))
        .await
        .map_err(|e| format!("RFB ServerInit gönderilemedi: {e}"))?;

    info!(width, height, view_only, "Gömülü RFB 3.8 oturumu başladı");

    let mut prev_frame: Option<Vec<u8>> = None;
    let mut cached_first: Option<Vec<u8>> = Some(initial_frame);
    let mut pending_fb_req: Option<bool> = None; // Some(incremental)

    loop {
        // Bekleyen FramebufferUpdateRequest varsa kare gönder
        if let Some(incremental) = pending_fb_req {
            let (curr, cw, ch) = if let Some(first) = cached_first.take() {
                (first, width, height)
            } else {
                capture_fn()?
            };

            if cw == width && ch == height {
                let rects = compute_dirty_tiles(
                    prev_frame.as_deref(),
                    &curr,
                    width,
                    height,
                    incremental,
                );
                if !rects.is_empty() {
                    let bpp_bytes = (pixel_format.bpp / 8).max(1) as usize;
                    let mut out = Vec::with_capacity(4 + rects.len() * (12 + 64 * 64 * bpp_bytes));
                    out.push(0); // FramebufferUpdate
                    out.push(0); // padding
                    out.extend_from_slice(&(rects.len() as u16).to_be_bytes());
                    for (rx, ry, rw, rh) in rects {
                        out.extend_from_slice(&rx.to_be_bytes());
                        out.extend_from_slice(&ry.to_be_bytes());
                        out.extend_from_slice(&rw.to_be_bytes());
                        out.extend_from_slice(&rh.to_be_bytes());
                        out.extend_from_slice(&0i32.to_be_bytes()); // Raw encoding = 0
                        encode_rect_pixels(&curr, width, rx, ry, rw, rh, &pixel_format, &mut out);
                    }
                    ws_tx
                        .send(Message::Binary(out.into()))
                        .await
                        .map_err(|e| format!("FramebufferUpdate gönderilemedi: {e}"))?;
                    prev_frame = Some(curr);
                    pending_fb_req = None;
                } else {
                    // Değişiklik yoksa kısa bekle ama gelen fare/klavye olaylarını geciktirme
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(55)) => {
                            continue;
                        }
                        maybe_msg = reader.rx.next() => {
                            match maybe_msg {
                                Some(Ok(Message::Binary(data))) => reader.buf.extend(data.iter().copied()),
                                Some(Ok(Message::Close(_))) | None => break,
                                Some(Ok(_)) => continue,
                                Some(Err(e)) => return Err(format!("WebSocket okuma hatası: {e}")),
                            }
                        }
                    }
                }
            } else {
                width = cw;
                height = ch;
                prev_frame = Some(curr);
                pending_fb_req = None;
            }
        }

        // Eğer tamponda veri yoksa yeni istemci mesajı bekle
        if !reader.has_buffered() {
            match reader.rx.next().await {
                Some(Ok(Message::Binary(data))) => reader.buf.extend(data.iter().copied()),
                Some(Ok(Message::Ping(p))) => {
                    let _ = ws_tx.send(Message::Pong(p)).await;
                    continue;
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(format!("WebSocket okuma hatası: {e}")),
            }
        }

        // Tampondaki tüm RFB istemci mesajlarını işle
        while reader.has_buffered() {
            let msg_type = reader.read_exact(1).await?[0];
            match msg_type {
                0 => {
                    // SetPixelFormat: 3 pad + 16 pixel_format
                    let payload = reader.read_exact(19).await?;
                    pixel_format = PixelFormat::from_bytes(&payload[3..19]);
                    debug!(?pixel_format, "RFB istemci piksel formatı güncellendi");
                }
                2 => {
                    // SetEncodings: 1 pad + 2 count + count*4
                    let hdr = reader.read_exact(3).await?;
                    let count = u16::from_be_bytes([hdr[1], hdr[2]]) as usize;
                    let _ = reader.read_exact(count * 4).await?;
                }
                3 => {
                    // FramebufferUpdateRequest: incremental(1) + x(2) + y(2) + w(2) + h(2)
                    let payload = reader.read_exact(9).await?;
                    let incremental = payload[0] != 0;
                    pending_fb_req = Some(match pending_fb_req {
                        Some(false) => false, // tam güncelleme isteği öncelikli
                        _ => incremental,
                    });
                }
                4 => {
                    // KeyEvent: down(1) + pad(2) + keysym(4)
                    let payload = reader.read_exact(7).await?;
                    if !view_only {
                        let down = payload[0] != 0;
                        let keysym = u32::from_be_bytes([
                            payload[3], payload[4], payload[5], payload[6],
                        ]);
                        key_fn(down, keysym);
                    }
                }
                5 => {
                    // PointerEvent: mask(1) + x(2) + y(2)
                    let payload = reader.read_exact(5).await?;
                    if !view_only {
                        let mask = payload[0];
                        let x = u16::from_be_bytes([payload[1], payload[2]]);
                        let y = u16::from_be_bytes([payload[3], payload[4]]);
                        pointer_fn(mask, x, y, width, height);
                    }
                }
                6 => {
                    // ClientCutText: pad(3) + len(4) + text
                    let hdr = reader.read_exact(7).await?;
                    let len = u32::from_be_bytes([hdr[3], hdr[4], hdr[5], hdr[6]]) as usize;
                    if len <= 1024 * 1024 {
                        let _ = reader.read_exact(len).await?;
                    } else {
                        return Err("Aşırı büyük pano verisi".to_string());
                    }
                }
                other => {
                    debug!(msg_type = other, "Bilinmeyen RFB istemci mesajı");
                    break;
                }
            }
        }
    }

    let _ = ws_tx.send(Message::Close(None)).await;
    Ok(())
}

#[cfg(target_os = "windows")]
mod win32_vnc {
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::Once;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_BACK, VK_CONTROL, VK_DELETE,
        VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU,
        VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT,
        VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetCursorInfo, GetIconInfo, GetSystemMetrics, SetProcessDPIAware, CURSORINFO,
        CURSOR_SHOWING, DI_NORMAL, ICONINFO, SM_CXSCREEN, SM_CYSCREEN,
    };

    static PREV_BUTTON_MASK: AtomicU8 = AtomicU8::new(0);
    static DPI_INIT: Once = Once::new();

    fn ensure_dpi_aware() {
        DPI_INIT.call_once(|| unsafe {
            let _ = SetProcessDPIAware();
        });
    }

    pub fn capture_screen_bgra() -> Result<(Vec<u8>, u16, u16), String> {
        ensure_dpi_aware();
        unsafe {
            let width = GetSystemMetrics(SM_CXSCREEN);
            let height = GetSystemMetrics(SM_CYSCREEN);
            if width <= 0 || height <= 0 {
                return Err("Windows ekran çözünürlüğü alınamadı".to_string());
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
            if blt_ok != 0 {
                // Win32 BitBlt donanım fare imlecini yakalamaz; gerçek imleci bitmap üzerine çiz
                let mut ci: CURSORINFO = std::mem::zeroed();
                ci.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
                if GetCursorInfo(&mut ci) != 0
                    && (ci.flags & CURSOR_SHOWING) != 0
                    && !ci.hCursor.is_null()
                {
                    let mut ii: ICONINFO = std::mem::zeroed();
                    let (hx, hy) = if GetIconInfo(ci.hCursor, &mut ii) != 0 {
                        if !ii.hbmMask.is_null() {
                            DeleteObject(ii.hbmMask as _);
                        }
                        if !ii.hbmColor.is_null() {
                            DeleteObject(ii.hbmColor as _);
                        }
                        (ii.xHotspot as i32, ii.yHotspot as i32)
                    } else {
                        (0, 0)
                    };
                    let _ = DrawIconEx(
                        mem_dc,
                        ci.ptScreenPos.x - hx,
                        ci.ptScreenPos.y - hy,
                        ci.hCursor,
                        0,
                        0,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
            }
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
            bi.bmiHeader.biHeight = -height;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;

            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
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

            Ok((bgra, width as u16, height as u16))
        }
    }

    pub fn inject_pointer(mask: u8, x: u16, y: u16, screen_w: u16, screen_h: u16) {
        ensure_dpi_aware();
        let prev = PREV_BUTTON_MASK.swap(mask, Ordering::Relaxed);
        let dx = if screen_w > 1 {
            ((x as u64 * 65535) / (screen_w as u64 - 1)) as i32
        } else {
            0
        };
        let dy = if screen_h > 1 {
            ((y as u64 * 65535) / (screen_h as u64 - 1)) as i32
        } else {
            0
        };

        let mut flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
        let mut mouse_data: u32 = 0;

        // Sol tuş (bit 0)
        if (mask & 1) != 0 && (prev & 1) == 0 {
            flags |= MOUSEEVENTF_LEFTDOWN;
        } else if (mask & 1) == 0 && (prev & 1) != 0 {
            flags |= MOUSEEVENTF_LEFTUP;
        }
        // Orta tuş (bit 1)
        if (mask & 2) != 0 && (prev & 2) == 0 {
            flags |= MOUSEEVENTF_MIDDLEDOWN;
        } else if (mask & 2) == 0 && (prev & 2) != 0 {
            flags |= MOUSEEVENTF_MIDDLEUP;
        }
        // Sağ tuş (bit 2)
        if (mask & 4) != 0 && (prev & 4) == 0 {
            flags |= MOUSEEVENTF_RIGHTDOWN;
        } else if (mask & 4) == 0 && (prev & 4) != 0 {
            flags |= MOUSEEVENTF_RIGHTUP;
        }
        // Kaydırma tekerleği (bit 3 = yukarı, bit 4 = aşağı)
        if (mask & 8) != 0 {
            flags |= MOUSEEVENTF_WHEEL;
            mouse_data = 120u32;
        } else if (mask & 16) != 0 {
            flags |= MOUSEEVENTF_WHEEL;
            mouse_data = (-120i32) as u32;
        }

        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn inject_key(down: bool, keysym: u32) {
        let up_flag = if down { 0 } else { KEYEVENTF_KEYUP };

        let vk: Option<u16> = match keysym {
            0xFF08 => Some(VK_BACK),
            0xFF09 => Some(VK_TAB),
            0xFF0D | 0xFF8D => Some(VK_RETURN),
            0xFF1B => Some(VK_ESCAPE),
            0xFFFF => Some(VK_DELETE),
            0xFF50 => Some(VK_HOME),
            0xFF51 => Some(VK_LEFT),
            0xFF52 => Some(VK_UP),
            0xFF53 => Some(VK_RIGHT),
            0xFF54 => Some(VK_DOWN),
            0xFF55 => Some(VK_PRIOR),
            0xFF56 => Some(VK_NEXT),
            0xFF57 => Some(VK_END),
            0xFF63 => Some(VK_INSERT),
            0xFFE1 => Some(VK_LSHIFT),
            0xFFE2 => Some(VK_RSHIFT),
            0xFFE3 => Some(VK_LCONTROL),
            0xFFE4 => Some(VK_RCONTROL),
            0xFFE9 => Some(VK_LMENU),
            0xFFEA => Some(VK_RMENU),
            0xFFEB => Some(VK_LWIN),
            0xFFEC => Some(VK_RWIN),
            0x0020 => Some(VK_SPACE),
            0xFFBE..=0xFFC9 => Some(VK_F1 + (keysym - 0xFFBE) as u16),
            _ => None,
        };

        let ki = if let Some(vk_code) = vk {
            let _ = (VK_CONTROL, VK_MENU, VK_SHIFT);
            KEYBDINPUT {
                wVk: vk_code,
                wScan: 0,
                dwFlags: up_flag,
                time: 0,
                dwExtraInfo: 0,
            }
        } else {
            // Unicode karakter (Latin + Türkçe çğışöüÇĞİŞÖÜ dahil)
            let unicode_cp = if (0x0100_0000..=0x0110_FFFF).contains(&keysym) {
                keysym - 0x0100_0000
            } else if (0x0020..=0x00FF).contains(&keysym) {
                keysym
            } else {
                return;
            };
            let Some(ch) = char::from_u32(unicode_cp) else {
                return;
            };
            let mut utf16 = [0u16; 2];
            let encoded = ch.encode_utf16(&mut utf16);
            KEYBDINPUT {
                wVk: 0,
                wScan: encoded[0],
                dwFlags: KEYEVENTF_UNICODE | up_flag,
                time: 0,
                dwExtraInfo: 0,
            }
        };

        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki },
        };

        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_dirty_tiles_detects_only_changed_tile() {
        let w: u16 = 128;
        let h: u16 = 64;
        let prev = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut curr = prev.clone();

        // Full (non-incremental) -> 2 tiles
        let full = compute_dirty_tiles(Some(&prev), &curr, w, h, false);
        assert_eq!(full, vec![(0, 0, 64, 64), (64, 0, 64, 64)]);

        // Incremental unchanged -> 0 tiles
        assert!(compute_dirty_tiles(Some(&prev), &curr, w, h, true).is_empty());

        // Change a pixel in second tile (x=70, y=5)
        let idx = (5 * w as usize + 70) * 4;
        curr[idx] = 255;
        let dirty = compute_dirty_tiles(Some(&prev), &curr, w, h, true);
        assert_eq!(dirty, vec![(64, 0, 64, 64)]);
    }
}
