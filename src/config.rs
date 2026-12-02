//! Nilai batas disimpan di %APPDATA%\BatteryLimit\limit.txt
//! (format sama dengan versi C#, jadi pengaturan lama tetap terbaca).

use std::fs;
use std::path::PathBuf;

const DEFAULT: u32 = 80;

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("BatteryLimit")
}

pub fn load() -> u32 {
    fs::read_to_string(dir().join("limit.txt"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| (20..=100).contains(v))
        .unwrap_or(DEFAULT)
}

pub fn save(v: u32) {
    let d = dir();
    let _ = fs::create_dir_all(&d);
    let _ = fs::write(d.join("limit.txt"), v.to_string());
}
