//! Finds installed VST3 plugins without loading them.

use std::path::{Path, PathBuf};

pub fn standard_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(p) = std::env::var_os("CommonProgramFiles") {
            out.push(PathBuf::from(p).join("VST3"));
        }
        if let Some(p) = std::env::var_os("LOCALAPPDATA") {
            out.push(PathBuf::from(p).join("Programs/Common/VST3"));
        }
    }
    #[cfg(target_os = "macos")]
    out.push("/Library/Audio/Plug-Ins/VST3".into());
    #[cfg(target_os = "linux")]
    out.extend(["/usr/lib/vst3".into(), "/usr/local/lib/vst3".into()]);
    out
}

/// Every `.vst3` file or bundle below `folder`.
pub fn find(folder: &Path) -> Vec<PathBuf> {
    fn walk(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else { return };
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3")) {
                out.push(path);
            } else if path.is_dir() && depth < 6 {
                walk(&path, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(folder, 0, &mut out);
    out.sort();
    out
}

/// The library file inside a bundle, or the file itself.
pub fn binary(path: &Path) -> PathBuf {
    if path.is_dir() {
        let name = path.file_name().unwrap_or_default();
        let inner = path.join("Contents/x86_64-win").join(name);
        if inner.exists() {
            return inner;
        }
    }
    path.to_owned()
}
