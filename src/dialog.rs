//! The system's file dialogs: `rfd`'s, and on Android, which it doesn't
//! know, `OakActivity`'s own (`FileDialog.java`) behind the same calls.
//! Each waits for the user's answer.

#[cfg(not(target_os = "android"))]
pub(crate) use rfd::FileDialog;

#[cfg(target_os = "android")]
#[derive(Default)]
pub(crate) struct FileDialog {
    name: String,
    dir: String,
    /// The endings offered; none: every file.
    only: Vec<String>,
}

#[cfg(target_os = "android")]
impl FileDialog {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// (The dialog says what it is for by its buttons.)
    pub(crate) fn set_title(self, _: impl Into<String>) -> Self {
        self
    }

    pub(crate) fn set_file_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub(crate) fn set_directory(mut self, dir: impl AsRef<std::path::Path>) -> Self {
        self.dir = dir.as_ref().display().to_string();
        self
    }

    pub(crate) fn add_filter(mut self, _: impl Into<String>, endings: &[impl ToString]) -> Self {
        self.only.extend(endings.iter().map(|e| e.to_string()));
        self
    }

    fn ask(self, mode: &str) -> Option<Vec<std::path::PathBuf>> {
        let ask = serde_json::json!({"mode": mode, "name": self.name, "dir": self.dir, "only": self.only});
        serde_json::from_str(&oak_sys::android::call("pick", &ask.to_string())?).ok()
    }

    pub(crate) fn pick_file(self) -> Option<std::path::PathBuf> {
        self.ask("file")?.pop()
    }

    pub(crate) fn pick_files(self) -> Option<Vec<std::path::PathBuf>> {
        self.ask("files")
    }

    pub(crate) fn pick_folder(self) -> Option<std::path::PathBuf> {
        self.ask("folder")?.pop()
    }

    pub(crate) fn save_file(self) -> Option<std::path::PathBuf> {
        self.ask("save")?.pop()
    }
}
