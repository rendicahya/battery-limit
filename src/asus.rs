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

/// Terapkan dan simpan sekaligus.
pub fn apply(percent: u32) -> Result<(), String> {
    set_limit(percent)?;
    crate::config::save(percent);
    Ok(())
}
