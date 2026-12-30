//! Ajan çıkış işlemi için platforma özgü yerel yönetici parolası giriş penceresi.

/// Kullanıcıdan yönetici parolasını ister. İptal edilirse `None` döner.
pub fn prompt_admin_password() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        return win32_prompt::prompt_password();
    }

    #[cfg(target_os = "linux")]
    {
        return linux_prompt::prompt_password();
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        None
    }
}

/// Hatalı parola veya bağlantı hatası durumunda kullanıcıya yerel uyarı gösterir.
pub fn show_error_dialog(message: &str) {
    #[cfg(target_os = "windows")]
    {
        win32_prompt::show_error(message);
    }

    #[cfg(target_os = "linux")]
    {
        linux_prompt::show_error(message);
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = message;
    }
}

/// Kullanıcıya bilgilendirme penceresi gösterir.
pub fn show_info_dialog(message: &str) {
    #[cfg(target_os = "windows")]
    {
        win32_prompt::show_info(message);
    }

    #[cfg(target_os = "linux")]
    {
        linux_prompt::show_info(message);
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = message;
    }
}

/// Kullanıcıdan yeni Ana PC (sunucu) IP/WebSocket adresini ister. İptal edilirse `None` döner.
pub fn prompt_server_address(current_url: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        return win32_prompt::prompt_text(
            "ETAP MYS — Ana PC (Sunucu) Ayarı",
            "Ana PC IP veya WebSocket adresini girin (ör. 192.168.1.133):",
            current_url,
            "Kaydet",
            false,
        );
    }

    #[cfg(target_os = "linux")]
    {
        return linux_prompt::prompt_server_address(current_url);
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = current_url;
        None
    }
}

#[cfg(target_os = "linux")]
mod linux_prompt {
    use std::process::Command;

    pub fn prompt_password() -> Option<String> {
        // Pardus ETAP 23 (KDE/XFCE) üzerinde kdialog veya zenity kullanılır
        if let Ok(out) = Command::new("kdialog")
            .args([
                "--title",
                "ETAP MYS — Yönetici Doğrulaması",
                "--password",
                "Ajanı kapatmak için yönetici parolasını girin:",
            ])
            .output()
        {
            if out.status.success() {
                let pw = String::from_utf8_lossy(&out.stdout)
                    .trim_end_matches(&['\r', '\n'][..])
                    .to_string();
                if !pw.is_empty() {
                    return Some(pw);
                }
            }
            return None;
        }

        if let Ok(out) = Command::new("zenity")
            .args([
                "--password",
                "--title=ETAP MYS — Yönetici Doğrulaması",
            ])
            .output()
        {
            if out.status.success() {
                let pw = String::from_utf8_lossy(&out.stdout)
                    .trim_end_matches(&['\r', '\n'][..])
                    .to_string();
                if !pw.is_empty() {
                    return Some(pw);
                }
            }
        }

        None
    }

    pub fn show_error(message: &str) {
        if Command::new("kdialog")
            .args(["--title", "ETAP MYS", "--error", message])
            .status()
            .is_ok()
        {
            return;
        }
        let _ = Command::new("zenity")
            .args(["--error", "--title=ETAP MYS", &format!("--text={message}")])
            .status();
    }

    pub fn show_info(message: &str) {
        if Command::new("kdialog")
            .args(["--title", "ETAP MYS", "--msgbox", message])
            .status()
            .is_ok()
        {
            return;
        }
        let _ = Command::new("zenity")
            .args(["--info", "--title=ETAP MYS", &format!("--text={message}")])
            .status();
    }

    pub fn prompt_server_address(current_url: &str) -> Option<String> {
        if let Ok(out) = Command::new("kdialog")
            .args([
                "--title",
                "ETAP MYS — Ana PC (Sunucu) Ayarı",
                "--inputbox",
                "Ana PC IP veya WebSocket adresini girin (ör. 192.168.1.133):",
                current_url,
            ])
            .output()
        {
            if out.status.success() {
                let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !val.is_empty() {
                    return Some(val);
                }
            }
            return None;
        }

        if let Ok(out) = Command::new("zenity")
            .args([
                "--entry",
                "--title=ETAP MYS — Ana PC (Sunucu) Ayarı",
                "--text=Ana PC IP veya WebSocket adresini girin (ör. 192.168.1.133):",
                &format!("--entry-text={current_url}"),
            ])
            .output()
        {
            if out.status.success() {
                let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }

        None
    }
}

#[cfg(target_os = "windows")]
mod win32_prompt {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, HFONT};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
        MessageBoxW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow,
        SetWindowLongPtrW, ShowWindow, TranslateMessage, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
        CW_USEDEFAULT, ES_AUTOHSCROLL, ES_PASSWORD, GWLP_USERDATA, IDC_ARROW, MB_ICONERROR,
        MB_ICONINFORMATION, MB_OK, MB_TOPMOST, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
        WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD,
        WS_EX_TOPMOST, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    };

    const ID_EDIT: usize = 4001;
    const ID_OK: usize = 4002;
    const ID_CANCEL: usize = 4003;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct PromptState {
        edit: HWND,
        font: HFONT,
        result: Option<String>,
    }

    impl Drop for PromptState {
        fn drop(&mut self) {
            unsafe {
                if !self.font.is_null() {
                    DeleteObject(self.font as _);
                }
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PromptState;
        match msg {
            WM_COMMAND => {
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    match wparam & 0xFFFF {
                        ID_OK => {
                            let len = GetWindowTextLengthW(st.edit);
                            if len > 0 {
                                let mut buf = vec![0u16; (len + 1) as usize];
                                let copied =
                                    GetWindowTextW(st.edit, buf.as_mut_ptr(), buf.len() as i32);
                                st.result = Some(String::from_utf16_lossy(
                                    &buf[..copied.max(0) as usize],
                                ));
                            } else {
                                st.result = Some(String::new());
                            }
                            DestroyWindow(hwnd);
                        }
                        ID_CANCEL => {
                            st.result = None;
                            DestroyWindow(hwnd);
                        }
                        _ => {}
                    }
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn prompt_password() -> Option<String> {
        prompt_text(
            "ETAP MYS — Yönetici Doğrulaması",
            "Devam etmek için yönetici parolasını girin:",
            "",
            "Doğrula",
            true,
        )
    }

    pub fn prompt_text(
        title: &str,
        prompt: &str,
        initial_value: &str,
        ok_label: &str,
        is_password: bool,
    ) -> Option<String> {
        unsafe {
            let hinstance = GetModuleHandleW(null());
            let class_name = to_wide("EtapMysAdminPromptWindow");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: (windows_sys::Win32::Graphics::Gdi::COLOR_WINDOW + 1) as _,
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let win_w = 460;
            let win_h = 195;
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let x = if sw > win_w {
                (sw - win_w) / 2
            } else {
                CW_USEDEFAULT
            };
            let y = if sh > win_h {
                (sh - win_h) / 2
            } else {
                CW_USEDEFAULT
            };

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST,
                class_name.as_ptr(),
                to_wide(title).as_ptr(),
                WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
                x,
                y,
                win_w,
                win_h,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            );
            if hwnd.is_null() {
                return None;
            }

            let face = to_wide("Segoe UI");
            let font = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());

            let label = CreateWindowExW(
                0,
                to_wide("STATIC").as_ptr(),
                to_wide(prompt).as_ptr(),
                WS_CHILD | WS_VISIBLE,
                18,
                16,
                410,
                24,
                hwnd,
                null_mut(),
                hinstance,
                null(),
            );
            SendMessageW(label, WM_SETFONT, font as WPARAM, 1);

            let edit_extra = if is_password {
                (ES_AUTOHSCROLL | ES_PASSWORD) as u32
            } else {
                ES_AUTOHSCROLL as u32
            };
            let edit = CreateWindowExW(
                0,
                to_wide("EDIT").as_ptr(),
                to_wide(initial_value).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | edit_extra,
                18,
                48,
                408,
                32,
                hwnd,
                ID_EDIT as _,
                hinstance,
                null(),
            );
            SendMessageW(edit, WM_SETFONT, font as WPARAM, 1);

            let ok_btn = CreateWindowExW(
                0,
                to_wide("BUTTON").as_ptr(),
                to_wide(ok_label).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                236,
                98,
                90,
                34,
                hwnd,
                ID_OK as _,
                hinstance,
                null(),
            );
            SendMessageW(ok_btn, WM_SETFONT, font as WPARAM, 1);

            let cancel_btn = CreateWindowExW(
                0,
                to_wide("BUTTON").as_ptr(),
                to_wide("İptal").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                336,
                98,
                90,
                34,
                hwnd,
                ID_CANCEL as _,
                hinstance,
                null(),
            );
            SendMessageW(cancel_btn, WM_SETFONT, font as WPARAM, 1);

            let mut state = Box::new(PromptState {
                edit,
                font,
                result: None,
            });
            let ptr: *mut PromptState = &mut *state;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

            ShowWindow(hwnd, SW_SHOWNORMAL);
            SetForegroundWindow(hwnd);

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == windows_sys::Win32::UI::WindowsAndMessaging::WM_KEYDOWN {
                    if msg.wParam == 0x0D {
                        SendMessageW(hwnd, WM_COMMAND, ID_OK, 0);
                        continue;
                    } else if msg.wParam == 0x1B {
                        SendMessageW(hwnd, WM_COMMAND, ID_CANCEL, 0);
                        continue;
                    }
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            state.result.take()
        }
    }

    pub fn show_error(message: &str) {
        unsafe {
            MessageBoxW(
                null_mut(),
                to_wide(message).as_ptr(),
                to_wide("ETAP MYS — Doğrulama Hatası").as_ptr(),
                MB_OK | MB_ICONERROR | MB_TOPMOST,
            );
        }
    }

    pub fn show_info(message: &str) {
        unsafe {
            MessageBoxW(
                null_mut(),
                to_wide(message).as_ptr(),
                to_wide("ETAP MYS").as_ptr(),
                MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
            );
        }
    }
}
