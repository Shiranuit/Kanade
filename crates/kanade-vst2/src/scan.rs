//! Finds VST2 plugins by reading files. None is loaded.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The names of the function that makes a plugin, newest first.
pub const ENTRIES: [&str; 2] = ["VSTPluginMain", "main"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Works,
    /// For programs of 32 bits.
    Old32,
    /// Another kind of library.
    No,
}

/// Whether a library is a VST2 plugin, from the list of functions it offers.
pub fn look(path: &Path) -> Kind {
    match offered(path) {
        Some((bits64, names)) if names.iter().any(|n| ENTRIES.contains(&n.as_str())) => if bits64 { Kind::Works } else { Kind::Old32 },
        _ => Kind::No,
    }
}

/// Is it for 64 bits, and the functions it offers.
pub fn offered(path: &Path) -> Option<(bool, Vec<String>)> {
    let mut f = File::open(path).ok()?;
    let mut read = |at: u64, n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0; n];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let start = read(0, 64)?;
    if start[..2] != *b"MZ" { return None }
    let pe = u32_at(&start, 60)? as u64;
    let head = read(pe, 24)?;
    if head[..4] != *b"PE\0\0" { return None }
    let (sections, optional) = (u16_at(&head, 6)? as usize, u16_at(&head, 20)? as usize);
    let options = read(pe + 24, optional)?;
    let bits64 = u16_at(&options, 0)? == 0x20b;
    let table = u32_at(&options, if bits64 { 112 } else { 96 })?;
    let list = read(pe + 24 + optional as u64, sections * 40)?;
    // Where a place in memory lies in the file.
    let place = |rva: u32| list.chunks(40).find_map(|s| {
        let (size, at, stored, file) = (u32_at(s, 8)?, u32_at(s, 12)?, u32_at(s, 16)?, u32_at(s, 20)?);
        (rva >= at && rva - at < size.max(stored)).then(|| (rva - at) as u64 + file as u64)
    });
    if table == 0 { return Some((bits64, vec![])) }
    let exports = read(place(table)?, 40)?;
    let count = u32_at(&exports, 24)?.min(20_000) as usize;
    let names = read(place(u32_at(&exports, 32)?)?, count * 4)?;
    let mut out = vec![];
    for i in 0..count {
        let at = place(u32_at(&names, i * 4)?)?;
        // Longer names are of no interest, and the last one may lie at the end of the file.
        let text = (0..6).rev().find_map(|k| read(at, 2usize << k)).unwrap_or_default();
        out.push(String::from_utf8_lossy(text.split(|b| *b == 0).next().unwrap_or_default()).into_owned());
    }
    Some((bits64, out))
}

/// Where VST2 plugins usually are, and where the user's programs were told to look for them.
pub fn standard_folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    #[cfg(windows)]
    {
        if let Some(p) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            out.extend(["VstPlugins", "VSTPlugins", "Steinberg/VstPlugins", "Common Files/VST2", "Common Files/Steinberg/VST2", "Native Instruments/VSTPlugins 64 bit"].map(|f| p.join(f)));
        }
        out.extend([("SOFTWARE\\VST", "VSTPluginsPath"), ("SOFTWARE\\Image-Line\\Shared\\Paths", "VST plugins")].iter().filter_map(|(k, v)| registry(Hive::Machine, k, v)));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| p.is_dir() && seen.insert(p.to_string_lossy().to_lowercase().replace('/', "\\").trim_end_matches('\\').to_owned()));
    out
}

/// Which part of the registry: for everyone, or for this user.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hive {
    Machine,
    User,
}

/// A whole number that a program wrote into the registry.
#[cfg(windows)]
pub fn registry_number(hive: Hive, key: &str, value: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    let hive = if hive == Hive::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (mut n, mut size) = (0u32, 4u32);
    (unsafe { RegGetValueW(hive, wide(key).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut n).cast(), &mut size) } == 0).then_some(n)
}

/// A path that a program wrote into the registry.
#[cfg(windows)]
pub fn registry(hive: Hive, key: &str, value: &str) -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let hive = if hive == Hive::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let ok = unsafe { RegGetValueW(hive, wide(key).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut size) } == 0;
    let text = String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(0)]);
    (ok && !text.trim().is_empty()).then(|| PathBuf::from(text.trim()))
}

/// Every VST2 plugin below `folder` that can run here.
pub fn find(folder: &Path) -> Vec<PathBuf> {
    fn walk(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() {
                // A VST3 plugin may be a folder with libraries of its own.
                if depth < 6 && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3")) { walk(&path, depth + 1, out) }
            } else if is_file(&path) && look(&path) == Kind::Works {
                out.push(path);
            }
        }
    }
    let mut out = vec![];
    walk(folder, 0, &mut out);
    out.sort();
    out
}

/// Whether the name is one a VST2 plugin could have.
pub fn is_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))
}
