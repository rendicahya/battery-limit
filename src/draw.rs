//! Menggambar piksel ikon baterai (tanpa API Windows), dipakai oleh aplikasi
//! dan build.rs (untuk ikon file exe).

/// Warna ARGB.
pub struct Style {
    pub outline: u32,
    /// Warna bagian dalam badan baterai (0 = transparan).
    pub inside: u32,
    pub fill: u32,
}

pub const GREEN: u32 = 0xFF3C_C86E;

/// Gambar ikon `s`×`s` piksel, baris dari atas ke bawah, format ARGB.
pub fn battery(limit: u32, s: i32, st: &Style) -> Vec<u32> {
    let mut px = vec![0u32; (s * s) as usize];
    let mut rect = |x0: i32, y0: i32, x1: i32, y1: i32, c: u32| {
        for y in y0.max(0)..y1.min(s) {
            for x in x0.max(0)..x1.min(s) {
                px[(y * s + x) as usize] = c;
            }
        }
    };

    let sf = s as f32;
    let t = (s / 16).max(1); // tebal garis

    // Badan baterai (vertikal)
    let bw = (sf * 0.5).round() as i32;
    let bx0 = (s - bw) / 2;
    let bx1 = bx0 + bw;
    let by0 = (sf * 0.16).round() as i32;
    let by1 = s - (s / 16).max(1);
    rect(bx0, by0, bx1, by1, st.outline);
    rect(bx0 + t, by0 + t, bx1 - t, by1 - t, st.inside);

    // Kutub positif
    let cw = (bw as f32 * 0.44).round() as i32;
    let ch = (sf * 0.1).round().max(1.0) as i32;
    let cx0 = (s - cw) / 2;
    rect(cx0, by0 - ch, cx0 + cw, by0, st.outline);

    // Isi sesuai batas
    let (ix0, ix1, iy0, iy1) = (bx0 + 2 * t, bx1 - 2 * t, by0 + 2 * t, by1 - 2 * t);
    let fh = ((iy1 - iy0) * limit.min(100) as i32 + 50) / 100;
    rect(ix0, iy1 - fh, ix1, iy1, st.fill);

    px
}

