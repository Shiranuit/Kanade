//! The system's file dialogs. Tests answer them by themselves.

#[cfg(not(test))]
pub use rfd::FileDialog;

#[cfg(test)]
pub use trial::FileDialog;

#[cfg(test)]
mod trial {
    use std::path::PathBuf;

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
