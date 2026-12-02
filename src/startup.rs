//! Jalan saat login lewat HKCU\...\Run (tidak butuh admin), plus lokasi instalasi.

use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

use crate::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "BatteryLimit";

/// %LOCALAPPDATA%\Programs\BatteryLimit
pub fn install_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Programs")
        .join("BatteryLimit")
}

pub fn installed_exe() -> PathBuf {
    install_dir().join("BatteryLimit.exe")
}

/// Isi value Run, mis. `"C:\...\BatteryLimit.exe" /tray`.
fn registered() -> Option<String> {
    unsafe {
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let ok = RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(NAME).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        ) == ERROR_SUCCESS;
        ok.then(|| {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        })
    }
}

/// Path exe yang terdaftar di Run.
fn registered_exe() -> Option<PathBuf> {
    let cmd = registered()?;
    let path = match cmd.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => cmd.split(' ').next()?,
    };
    Some(PathBuf::from(path))
}

pub fn is_enabled() -> bool {
    registered().is_some()
}

/// Aktifkan startup untuk exe tertentu.
pub fn enable_for(exe: &std::path::Path) {
    let data = wide(&format!("\"{}\" /tray", exe.display()));
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(NAME).as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        );
    }
}

/// Aktif: pakai exe hasil instalasi kalau ada, kalau tidak pakai exe yang sedang jalan.
pub fn set(enabled: bool) {
    if enabled {
        let installed = installed_exe();
        let exe = if installed.exists() {
            installed
        } else {
            std::env::current_exe().unwrap_or_default()
        };
        enable_for(&exe);
    } else {
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide(NAME).as_ptr());
        }
    }
}

/// Perbaiki path di registry hanya kalau exe yang terdaftar sudah tidak ada
/// (mis. `cargo clean`, atau folder dipindah).
pub fn migrate() {
    if let Some(exe) = registered_exe() {
        if !exe.exists() {
            set(true);
        }
    }
}
