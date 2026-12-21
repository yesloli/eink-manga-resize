//! Native file dialogs behind an injectable interface (node 29).
//!
//! The real `mrz-gui` binary uses [`SystemDialogs`] (native Win32 dialogs via
//! `rfd`); headless tests inject [`FakeDialogs`] so no dialog ever appears.
//! Both methods take the configured `last_dir` as the starting directory.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Abstract native file dialogs used by the GUI.
pub trait FileDialogs: Send + Sync {
    /// Pick one or more supported book files. Returns an empty vec on cancel.
    fn pick_files(&self, start_dir: &str) -> Vec<PathBuf>;
    /// Pick a folder. Returns `None` on cancel.
    fn pick_folder(&self, start_dir: &str) -> Option<PathBuf>;
    /// Pick one screenshot image for novel calibration (node 31).
    fn pick_image(&self, start_dir: &str) -> Option<PathBuf>;
    /// Pick a save path with a default file name / EPUB filter (node 31).
    fn save_file(&self, start_dir: &str, default_name: &str) -> Option<PathBuf>;
    /// Pick an executable (ffmpeg / Calibre path override, node 33).
    fn pick_executable(&self, start_dir: &str, title: &str) -> Option<PathBuf>;
}

/// Real OS dialogs (Windows common dialogs through `rfd`). Blocking: called
/// from the click handler on the UI thread, exactly like Studio's file dialogs.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDialogs;

impl SystemDialogs {
    fn dir(start_dir: &str) -> Option<PathBuf> {
        let s = start_dir.trim();
        if !s.is_empty() && std::path::Path::new(s).is_dir() {
            Some(PathBuf::from(s))
        } else {
            None
        }
    }
}

fn book_filter() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .add_filter(
            "支持的电子书 (*.epub;*.mobi;*.azw3;*.azw;*.prc;*.zip;*.cbz;*.pdf)",
            &["epub", "mobi", "azw3", "azw", "prc", "zip", "cbz", "pdf"],
        )
        .add_filter("EPUB (*.epub)", &["epub"])
        .add_filter("Kindle (*.mobi;*.azw3;*.azw)", &["mobi", "azw3", "azw"])
        .add_filter("压缩包 (*.zip;*.cbz)", &["zip", "cbz"])
        .add_filter("PDF (*.pdf)", &["pdf"])
        .add_filter("全部文件 (*.*)", &["*"])
}

impl FileDialogs for SystemDialogs {
    fn pick_files(&self, start_dir: &str) -> Vec<PathBuf> {
        let mut dialog = book_filter();
        if let Some(dir) = Self::dir(start_dir) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_files().unwrap_or_default()
    }

    fn pick_folder(&self, start_dir: &str) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = Self::dir(start_dir) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_folder()
    }

    fn pick_image(&self, start_dir: &str) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .add_filter(
                "图片 (*.png;*.jpg;*.jpeg;*.bmp)",
                &["png", "jpg", "jpeg", "bmp"],
            )
            .add_filter("全部文件 (*.*)", &["*"]);
        if let Some(dir) = Self::dir(start_dir) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_file()
    }

    fn save_file(&self, start_dir: &str, default_name: &str) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("EPUB 电子书 (*.epub)", &["epub"]);
        if let Some(dir) = Self::dir(start_dir) {
            dialog = dialog.set_directory(dir);
        }
        dialog.save_file()
    }

    fn pick_executable(&self, start_dir: &str, title: &str) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter("可执行文件 (*.exe)", &["exe"])
            .add_filter("全部文件 (*.*)", &["*"]);
        if let Some(dir) = Self::dir(start_dir) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_file()
    }
}

/// Queue-driven fake used by tests and the headless selftest. `push_files` and
/// `push_folder` queue results; each call records itself in `calls()`.
#[derive(Debug, Default)]
pub struct FakeDialogs {
    files: Mutex<VecDeque<Vec<PathBuf>>>,
    folders: Mutex<VecDeque<Option<PathBuf>>>,
    images: Mutex<VecDeque<Option<PathBuf>>>,
    saves: Mutex<VecDeque<Option<PathBuf>>>,
    executables: Mutex<VecDeque<Option<PathBuf>>>,
    calls: Mutex<Vec<DialogCall>>,
}

/// Which fake dialog was invoked (with the start directory it received).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogCall {
    PickFiles(String),
    PickFolder(String),
    PickImage(String),
    /// Save dialog: `(start_dir, default_file_name)`.
    SaveFile(String, String),
    /// Executable picker: `(start_dir, dialog_title)` (node 33).
    PickExecutable(String, String),
}

impl FakeDialogs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_files(&self, paths: Vec<PathBuf>) {
        self.files.lock().unwrap().push_back(paths);
    }

    pub fn push_folder(&self, path: Option<PathBuf>) {
        self.folders.lock().unwrap().push_back(path);
    }

    /// Queue a screenshot picker result (`None` = cancel).
    pub fn push_image(&self, path: Option<PathBuf>) {
        self.images.lock().unwrap().push_back(path);
    }

    /// Queue a save-dialog result (`None` = cancel).
    pub fn push_save(&self, path: Option<PathBuf>) {
        self.saves.lock().unwrap().push_back(path);
    }

    /// Queue an executable-picker result (`None` = cancel, node 33).
    pub fn push_executable(&self, path: Option<PathBuf>) {
        self.executables.lock().unwrap().push_back(path);
    }

    /// Recorded calls in order (each entry carries the start dir it got).
    pub fn calls(&self) -> Vec<DialogCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl FileDialogs for FakeDialogs {
    fn pick_files(&self, start_dir: &str) -> Vec<PathBuf> {
        self.calls
            .lock()
            .unwrap()
            .push(DialogCall::PickFiles(start_dir.to_owned()));
        self.files.lock().unwrap().pop_front().unwrap_or_default()
    }

    fn pick_folder(&self, start_dir: &str) -> Option<PathBuf> {
        self.calls
            .lock()
            .unwrap()
            .push(DialogCall::PickFolder(start_dir.to_owned()));
        self.folders.lock().unwrap().pop_front().flatten()
    }

    fn pick_image(&self, start_dir: &str) -> Option<PathBuf> {
        self.calls
            .lock()
            .unwrap()
            .push(DialogCall::PickImage(start_dir.to_owned()));
        self.images.lock().unwrap().pop_front().flatten()
    }

    fn save_file(&self, start_dir: &str, default_name: &str) -> Option<PathBuf> {
        self.calls.lock().unwrap().push(DialogCall::SaveFile(
            start_dir.to_owned(),
            default_name.to_owned(),
        ));
        self.saves.lock().unwrap().pop_front().flatten()
    }

    fn pick_executable(&self, start_dir: &str, title: &str) -> Option<PathBuf> {
        self.calls.lock().unwrap().push(DialogCall::PickExecutable(
            start_dir.to_owned(),
            title.to_owned(),
        ));
        self.executables.lock().unwrap().pop_front().flatten()
    }
}

/// Shared handle type stored on [`crate::app::GuiApp`].
pub type DialogsHandle = Arc<dyn FileDialogs>;

/// Helper for tests: `Arc<FakeDialogs>` as a trait object handle.
pub fn fake_handle(fake: &Arc<FakeDialogs>) -> DialogsHandle {
    fake.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_dialogs_queue_and_record_calls() {
        let fake = FakeDialogs::new();
        fake.push_files(vec![PathBuf::from("D:/a.epub"), PathBuf::from("D:/b.epub")]);
        fake.push_folder(Some(PathBuf::from("D:/books")));
        fake.push_image(Some(PathBuf::from("D:/shot.png")));
        fake.push_save(Some(PathBuf::from("D:/out/标定.epub")));
        assert_eq!(
            fake.pick_files("D:/last"),
            vec![PathBuf::from("D:/a.epub"), PathBuf::from("D:/b.epub")]
        );
        assert!(
            fake.pick_files("D:/last").is_empty(),
            "queue exhausted -> cancel"
        );
        assert_eq!(fake.pick_folder("D:/last"), Some(PathBuf::from("D:/books")));
        assert_eq!(
            fake.pick_folder("D:/last"),
            None,
            "queue exhausted -> cancel"
        );
        assert_eq!(
            fake.pick_image("D:/last"),
            Some(PathBuf::from("D:/shot.png"))
        );
        assert_eq!(fake.pick_image("D:/last"), None);
        assert_eq!(
            fake.save_file("D:/last", "屏幕标定测试.epub"),
            Some(PathBuf::from("D:/out/标定.epub"))
        );
        assert_eq!(fake.save_file("D:/last", "屏幕标定测试.epub"), None);
        fake.push_executable(Some(PathBuf::from("C:/tools/ffmpeg.exe")));
        assert_eq!(
            fake.pick_executable("D:/last", "选择 ffmpeg"),
            Some(PathBuf::from("C:/tools/ffmpeg.exe"))
        );
        assert_eq!(fake.pick_executable("D:/last", "选择 ffmpeg"), None);
        assert_eq!(
            fake.calls(),
            vec![
                DialogCall::PickFiles("D:/last".to_owned()),
                DialogCall::PickFiles("D:/last".to_owned()),
                DialogCall::PickFolder("D:/last".to_owned()),
                DialogCall::PickFolder("D:/last".to_owned()),
                DialogCall::PickImage("D:/last".to_owned()),
                DialogCall::PickImage("D:/last".to_owned()),
                DialogCall::SaveFile("D:/last".to_owned(), "屏幕标定测试.epub".to_owned()),
                DialogCall::SaveFile("D:/last".to_owned(), "屏幕标定测试.epub".to_owned()),
                DialogCall::PickExecutable("D:/last".to_owned(), "选择 ffmpeg".to_owned()),
                DialogCall::PickExecutable("D:/last".to_owned(), "选择 ffmpeg".to_owned()),
            ]
        );
    }

    #[test]
    fn system_dialogs_ignores_missing_start_dir() {
        assert_eq!(SystemDialogs::dir(""), None);
        assert_eq!(SystemDialogs::dir("  "), None);
        assert_eq!(SystemDialogs::dir("D:/definitely/not/here/xyz"), None);
    }
}
