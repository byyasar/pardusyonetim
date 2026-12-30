//! Windows için GPU/OpenGL/DX12 gerektirmeyen saf Win32 Native bildirim penceresi.
//!
//! Herhangi bir Windows 7/10/11, RDP veya sanal makinede sıfır GPU bağımlılığı ile
//! ekran ortasında, her zaman üstte (`HWND_TOPMOST`) açılır.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::time::Instant;

use protocol::{DeliveryStatus, PopupInput, PopupOutput, ReplyType, MAX_ANNOUNCEMENT_CHARS};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, SetBkMode, SetTextColor, DT_CALCRECT, DT_LEFT, DT_WORDBREAK, HBRUSH, HDC,
    HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetTimer, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, BM_SETSTYLE, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, ES_AUTOHSCROLL, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, MSG, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOWNORMAL, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_PAINT, WM_SETFONT,
    WM_TIMER, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

use crate::state::PopupState;

const TIMER_ID: usize = 1;
const ID_ACK: usize = 1001;
const ID_YES: usize = 1002;
const ID_NO: usize = 1003;
const ID_SEND: usize = 1004;
const ID_CLOSE: usize = 1005;
const ID_EDIT: usize = 1006;
const ID_QUICK_BASE: usize = 2000;

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

struct WinPopupData {
    state: PopupState,
    started_at: Instant,
    output: Option<PopupOutput>,
    edit_hwnd: HWND,
    font_title: HFONT,
    font_body: HFONT,
    font_btn: HFONT,
    font_small: HFONT,
    quick_replies: Vec<String>,
}

impl Drop for WinPopupData {
    fn drop(&mut self) {
        unsafe {
            for f in [self.font_title, self.font_body, self.font_btn, self.font_small] {
                if !f.is_null() {
                    DeleteObject(f as _);
                }
            }
        }
    }
}

pub fn run_windows_popup(input: PopupInput) -> Result<PopupOutput, String> {
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let class_name = to_wide("EtapMysPopupWindowClass");

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let win_w: i32 = match input.reply_type {
            ReplyType::FreeText => 680,
            ReplyType::AckOnly | ReplyType::YesNo => 620,
        };
        let win_h: i32 = match input.reply_type {
            ReplyType::FreeText => {
                if input.quick_replies.is_empty() {
                    400
                } else if input.quick_replies.len() <= 3 {
                    460
                } else {
                    520
                }
            }
            ReplyType::AckOnly | ReplyType::YesNo => 360,
        };

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let pos_x = if screen_w > win_w {
            (screen_w - win_w) / 2
        } else {
            CW_USEDEFAULT
        };
        let pos_y = if screen_h > win_h {
            (screen_h - win_h) / 2
        } else {
            CW_USEDEFAULT
        };

        let title = if input.important {
            "ÖNEMLİ DUYURU — ETAP MYS"
        } else {
            "ETAP MYS — Okul Duyurusu"
        };
        let title_w = to_wide(title);

        let quick_replies = input.quick_replies.clone();
        let mut data = Box::new(WinPopupData {
            state: PopupState::new(input),
            started_at: Instant::now(),
            output: None,
            edit_hwnd: null_mut(),
            font_title: make_font(22, 700),
            font_body: make_font(24, 400),
            font_btn: make_font(19, 700),
            font_small: make_font(16, 400),
            quick_replies,
        });
        let data_ptr: *mut WinPopupData = &mut *data;

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            class_name.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            pos_x,
            pos_y,
            win_w,
            win_h,
            null_mut(),
            null_mut(),
            hinstance,
            data_ptr as _,
        );

        if hwnd.is_null() {
            return Err("Win32 penceresi oluşturulamadı".to_string());
        }

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, data_ptr as isize);
        create_controls(hwnd, hinstance, &mut data);
        SetTimer(hwnd, TIMER_ID, 100, None);
        ShowWindow(hwnd, SW_SHOWNORMAL);

        // Pencereyi her zaman üstte öne getir
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | windows_sys::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
        );

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        Ok(data.output.take().unwrap_or(PopupOutput {
            status: DeliveryStatus::Dismissed,
            reply_text: None,
        }))
    }
}

unsafe fn make_font(height: i32, weight: i32) -> HFONT {
    let face = to_wide("Segoe UI");
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1, // DEFAULT_CHARSET
        0,
        0,
        5, // CLEARTYPE_QUALITY
        0,
        face.as_ptr(),
    )
}

unsafe fn create_controls(hwnd: HWND, hinstance: *mut core::ffi::c_void, data: &mut WinPopupData) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let cw = rc.right - rc.left;
    let ch = rc.bottom - rc.top;

    let btn_class = to_wide("BUTTON");
    let edit_class = to_wide("EDIT");

    // Sağ üst kapatma düğmesi
    let close_txt = to_wide("Kapat (X)");
    let close_btn = CreateWindowExW(
        0,
        btn_class.as_ptr(),
        close_txt.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        cw - 112,
        14,
        94,
        36,
        hwnd,
        ID_CLOSE as _,
        hinstance,
        null(),
    );
    SendMessageW(close_btn, WM_SETFONT, data.font_small as WPARAM, 1);

    // Alt geri sayım çubuğu için alt 52px ayrılır
    let footer_top = ch - 54;

    match data.state.input().reply_type {
        ReplyType::AckOnly => {
            let txt = to_wide("Tamam, okudum");
            let btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                20,
                footer_top - 64,
                cw - 40,
                50,
                hwnd,
                ID_ACK as _,
                hinstance,
                null(),
            );
            SendMessageW(btn, WM_SETFONT, data.font_btn as WPARAM, 1);
            SendMessageW(btn, BM_SETSTYLE, BS_DEFPUSHBUTTON as WPARAM, 1);
        }
        ReplyType::YesNo => {
            let gap = 14;
            let half = (cw - 40 - gap) / 2;
            let yes_txt = to_wide("Evet");
            let yes_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                yes_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                20,
                footer_top - 64,
                half,
                50,
                hwnd,
                ID_YES as _,
                hinstance,
                null(),
            );
            SendMessageW(yes_btn, WM_SETFONT, data.font_btn as WPARAM, 1);

            let no_txt = to_wide("Hayır");
            let no_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                no_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                20 + half + gap,
                footer_top - 64,
                half,
                50,
                hwnd,
                ID_NO as _,
                hinstance,
                null(),
            );
            SendMessageW(no_btn, WM_SETFONT, data.font_btn as WPARAM, 1);
        }
        ReplyType::FreeText => {
            // Metin giriş kutusu + Gönder düğmesi (alt sıraya sabit)
            let input_y = footer_top - 58;
            let send_w = 130;
            let gap = 10;
            let edit_w = cw - 40 - send_w - gap;

            let edit = CreateWindowExW(
                0,
                edit_class.as_ptr(),
                to_wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                20,
                input_y,
                edit_w,
                44,
                hwnd,
                ID_EDIT as _,
                hinstance,
                null(),
            );
            SendMessageW(edit, WM_SETFONT, data.font_body as WPARAM, 1);
            data.edit_hwnd = edit;

            let send_txt = to_wide("Gönder");
            let send_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                send_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                20 + edit_w + gap,
                input_y,
                send_w,
                44,
                hwnd,
                ID_SEND as _,
                hinstance,
                null(),
            );
            SendMessageW(send_btn, WM_SETFONT, data.font_btn as WPARAM, 1);

            // Hızlı cevap düğmeleri (en fazla 6, 3'erli 2 satır)
            let count = data.quick_replies.len();
            if count > 0 {
                let cols = count.min(3) as i32;
                let rows = ((count + 2) / 3) as i32;
                let q_gap = 8;
                let q_h = 40;
                let total_q_h = rows * q_h + (rows - 1) * q_gap;
                let start_y = input_y - 12 - total_q_h;
                let btn_w = (cw - 40 - (cols - 1) * q_gap) / cols;

                for (idx, text) in data.quick_replies.iter().enumerate() {
                    let r = (idx / 3) as i32;
                    let c = (idx % 3) as i32;
                    let x = 20 + c * (btn_w + q_gap);
                    let y = start_y + r * (q_h + q_gap);
                    let wtxt = to_wide(text);
                    let qbtn = CreateWindowExW(
                        0,
                        btn_class.as_ptr(),
                        wtxt.as_ptr(),
                        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                        x,
                        y,
                        btn_w,
                        q_h,
                        hwnd,
                        (ID_QUICK_BASE + idx) as _,
                        hinstance,
                        null(),
                    );
                    SendMessageW(qbtn, WM_SETFONT, data.font_small as WPARAM, 1);
                }
            }
        }
    }
}

unsafe fn get_edit_text(edit: HWND) -> String {
    if edit.is_null() {
        return String::new();
    }
    let len = GetWindowTextLengthW(edit);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..copied.max(0) as usize])
        .chars()
        .take(MAX_ANNOUNCEMENT_CHARS)
        .collect()
}

unsafe fn finish_window(hwnd: HWND, data: &mut WinPopupData, output: PopupOutput) {
    if data.output.is_none() {
        data.output = Some(output);
    }
    DestroyWindow(hwnd);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinPopupData;

    match msg {
        WM_CREATE => 0,
        WM_TIMER => {
            if !ptr.is_null() {
                let data = &mut *ptr;
                let elapsed = data.started_at.elapsed().as_secs_f32();
                if let Some(out) = data.state.tick(elapsed) {
                    finish_window(hwnd, data, out);
                    return 0;
                }
                // Yalnızca alt geri sayım alanını yeniden çiz
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let footer_rc = RECT {
                    left: 0,
                    top: rc.bottom - 54,
                    right: rc.right,
                    bottom: rc.bottom,
                };
                InvalidateRect(hwnd, &footer_rc, 0);
            }
            0
        }
        WM_COMMAND => {
            if !ptr.is_null() {
                let data = &mut *ptr;
                let cmd_id = wparam & 0xFFFF;
                match cmd_id {
                    ID_ACK => {
                        let out = data.state.acknowledge();
                        finish_window(hwnd, data, out);
                    }
                    ID_YES => {
                        let out = data.state.answer_yes_no(true);
                        finish_window(hwnd, data, out);
                    }
                    ID_NO => {
                        let out = data.state.answer_yes_no(false);
                        finish_window(hwnd, data, out);
                    }
                    ID_CLOSE => {
                        let out = data.state.dismiss();
                        finish_window(hwnd, data, out);
                    }
                    ID_SEND => {
                        let txt = get_edit_text(data.edit_hwnd);
                        if let Some(out) = data.state.submit_reply(txt) {
                            finish_window(hwnd, data, out);
                        }
                    }
                    id if id >= ID_QUICK_BASE && id < ID_QUICK_BASE + data.quick_replies.len() => {
                        let idx = id - ID_QUICK_BASE;
                        let reply = data.quick_replies[idx].clone();
                        if let Some(out) = data.state.submit_reply(reply) {
                            finish_window(hwnd, data, out);
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc: HDC = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                let data = &*ptr;
                paint_window(hwnd, hdc, data);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => {
            if !ptr.is_null() {
                let data = &mut *ptr;
                let out = data.state.dismiss();
                finish_window(hwnd, data, out);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_window(hwnd: HWND, hdc: HDC, data: &WinPopupData) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let cw = rc.right - rc.left;
    let ch = rc.bottom - rc.top;
    let important = data.state.input().important;

    let accent = if important {
        rgb(217, 56, 36)
    } else {
        rgb(24, 90, 157)
    };
    let banner_bg = if important {
        rgb(254, 242, 240)
    } else {
        rgb(235, 243, 252)
    };

    // Arka plan
    fill_solid(hdc, &rc, rgb(248, 250, 252));

    // Üst şerit
    let header_rc = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: 64,
    };
    fill_solid(hdc, &header_rc, banner_bg);

    // Üst vurgu çizgisi
    let top_bar = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: if important { 5 } else { 3 },
    };
    fill_solid(hdc, &top_bar, accent);

    SetBkMode(hdc, TRANSPARENT as i32);

    // Başlık metni
    let header_text = if important {
        "⚠ ÖNEMLİ — ETAP MYS Okul Duyurusu"
    } else {
        "ETAP MYS — Okul Duyurusu"
    };
    let mut header_w = to_wide(header_text);
    let mut title_rc = RECT {
        left: 20,
        top: 20,
        right: cw - 124,
        bottom: 56,
    };
    let prev_font = windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, data.font_title as _);
    SetTextColor(hdc, accent);
    DrawTextW(
        hdc,
        header_w.as_mut_ptr(),
        -1,
        &mut title_rc,
        DT_LEFT | DT_WORDBREAK,
    );

    // Mesaj kartı alanı
    let footer_top = ch - 54;
    let body_bottom = match data.state.input().reply_type {
        ReplyType::AckOnly | ReplyType::YesNo => footer_top - 78,
        ReplyType::FreeText => {
            let extra = if data.quick_replies.is_empty() {
                72
            } else if data.quick_replies.len() <= 3 {
                126
            } else {
                176
            };
            (footer_top - extra).max(150)
        }
    };
    let card_rc = RECT {
        left: 20,
        top: 78,
        right: cw - 20,
        bottom: body_bottom,
    };
    fill_solid(hdc, &card_rc, rgb(255, 255, 255));

    // Mesaj metni
    let mut body_w = to_wide(&data.state.input().body);
    let mut body_rc = RECT {
        left: card_rc.left + 16,
        top: card_rc.top + 14,
        right: card_rc.right - 16,
        bottom: card_rc.bottom - 14,
    };
    windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, data.font_body as _);
    SetTextColor(hdc, rgb(22, 28, 38));
    let _ = DrawTextW(
        hdc,
        body_w.as_mut_ptr(),
        -1,
        &mut body_rc,
        DT_LEFT | DT_WORDBREAK,
    );

    // Alt geri sayım çubuğu (süresiz ise yalnızca bilgi metni gösterilir)
    if data.state.is_unlimited() {
        let mut rem_w = to_wide("Süresiz duyuru");
        let mut rem_rc = RECT {
            left: 20,
            top: ch - 34,
            right: cw - 20,
            bottom: ch - 8,
        };
        windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, data.font_small as _);
        SetTextColor(hdc, rgb(90, 102, 118));
        DrawTextW(hdc, rem_w.as_mut_ptr(), -1, &mut rem_rc, DT_LEFT);
    } else {
        let bar_bg = RECT {
            left: 20,
            top: ch - 42,
            right: cw - 20,
            bottom: ch - 30,
        };
        fill_solid(hdc, &bar_bg, rgb(226, 232, 240));

        let progress = data.state.progress().clamp(0.0, 1.0);
        let bar_w = ((bar_bg.right - bar_bg.left) as f32 * progress) as i32;
        if bar_w > 0 {
            let bar_fg = RECT {
                left: bar_bg.left,
                top: bar_bg.top,
                right: bar_bg.left + bar_w,
                bottom: bar_bg.bottom,
            };
            fill_solid(hdc, &bar_fg, accent);
        }

        let remaining = data.state.remaining_secs().ceil() as u32;
        let mut rem_w = to_wide(&format!("Kalan süre: {remaining} sn"));
        let mut rem_rc = RECT {
            left: 20,
            top: ch - 26,
            right: cw - 20,
            bottom: ch - 4,
        };
        windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, data.font_small as _);
        SetTextColor(hdc, rgb(90, 102, 118));
        DrawTextW(hdc, rem_w.as_mut_ptr(), -1, &mut rem_rc, DT_LEFT);
    }

    let _ = DT_CALCRECT;
    windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, prev_font);
}

unsafe fn fill_solid(hdc: HDC, rc: &RECT, color: COLORREF) {
    let brush: HBRUSH = CreateSolidBrush(color);
    if !brush.is_null() {
        FillRect(hdc, rc, brush);
        DeleteObject(brush as _);
    }
}
