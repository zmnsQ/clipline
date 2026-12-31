//! One background batch at a time. Only newly published paths are returned to the board.
mod engine;
mod picture;
#[cfg(test)]
mod tests;

use egui::{Context, ViewportId};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Picture,
    Audio,
    Video,
}

fn kind(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "tiff" | "tif" | "bmp" => Some(Kind::Picture),
        "wav" | "flac" | "mp3" | "aac" | "m4a" | "opus" | "ogg" | "oga" | "aif" | "aiff"
        | "wma" | "caf" | "ac3" | "dts" | "amr" | "ape" | "alac" | "mka" => Some(Kind::Audio),
        "mp4" | "mov" | "mkv" | "webm" | "m4v" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "m2v"
        | "vob" | "mts" | "m2ts" | "ts" | "mxf" | "3gp" | "3g2" | "ogv" | "asf" | "rmvb" | "rm"
        | "f4v" | "h264" | "hevc" | "h265" => Some(Kind::Video),
        _ => None,
    }
}

pub(crate) fn targets(paths: &[PathBuf]) -> Vec<&'static str> {
    let Some(group) = paths.first().and_then(|p| kind(p)) else {
        return vec![];
    };
    if paths.iter().any(|p| kind(p) != Some(group)) {
        return vec![];
    }
    let choices: &[&str] = match group {
        Kind::Picture => &["PNG", "JPG", "WebP", "TIFF", "BMP"],
        Kind::Audio => &["WAV", "FLAC", "M4A", "MP3", "AAC"],
        Kind::Video => &["MOV", "MP4", "MKV", "ProRes"],
    };
    choices
        .iter()
        .copied()
        .filter(|target| paths.iter().any(|p| !is_same(p, target)))
        .collect()
}
fn is_same(path: &Path, target: &str) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case(target)
                || (target == "JPG" && ext.eq_ignore_ascii_case("jpeg"))
                || (target == "TIFF" && ext.eq_ignore_ascii_case("tif"))
        })
}
pub(crate) fn lossy(target: &str) -> bool {
    matches!(
        target,
        "JPG" | "MP3" | "AAC" | "MOV" | "MP4" | "ProRes" | "M4A" | "FLAC"
    )
}

enum Event {
    Progress(String),
    Finished(Vec<PathBuf>, String),
}
#[derive(Default)]
pub(crate) struct Queue {
    active: Option<mpsc::Receiver<Event>>,
    label: Option<String>,
}
impl Queue {
    pub(crate) fn label(&self) -> Option<String> {
        self.label.clone()
    }
    pub(crate) fn start(
        &mut self,
        ctx: &Context,
        paths: Vec<PathBuf>,
        target: &'static str,
    ) -> Result<(), String> {
        if self.active.is_some() {
            return Err("上一批还在转换中".into());
        }
        if !targets(&paths).contains(&target) {
            return Err("请选择同一类文件和不同的目标格式".into());
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let n = paths.len();
        std::thread::Builder::new()
            .name("clipline-convert".into())
            .spawn(move || {
                let emit = |event| {
                    let _ = tx.send(event);
                    ctx.request_repaint_of(ViewportId::ROOT);
                };
                let mut outputs = Vec::new();
                let mut errors = Vec::new();
                let mut skipped = 0;
                let mut reencoded = false;
                for (i, path) in paths.into_iter().enumerate() {
                    if is_same(&path, target) {
                        skipped += 1;
                        continue;
                    }
                    let progress = |detail: &str| {
                        emit(Event::Progress(format!(
                            "转 {target} {}/{n} {detail}",
                            i + 1
                        )))
                    };
                    progress("");
                    match convert_one(&path, target, &progress) {
                        Ok((out, changed)) => {
                            outputs.push(out);
                            reencoded |= changed
                        }
                        Err(e) => errors.push(format!(
                            "{}：{e}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        )),
                    }
                }
                let mut summary = format!("已转 {} 个文件", outputs.len());
                if reencoded {
                    summary.push_str(" · 含有损转换")
                }
                if skipped > 0 {
                    summary.push_str(&format!(" · 跳过 {skipped} 个同格式"))
                }
                if let Some(first) = errors.first() {
                    summary.push_str(&format!(" · {} 个失败，{first}", errors.len()))
                }
                emit(Event::Finished(outputs, summary));
            })
            .map_err(|_| "无法启动转换任务")?;
        self.active = Some(rx);
        self.label = Some(format!("转 {target} 1/{n}"));
        Ok(())
    }
    pub(crate) fn poll(&mut self) -> Option<(Vec<PathBuf>, String)> {
        let rx = self.active.as_ref()?;
        let result = loop {
            match rx.try_recv() {
                Ok(Event::Progress(text)) => self.label = Some(text),
                Ok(Event::Finished(out, text)) => break (out, text),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break (vec![], "转换意外中断，请检查原目录".into());
                }
            }
        };
        *self = Self::default();
        Some(result)
    }
}

fn convert_one(
    path: &Path,
    target: &str,
    progress: &dyn Fn(&str),
) -> Result<(PathBuf, bool), String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("不是可读取的本地文件".into());
    }
    let dir = path.parent().ok_or("文件位置无效")?;
    let stem = path.file_stem().ok_or("文件名无效")?;
    let ext = if target == "ProRes" {
        "mov".to_owned()
    } else {
        target.to_ascii_lowercase()
    };
    let mut stage = tempfile::Builder::new();
    stage.prefix(".clipline-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        stage.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let stage = stage
        .tempdir_in(dir)
        .map_err(|_| "无法在原目录写入，请检查权限和空间")?;
    let file = stage.path().join(format!("output.{ext}"));
    let changed = match kind(path).ok_or("不支持的格式")? {
        Kind::Picture => picture::write(path, &file, target)?,
        _ => engine::write(path, &file, target, progress)?,
    };
    let mut tmp = tempfile::TempPath::try_from_path(file).map_err(|_| "无法暂存")?;
    if !tmp
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    {
        return Err("转换未产生有效内容".into());
    }
    // Atomic no-replace even if another process creates the same destination during conversion.
    for i in 1..=9999 {
        let mut name = stem.to_owned();
        if i > 1 {
            name.push(format!(" ({i})"))
        }
        name.push(format!(".{ext}"));
        let out = dir.join(name);
        match tmp.persist_noclobber(&out) {
            Ok(_) => return Ok((out, changed)),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => tmp = e.path,
            Err(_) => return Err("无法保存到原目录，未覆盖原件".into()),
        }
    }
    Err("同名文件过多".into())
}
