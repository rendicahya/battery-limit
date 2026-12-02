//! `/install` dan `/uninstall`: salin exe ke %LOCALAPPDATA%\Programs\BatteryLimit
//! dan daftarkan startup, atau hapus semuanya.

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, MessageBoxW, PostMessageW, MB_ICONERROR,
    MB_ICONINFORMATION, MB_OK, WM_CLOSE,
};

use crate::{asus, config, startup, wide, TRAY_CLASS};

const SYNCHRONIZE: u32 = 0x0010_0000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Tutup instance yang sedang berjalan dan tunggu sampai prosesnya selesai.
fn stop_running() {
    unsafe {
        let h = FindWindowW(wide(TRAY_CLASS).as_ptr(), null());
        if h.is_null() {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let process = OpenProcess(SYNCHRONIZE, 0, pid);
        PostMessageW(h, WM_CLOSE, 0, 0);
        if !process.is_null() {
            WaitForSingleObject(process, 5000);
            CloseHandle(process);
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn message(text: &str, error: bool) {
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(null_mut(), wide(text).as_ptr(), wide("Battery Limit").as_ptr(), MB_OK | icon);
    }
}

fn install() -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|e| e.to_string())?;
    let dst = startup::installed_exe();
    stop_running();
    if !same_path(&src, &dst) {
        fs::create_dir_all(startup::install_dir()).map_err(|e| e.to_string())?;
        fs::copy(&src, &dst).map_err(|e| format!("Cannot copy to {}: {e}", dst.display()))?;
    }
    startup::enable_for(&dst);
    Command::new(&dst).arg("/tray").spawn().map_err(|e| e.to_string())?;
    Ok(dst)
}

fn uninstall() {
    stop_running();
    startup::set(false);
    let _ = asus::set_limit(100); // kembalikan ke pengisian penuh
    let _ = fs::remove_dir_all(config::dir());

    let dir = startup::install_dir();
    let running_from_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.canonicalize().ok())
        .zip(dir.canonicalize().ok())
        .is_some_and(|(exe, d)| exe.starts_with(d));
    if running_from_dir {
        // Exe yang sedang jalan tidak bisa menghapus dirinya sendiri: hapus setelah proses ini selesai
        let _ = Command::new("cmd")
            .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & rd /s /q \"{}\"", dir.display()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    } else {
        let _ = fs::remove_dir_all(&dir);
    }
}

/// Jalankan perintah instalasi kalau ada; true jika sudah ditangani.
pub fn handle(mode: &str) -> bool {
    match mode {
        "/install" => {
            match install() {
                Ok(p) => message(
                    &format!(
                        "Installed to:\n{}\n\nBattery Limit is now running in the system tray \
                         and will start automatically when you sign in.",
                        p.display()
                    ),
                    false,
                ),
                Err(e) => message(&format!("Installation failed: {e}"), true),
            }
            true
        }
        "/uninstall" => {
            uninstall();
            message(
                "Battery Limit has been removed.\nThe charge limit has been reset to 100%.",
                false,
            );
            true
        }
        _ => false,
    }
}
