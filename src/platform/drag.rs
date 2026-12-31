//! Keep files and plain text distinct all the way to the native drop
//! target. The drag session never takes ownership of the clipboard.
use raw_window_handle::RawWindowHandle;
use std::path::{Path, PathBuf};

#[cfg_attr(windows, path = "drag/windows.rs")]
#[cfg_attr(target_os = "macos", path = "drag/macos.rs")]
#[cfg_attr(target_os = "linux", path = "drag/linux.rs")]
mod native;
pub use native::Source;

enum Payload<'a> {
    File(&'a Path),
    Files(&'a [PathBuf]),
    Text(&'a str),
}

impl Source {
    pub fn start(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        path: &Path,
        done: Finish,
    ) -> Result<(), String> {
        self.start_payload(handle, secondary, Payload::File(path), done)
    }

    pub fn start_files(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        paths: &[PathBuf],
        done: Finish,
    ) -> Result<(), String> {
        validate_paths(paths)?;
        if let [only] = paths {
            return self.start(handle, secondary, only, done);
        }
        self.start_payload(handle, secondary, Payload::Files(paths), done)
    }

    pub fn start_text(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        text: &str,
        done: Finish,
    ) -> Result<(), String> {
        if text.is_empty() || text.contains('\0') {
            return Err("文本为空或包含空字符，无法拖出".into());
        }
        self.start_payload(handle, secondary, Payload::Text(text), done)
    }
}

#[derive(Clone)]
pub struct Finish {
    pub tx: std::sync::mpsc::Sender<bool>,
    pub ctx: egui::Context,
}

impl Finish {
    pub fn finish(&self, accepted: bool) {
        if self.tx.send(accepted).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

fn validate_paths(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("没有可拖出的文件".into());
    }
    for path in paths {
        if path.to_str().and_then(crate::history::local_file).is_none() {
            return Err(format!(
                "找不到「{}」，已取消整组拖出",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_incomplete_group_does_not_silently_drop_a_subset() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            dir.path().join("春天 #1.mov"),
            dir.path().join("春天 #2.mov"),
        ];
        assert!(validate_paths(&[]).is_err());
        std::fs::write(&paths[0], "1").unwrap();
        assert!(validate_paths(&paths).is_err());
        std::fs::write(&paths[1], "2").unwrap();
        assert!(validate_paths(&paths).is_ok());
        std::fs::remove_file(&paths[1]).unwrap();
        assert!(validate_paths(&paths).is_err());
    }
}
