//! İstemci sistem tepsisi (System Tray) ikonu, canlı bağlantı durumu tooltip'i ve güncelleme menüsü.
//!
//! - Windows: Saf Win32 `Shell_NotifyIconW` (sıfır harici GUI/DLL bağımlılığı)
//! - Linux (Pardus ETAP 23): Saf Rust D-Bus `StatusNotifierItem` (`ksni`)
//! - Diğer platformlar: No-op

use protocol::UpdateCheckResponse;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;

static BALLOON_SEQ: AtomicU64 = AtomicU64::new(1);

/// Sistem tepsisi menüsünden ajana gönderilen kullanıcı komutları.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    CheckUpdate,
    ApplyUpdate,
    OpenServerSettings,
    ChangeServer {
        new_server_url: String,
        password: String,
    },
    Quit,
    QuitWithPassword(String),
}

/// Sistem tepsisi ikonunun ve tooltip'inin anlık görünüm verisi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraySnapshot {
    pub connected: bool,
    pub board_name: String,
    pub current_version: String,
    #[serde(default)]
    pub server_url: String,
    pub available_update: Option<UpdateCheckResponse>,
    pub updating: bool,
    pub last_note: Option<String>,
    /// Sistem tepsisi ikonu üzerinde gösterilecek balon bildirimi: `(sıra_no, başlık, mesaj)`.
    #[serde(default)]
    pub balloon: Option<(u64, String, String)>,
}

impl TraySnapshot {
    pub fn new(board_name: String, current_version: String) -> Self {
        Self {
            connected: false,
            board_name,
            current_version,
            server_url: String::new(),
            available_update: None,
            updating: false,
            last_note: None,
            balloon: None,
        }
    }

    /// Fare ikonun üzerine geldiğinde gösterilecek Türkçe durum metni.
    pub fn tooltip(&self) -> String {
        let conn = if self.connected {
            "Bağlı"
        } else {
            "Bağlantı kesildi"
        };
        let mut text = format!(
            "ETAP MYS — {} ({}) v{}",
            conn, self.board_name, self.current_version
        );
        if self.updating {
            text.push_str(" • Güncelleniyor...");
        } else if let Some(ref upd) = self.available_update {
            text.push_str(&format!(" • Güncelleme var: v{}", upd.latest_version));
        } else if let Some(ref note) = self.last_note {
            text.push_str(&format!(" • {note}"));
        }
        // Windows NOTIFYICONDATAW.szTip 128 UTF-16 birimi (127 karakter + NUL) sınırına uyar
        text.chars().take(126).collect()
    }
}

/// Paylaşılan sistem tepsisi durumu ve platform tazeleme köprüsü.
#[derive(Clone)]
pub struct TrayHandle {
    state: Arc<RwLock<TraySnapshot>>,
    notify_refresh: Arc<dyn Fn() + Send + Sync>,
}

impl TrayHandle {
    /// Durumu günceller ve platform sistem tepsisini anında tazeler.
    pub fn update<F: FnOnce(&mut TraySnapshot)>(&self, f: F) {
        let snap = if let Ok(mut guard) = self.state.write() {
            f(&mut guard);
            Some(guard.clone())
        } else {
            None
        };
        if let Some(snap) = snap {
            crate::tray_ipc::write_status_snapshot(&snap);
        }
        (self.notify_refresh)();
    }

    /// Yalnızca yerel tepsi görünümünü günceller (status.json dosyasına yazmaz).
    pub fn update_local<F: FnOnce(&mut TraySnapshot)>(&self, f: F) {
        if let Ok(mut guard) = self.state.write() {
            f(&mut guard);
        }
        (self.notify_refresh)();
    }

    /// Anlık durum kopyasını döndürür.
    pub fn snapshot(&self) -> TraySnapshot {
        self.state
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| TraySnapshot::new(String::new(), String::new()))
    }

    /// Sistem tepsisi ikonunun üzerinde bilgi balonu (balloon notification) gösterir.
    pub fn notify_balloon(&self, title: &str, message: &str) {
        let seq = BALLOON_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let t = title.to_string();
        let m = message.to_string();
        self.update(|s| {
            s.balloon = Some((seq, t, m));
        });
    }
}

/// 16x16 RGBA (R, G, B, A) durum ikonu piksel tamponu üretir.
/// - Bağlı + güncel: yeşil daire
/// - Bağlı + güncelleme var: mavi daire + turuncu bildirim noktası
/// - Bağlantı kesildi: kırmızı daire
pub fn generate_icon_rgba(connected: bool, has_update: bool) -> Vec<u8> {
    const SIZE: usize = 16;
    let mut pixels = vec![0u8; SIZE * SIZE * 4];

    let (fill_r, fill_g, fill_b) = if !connected {
        (220u8, 38u8, 38u8) // Kırmızı: bağlantı yok
    } else if has_update {
        (37u8, 99u8, 235u8) // Mavi: güncelleme mevcut
    } else {
        (22u8, 163u8, 74u8) // Yeşil: bağlı ve güncel
    };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (y * SIZE + x) * 4;

            if dist <= 6.8 {
                if dist >= 5.6 {
                    // Beyaz dış çerçeve
                    pixels[idx] = 255;
                    pixels[idx + 1] = 255;
                    pixels[idx + 2] = 255;
                    pixels[idx + 3] = 255;
                } else {
                    pixels[idx] = fill_r;
                    pixels[idx + 1] = fill_g;
                    pixels[idx + 2] = fill_b;
                    pixels[idx + 3] = 255;
                }
            }

            // Güncelleme varsa sağ üstte turuncu nokta
            if has_update {
                let ndx = x as f32 - 12.2;
                let ndy = y as f32 - 3.5;
                if (ndx * ndx + ndy * ndy).sqrt() <= 2.6 {
                    pixels[idx] = 249;
                    pixels[idx + 1] = 115;
                    pixels[idx + 2] = 22;
                    pixels[idx + 3] = 255;
                }
            }
        }
    }

    pixels
}

/// Platforma uygun sistem tepsisi servisini başlatır.
pub fn spawn_tray(
    board_name: String,
    current_version: String,
    cmd_tx: mpsc::UnboundedSender<TrayCommand>,
) -> TrayHandle {
    let state = Arc::new(RwLock::new(TraySnapshot::new(board_name, current_version)));

    #[cfg(target_os = "windows")]
    {
        return win32_tray::spawn(state, cmd_tx);
    }

    #[cfg(target_os = "linux")]
    {
        return linux_tray::spawn(state, cmd_tx);
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = cmd_tx;
        TrayHandle {
            state,
            notify_refresh: Arc::new(|| {}),
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_tray {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD,
        NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW,
        GetWindowLongPtrW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
        SetWindowLongPtrW, TrackPopupMenu, TranslateMessage, GWLP_USERDATA, HICON, ICONINFO,
        MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP,
        WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_RBUTTONUP, WNDCLASSW,
    };

    const WM_TRAY_ICON: u32 = WM_APP + 1;
    const WM_TRAY_REFRESH: u32 = WM_APP + 2;
    const TRAY_UID: u32 = 1;

    const MENU_STATUS: usize = 3001;
    const MENU_CHECK_UPDATE: usize = 3002;
    const MENU_APPLY_UPDATE: usize = 3003;
    const MENU_QUIT: usize = 3004;
    const MENU_SERVER_SETTINGS: usize = 3005;

    struct WinTrayCtx {
        state: Arc<RwLock<TraySnapshot>>,
        cmd_tx: mpsc::UnboundedSender<TrayCommand>,
        current_icon: HICON,
        last_balloon_seq: u64,
    }

    impl Drop for WinTrayCtx {
        fn drop(&mut self) {
            unsafe {
                if !self.current_icon.is_null() {
                    DestroyIcon(self.current_icon);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    unsafe fn create_hicon_from_rgba(rgba: &[u8]) -> HICON {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = 16;
        bi.bmiHeader.biHeight = -16; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut core::ffi::c_void = null_mut();
        let hdc = CreateCompatibleDC(null_mut());
        let hbm_color = CreateDIBSection(hdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bits.is_null() && !hbm_color.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, 16 * 16 * 4);
            for i in 0..(16 * 16) {
                let r = rgba[i * 4];
                let g = rgba[i * 4 + 1];
                let b = rgba[i * 4 + 2];
                let a = rgba[i * 4 + 3];
                dst[i * 4] = b;
                dst[i * 4 + 1] = g;
                dst[i * 4 + 2] = r;
                dst[i * 4 + 3] = a;
            }
        }
        let mask_bytes = [0u8; 16 * 4];
        let hbm_mask = CreateBitmap(16, 16, 1, 1, mask_bytes.as_ptr() as _);

        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii);

        if !hbm_color.is_null() {
            DeleteObject(hbm_color as _);
        }
        if !hbm_mask.is_null() {
            DeleteObject(hbm_mask as _);
        }
        if !hdc.is_null() {
            DeleteDC(hdc);
        }
        icon
    }

    unsafe fn update_notify_icon(hwnd: HWND, ctx: &mut WinTrayCtx, is_add: bool) {
        let snap = ctx
            .state
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| TraySnapshot::new(String::new(), String::new()));

        let rgba = generate_icon_rgba(snap.connected, snap.available_update.is_some());
        let new_icon = create_hicon_from_rgba(&rgba);
        if !ctx.current_icon.is_null() {
            DestroyIcon(ctx.current_icon);
        }
        ctx.current_icon = new_icon;

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_UID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = ctx.current_icon;

        let tip_w: Vec<u16> = OsStr::new(&snap.tooltip()).encode_wide().collect();
        let copy_len = tip_w.len().min(nid.szTip.len().saturating_sub(1));
        nid.szTip[..copy_len].copy_from_slice(&tip_w[..copy_len]);
        nid.szTip[copy_len] = 0;

        if let Some((seq, ref title, ref body)) = snap.balloon {
            if seq != ctx.last_balloon_seq {
                ctx.last_balloon_seq = seq;
                nid.uFlags |= NIF_INFO;
                nid.dwInfoFlags = NIIF_INFO;

                let title_w: Vec<u16> = OsStr::new(title).encode_wide().collect();
                let tlen = title_w.len().min(nid.szInfoTitle.len().saturating_sub(1));
                nid.szInfoTitle[..tlen].copy_from_slice(&title_w[..tlen]);
                nid.szInfoTitle[tlen] = 0;

                let body_w: Vec<u16> = OsStr::new(body).encode_wide().collect();
                let blen = body_w.len().min(nid.szInfo.len().saturating_sub(1));
                nid.szInfo[..blen].copy_from_slice(&body_w[..blen]);
                nid.szInfo[blen] = 0;
            }
        }

        Shell_NotifyIconW(if is_add { NIM_ADD } else { NIM_MODIFY }, &nid);
    }

    unsafe fn show_context_menu(hwnd: HWND, ctx: &WinTrayCtx) {
        let snap = ctx
            .state
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| TraySnapshot::new(String::new(), String::new()));

        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }

        let status_label = if snap.connected {
            format!("Durum: Bağlı ({}) — v{}", snap.board_name, snap.current_version)
        } else {
            format!(
                "Durum: Bağlantı kesildi ({}) — v{}",
                snap.board_name, snap.current_version
            )
        };
        AppendMenuW(menu, MF_STRING | MF_GRAYED, MENU_STATUS, to_wide(&status_label).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());

        if let Some(ref upd) = snap.available_update {
            let upd_label = if snap.updating {
                format!("Güncelleniyor (v{})...", upd.latest_version)
            } else {
                format!("Güncelle (v{})", upd.latest_version)
            };
            let flags = if snap.updating {
                MF_STRING | MF_GRAYED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, MENU_APPLY_UPDATE, to_wide(&upd_label).as_ptr());
        }

        AppendMenuW(
            menu,
            MF_STRING,
            MENU_CHECK_UPDATE,
            to_wide("Güncellemeleri Kontrol Et").as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_SERVER_SETTINGS,
            to_wide("Ana PC (Sunucu) Ayarı...").as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, MENU_QUIT, to_wide("Çıkış").as_ptr());

        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinTrayCtx;
        match msg {
            WM_TRAY_REFRESH => {
                if !ptr.is_null() {
                    update_notify_icon(hwnd, &mut *ptr, false);
                }
                0
            }
            WM_TRAY_ICON => {
                let ev = (lparam as u32) & 0xFFFF;
                if (ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU) && !ptr.is_null() {
                    show_context_menu(hwnd, &*ptr);
                }
                0
            }
            WM_COMMAND => {
                if !ptr.is_null() {
                    let ctx = &*ptr;
                    match wparam & 0xFFFF {
                        MENU_CHECK_UPDATE => {
                            let _ = ctx.cmd_tx.send(TrayCommand::CheckUpdate);
                        }
                        MENU_APPLY_UPDATE => {
                            let _ = ctx.cmd_tx.send(TrayCommand::ApplyUpdate);
                        }
                        MENU_SERVER_SETTINGS => {
                            let _ = ctx.cmd_tx.send(TrayCommand::OpenServerSettings);
                        }
                        MENU_QUIT => {
                            let _ = ctx.cmd_tx.send(TrayCommand::Quit);
                        }
                        _ => {}
                    }
                }
                0
            }
            WM_DESTROY => {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = TRAY_UID;
                Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn spawn(
        state: Arc<RwLock<TraySnapshot>>,
        cmd_tx: mpsc::UnboundedSender<TrayCommand>,
    ) -> TrayHandle {
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let hwnd_for_thread = Arc::clone(&hwnd_slot);
        let state_for_thread = Arc::clone(&state);

        std::thread::spawn(move || unsafe {
            let hinstance = GetModuleHandleW(null());
            let class_name = to_wide("EtapMysTrayHiddenWindow");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                to_wide("ETAP MYS Tray").as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            );
            if hwnd.is_null() {
                return;
            }

            let mut ctx = Box::new(WinTrayCtx {
                state: state_for_thread,
                cmd_tx,
                current_icon: null_mut(),
                last_balloon_seq: 0,
            });
            let ctx_ptr: *mut WinTrayCtx = &mut *ctx;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
            update_notify_icon(hwnd, &mut ctx, true);
            hwnd_for_thread.store(hwnd as isize, Ordering::SeqCst);

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });

        let hwnd_for_notify = Arc::clone(&hwnd_slot);
        TrayHandle {
            state,
            notify_refresh: Arc::new(move || {
                let raw = hwnd_for_notify.load(Ordering::SeqCst);
                if raw != 0 {
                    unsafe {
                        PostMessageW(raw as HWND, WM_TRAY_REFRESH, 0, 0);
                    }
                }
            }),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_tray {
    use super::*;
    use ksni::menu::{MenuItem, StandardItem};
    use ksni::{Icon, ToolTip, Tray, TrayService};

    struct LinuxTray {
        state: Arc<RwLock<TraySnapshot>>,
        cmd_tx: mpsc::UnboundedSender<TrayCommand>,
    }

    impl Tray for LinuxTray {
        fn id(&self) -> String {
            "etap-mys-agent".to_string()
        }

        fn title(&self) -> String {
            "ETAP MYS Tahta Ajanı".to_string()
        }

        fn tool_tip(&self) -> ToolTip {
            let snap = self
                .state
                .read()
                .map(|g| g.clone())
                .unwrap_or_else(|_| TraySnapshot::new(String::new(), String::new()));
            ToolTip {
                title: "ETAP MYS Tahta Ajanı".to_string(),
                description: snap.tooltip(),
                ..Default::default()
            }
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            let snap = self
                .state
                .read()
                .map(|g| g.clone())
                .unwrap_or_else(|_| TraySnapshot::new(String::new(), String::new()));
            let rgba = generate_icon_rgba(snap.connected, snap.available_update.is_some());
            // ksni ARGB32 (network byte order) bekler
            let mut argb = Vec::with_capacity(rgba.len());
            for px in rgba.chunks_exact(4) {
                argb.push(px[3]);
                argb.push(px[0]);
                argb.push(px[1]);
                argb.push(px[2]);
            }
            vec![Icon {
                width: 16,
                height: 16,
                data: argb,
            }]
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let snap = self
                .state
                .read()
                .map(|g| g.clone())
                .unwrap_or_else(|_| TraySnapshot::new(String::new(), String::new()));

            let status_label = if snap.connected {
                format!("Durum: Bağlı ({}) — v{}", snap.board_name, snap.current_version)
            } else {
                format!(
                    "Durum: Bağlantı kesildi ({}) — v{}",
                    snap.board_name, snap.current_version
                )
            };

            let mut items = vec![
                MenuItem::Standard(StandardItem {
                    label: status_label,
                    enabled: false,
                    ..Default::default()
                }),
                MenuItem::Separator,
            ];

            if let Some(ref upd) = snap.available_update {
                let label = if snap.updating {
                    format!("Güncelleniyor (v{})...", upd.latest_version)
                } else {
                    format!("Güncelle (v{})", upd.latest_version)
                };
                let enabled = !snap.updating;
                items.push(MenuItem::Standard(StandardItem {
                    label,
                    enabled,
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.cmd_tx.send(TrayCommand::ApplyUpdate);
                    }),
                    ..Default::default()
                }));
            }

            items.push(MenuItem::Standard(StandardItem {
                label: "Güncellemeleri Kontrol Et".to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.cmd_tx.send(TrayCommand::CheckUpdate);
                }),
                ..Default::default()
            }));

            items.push(MenuItem::Standard(StandardItem {
                label: "Ana PC (Sunucu) Ayarı...".to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.cmd_tx.send(TrayCommand::OpenServerSettings);
                }),
                ..Default::default()
            }));

            items.push(MenuItem::Separator);
            items.push(MenuItem::Standard(StandardItem {
                label: "Çıkış".to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.cmd_tx.send(TrayCommand::Quit);
                }),
                ..Default::default()
            }));

            items
        }
    }

    pub fn spawn(
        state: Arc<RwLock<TraySnapshot>>,
        cmd_tx: mpsc::UnboundedSender<TrayCommand>,
    ) -> TrayHandle {
        let tray = LinuxTray {
            state: Arc::clone(&state),
            cmd_tx,
        };
        let service = TrayService::new(tray);
        let handle = service.handle();
        // D-Bus session bus yoksa (ör. root systemd servisi) sessizce sonlanır, ajanı çökertmez
        std::thread::spawn(move || {
            let _ = service.run();
        });

        TrayHandle {
            state,
            notify_refresh: Arc::new(move || {
                handle.update(|_| {});
            }),
        }
    }
}

/// Linux kullanıcı oturumunda yalnızca sistem tepsisi ikonunu çalıştırır (`--tray-only`).
/// Root `systemd` servisinin yazdığı `/run/etap-mys/status.json` dosyasını izler.
#[cfg(target_os = "linux")]
pub async fn run_tray_only() {
    use std::os::unix::process::CommandExt;

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<TrayCommand>();
    let my_version = env!("CARGO_PKG_VERSION");
    let initial = crate::tray_ipc::read_status_snapshot().unwrap_or_else(|| {
        TraySnapshot::new("ETAP Tahta".to_string(), my_version.to_string())
    });
    let mut last_seen_note = initial.last_note.clone();
    let mut last_balloon_seq: u64 = initial.balloon.as_ref().map(|(seq, _, _)| *seq).unwrap_or(0);
    let tray = spawn_tray(initial.board_name.clone(), initial.current_version.clone(), cmd_tx);
    tray.update_local(|s| *s = initial);

    let mut waiting_quit_result = false;
    let mut poll = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = poll.tick() => {
                if let Some(snap) = crate::tray_ipc::read_status_snapshot() {
                    // Arka plandaki root servisi yeni sürüme güncellendiyse tepsi ikonunu da yeni ikiliyle yenile
                    if !snap.current_version.is_empty() && snap.current_version != my_version {
                        let exe = std::path::Path::new("/usr/bin/etap-mys-agent");
                        let bin = if exe.exists() {
                            exe.to_path_buf()
                        } else {
                            std::env::current_exe().unwrap_or_else(|_| exe.to_path_buf())
                        };
                        let _ = std::process::Command::new(bin).arg("--tray-only").exec();
                    }

                    if snap.last_note != last_seen_note {
                        last_seen_note = snap.last_note.clone();
                        match snap.last_note.as_deref() {
                            Some("Yönetici kapattı") => {
                                break;
                            }
                            Some("Parola hatalı") if waiting_quit_result => {
                                waiting_quit_result = false;
                                let _ = tokio::task::spawn_blocking(|| {
                                    crate::exit_auth::show_error_dialog("Yönetici parolası hatalı!");
                                })
                                .await;
                            }
                            Some("Doğrulama başarısız") if waiting_quit_result => {
                                waiting_quit_result = false;
                                let _ = tokio::task::spawn_blocking(|| {
                                    crate::exit_auth::show_error_dialog(
                                        "Sunucu doğrulaması yapılamadı!",
                                    );
                                })
                                .await;
                            }
                            Some("Sunucu güncellendi") if waiting_quit_result => {
                                waiting_quit_result = false;
                                let url = snap.server_url.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    crate::exit_auth::show_info_dialog(&format!(
                                        "Ana PC adresi güncellendi ve bağlantı yenileniyor:\n{url}"
                                    ));
                                })
                                .await;
                            }
                            Some(note)
                                if waiting_quit_result && note.starts_with("Ayar hatası:") =>
                            {
                                waiting_quit_result = false;
                                let msg = note.to_string();
                                let _ = tokio::task::spawn_blocking(move || {
                                    crate::exit_auth::show_error_dialog(&msg);
                                })
                                .await;
                            }
                            _ => {}
                        }
                    }

                    if let Some((seq, ref title, ref body)) = snap.balloon {
                        if seq != last_balloon_seq {
                            last_balloon_seq = seq;
                            let t = title.clone();
                            let b = body.clone();
                            tokio::task::spawn_blocking(move || {
                                let _ = std::process::Command::new("notify-send")
                                    .args(["-a", "ETAP MYS", "-i", "dialog-information", &t, &b])
                                    .status();
                            });
                        }
                    }

                    tray.update_local(|s| *s = snap);
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(TrayCommand::OpenServerSettings) => {
                        let current_url = tray.snapshot().server_url;
                        let result = tokio::task::spawn_blocking(move || {
                            let pw = crate::exit_auth::prompt_admin_password()?;
                            let url = crate::exit_auth::prompt_server_address(&current_url)?;
                            Some((url, pw))
                        })
                        .await;
                        if let Ok(Some((new_server_url, password))) = result {
                            waiting_quit_result = true;
                            crate::tray_ipc::send_ipc_command(TrayCommand::ChangeServer {
                                new_server_url,
                                password,
                            });
                        }
                    }
                    Some(TrayCommand::Quit) => {
                        if let Ok(Some(password)) = tokio::task::spawn_blocking(
                            crate::exit_auth::prompt_admin_password,
                        )
                        .await
                        {
                            waiting_quit_result = true;
                            crate::tray_ipc::send_ipc_command(TrayCommand::QuitWithPassword(password));
                        }
                    }
                    Some(other) => {
                        crate::tray_ipc::send_ipc_command(other);
                    }
                    None => break,
                }
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub async fn run_tray_only() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tray_tooltip_states() {
        let mut snap = TraySnapshot::new("10-A".to_string(), "0.1.0".to_string());
        assert!(snap.tooltip().contains("Bağlantı kesildi"));

        snap.connected = true;
        assert!(snap.tooltip().contains("Bağlı"));
        assert!(snap.tooltip().contains("10-A"));

        snap.available_update = Some(UpdateCheckResponse {
            latest_version: "0.2.0".to_string(),
            download_path: "/api/agent/update/download/windows-x86_64".to_string(),
            file_name: "etap-mys-windows-x86_64.zip".to_string(),
            sha256: "abc".to_string(),
            notes: None,
        });
        assert!(snap.tooltip().contains("Güncelleme var: v0.2.0"));
    }

    #[test]
    fn test_generate_icon_rgba_size() {
        assert_eq!(generate_icon_rgba(true, false).len(), 16 * 16 * 4);
        assert_eq!(generate_icon_rgba(false, false).len(), 16 * 16 * 4);
        assert_eq!(generate_icon_rgba(true, true).len(), 16 * 16 * 4);
    }
}
