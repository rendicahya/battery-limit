//! Akses langsung ke driver ASUS (\\.\ATKACPI) — tidak butuh hak admin.

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::wide;

const BATTERY_CHARGE_LIMIT: u32 = 0x0012_0057;
const METHOD_DEVS: u32 = 0x5356_4544; // "DEVS"
const IOCTL_ATK: u32 = 0x0022_240C;

pub fn set_limit(percent: u32) -> Result<(), String> {
    unsafe {
        let h = CreateFileW(
            wide(r"\\.\ATKACPI").as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(format!("Cannot open the ATKACPI driver (error {})", GetLastError()));
        }

        let mut input = [0u8; 16];
        input[0..4].copy_from_slice(&METHOD_DEVS.to_le_bytes());
        input[4..8].copy_from_slice(&8u32.to_le_bytes()); // panjang argumen
        input[8..12].copy_from_slice(&BATTERY_CHARGE_LIMIT.to_le_bytes());
        input[12..16].copy_from_slice(&percent.to_le_bytes());
        let mut output = [0u8; 16];
        let mut returned = 0u32;

        let ok = DeviceIoControl(
            h,
            IOCTL_ATK,
            input.as_ptr().cast(),
            input.len() as u32,
            output.as_mut_ptr().cast(),
            output.len() as u32,
            &mut returned,
            null_mut(),
        );
        let err = GetLastError();
        CloseHandle(h);

        if ok == 0 {
            return Err(format!("Driver call failed (error {err})"));
        }
        let code = u32::from_le_bytes([output[0], output[1], output[2], output[3]]);
        if code != 1 {
            return Err(format!("Firmware rejected the command (code 0x{code:X})"));
        }
        Ok(())
    }
}

const MYASUS_KEY: &str =
    r"SOFTWARE\ASUS\ASUS System Control Interface\AsusOptimization\ASUS Keyboard Hotkeys";
const MYASUS_VALUE: &str = "ChargingRate";
const MYASUS_SERVICE: &str = "ASUSOptimization";

/// Batas pengisian yang disetel di MyASUS (dibaca dari registry layanan AsusOptimization),
/// atau None jika MyASUS tidak terpasang / nilainya tidak ada. Hanya membaca, tanpa hak admin.
pub fn myasus_limit() -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

    let mut v: u32 = 0;
    let mut size = 4u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(MYASUS_KEY).as_ptr(),
            wide(MYASUS_VALUE).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        ) == ERROR_SUCCESS
    };
    (ok && (20..=100).contains(&v)).then_some(v)
}

/// Samakan batas MyASUS (butuh hak admin): hentikan layanan AsusOptimization supaya tidak
/// menimpa nilai saat berhenti, tulis ChargingRate, lalu jalankan lagi layanannya.
/// Terakhir terapkan batas ke firmware, kalau-kalau layanan menerapkan nilai lain saat mulai.
pub fn set_myasus_limit(percent: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_DWORD};

    let mut problems = Vec::new();
    if let Err(e) = service("Stop-Service", "-Force") {
        problems.push(format!("Could not stop the {MYASUS_SERVICE} service: {e}"));
    }

    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            wide(MYASUS_KEY).as_ptr(),
            wide(MYASUS_VALUE).as_ptr(),
            REG_DWORD,
            (&percent as *const u32).cast(),
            4,
        )
    };
    let written = rc == ERROR_SUCCESS;
    if !written {
        problems.push(format!("Could not write the MyASUS setting (error {rc})"));
    }

    if let Err(e) = service("Start-Service", "") {
        problems.push(format!("Could not start the {MYASUS_SERVICE} service: {e}"));
    }
    std::thread::sleep(std::time::Duration::from_secs(3));
    let _ = set_limit(percent);

    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Jalankan cmdlet layanan PowerShell (menunggu sampai selesai) untuk layanan MyASUS.
fn service(cmdlet: &str, extra: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("{cmdlet} -Name {MYASUS_SERVICE} {extra} -ErrorAction Stop"))
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr);
        Err(msg.lines().next().unwrap_or("unknown error").trim().to_string())
    }
}

/// Terapkan dan simpan sekaligus.
pub fn apply(percent: u32) -> Result<(), String> {
    set_limit(percent)?;
    crate::config::save(percent);
    Ok(())
}
