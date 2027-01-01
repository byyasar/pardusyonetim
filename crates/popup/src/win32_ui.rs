//! Windows için GPU/OpenGL/DX12 gerektirmeyen saf Win32 Native bildirim penceresi.
//!
//! Herhangi bir Windows 7/10/11, RDP veya sanal makinede sıfır GPU bağımlılığı ile
//! ekran çalışma alanına göre ölçeklenerek ortalanır, her zaman üstte (`HWND_TOPMOST`)
//! açılır ve uzun duyurularda kesilmeden dikey kaydırma sunar.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::time::Instant;

use protocol::{DeliveryStatus, PopupInput, PopupOutput, ReplyType, MAX_ANNOUNCEMENT_CHARS};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    FrameRect, InvalidateRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, DT_LEFT,
    DT_WORDBREAK, HBRUSH, HDC, HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, LoadCursorW, MoveWindow, PostQuitMessage, RegisterClassW, SendMessageW,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    BM_SETSTYLE, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, MINMAXINFO,
    MSG, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_SHOWNORMAL, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_GETMINMAXINFO, WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_SYSMENU, WS_TABSTOP,
    WS_THICKFRAME, WS_VISIBLE, WS_VSCROLL,
};

use crate::layout::{compute_layout, normalize_crlf, PopupLayoutSpec, ScreenSize};
use crate::state::PopupState;

const TIMER_ID: usize = 1;
const ID_ACK: usize = 1001;
const ID_YES: usize = 1002;
const ID_NO: usize = 1003;
const ID_SEND: usize = 1004;
const ID_CLOSE: usize = 1005;
const ID_EDIT: usize = 1006;
const ID_BODY_EDIT: usize = 1007;
const ID_QUICK_BASE: usize = 2000;

const HEADER_H: i32 = 64;
const FOOTER_COUNTDOWN_H: i32 = 52;
const OUTER_PAD: i32 = 20;
const POPUP_WIN_STYLE: u32 =
    WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_CLIPCHILDREN | WS_VISIBLE;
const POPUP_WIN_EX_STYLE: u32 = WS_EX_TOPMOST;

unsafe fn client_to_outer_size(client_w: i32, client_h: i32) -> (i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    if AdjustWindowRectEx(&mut rc, POPUP_WIN_STYLE, 0, POPUP_WIN_EX_STYLE) != 0 {
        (rc.right - rc.left, rc.bottom - rc.top)
    } else {
        (client_w + 16, client_h + 39)
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

struct WinPopupData {
    state: PopupState,
    layout: PopupLayoutSpec,
    started_at: Instant,
    output: Option<PopupOutput>,
    close_btn_hwnd: HWND,
    body_edit_hwnd: HWND,
    ack_btn_hwnd: HWND,
    yes_btn_hwnd: HWND,
    no_btn_hwnd: HWND,
    edit_hwnd: HWND,
    send_btn_hwnd: HWND,
    quick_btn_hwnds: Vec<HWND>,
    bg_white_brush: HBRUSH,
    font_title: HFONT,
    font_body: HFONT,
    font_btn: HFONT,
    font_small: HFONT,
    quick_replies: Vec<String>,
}

impl Drop for WinPopupData {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.font_title,
                self.font_body,
                self.font_btn,
                self.font_small,
            ] {
                if !f.is_null() {
                    DeleteObject(f as _);
                }
            }
            if !self.bg_white_brush.is_null() {
                DeleteObject(self.bg_white_brush as _);
            }
        }
    }
}

unsafe fn query_work_area() -> RECT {
    let mut work: RECT = std::mem::zeroed();
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut RECT as _, 0) != 0
        && work.right > work.left
        && work.bottom > work.top
    {
        return work;
    }
    RECT {
        left: 0,
        top: 0,
        right: GetSystemMetrics(SM_CXSCREEN).max(800),
        bottom: GetSystemMetrics(SM_CYSCREEN).max(600),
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

        let work = query_work_area();
        let work_w = (work.right - work.left) as f32;
        let work_h = (work.bottom - work.top) as f32;
        let layout = compute_layout(
            &input,
            ScreenSize {
                width: work_w,
                height: work_h,
            },
        );

        let (outer_w, outer_h) = client_to_outer_size(
            layout.window_w.round() as i32,
            layout.window_h.round() as i32,
        );
        let max_work_w = (work.right - work.left).max(320);
        let max_work_h = (work.bottom - work.top).max(240);
        let win_w = outer_w.min(max_work_w);
        let win_h = outer_h.min(max_work_h);
        let pos_x = work.left + ((max_work_w - win_w) / 2).max(0);
        let pos_y = work.top + ((max_work_h - win_h) / 2).max(0);

        let title = if input.important {
            "⚠ ÖNEMLİ DUYURU — ETAP MYS"
        } else {
            "ETAP MYS — Okul Duyurusu"
        };
        let title_w = to_wide(title);

        let quick_replies = input.quick_replies.clone();
        let mut data = Box::new(WinPopupData {
            state: PopupState::new(input),
            layout,
            started_at: Instant::now(),
            output: None,
            close_btn_hwnd: null_mut(),
            body_edit_hwnd: null_mut(),
            ack_btn_hwnd: null_mut(),
            yes_btn_hwnd: null_mut(),
            no_btn_hwnd: null_mut(),
            edit_hwnd: null_mut(),
            send_btn_hwnd: null_mut(),
            quick_btn_hwnds: Vec::new(),
            bg_white_brush: CreateSolidBrush(rgb(255, 255, 255)),
            font_title: make_font(layout.header_font_size.round() as i32, 700),
            font_body: make_font((layout.body_font_size * 1.15).round() as i32, 400),
            font_btn: make_font(layout.button_font_size.round() as i32, 700),
            font_small: make_font(layout.meta_font_size.round() as i32, 400),
            quick_replies,
        });
        let data_ptr: *mut WinPopupData = &mut *data;

        let hwnd = CreateWindowExW(
            POPUP_WIN_EX_STYLE,
            class_name.as_ptr(),
            title_w.as_ptr(),
            POPUP_WIN_STYLE,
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
        layout_controls(hwnd, &data);
        SetTimer(hwnd, TIMER_ID, 100, None);
        ShowWindow(hwnd, SW_SHOWNORMAL);

        // Pencereyi her zaman üstte öne getir
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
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
    let btn_class = to_wide("BUTTON");
    let edit_class = to_wide("EDIT");

    // Sağ üst kapatma düğmesi
    let close_txt = to_wide("Kapat (✕)");
    let close_btn = CreateWindowExW(
        0,
        btn_class.as_ptr(),
        close_txt.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        0,
        0,
        96,
        36,
        hwnd,
        ID_CLOSE as _,
        hinstance,
        null(),
    );
    SendMessageW(close_btn, WM_SETFONT, data.font_small as WPARAM, 1);
    data.close_btn_hwnd = close_btn;

    // Salt-okunur çok satırlı kaydırılabilir duyuru metni alanı
    let body_crlf = normalize_crlf(&data.state.input().body);
    let body_w = to_wide(&body_crlf);
    let body_edit = CreateWindowExW(
        0,
        edit_class.as_ptr(),
        body_w.as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_VSCROLL
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32,
        0,
        0,
        100,
        100,
        hwnd,
        ID_BODY_EDIT as _,
        hinstance,
        null(),
    );
    SendMessageW(body_edit, WM_SETFONT, data.font_body as WPARAM, 1);
    data.body_edit_hwnd = body_edit;

    match data.state.input().reply_type {
        ReplyType::AckOnly => {
            let txt = to_wide("Tamam, okudum");
            let btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                0,
                0,
                100,
                50,
                hwnd,
                ID_ACK as _,
                hinstance,
                null(),
            );
            SendMessageW(btn, WM_SETFONT, data.font_btn as WPARAM, 1);
            SendMessageW(btn, BM_SETSTYLE, BS_DEFPUSHBUTTON as WPARAM, 1);
            data.ack_btn_hwnd = btn;
        }
        ReplyType::YesNo => {
            let yes_txt = to_wide("Evet");
            let yes_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                yes_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                0,
                0,
                100,
                50,
                hwnd,
                ID_YES as _,
                hinstance,
                null(),
            );
            SendMessageW(yes_btn, WM_SETFONT, data.font_btn as WPARAM, 1);
            data.yes_btn_hwnd = yes_btn;

            let no_txt = to_wide("Hayır");
            let no_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                no_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                0,
                0,
                100,
                50,
                hwnd,
                ID_NO as _,
                hinstance,
                null(),
            );
            SendMessageW(no_btn, WM_SETFONT, data.font_btn as WPARAM, 1);
            data.no_btn_hwnd = no_btn;
        }
        ReplyType::FreeText => {
            let edit = CreateWindowExW(
                0,
                edit_class.as_ptr(),
                to_wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                0,
                0,
                100,
                44,
                hwnd,
                ID_EDIT as _,
                hinstance,
                null(),
            );
            SendMessageW(edit, WM_SETFONT, data.font_btn as WPARAM, 1);
            data.edit_hwnd = edit;

            let send_txt = to_wide("Gönder");
            let send_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                send_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                0,
                0,
                130,
                44,
                hwnd,
                ID_SEND as _,
                hinstance,
                null(),
            );
            SendMessageW(send_btn, WM_SETFONT, data.font_btn as WPARAM, 1);
            data.send_btn_hwnd = send_btn;

            for (idx, text) in data.quick_replies.iter().enumerate() {
                let wtxt = to_wide(text);
                let qbtn = CreateWindowExW(
                    0,
                    btn_class.as_ptr(),
                    wtxt.as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                    0,
                    0,
                    100,
                    40,
                    hwnd,
                    (ID_QUICK_BASE + idx) as _,
                    hinstance,
                    null(),
                );
                SendMessageW(qbtn, WM_SETFONT, data.font_small as WPARAM, 1);
                data.quick_btn_hwnds.push(qbtn);
            }
        }
    }
}

fn compute_card_rect(cw: i32, ch: i32, reply_type: ReplyType, quick_count: usize) -> RECT {
    let footer_top = ch - FOOTER_COUNTDOWN_H;
    let actions_top = match reply_type {
        ReplyType::AckOnly | ReplyType::YesNo => footer_top - 64,
        ReplyType::FreeText => {
            let input_y = footer_top - 56;
            if quick_count == 0 {
                input_y
            } else {
                let rows = quick_count.div_ceil(3) as i32;
                let total_q_h = rows * 40 + (rows - 1) * 8;
                input_y - 10 - total_q_h
            }
        }
    };
    let card_top = HEADER_H + 14;
    let max_card_bottom = (actions_top - 10).max(card_top);
    let card_bottom = (actions_top - 14).max(card_top + 40).min(max_card_bottom);
    RECT {
        left: OUTER_PAD,
        top: card_top,
        right: (cw - OUTER_PAD).max(OUTER_PAD + 120),
        bottom: card_bottom,
    }
}

unsafe fn layout_controls(hwnd: HWND, data: &WinPopupData) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let cw = (rc.right - rc.left).max(300);
    let ch = (rc.bottom - rc.top).max(220);

    // Kapatma düğmesi
    if !data.close_btn_hwnd.is_null() {
        MoveWindow(data.close_btn_hwnd, cw - 114, 14, 94, 36, 1);
    }

    // Mesaj kartı içindeki salt-okunur kaydırılabilir EDIT alanı
    let card_rc = compute_card_rect(
        cw,
        ch,
        data.state.input().reply_type,
        data.quick_replies.len(),
    );
    if !data.body_edit_hwnd.is_null() {
        let pad_x = 16;
        let pad_y = 14;
        let bx = card_rc.left + pad_x;
        let by = card_rc.top + pad_y;
        let bw = (card_rc.right - card_rc.left - pad_x * 2).max(80);
        let bh = (card_rc.bottom - card_rc.top - pad_y * 2).max(60);
        MoveWindow(data.body_edit_hwnd, bx, by, bw, bh, 1);
    }

    let footer_top = ch - FOOTER_COUNTDOWN_H;

    match data.state.input().reply_type {
        ReplyType::AckOnly => {
            if !data.ack_btn_hwnd.is_null() {
                MoveWindow(
                    data.ack_btn_hwnd,
                    OUTER_PAD,
                    footer_top - 62,
                    (cw - OUTER_PAD * 2).max(120),
                    48,
                    1,
                );
            }
        }
        ReplyType::YesNo => {
            let gap = 14;
            let half = ((cw - OUTER_PAD * 2 - gap) / 2).max(80);
            if !data.yes_btn_hwnd.is_null() {
                MoveWindow(data.yes_btn_hwnd, OUTER_PAD, footer_top - 62, half, 48, 1);
            }
            if !data.no_btn_hwnd.is_null() {
                MoveWindow(
                    data.no_btn_hwnd,
                    OUTER_PAD + half + gap,
                    footer_top - 62,
                    half,
                    48,
                    1,
                );
            }
        }
        ReplyType::FreeText => {
            let input_y = footer_top - 56;
            let send_w = 130;
            let gap = 10;
            let edit_w = (cw - OUTER_PAD * 2 - send_w - gap).max(120);

            if !data.edit_hwnd.is_null() {
                MoveWindow(data.edit_hwnd, OUTER_PAD, input_y, edit_w, 44, 1);
            }
            if !data.send_btn_hwnd.is_null() {
                MoveWindow(
                    data.send_btn_hwnd,
                    OUTER_PAD + edit_w + gap,
                    input_y,
                    send_w,
                    44,
                    1,
                );
            }

            let count = data.quick_btn_hwnds.len();
            if count > 0 {
                let cols = count.min(3) as i32;
                let rows = count.div_ceil(3) as i32;
                let q_gap = 8;
                let q_h = 40;
                let total_q_h = rows * q_h + (rows - 1) * q_gap;
                let start_y = input_y - 10 - total_q_h;
                let btn_w = ((cw - OUTER_PAD * 2 - (cols - 1) * q_gap) / cols).max(80);

                for (idx, &qbtn) in data.quick_btn_hwnds.iter().enumerate() {
                    let r = (idx / 3) as i32;
                    let c = (idx % 3) as i32;
                    let x = OUTER_PAD + c * (btn_w + q_gap);
                    let y = start_y + r * (q_h + q_gap);
                    MoveWindow(qbtn, x, y, btn_w, q_h, 1);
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
        WM_GETMINMAXINFO => {
            if !ptr.is_null() && lparam != 0 {
                let data = &*ptr;
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                let (min_outer_w, min_outer_h) = client_to_outer_size(
                    data.layout.min_w.round() as i32,
                    data.layout.min_h.round() as i32,
                );
                mmi.ptMinTrackSize.x = min_outer_w;
                mmi.ptMinTrackSize.y = min_outer_h;
            }
            0
        }
        WM_SIZE => {
            if !ptr.is_null() {
                let data = &*ptr;
                layout_controls(hwnd, data);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            if !ptr.is_null() {
                let data = &*ptr;
                let ctrl_hwnd = lparam as HWND;
                if ctrl_hwnd == data.body_edit_hwnd {
                    let hdc = wparam as HDC;
                    SetTextColor(hdc, rgb(20, 27, 38));
                    SetBkColor(hdc, rgb(255, 255, 255));
                    return data.bg_white_brush as LRESULT;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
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
                    top: rc.bottom - FOOTER_COUNTDOWN_H,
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
    let card_border = if important {
        rgb(245, 183, 177)
    } else {
        rgb(218, 226, 236)
    };

    // Arka plan
    fill_solid(hdc, &rc, rgb(245, 248, 252));

    // Üst şerit
    let header_rc = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: HEADER_H,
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
        left: OUTER_PAD,
        top: 19,
        right: cw - 126,
        bottom: 56,
    };
    let prev_font = SelectObject(hdc, data.font_title as _);
    SetTextColor(hdc, accent);
    DrawTextW(
        hdc,
        header_w.as_mut_ptr(),
        -1,
        &mut title_rc,
        DT_LEFT | DT_WORDBREAK,
    );

    // Mesaj kartı arka planı + ince kenarlık (metin salt-okunur EDIT içinde gösterilir)
    let card_rc = compute_card_rect(
        cw,
        ch,
        data.state.input().reply_type,
        data.quick_replies.len(),
    );
    fill_solid(hdc, &card_rc, rgb(255, 255, 255));
    let border_brush = CreateSolidBrush(card_border);
    if !border_brush.is_null() {
        FrameRect(hdc, &card_rc, border_brush);
        DeleteObject(border_brush as _);
    }

    // Alt geri sayım çubuğu (süresiz ise yalnızca bilgi metni gösterilir)
    if data.state.is_unlimited() {
        let mut rem_w = to_wide("Süresiz duyuru");
        let mut rem_rc = RECT {
            left: OUTER_PAD,
            top: ch - 34,
            right: cw - OUTER_PAD,
            bottom: ch - 8,
        };
        SelectObject(hdc, data.font_small as _);
        SetTextColor(hdc, rgb(86, 99, 117));
        DrawTextW(hdc, rem_w.as_mut_ptr(), -1, &mut rem_rc, DT_LEFT);
    } else {
        let bar_bg = RECT {
            left: OUTER_PAD,
            top: ch - 40,
            right: cw - OUTER_PAD,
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
            left: OUTER_PAD,
            top: ch - 25,
            right: cw - OUTER_PAD,
            bottom: ch - 4,
        };
        SelectObject(hdc, data.font_small as _);
        SetTextColor(hdc, rgb(86, 99, 117));
        DrawTextW(hdc, rem_w.as_mut_ptr(), -1, &mut rem_rc, DT_LEFT);
    }

    SelectObject(hdc, prev_font);
}

unsafe fn fill_solid(hdc: HDC, rc: &RECT, color: COLORREF) {
    let brush: HBRUSH = CreateSolidBrush(color);
    if !brush.is_null() {
        FillRect(hdc, rc, brush);
        DeleteObject(brush as _);
    }
}
