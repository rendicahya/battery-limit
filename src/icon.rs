//! Membuat HICON baterai yang terisi sesuai batas pengisian.

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, DeleteDC,
    DeleteObject, GdiFlush, GetTextMetricsW, SelectObject, SetBkMode, SetTextColor, TextOutW,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, FW_NORMAL, LOGFONTW,
    TEXTMETRICW, TRANSPARENT,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use crate::draw::{self, Style, GREEN};
use crate::wide;

/// Warna ikon tray: (petir, angka). Angka putih (gelap di taskbar terang agar terlihat);
/// petir hijau saat dibatasi, sewarna angka saat 100%.
fn tray_colors(limit: u32, light_taskbar: bool) -> (u32, u32) {
    let fg = if light_taskbar { 0xFF1E_1E1E } else { 0xFFFF_FFFF };
    let green = if light_taskbar { 0xFF1A_8A4A } else { GREEN };
    (if limit >= 100 { fg } else { green }, fg)
}

/// Ikon tray: petir + angka batas. Pemanggil wajib DestroyIcon.
pub fn draw_tray(limit: u32, s: i32, light_taskbar: bool) -> HICON {
    from_pixels(&tray_pixels(limit, s, light_taskbar), s)
}

/// Piksel ikon tray (ARGB, `s`×`s`): petir di kiri, angka Segoe UI (regular) di kanan,
/// keduanya dihaluskan dan diletakkan di tengah sebagai satu kelompok.
pub fn tray_pixels(limit: u32, s: i32, light_taskbar: bool) -> Vec<u32> {
    let (bolt_color, text_color) = tray_colors(limit, light_taskbar);
    let mut px = vec![0u32; (s * s) as usize];

    // Angka 3 digit (100) butuh ruang lebih: petirnya diperkecil
    let text = limit.to_string();
    let bolt_scale = if text.len() >= 3 { 0.56 } else { 0.72 };
    let bolt_h = (s as f32 * bolt_scale).round() as i32;
    let bolt_w = (bolt_h as f32 * 0.46).round() as i32;
    let gap = (s / 16).max(1);
    let avail = s - bolt_w - gap;

    // Angka sebesar mungkin di sisa lebar (dipadatkan kalau perlu)
    let max_h = (s as f32 * 0.78).round() as i32;
    let digits = fit_text(&text, avail, max_h);

    let group_w = bolt_w + digits.as_ref().map_or(0, |d| gap + d.w);
    let x0 = (s - group_w) / 2;
    bolt(&mut px, s, x0, (s - bolt_h) / 2, bolt_w, bolt_h, bolt_color);

    if let Some(d) = digits {
        stamp(&mut px, s, &d, x0 + bolt_w + gap, (s - d.h) / 2, text_color);
    }
    px
}

/// Tempelkan tinta teks di (dx, dy) dengan warna `color`.
fn stamp(px: &mut [u32], s: i32, ink: &Ink, dx: i32, dy: i32, color: u32) {
    for y in 0..ink.h {
        for x in 0..ink.w {
            let a = ink.cov[(y * ink.w + x) as usize];
            let (px_x, px_y) = (dx + x, dy + y);
            if a > 0 && (0..s).contains(&px_x) && (0..s).contains(&px_y) {
                let i = (px_y * s + px_x) as usize;
                px[i] = blend(px[i], color, a);
            }
        }
    }
}

/// Gambar petir di kotak (x, y, w, h) dengan antialiasing (4×4 sampel per piksel).
fn bolt(px: &mut [u32], s: i32, x: i32, y: i32, w: i32, h: i32, color: u32) {
    // Titik-titik petir dalam koordinat 0..1 relatif terhadap kotak
    const P: [(f32, f32); 6] =
        [(0.70, 0.00), (0.05, 0.56), (0.45, 0.56), (0.30, 1.00), (0.95, 0.42), (0.55, 0.42)];
    let pts: Vec<(f32, f32)> =
        P.iter().map(|&(u, v)| (x as f32 + u * w as f32, y as f32 + v * h as f32)).collect();
    let inside = |qx: f32, qy: f32| {
        let mut c = false;
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let ((xi, yi), (xj, yj)) = (pts[i], pts[j]);
            if (yi > qy) != (yj > qy) && qx < (xj - xi) * (qy - yi) / (yj - yi) + xi {
                c = !c;
            }
            j = i;
        }
        c
    };
    for py in y.max(0)..(y + h).min(s) {
        for pxx in x.max(0)..(x + w).min(s) {
            let mut n = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let qx = pxx as f32 + (sx as f32 + 0.5) / 4.0;
                    let qy = py as f32 + (sy as f32 + 0.5) / 4.0;
                    n += inside(qx, qy) as u32;
                }
            }
            if n > 0 {
                let i = (py * s + pxx) as usize;
                px[i] = blend(px[i], color, (n * 255 / 16) as u8);
            }
        }
    }
}

/// Tinta teks yang sudah dipotong ke batas pikselnya: tutupan 0–255 per piksel.
struct Ink {
    w: i32,
    h: i32,
    cov: Vec<u8>,
}

/// Cari ukuran font terbesar yang tintanya muat di `bw`×`bh`. Kalau hanya lebarnya yang
/// tidak muat (mis. "100" di ikon 16 px), huruf dipadatkan sampai 70% lebar normal.
fn fit_text(text: &str, bw: i32, bh: i32) -> Option<Ink> {
    if bw <= 0 || bh <= 0 {
        return None;
    }
    for em in (4..=bh * 2).rev() {
        let (ink, avg) = render_text(text, em, 0)?;
        if ink.h > bh {
            continue;
        }
        if ink.w <= bw {
            return Some(ink);
        }
        // Coba padatkan: lebar rata-rata karakter diperkecil sedikit demi sedikit
        let mut width = avg * bw / ink.w;
        while width * 10 >= avg * 7 && width > 0 {
            let (c, _) = render_text(text, em, width)?;
            if c.w <= bw && c.h <= bh {
                return Some(c);
            }
            width -= 1;
        }
    }
    None
}

/// Render `text` dengan GDI (putih di atas hitam, antialiasing grayscale), lalu potong
/// ke batas tintanya. `width` = lebar rata-rata karakter (0 = normal).
/// Mengembalikan tinta dan lebar rata-rata karakter normal font tersebut.
fn render_text(text: &str, em: i32, width: i32) -> Option<(Ink, i32)> {
    let c = em * 4; // kanvas cukup lebar untuk "100"
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: c,
            biHeight: -c,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dc.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            DeleteDC(dc);
            return None;
        }
        let old_bmp = SelectObject(dc, bmp);

        let mut lf: LOGFONTW = std::mem::zeroed();
        lf.lfHeight = -em;
        lf.lfWidth = width;
        lf.lfWeight = FW_NORMAL as i32;
        lf.lfQuality = ANTIALIASED_QUALITY as u8;
        crate::copy_wstr(&mut lf.lfFaceName, "Segoe UI");
        let font = CreateFontIndirectW(&lf);
        let old_font = SelectObject(dc, font);
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut tm);

        SetTextColor(dc, 0x00FF_FFFF);
        SetBkMode(dc, TRANSPARENT as _);
        let w: Vec<u16> = text.encode_utf16().collect();
        TextOutW(dc, em / 2, em / 2, w.as_ptr(), w.len() as i32);
        GdiFlush();

        // Tutupan = kanal hijau (teks abu-abu, jadi semua kanal sama)
        let px = std::slice::from_raw_parts(bits.cast::<u32>(), (c * c) as usize);
        let cov = |x: i32, y: i32| ((px[(y * c + x) as usize] >> 8) & 0xFF) as u8;
        let (mut minx, mut miny, mut maxx, mut maxy) = (c, c, -1, -1);
        for y in 0..c {
            for x in 0..c {
                if cov(x, y) > 0 {
                    minx = minx.min(x);
                    maxx = maxx.max(x);
                    miny = miny.min(y);
                    maxy = maxy.max(y);
                }
            }
        }
        let ink = if maxx >= 0 {
            let (w, h) = (maxx - minx + 1, maxy - miny + 1);
            let mut v = Vec::with_capacity((w * h) as usize);
            for y in miny..=maxy {
                for x in minx..=maxx {
                    v.push(cov(x, y));
                }
            }
            Some(Ink { w, h, cov: v })
        } else {
            None
        };

        SelectObject(dc, old_font);
        DeleteObject(font);
        SelectObject(dc, old_bmp);
        DeleteObject(bmp);
        DeleteDC(dc);
        ink.map(|i| (i, tm.tmAveCharWidth))
    }
}

/// Tumpuk warna `src` (ARGB) dengan tutupan `a` di atas `dst` (alpha lurus, bukan premultiplied).
fn blend(dst: u32, src: u32, a: u8) -> u32 {
    let sa = (src >> 24) * a as u32 / 255;
    let da = dst >> 24;
    let oa = sa + da * (255 - sa) / 255;
    if oa == 0 {
        return 0;
    }
    let ch = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        (s * sa + d * da * (255 - sa) / 255) / oa
    };
    oa << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// Gaya ikon jendela/exe: garis gelap dengan bagian dalam putih (terlihat di latar terang & gelap).
pub fn solid_style() -> Style {
    Style { outline: 0xFF33_3333, inside: 0xFFFF_FFFF, fill: GREEN }
}

/// Membuat HICON berukuran `s`×`s` piksel. Pemanggil wajib DestroyIcon.
pub fn draw(limit: u32, s: i32, style: &Style) -> HICON {
    from_pixels(&draw::battery(limit, s, style), s)
}

/// HICON dari piksel ARGB `s`×`s` (baris dari atas ke bawah).
fn from_pixels(px: &[u32], s: i32) -> HICON {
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
