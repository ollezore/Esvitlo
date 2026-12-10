//! Windows: іконка в треї (Shell_NotifyIcon напряму — так доступні рідні сповіщення і наведення),
//! автозапуск, «завжди на панелі завдань», розміщення вікна над треєм.

use std::cell::RefCell;
use std::ptr::null;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winreg::RegKey;
use winreg::enums::*;

pub use crate::common::*;
use slint::winit_030::winit::window::Window as WinitWindow;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

/// false — програма вже запущена. (Колбек для другого запуску на Windows не потрібен.)
pub fn single_instance(_on_second_launch: fn()) -> bool {
    unsafe {
        let name = wide("Svitlo_rs_single_instance");
        let h = CreateMutexW(null(), 1, name.as_ptr());
        !(h.is_null() || GetLastError() == ERROR_ALREADY_EXISTS)
    }
}

// ---------- іконки ----------

/// HICON з блискавкою потрібного кольору.
fn bolt_icon(rgb: [u8; 3], size: i32) -> HICON {
    let rgba = bolt_rgba(rgb, size as u32);
    let mut bgra = rgba.clone();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let and_mask = vec![0u8; (size * size / 8) as usize];
    unsafe { CreateIcon(GetModuleHandleW(null()), size, size, 1, 32, and_mask.as_ptr(), bgra.as_ptr()) }
}

// ---------- трей ----------

const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;

struct Tray {
    hwnd: HWND,
    icon: HICON,
    big_icon: HICON,
    tip: String,
    handler: Box<dyn Fn(TrayEvent)>,
    taskbar_created: u32,
    /// показувати стандартну підказку (коли панель при наведенні вимкнена)
    show_tip: bool,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

fn base_data(t: &Tray) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = t.hwnd;
    d.uID = TRAY_ID;
    d
}

fn add_icon(t: &Tray) {
    let mut d = base_data(t);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | if t.show_tip { NIF_SHOWTIP } else { 0 };
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = t.icon;
    copy_wide(&mut d.szTip, &t.tip);
    unsafe { Shell_NotifyIconW(NIM_ADD, &d) };
    // версія 4: Windows сам повідомляє про наведення (NIN_POPUPOPEN/CLOSE),
    // а без NIF_SHOWTIP стандартна підказка не з'являється — замість неї наше вікно
    let mut v = base_data(t);
    v.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    unsafe { Shell_NotifyIconW(NIM_SETVERSION, &v) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        // у версії 4 подія — у молодшому слові lParam
        let ev = match (lp as u32) & 0xFFFF {
            WM_LBUTTONUP => Some(TrayEvent::LeftClick),
            NIN_POPUPOPEN => Some(TrayEvent::HoverStart),
            NIN_POPUPCLOSE => Some(TrayEvent::HoverEnd),
            NIN_BALLOONUSERCLICK => Some(TrayEvent::BalloonClick),
            WM_CONTEXTMENU => show_menu(hwnd).map(TrayEvent::Menu),
            _ => None,
        };
        if let Some(ev) = ev {
            // обробник викликаємо поза borrow, бо він може знову звернутися до трею
            let h = TRAY.with(|t| t.borrow().as_ref().map(|t| &*t.handler as *const dyn Fn(TrayEvent)));
            if let Some(h) = h {
                unsafe { (*h)(ev) };
            }
        }
        return 0;
    }
    let recreated = TRAY.with(|t| {
        if let Some(t) = t.borrow().as_ref() {
            if msg == t.taskbar_created {
                add_icon(t); // Провідник перезапустився
                return true;
            }
        }
        false
    });
    if recreated {
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn show_menu(hwnd: HWND) -> Option<u32> {
    unsafe {
        let m = CreatePopupMenu();
        for (id, text) in [(MENU_OPEN, "Відкрити"), (MENU_REFRESH, "Оновити графік"), (MENU_SETTINGS, "Налаштування…")] {
            AppendMenuW(m, MF_STRING, id as usize, wide(text).as_ptr());
        }
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, MENU_QUIT as usize, wide("Вийти").as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m);
        (cmd > 0).then_some(cmd as u32)
    }
}

/// Створює приховане вікно й іконку. Повідомлення обробляє цикл подій winit (той самий потік).
pub fn create_tray(handler: impl Fn(TrayEvent) + Send + 'static) -> bool {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class = wide("SvitloTrayWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), hinst, null());
        if hwnd.is_null() {
            return false;
        }
        let t = Tray {
            hwnd,
            icon: bolt_icon(GRAY, 32),
            big_icon: bolt_icon(GREEN, 64),
            tip: "Світло".into(),
            handler: Box::new(handler),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            show_tip: false,
        };
        add_icon(&t);
        TRAY.with(|x| *x.borrow_mut() = Some(t));
        true
    }
}

fn null_mut<T>() -> *mut T {
    std::ptr::null_mut()
}

pub fn set_tray(color: [u8; 3], tip: &str) {
    TRAY.with(|x| {
        if let Some(t) = x.borrow_mut().as_mut() {
            let tip: String = tip.chars().take(127).collect();
            let icon = bolt_icon(color, 32);
            let old = std::mem::replace(&mut t.icon, icon);
            t.tip = tip;
            let mut d = base_data(t);
            d.uFlags = NIF_ICON | NIF_TIP | if t.show_tip { NIF_SHOWTIP } else { 0 };
            d.hIcon = t.icon;
            copy_wide(&mut d.szTip, &t.tip);
            unsafe {
                Shell_NotifyIconW(NIM_MODIFY, &d);
                DestroyIcon(old);
            }
        }
    });
}

/// Рідне сповіщення Windows (у Windows 10/11 показується як toast).
pub fn notify(title: &str, text: &str) {
    TRAY.with(|x| {
        if let Some(t) = x.borrow().as_ref() {
            let mut d = base_data(t);
            d.uFlags = NIF_INFO;
            copy_wide(&mut d.szInfoTitle, title);
            copy_wide(&mut d.szInfo, text);
            d.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
            d.hBalloonIcon = t.big_icon;
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
        }
    });
}

/// true — стандартна підказка Windows; false — замість неї Windows шле NIN_POPUPOPEN (наша панель).
pub fn set_show_tip(on: bool) {
    TRAY.with(|x| {
        if let Some(t) = x.borrow_mut().as_mut() {
            t.show_tip = on;
            let mut d = base_data(t);
            d.uFlags = NIF_TIP | if on { NIF_SHOWTIP } else { 0 };
            copy_wide(&mut d.szTip, &t.tip);
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
        }
    });
}

pub fn remove_tray() {
    TRAY.with(|x| {
        if let Some(t) = x.borrow_mut().take() {
            let d = base_data(&t);
            unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
        }
    });
}

// ---------- вікно ----------

fn hwnd(w: &WinitWindow) -> Option<HWND> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as _),
        _ => None,
    }
}

fn to_rect(r: RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

/// Вікно прозоре — кути й тінь малює сама картка, тож системні заокруглення й рамку вимикаємо.
pub fn prepare(w: &WinitWindow) {
    let Some(h) = hwnd(w) else { return };
    unsafe {
        let pref: i32 = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &pref as *const i32 as *const _, 4);
        let none: u32 = DWMWA_COLOR_NONE;
        DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as u32, &none as *const u32 as *const _, 4);
    }
}

/// Де поставити вікно розміром w×h: правий нижній кут робочої області (над треєм).
/// Повертає (x, y, картка притиснута до верху вікна?).
pub fn popup_origin(_w: &WinitWindow, width: i32, height: i32) -> (i32, i32, bool) {
    let wa = work_area(_w);
    (wa.right - width, wa.bottom - height, false)
}

/// Робоча область основного монітора (без панелі завдань), фізичні пікселі.
pub fn work_area(_w: &WinitWindow) -> Rect {
    let mut r = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) };
    to_rect(r)
}

/// Частина вікна, що ловить мишу: від `top` до низу (клієнтські координати).
/// Прозора частина над карткою пропускає кліки до вікон позаду.
pub fn set_hit_region(w: &WinitWindow, top: i32) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
    let Some(h) = hwnd(w) else { return };
    unsafe {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(h, &mut r);
        let rgn = CreateRectRgn(0, top.clamp(0, r.bottom), r.right, r.bottom);
        SetWindowRgn(h, rgn, 1); // регіон тепер належить системі
    }
}

/// Розмір і положення вікна одним викликом.
pub fn set_bounds(w: &WinitWindow, r: Rect) {
    if let Some(h) = hwnd(w) {
        unsafe { SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}

pub fn window_rect(w: &WinitWindow) -> Rect {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if let Some(h) = hwnd(w) {
        unsafe { GetWindowRect(h, &mut r) };
    }
    to_rect(r)
}

/// Чи курсор зараз над прямокутником. None — невідомо.
pub fn cursor_in(r: &Rect) -> Option<bool> {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut pt) };
    Some(r.contains(pt.x, pt.y))
}

pub fn focus(w: &WinitWindow) {
    if let Some(h) = hwnd(w) {
        unsafe { SetForegroundWindow(h) };
    }
    w.focus_window();
}

/// HTTPS через ureq + системний TLS Windows (SChannel).
pub fn http_get(url: &str) -> Result<String, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        .timeout(std::time::Duration::from_secs(25))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Esvitlo/1.0")
        .build();
    match agent.get(url).call() {
        Ok(r) => r.into_string().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(code, _)) => Err(format!("сервер відповів {code}")),
        Err(ureq::Error::Transport(_)) => Err("немає з'єднання з інтернетом".into()),
    }
}

pub fn open_url(url: &str) {
    unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

// ---------- реєстр ----------

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "SvitloTray";

pub fn autostart() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(RUN_NAME))
        .map(|v| v.to_lowercase().contains(&exe_path().to_lowercase()))
        .unwrap_or(false)
}

pub fn set_autostart(on: bool) {
    if let Ok((k, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY) {
        if on {
            let _ = k.set_value(RUN_NAME, &format!("\"{}\"", exe_path()));
        } else {
            let _ = k.delete_value(RUN_NAME);
        }
    }
}

fn exe_path() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}

/// Windows 11 зберігає для кожної іконки трею ключ NotifyIconSettings\<id> з ExecutablePath і IsPromoted.
/// IsPromoted=1 — іконка на панелі завдань, а не під «^». Ключ з'являється не одразу після показу іконки.
pub fn set_taskbar_promoted(on: bool) -> bool {
    let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Control Panel\NotifyIconSettings") else { return false };
    let exe = exe_path().to_lowercase();
    let mut found = false;
    for name in root.enum_keys().flatten() {
        let Ok(k) = root.open_subkey_with_flags(&name, KEY_READ | KEY_WRITE) else { continue };
        let Ok(path) = k.get_value::<String, _>("ExecutablePath") else { continue };
        if path.to_lowercase() != exe {
            continue;
        }
        found = true;
        let want = u32::from(on);
        if k.get_value::<u32, _>("IsPromoted").ok() != Some(want) {
            let _ = k.set_value("IsPromoted", &want);
        }
    }
    found
}
