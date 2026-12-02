//! Membuat HICON baterai yang terisi sesuai batas pengisian.

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use crate::draw::{self, Style, GREEN};
use crate::wide;

/// Gaya ikon tray: garis mengikuti tema taskbar, bagian dalam transparan.
pub fn tray_style(limit: u32, light_taskbar: bool) -> Style {
    let fg = if light_taskbar { 0xFF1E_1E1E } else { 0xFFFF_FFFF };
    Style { outline: fg, inside: 0, fill: if limit >= 100 { fg } else { GREEN } }
}

/// Gaya ikon jendela/exe: garis gelap dengan bagian dalam putih (terlihat di latar terang & gelap).
pub fn solid_style() -> Style {
    Style { outline: 0xFF33_3333, inside: 0xFFFF_FFFF, fill: GREEN }
}

/// Membuat HICON berukuran `s`×`s` piksel. Pemanggil wajib DestroyIcon.
pub fn draw(limit: u32, s: i32, style: &Style) -> HICON {
    let px = draw::battery(limit, s, style);
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: s,
            biHeight: -s, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let color = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !color.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u32>(), px.len());
        }

        // Mask monokrom kosong: transparansi diambil dari kanal alpha
        let row = (((s + 15) / 16) * 2) as usize;
        let zeros = vec![0u8; row * s as usize];
        let mask = CreateBitmap(s, s, 1, 1, zeros.as_ptr().cast());

        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

/// true jika taskbar memakai tema terang.
pub fn taskbar_is_light() -> bool {
    let mut v: u32 = 0;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        ) == ERROR_SUCCESS
            && v == 1
    }
}
