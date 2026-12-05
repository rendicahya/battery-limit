#![windows_subsystem = "windows"]

mod asus;
mod config;
mod draw;
mod icon;
mod install;
mod startup;

use std::cell::Cell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetMonitorInfoW, GetSysColor, GetSysColorBrush,
    InvalidateRect, MonitorFromWindow, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, COLOR_BTNFACE,
    COLOR_WINDOWTEXT, FW_BOLD, FW_NORMAL, HDC, HFONT, LOGFONTW, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub const TRAY_CLASS: &str = "BatteryLimitTray";
const SETTINGS_CLASS: &str = "BatteryLimitSettings";
const MUTEX_NAME: &str = "BatteryLimit_SingleInstance";

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_SETTINGS: u32 = WM_APP + 2;
const TIMER_BATTERY: usize = 1; // jendela pengaturan: perbarui info baterai
const TIMER_REAPPLY: usize = 2; // jendela tray: terapkan ulang batas beberapa detik setelah event power
// Jendela tray: tiap 60 detik terapkan ulang batas (aplikasi lain seperti MyASUS bisa
// menimpanya, dan firmware tidak bisa dibaca balik)
const TIMER_PERIODIC: usize = 3;

// Tidak diekspor windows-sys 0.59 di modul yang kita pakai
const SS_LEFT: u32 = 0;
const BCM_SETSHIELD: u32 = 0x160C;

const PRESETS: [u32; 7] = [50, 60, 70, 80, 90, 95, 100];

// ID kontrol jendela pengaturan
const ID_TITLE: i32 = 10;
const ID_VALUE: i32 = 11;
const ID_PRESET: i32 = 100; // + persen (tombol 50%..100%)
const ID_STARTUP: i32 = 17;
const ID_BATTERY: i32 = 18;
const ID_STATUS: i32 = 19;
const ID_MYASUS: i32 = 20; // peringatan jika batas MyASUS berbeda
const ID_SYNC: i32 = 21; // tombol "Set MyASUS to N%"

// ID menu tray
const MENU_PRESET: usize = 100; // + persen
const MENU_SETTINGS: usize = 200;
const MENU_STARTUP: usize = 201;
const MENU_EXIT: usize = 202;

const SETTINGS_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU; // hanya tombol tutup
const SETTINGS_EXSTYLE: u32 = WS_EX_CONTROLPARENT;

#[derive(Clone, Copy, PartialEq)]
enum Status {
    None,
    Ok,
    Err,
}

// State global (satu thread UI)
struct App {
    tray: Cell<HWND>,
    settings: Cell<HWND>,
    icon: Cell<HICON>,     // ikon tray (warna mengikuti tema taskbar)
    win_icon: Cell<HICON>, // ikon jendela (garis gelap, untuk judul jendela yang terang)
    font: Cell<HFONT>,
    font_big: Cell<HFONT>,
    font_bold: Cell<HFONT>,
    status: Cell<Status>,
    taskbar_created: Cell<u32>,
    ac_online: Cell<u8>, // status charger terakhir (ACLineStatus)
}

thread_local! {
    static APP: App = App {
        tray: Cell::new(null_mut()),
        settings: Cell::new(null_mut()),
        icon: Cell::new(null_mut()),
        win_icon: Cell::new(null_mut()),
        font: Cell::new(null_mut()),
        font_big: Cell::new(null_mut()),
        font_bold: Cell::new(null_mut()),
        status: Cell::new(Status::None),
        taskbar_created: Cell::new(0),
        ac_online: Cell::new(255),
    };
}

fn app<R>(f: impl FnOnce(&App) -> R) -> R {
    APP.with(f)
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(|s| s.to_ascii_lowercase()).unwrap_or_default();

    // Mode diam: "/apply" (pakai nilai tersimpan) atau "/apply 80" (set & simpan)
    if mode == "/apply" {
        let arg = args.get(1).and_then(|s| s.parse::<u32>().ok()).filter(|v| (20..=100).contains(v));
        let result = match arg {
            Some(v) => asus::apply(v),
            None => asus::set_limit(config::load()),
        };
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    // Dijalankan dengan hak admin oleh tombol "Set MyASUS to N%" di jendela pengaturan
    if mode == "/set-myasus" {
        let arg = args.get(1).and_then(|s| s.parse::<u32>().ok()).filter(|v| (20..=100).contains(v));
        let result = match arg {
            Some(v) => asus::set_myasus_limit(v),
            None => Err("Invalid limit".into()),
        };
        if let Err(e) = result {
            unsafe {
                MessageBoxW(
                    null_mut(),
                    wide(&format!("Could not update MyASUS:\n{e}")).as_ptr(),
                    wide("Battery Limit").as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        std::process::exit(0);
    }
    if install::handle(&mode) {
        return;
    }

    unsafe {
        // Satu instance saja. Kalau sudah jalan, minta instance itu membuka jendela pengaturan.
        let _mutex = CreateMutexW(null(), 1, wide(MUTEX_NAME).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if mode != "/tray" {
                let h = FindWindowW(wide(TRAY_CLASS).as_ptr(), null());
                if !h.is_null() {
                    AllowSetForegroundWindow(ASFW_ANY);
                    PostMessageW(h, WM_SHOW_SETTINGS, 0, 0);
                }
            }
            return;
        }

        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        startup::migrate();

        let hinst = GetModuleHandleW(null());
        register_class(TRAY_CLASS, Some(tray_proc), hinst);
        register_class(SETTINGS_CLASS, Some(settings_proc), hinst);

        // Jendela tersembunyi untuk ikon tray & event power (harus top-level, bukan message-only,
        // supaya menerima broadcast WM_POWERBROADCAST dan TaskbarCreated)
        let tray = CreateWindowExW(
            0,
            wide(TRAY_CLASS).as_ptr(),
            wide("Battery Limit").as_ptr(),
            WS_OVERLAPPED,
            0, 0, 0, 0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        app(|a| {
            a.tray.set(tray);
            a.taskbar_created.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            a.ac_online.set(ac_status());
        });

        tray_add(tray);
        apply_saved();
        SetTimer(tray, TIMER_PERIODIC, 60_000, None);

        if mode != "/tray" {
            show_settings();
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let s = app(|a| a.settings.get());
            if !s.is_null() && IsDialogMessageW(s, &msg) != 0 {
                continue; // Tab, Enter, Esc di jendela pengaturan
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn register_class(name: &str, proc_: WNDPROC, hinst: HINSTANCE) {
    let cls = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc_,
        hInstance: hinst,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
        lpszClassName: wide(name).leak().as_ptr(),
        ..zeroed()
    };
    RegisterClassExW(&cls);
}

// ───────────────────────────── Tray ─────────────────────────────

unsafe fn nid(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut n: NOTIFYICONDATAW = zeroed();
    n.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = 1;
    n
}

fn copy_wstr(dst: &mut [u16], s: &str) {
    let v: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}

unsafe fn tray_add(hwnd: HWND) {
    make_icon();
    let limit = config::load();
    let mut n = nid(hwnd);
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = app(|a| a.icon.get());
    copy_wstr(&mut n.szTip, &format!("Battery Limit: {limit}%"));
    Shell_NotifyIconW(NIM_ADD, &n);
}

/// Gambar ulang ikon sesuai batas & tema, lalu pasang di tray dan jendela pengaturan.
unsafe fn make_icon() {
    let size = GetSystemMetrics(SM_CXSMICON);
    let limit = config::load();
    let tray_icon = icon::draw_tray(limit, size, icon::taskbar_is_light());
    let win_icon = icon::draw(limit, size, &icon::solid_style());
    let (old, old_win) = app(|a| (a.icon.replace(tray_icon), a.win_icon.replace(win_icon)));
    let s = app(|a| a.settings.get());
    if !s.is_null() {
        set_window_icon(s);
    }
    for h in [old, old_win] {
        if !h.is_null() {
            DestroyIcon(h);
        }
    }
}

unsafe fn set_window_icon(hwnd: HWND) {
    let ic = app(|a| a.win_icon.get());
    SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, ic as LPARAM);
    SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, ic as LPARAM);
}

unsafe fn refresh_tray() {
    make_icon();
    let limit = config::load();
    let mut n = nid(app(|a| a.tray.get()));
    n.uFlags = NIF_ICON | NIF_TIP;
    n.hIcon = app(|a| a.icon.get());
    copy_wstr(&mut n.szTip, &format!("Battery Limit: {limit}%"));
    Shell_NotifyIconW(NIM_MODIFY, &n);
}

unsafe fn notify_error(text: &str) {
    let mut n = nid(app(|a| a.tray.get()));
    n.uFlags = NIF_INFO;
    n.dwInfoFlags = NIIF_ERROR;
    copy_wstr(&mut n.szInfoTitle, "Battery Limit");
    copy_wstr(&mut n.szInfo, text);
    Shell_NotifyIconW(NIM_MODIFY, &n);
}

/// Terapkan batas tersimpan (saat mulai dan setelah resume dari sleep).
unsafe fn apply_saved() {
    if let Err(e) = asus::set_limit(config::load()) {
        notify_error(&format!("Failed to apply limit: {e}"));
    }
    refresh_tray();
}

/// Terapkan sekarang, lalu sekali lagi 3 detik kemudian (firmware kadang
/// mereset batas sesaat setelah resume atau charger dicolok).
unsafe fn reapply(tray: HWND) {
    apply_saved();
    SetTimer(tray, TIMER_REAPPLY, 3000, None);
}

/// ACLineStatus: 0 = baterai, 1 = charger, 255 = tidak diketahui.
unsafe fn ac_status() -> u8 {
    let mut ps: SYSTEM_POWER_STATUS = zeroed();
    if GetSystemPowerStatus(&mut ps) == 0 {
        return 255;
    }
    ps.ACLineStatus
}
/// Terapkan batas dari menu tray atau jendela pengaturan, lalu sinkronkan UI.
unsafe fn set_limit(v: u32) -> Result<(), String> {
    asus::apply(v)?;
    refresh_tray();
    let s = app(|a| a.settings.get());
    if !s.is_null() {
        set_text(GetDlgItem(s, ID_VALUE), &format!("{v}%"));
        mark_active(s);
        refresh_myasus(s);
    }
    Ok(())
}

unsafe fn show_menu(hwnd: HWND) {
    let m = CreatePopupMenu();
    let current = config::load();

    AppendMenuW(m, MF_STRING | MF_GRAYED, 0, wide("Battery charge limit").as_ptr());
    for p in PRESETS {
        let flags = MF_STRING | if p == current { MF_CHECKED } else { 0 };
        AppendMenuW(m, flags, MENU_PRESET + p as usize, wide(&format!("{p}%")).as_ptr());
    }
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(m, MF_STRING, MENU_SETTINGS, wide("Settings...").as_ptr());
    let st = MF_STRING | if startup::is_enabled() { MF_CHECKED } else { 0 };
    AppendMenuW(m, st, MENU_STARTUP, wide("Run at startup").as_ptr());
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(m, MF_STRING, MENU_EXIT, wide("Exit").as_ptr());

    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd); // supaya menu tertutup saat klik di luar
    let cmd = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    ) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(m);

    match cmd {
        MENU_SETTINGS => show_settings(),
        MENU_STARTUP => startup::set(!startup::is_enabled()),
        MENU_EXIT => {
            DestroyWindow(hwnd);
        }
        c if c > MENU_PRESET && c <= MENU_PRESET + 100 => {
            if let Err(e) = set_limit((c - MENU_PRESET) as u32) {
                notify_error(&format!("Failed: {e}"));
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match (lp as u32) & 0xFFFF {
                WM_LBUTTONDBLCLK => show_settings(),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            return 0;
        }
        WM_SHOW_SETTINGS => {
            show_settings();
            return 0;
        }
        WM_POWERBROADCAST => {
            match wp {
                // PBT_APMRESUMESUSPEND / PBT_APMRESUMEAUTOMATIC:
                // batas bisa reset setelah sleep/hibernate — terapkan ulang
                0x7 | 0x12 => reapply(hwnd),
                // PBT_APMPOWERSTATUSCHANGE: terapkan ulang kalau charger dicolok/dicabut
                0xA => {
                    let ac = ac_status();
                    if ac != app(|a| a.ac_online.replace(ac)) {
                        reapply(hwnd);
                    }
                }
                _ => {}
            }
            return 1;
        }
        WM_TIMER if wp == TIMER_REAPPLY => {
            KillTimer(hwnd, TIMER_REAPPLY);
            apply_saved();
            return 0;
        }
        WM_TIMER if wp == TIMER_PERIODIC => {
            // Diam saat gagal: error sudah dilaporkan saat start/event, jangan spam notifikasi
            let _ = asus::set_limit(config::load());
            return 0;
        }
        WM_SETTINGCHANGE => {
            refresh_tray(); // tema terang/gelap berubah
        }
        WM_DESTROY => {
            let n = nid(hwnd);
            Shell_NotifyIconW(NIM_DELETE, &n);
            let s = app(|a| a.settings.get());
            if !s.is_null() {
                DestroyWindow(s);
            }
            PostQuitMessage(0);
            return 0;
        }
        m if m != 0 && m == app(|a| a.taskbar_created.get()) => {
            tray_add(hwnd); // Explorer restart: pasang ulang ikon
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

// ─────────────────────── Jendela pengaturan ───────────────────────

unsafe fn show_settings() {
    let existing = app(|a| a.settings.get());
    if !existing.is_null() {
        ShowWindow(existing, SW_RESTORE);
        SetForegroundWindow(existing);
        return;
    }

    let hinst = GetModuleHandleW(null());
    let hwnd = CreateWindowExW(
        SETTINGS_EXSTYLE,
        wide(SETTINGS_CLASS).as_ptr(),
        wide("Battery Limit").as_ptr(),
        SETTINGS_STYLE,
        CW_USEDEFAULT, CW_USEDEFAULT, 0, 0,
        null_mut(),
        null_mut(),
        hinst,
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    app(|a| a.settings.set(hwnd));
    set_window_icon(hwnd);

    layout(hwnd);
    center(hwnd);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
}

unsafe fn create_controls(hwnd: HWND) {
    let hinst = GetModuleHandleW(null());
    let mk = |class: &str, text: &str, style: u32, id: i32| -> HWND {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0, 0, 0, 0,
            hwnd,
            id as usize as HMENU,
            hinst,
            null(),
        )
    };
    let current = config::load();

    mk("STATIC", "Maximum charge limit", SS_LEFT, ID_TITLE);
    mk("STATIC", &format!("{current}%"), SS_LEFT, ID_VALUE);

    for p in PRESETS {
        mk("BUTTON", &format!("{p}%"), BS_PUSHBUTTON as u32 | WS_TABSTOP, ID_PRESET + p as i32);
    }

    let chk = mk("BUTTON", "Run at startup", BS_AUTOCHECKBOX as u32 | WS_TABSTOP, ID_STARTUP);
    SendMessageW(chk, BM_SETCHECK, startup::is_enabled() as WPARAM, 0);

    mk("STATIC", "", SS_LEFT, ID_BATTERY);
    mk("STATIC", "", SS_LEFT, ID_STATUS);
    mk("STATIC", "", SS_LEFT, ID_MYASUS);
    let sync = mk("BUTTON", "", BS_PUSHBUTTON as u32 | WS_TABSTOP, ID_SYNC);
    SendMessageW(sync, BCM_SETSHIELD, 0, 1); // ikon perisai UAC: butuh hak admin

    app(|a| a.status.set(Status::None));
    update_battery(hwnd);
    SetTimer(hwnd, TIMER_BATTERY, 5000, None);
}

unsafe fn make_font(pt: f32, bold: bool, dpi: u32) -> HFONT {
    let mut lf: LOGFONTW = zeroed();
    lf.lfHeight = -((pt * dpi as f32 / 72.0).round() as i32);
    lf.lfWeight = if bold { FW_BOLD } else { FW_NORMAL } as i32;
    lf.lfQuality = CLEARTYPE_QUALITY as u8;
    copy_wstr(&mut lf.lfFaceName, "Segoe UI");
    CreateFontIndirectW(&lf)
}

/// Susun ulang kontrol sesuai DPI jendela (dipanggil saat dibuat & saat pindah monitor).
unsafe fn layout(hwnd: HWND) {
    let dpi = GetDpiForWindow(hwnd);
    let sc = |v: i32| (v as i64 * dpi as i64 / 96) as i32;

    let font = make_font(9.5, false, dpi);
    let big = make_font(22.0, true, dpi);
    let bold = make_font(9.5, true, dpi);
    let olds = app(|a| [a.font.replace(font), a.font_big.replace(big), a.font_bold.replace(bold)]);

    // Lebar konten mengikuti jumlah tombol preset (satu baris)
    const BTN_W: i32 = 56;
    const BTN_STEP: i32 = 60;
    let content_w = PRESETS.len() as i32 * BTN_STEP - (BTN_STEP - BTN_W);

    // (id, x, y, w, h) dalam satuan 96-DPI
    let mut items = vec![
        (ID_TITLE, 16, 12, content_w, 20),
        (ID_VALUE, 16, 32, content_w, 46),
        (ID_STARTUP, 16, 128, content_w, 22),
        (ID_BATTERY, 16, 160, content_w, 20),
        (ID_STATUS, 16, 182, content_w, 38),
        (ID_MYASUS, 16, 222, content_w - 160, 38),
        (ID_SYNC, 16 + content_w - 150, 226, 150, 30),
    ];
    for (i, p) in PRESETS.iter().enumerate() {
        items.push((ID_PRESET + *p as i32, 16 + i as i32 * BTN_STEP, 86, BTN_W, 30));
    }
    for (id, x, y, w, h) in items {
        let c = GetDlgItem(hwnd, id);
        let f = if id == ID_VALUE { big } else { font };
        SendMessageW(c, WM_SETFONT, f as WPARAM, 0);
        SetWindowPos(c, null_mut(), sc(x), sc(y), sc(w), sc(h), SWP_NOZORDER | SWP_NOACTIVATE);
    }

    // Peringatan MyASUS memperpanjang jendela hanya saat tampil
    let warn = update_myasus(hwnd);
    let height = if warn { 266 } else { 224 };
    let mut rc = RECT { left: 0, top: 0, right: sc(content_w + 32), bottom: sc(height) };
    AdjustWindowRectExForDpi(&mut rc, SETTINGS_STYLE, 0, SETTINGS_EXSTYLE, dpi);
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        rc.right - rc.left,
        rc.bottom - rc.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );

    mark_active(hwnd);
    for f in olds {
        if !f.is_null() {
            DeleteObject(f);
        }
    }
}

/// Tandai tombol preset yang sesuai batas saat ini (tebal + centang).
unsafe fn mark_active(hwnd: HWND) {
    let current = config::load();
    let (font, bold) = app(|a| (a.font.get(), a.font_bold.get()));
    for p in PRESETS {
        let b = GetDlgItem(hwnd, ID_PRESET + p as i32);
        let on = p == current;
        set_text(b, &if on { format!("\u{2713} {p}%") } else { format!("{p}%") });
        SendMessageW(b, WM_SETFONT, (if on { bold } else { font }) as WPARAM, 1);
    }
}

unsafe fn center(hwnd: HWND) {
    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
    let (w, h) = (wr.right - wr.left, wr.bottom - wr.top);
    let x = mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - w) / 2;
    let y = mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - h) / 2;
    SetWindowPos(hwnd, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
}

unsafe fn set_text(h: HWND, s: &str) {
    SetWindowTextW(h, wide(s).as_ptr());
}

unsafe fn update_battery(hwnd: HWND) {
    let mut ps: SYSTEM_POWER_STATUS = zeroed();
    if GetSystemPowerStatus(&mut ps) == 0 {
        return;
    }
    let plug = if ps.ACLineStatus == 1 { "plugged in" } else { "on battery" };
    let pct = if ps.BatteryLifePercent <= 100 {
        format!("{}%", ps.BatteryLifePercent)
    } else {
        "unknown".into()
    };
    set_text(GetDlgItem(hwnd, ID_BATTERY), &format!("Battery: {pct} ({plug})"));
}

/// Isi/tampilkan peringatan jika batas MyASUS berbeda. Mengembalikan true jika tampil.
unsafe fn update_myasus(hwnd: HWND) -> bool {
    let ours = config::load();
    let label = GetDlgItem(hwnd, ID_MYASUS);
    let button = GetDlgItem(hwnd, ID_SYNC);
    match asus::myasus_limit().filter(|&m| m != ours) {
        Some(m) => {
            set_text(
                label,
                &format!("Warning: MyASUS is set to {m}% and may override this limit."),
            );
            set_text(button, &format!("Set MyASUS to {ours}%"));
            ShowWindow(label, SW_SHOW);
            ShowWindow(button, SW_SHOW);
            true
        }
        None => {
            ShowWindow(label, SW_HIDE);
            ShowWindow(button, SW_HIDE);
            false
        }
    }
}

/// Jalankan ulang exe ini dengan hak admin (prompt UAC) untuk menyamakan batas MyASUS.
/// Tidak menunggu: timer jendela akan menyembunyikan peringatan setelah registry berubah.
unsafe fn sync_myasus(hwnd: HWND) {
    let Ok(exe) = std::env::current_exe() else { return };
    let params = format!("/set-myasus {}", config::load());
    let r = ShellExecuteW(
        hwnd,
        wide("runas").as_ptr(),
        wide(&exe.to_string_lossy()).as_ptr(),
        wide(&params).as_ptr(),
        null(),
        SW_HIDE,
    ) as isize;
    if r <= 32 && r != 5 {
        // 5 = ditolak (mis. prompt UAC dibatalkan): tidak perlu pesan
        let status = GetDlgItem(hwnd, ID_STATUS);
        app(|a| a.status.set(Status::Err));
        set_text(status, &format!("Could not start the MyASUS update (error {r})."));
        InvalidateRect(status, null(), 1);
    }
}

/// Perbarui peringatan MyASUS; susun ulang jendela jika peringatan muncul/hilang.
unsafe fn refresh_myasus(hwnd: HWND) {
    let was = IsWindowVisible(GetDlgItem(hwnd, ID_MYASUS)) != 0;
    if update_myasus(hwnd) != was {
        layout(hwnd);
    }
}

unsafe fn apply_from_settings(hwnd: HWND, v: u32) {
    let status = GetDlgItem(hwnd, ID_STATUS);
    match set_limit(v) {
        Ok(()) => {
            app(|a| a.status.set(Status::Ok));
            set_text(status, &format!("Charge limit set to {v}%."));
        }
        Err(e) => {
            app(|a| a.status.set(Status::Err));
            set_text(status, &format!("Failed: {e}"));
        }
    }
    InvalidateRect(status, null(), 1);
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            create_controls(hwnd);
            return 0;
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as i32;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if id > ID_PRESET && id <= ID_PRESET + 100 {
                apply_from_settings(hwnd, (id - ID_PRESET) as u32);
            } else if id == ID_SYNC && code == BN_CLICKED {
                sync_myasus(hwnd);
            } else if id == IDCANCEL {
                DestroyWindow(hwnd); // Esc
            } else if id == ID_STARTUP && code == BN_CLICKED {
                let checked = SendMessageW(GetDlgItem(hwnd, ID_STARTUP), BM_GETCHECK, 0, 0) == 1;
                startup::set(checked);
            }
            return 0;
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wp as HDC;
            let id = GetDlgCtrlID(lp as HWND);
            let gray = rgb(105, 105, 105);
            let color = match id {
                ID_BATTERY => gray,
                ID_MYASUS => rgb(196, 98, 0), // oranye tua
                ID_STATUS => match app(|a| a.status.get()) {
                    Status::Ok => rgb(46, 139, 87),
                    Status::Err => rgb(178, 34, 34),
                    Status::None => gray,
                },
                _ => GetSysColor(COLOR_WINDOWTEXT),
            };
            SetTextColor(hdc, color);
            SetBkMode(hdc, TRANSPARENT as _);
            return GetSysColorBrush(COLOR_BTNFACE) as LRESULT;
        }
        WM_TIMER => {
            if wp == TIMER_BATTERY {
                update_battery(hwnd);
                refresh_myasus(hwnd); // setelan MyASUS bisa diubah saat jendela terbuka
            }
            return 0;
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout(hwnd);
            return 0;
        }
        // WM_NCDESTROY: dikirim setelah semua kontrol anak hancur, jadi font aman dihapus
        WM_NCDESTROY => {
            KillTimer(hwnd, TIMER_BATTERY);
            app(|a| {
                a.settings.set(null_mut());
                for f in [
                    a.font.replace(null_mut()),
                    a.font_big.replace(null_mut()),
                    a.font_bold.replace(null_mut()),
                ] {
                    if !f.is_null() {
                        DeleteObject(f);
                    }
                }
            });
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
