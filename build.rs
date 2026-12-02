//! Menyematkan resource Windows ke exe tanpa windres/rc.exe:
//! - manifest: Common Controls v6 (tampilan modern), DPI per-monitor v2, asInvoker (tanpa admin)
//! - ikon file exe (digambar dengan kode yang sama dengan ikon aplikasi)
//!
//! Di target GNU, resource ditulis langsung sebagai objek COFF berisi section .rsrc
//! lalu ikut di-link ke exe.

#[path = "src/draw.rs"]
mod draw;

use std::env;
use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_MANIFEST: u32 = 24;
const ICON_SIZES: [i32; 8] = [16, 20, 24, 32, 40, 48, 64, 128];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/draw.rs");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let manifest = embed_manifest::new_manifest("BatteryLimit");
    let target = env::var("TARGET").unwrap_or_default();
    if target.ends_with("-msvc") {
        // MSVC: cukup manifest lewat linker (proyek ini memakai toolchain GNU)
        embed_manifest::embed_manifest(manifest).expect("unable to embed manifest");
        return;
    }

    let (machine, reloc_type) = match target.split('-').next() {
        Some("i686") => (0x014c_u16, 7_u16),
        Some("aarch64") => (0xaa64, 2),
        _ => (0x8664, 3), // x86_64: IMAGE_REL_AMD64_ADDR32NB
    };

    let mut res = Vec::new();
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes()); // reserved
    group.extend(1u16.to_le_bytes()); // type: icon
    group.extend((ICON_SIZES.len() as u16).to_le_bytes());
    for (i, &s) in ICON_SIZES.iter().enumerate() {
        let id = i as u32 + 1;
        let img = icon_image(s);
        group.push(if s >= 256 { 0 } else { s as u8 });
        group.push(if s >= 256 { 0 } else { s as u8 });
        group.extend([0u8, 0]); // jumlah warna, reserved
        group.extend(1u16.to_le_bytes()); // planes
        group.extend(32u16.to_le_bytes()); // bit per piksel
        group.extend((img.len() as u32).to_le_bytes());
        group.extend((id as u16).to_le_bytes());
        res.push(Res { ty: RT_ICON, name: id, data: img });
    }
    res.push(Res { ty: RT_GROUP_ICON, name: 1, data: group });
    res.push(Res { ty: RT_MANIFEST, name: 1, data: manifest.to_string().into_bytes() });

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("resources.o");
    std::fs::write(&out, coff_object(res, machine, reloc_type)).expect("write resources.o");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// Gambar ikon dalam format resource RT_ICON: BITMAPINFOHEADER + piksel BGRA (bawah ke atas) + mask AND.
fn icon_image(s: i32) -> Vec<u8> {
    let style = draw::Style { outline: 0xFF33_3333, inside: 0xFFFF_FFFF, fill: draw::GREEN };
    let px = draw::battery(80, s, &style);
    let mask_row = (((s + 31) / 32) * 4) as usize;

    let mut v = Vec::new();
    v.extend(40u32.to_le_bytes()); // biSize
    v.extend(s.to_le_bytes()); // biWidth
    v.extend((s * 2).to_le_bytes()); // biHeight (warna + mask)
    v.extend(1u16.to_le_bytes()); // biPlanes
    v.extend(32u16.to_le_bytes()); // biBitCount
    v.extend([0u8; 24]); // kompresi, ukuran, resolusi, palet
    for y in (0..s).rev() {
        for x in 0..s {
            v.extend(px[(y * s + x) as usize].to_le_bytes());
        }
    }
    v.extend(vec![0u8; mask_row * s as usize]);
    v
}

struct Res {
    ty: u32,
    name: u32,
    data: Vec<u8>,
}

fn dir_table(sec: &mut Vec<u8>, count: usize) {
    sec.extend([0u8; 12]); // characteristics, timestamp, versi
    sec.extend(0u16.to_le_bytes()); // entri bernama
    sec.extend((count as u16).to_le_bytes()); // entri ID
}

fn dir_entry(sec: &mut Vec<u8>, id: u32, offset: u32, subdir: bool) {
    sec.extend(id.to_le_bytes());
    sec.extend((offset | if subdir { 0x8000_0000 } else { 0 }).to_le_bytes());
}

/// Objek COFF dengan satu section .rsrc berisi pohon resource
/// (tipe → nama → bahasa → data). Alamat data direlokasi oleh linker.
fn coff_object(mut res: Vec<Res>, machine: u16, reloc_type: u16) -> Vec<u8> {
    res.sort_by_key(|r| (r.ty, r.name));
    let mut types: Vec<u32> = res.iter().map(|r| r.ty).collect();
    types.dedup();
    let n = res.len() as u32;
    let rr = &res;
    let of_type = |t: u32| (0..rr.len()).filter(move |&i| rr[i].ty == t);

    // Hitung posisi setiap bagian
    let mut off = 16 + 8 * types.len() as u32;
    let mut type_off = Vec::new();
    for &t in &types {
        type_off.push(off);
        off += 16 + 8 * of_type(t).count() as u32;
    }
    let lang_start = off;
    let entry_start = lang_start + 24 * n;
    off = entry_start + 16 * n;
    let mut data_off = Vec::new();
    for r in &res {
        off = (off + 7) & !7;
        data_off.push(off);
        off += r.data.len() as u32;
    }
    let total = (off + 7) & !7;

    // Section .rsrc
    let mut sec = Vec::with_capacity(total as usize);
    dir_table(&mut sec, types.len());
    for (i, &t) in types.iter().enumerate() {
        dir_entry(&mut sec, t, type_off[i], true);
    }
    for &t in &types {
        dir_table(&mut sec, of_type(t).count());
        for i in of_type(t) {
            dir_entry(&mut sec, res[i].name, lang_start + 24 * i as u32, true);
        }
    }
    for i in 0..n {
        dir_table(&mut sec, 1);
        dir_entry(&mut sec, 1033, entry_start + 16 * i, false);
    }
    let mut relocs = Vec::new();
    for (i, r) in res.iter().enumerate() {
        relocs.push(sec.len() as u32);
        sec.extend(data_off[i].to_le_bytes()); // RVA (direlokasi)
        sec.extend((r.data.len() as u32).to_le_bytes());
        sec.extend([0u8; 8]); // codepage, reserved
    }
    for (i, r) in res.iter().enumerate() {
        sec.resize(data_off[i] as usize, 0);
        sec.extend(&r.data);
    }
    sec.resize(total as usize, 0);

    // File COFF: header (20) + header section (40) + data + relokasi + tabel simbol
    let reloc_ptr = 60 + total;
    let symtab_ptr = reloc_ptr + 10 * relocs.len() as u32;
    let mut o = Vec::new();
    o.extend(machine.to_le_bytes());
    o.extend(1u16.to_le_bytes()); // jumlah section
    o.extend(0u32.to_le_bytes()); // timestamp
    o.extend(symtab_ptr.to_le_bytes());
    o.extend(2u32.to_le_bytes()); // jumlah simbol (termasuk aux)
    o.extend([0u8; 4]); // optional header, characteristics

    o.extend(b".rsrc\0\0\0");
    o.extend([0u8; 8]); // virtual size, virtual address
    o.extend(total.to_le_bytes());
    o.extend(60u32.to_le_bytes()); // pointer ke data
    o.extend(reloc_ptr.to_le_bytes());
    o.extend(0u32.to_le_bytes()); // pointer ke line number
    o.extend((relocs.len() as u16).to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.extend(0xC030_0040u32.to_le_bytes()); // initialized data, align 4, read, write

    o.extend(&sec);
    for r in &relocs {
        o.extend(r.to_le_bytes());
        o.extend(0u32.to_le_bytes()); // simbol #0 (.rsrc)
        o.extend(reloc_type.to_le_bytes());
    }

    // Simbol section .rsrc + aux
    o.extend(b".rsrc\0\0\0");
    o.extend(0u32.to_le_bytes()); // value
    o.extend(1u16.to_le_bytes()); // section 1
    o.extend([0u8, 0, 3, 1]); // type, class static, 1 aux
    o.extend(total.to_le_bytes());
    o.extend((relocs.len() as u16).to_le_bytes());
    o.extend([0u8; 12]);
    o.extend(4u32.to_le_bytes()); // tabel string kosong
    o
}
