//! The system's file dialogs. Tests answer them by themselves.

#[cfg(not(test))]
pub use rfd::FileDialog;

#[cfg(test)]
pub use trial::{FileDialog, launch, reveal};
#[cfg(not(test))]
pub use real::{launch, reveal};

#[cfg(not(test))]
mod real {
    use std::path::Path;

    /// Starts a program as if it was double-clicked, so that Windows looks at it first and asks for rights if it needs them.
    pub fn launch(f: &Path) -> kanade_core::Result<()> {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            let file: Vec<u16> = f.as_os_str().encode_wide().chain([0]).collect();
            let folder: Vec<u16> = f.parent().unwrap_or(f).as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: both texts end in 0 and live until the end of the call.
            let r = unsafe { ShellExecuteW(std::ptr::null_mut(), windows_sys::w!("open"), file.as_ptr(), std::ptr::null(), folder.as_ptr(), 1) };
            if r as usize <= 32 { return kanade_core::fail(format!("Windows did not start it: {}", std::io::Error::last_os_error())) }
            Ok(())
        }
        #[cfg(not(windows))]
        kanade_core::fail(format!("Start it yourself: {}", f.display()))
    }
    /// Shows a file in its folder.
    pub fn reveal(f: &Path) {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", f.display())).spawn();
        }
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg("-R").arg(f).spawn();
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(f.parent().unwrap_or(f)).spawn();
    }
}

#[cfg(test)]
mod trial {
    use std::path::PathBuf;

    /// Tests start nothing.
    pub fn launch(_: &std::path::Path) -> kanade_core::Result<()> {
        Ok(())
    }
    pub fn reveal(_: &std::path::Path) {}

    pub struct FileDialog(String);

    impl FileDialog {
        pub fn new() -> Self {
            Self(String::new())
        }
        pub fn add_filter(self, _: &str, _: &[&str]) -> Self {
            self
        }
        pub fn set_file_name(self, name: String) -> Self {
            Self(name)
        }
        pub fn save_file(self) -> Option<PathBuf> {
            Some(kanade_studio::home().join(self.0))
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            None
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            None
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            None
        }
    }
}
