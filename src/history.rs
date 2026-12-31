mod collection;
pub(crate) use collection::Manifest;
pub(crate) mod drops;
mod sticky;
mod sweep;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub use sticky::{StickyData, Task};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Kind {
    Text,
    Link,
    Image,
    Shot,
    File,
    Sticky,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "文本",
            Self::Link => "链接",
            Self::Image => "图片",
            Self::Shot => "截图",
            Self::File => "文件",
            Self::Sticky => "便利贴",
        }
    }
    pub fn image(self) -> bool {
        matches!(self, Self::Image | Self::Shot)
    }
    pub fn of(text: &str) -> Self {
        let s = text.trim();
        if !s.contains(char::is_whitespace)
            && url::Url::parse(s).is_ok_and(|u| {
                matches!(u.scheme(), "https" | "http")
                    && u.has_host()
                    && u.username().is_empty()
                    && u.password().is_none()
            })
        {
            Self::Link
        } else {
            Self::Text
        }
    }
}

/// Only local files and folders can be copied or dragged out. Recheck the
/// reference at use time, including when reading a hand-edited history.
pub fn local_file(path: &str) -> Option<&Path> {
    local_reference(path).map(|(file, _)| file)
}

fn local_reference(path: &str) -> Option<(&Path, bool)> {
    let file = Path::new(path);
    if !file.is_absolute() || path.starts_with("//") || file.file_name().is_none() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(prefix)) = file.components().next() else {
            return None;
        };
        if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
            return None;
        }
    }
    let meta = file.metadata().ok()?;
    (meta.is_file() || meta.is_dir()).then_some((file, meta.is_dir()))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub kind: Kind,
    // Snapshot the type on import. Painting a card must never stat the
    // original path (which may be on a sleeping or disconnected drive).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    folder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) collection: Option<std::sync::Arc<Manifest>>,
    pub created: u64,
    pub text: String,
    pub name: String,
    pub star: bool,
    pub sample: bool,
    pub color: u8,
}
impl Item {
    pub fn is_folder(&self) -> bool {
        self.kind == Kind::File && self.folder
    }

    fn counts_toward_limit(&self) -> bool {
        !self.star && !self.sample && self.kind != Kind::Sticky
    }

    pub fn title(&self) -> &str {
        if !self.name.is_empty() {
            &self.name
        } else {
            self.text.lines().next().unwrap_or(self.kind.label())
        }
    }
    pub fn is_code(&self) -> bool {
        [
            "const ",
            "let ",
            "function ",
            "async ",
            "fn ",
            "pub fn ",
            "import ",
            "def ",
            "class ",
            "#include ",
            "<html",
        ]
        .iter()
        .any(|prefix| self.text.trim_start().starts_with(prefix))
    }
    pub fn age(&self) -> String {
        match now().saturating_sub(self.created) / 60 {
            0 => "刚刚".into(),
            m @ 1..=59 => format!("{m} 分钟前"),
            m @ 60..=1439 => format!("{} 小时前", m / 60),
            m => format!("{} 天前", m / 1440),
        }
    }
    pub fn matches(&self, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {} {}",
            if self.is_folder() {
                "文件夹"
            } else {
                self.kind.label()
            },
            self.name,
            self.text,
            if self.star { "收藏" } else { "" }
        )
        .to_lowercase();
        q.split_whitespace().all(|term| {
            haystack.contains(term)
                || self.collection.as_ref().is_some_and(|list| {
                    list.entries
                        .iter()
                        .any(|m| m.name().to_lowercase().contains(term))
                })
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Library {
    pub items: Vec<Item>,
    #[serde(default)]
    pub stickies: BTreeMap<u64, StickyData>,
    pub monitoring: bool,
    #[serde(default)]
    pub shortcuts: crate::shortcuts::Shortcuts,
    #[serde(default)]
    pub reduce_motion: bool,
    #[serde(default = "default_enabled")]
    pub auto_update: bool,
    #[serde(default)]
    pub transparent_compat: bool,
    #[serde(default)]
    pub pet: u8,
    #[serde(default)]
    pub pet_position: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pet_display: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_display: Option<String>,
    #[serde(default)]
    pub pet_still: bool,
    #[serde(default = "default_enabled")]
    pub auto_perch_play: bool,
    #[serde(default = "default_enabled")]
    pub auto_perch_sleep: bool,
    #[serde(default)]
    pub pet_quotas: [bool; 4],
    #[serde(default = "default_quota_minutes")]
    pub quota_minutes: [u8; 4],
    #[serde(default)]
    pub pet_metrics: [bool; 3],
    #[serde(default)]
    pub media_enabled: bool,
    #[serde(default)]
    pub usb_enabled: bool,
    #[serde(default)]
    pub usb_numbers: bool,
    #[serde(default)]
    pub media_light: bool,
    #[serde(default)]
    pub first_launch: bool,
    #[serde(default)]
    pub reminders: crate::wellness::Preferences,
    #[serde(default)]
    pub media_style: crate::media::Style,
    #[serde(default = "default_metric_opacity")]
    pub metric_opacity: u8,
    #[serde(default = "default_pomodoro_minutes")]
    pub pomodoro_minutes: [u8; 3],
    #[serde(default)]
    pub quota_numbers: bool,
    #[serde(default = "show_all_periods")]
    pub quota_visible: [[bool; 2]; 4],
    #[serde(default = "show_all_metrics")]
    pub metric_numbers: [bool; 4],
    #[serde(default = "default_enabled")]
    pub quota_alerts: bool,
    #[serde(default)]
    pub public_resets: bool,
    #[serde(default)]
    pub immersive: bool,
    #[serde(default)]
    pub desktop_on_top: bool,
    #[serde(default)]
    pub pet_on_top: bool,
    #[serde(default = "default_rope_percent")]
    pub rope_percent: u16,
    // Both the desktop and the board use this scale during a drag. An
    // unrelated clipboard write must not save a half-finished adjustment.
    #[serde(skip)]
    pub rope_preview: Option<u16>,
    #[serde(default = "default_rail_opacity")]
    pub rail_opacity_percent: u8,
    #[serde(skip)]
    pub rail_opacity_preview: Option<u8>,
    pub list: bool,
    pub on_top: bool,
    pub sort: u8,
    next_id: u64,
    // Hidden records still own their original IDs until the undo window ends.
    #[serde(skip)]
    swept_ids: BTreeSet<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_cleanup: Vec<sweep::Asset>,
}

fn default_enabled() -> bool {
    true
}

fn show_all_periods() -> [[bool; 2]; 4] {
    [[true; 2]; 4]
}
fn show_all_metrics() -> [bool; 4] {
    [true; 4]
}
fn default_pomodoro_minutes() -> [u8; 3] {
    [25, 5, 15]
}
fn default_quota_minutes() -> [u8; 4] {
    [5; 4]
}
fn default_metric_opacity() -> u8 {
    100
}
fn default_rail_opacity() -> u8 {
    Library::RAIL_OPACITY_DEFAULT
}
fn default_rope_percent() -> u16 {
    100
}

impl Default for Library {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            stickies: BTreeMap::new(),
            list: false,
            monitoring: true,
            shortcuts: Default::default(),
            reduce_motion: false,
            auto_update: true,
            transparent_compat: false,
            pet: 0,
            pet_position: None,
            pet_display: None,
            line_display: None,
            pet_still: false,
            auto_perch_play: true,
            auto_perch_sleep: true,
            pet_quotas: [false; 4],
            quota_minutes: default_quota_minutes(),
            pet_metrics: [false; 3],
            media_enabled: false,
            usb_enabled: false,
            usb_numbers: false,
            media_light: false,
            first_launch: false,
            reminders: Default::default(),
            media_style: Default::default(),
            metric_opacity: default_metric_opacity(),
            pomodoro_minutes: default_pomodoro_minutes(),
            quota_numbers: false,
            quota_visible: show_all_periods(),
            metric_numbers: show_all_metrics(),
            quota_alerts: true,
            public_resets: false,
            immersive: false,
            desktop_on_top: false,
            pet_on_top: false,
            rope_percent: default_rope_percent(),
            rope_preview: None,
            rail_opacity_percent: default_rail_opacity(),
            rail_opacity_preview: None,
            on_top: false,
            sort: 0,
            next_id: 1,
            swept_ids: BTreeSet::new(),
            pending_cleanup: Vec::new(),
        }
    }
}

impl Library {
    pub fn sample_metrics(&self) -> [bool; 3] {
        let [cpu, ram, net] = self.pet_metrics;
        [
            cpu,
            ram,
            net && (self.metric_numbers[2] || self.metric_numbers[3]),
        ]
    }

    const LIMIT: usize = 200;
    pub const ROPE_MIN: u16 = 70;
    pub const ROPE_MAX: u16 = 140;

    pub const RAIL_OPACITY_MIN: u8 = 10;
    pub const RAIL_OPACITY_DEFAULT: u8 = 30;

    pub fn rail_opacity(&self) -> f32 {
        f32::from(
            self.rail_opacity_preview
                .unwrap_or(self.rail_opacity_percent)
                .clamp(Self::RAIL_OPACITY_MIN, 100),
        ) / 100.
    }

    pub fn rope_scale(&self) -> f32 {
        self.rope_preview
            .unwrap_or(self.rope_percent)
            .clamp(Self::ROPE_MIN, Self::ROPE_MAX) as f32
            / 100.
    }

    pub fn find(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }
    // A stale counter in an imported index must not replace an existing
    // note or reuse a live attachment's ID. Zero is reserved for failure.
    fn available_id(&self, start: u64) -> u64 {
        let mut id = start.max(1);
        while self.find(id).is_some()
            || self.stickies.contains_key(&id)
            || self.stickies.values().any(|s| s.images.contains(&id))
            || self.swept_ids.contains(&id)
            || self.pending_cleanup.iter().any(|asset| asset.owns(id))
        {
            id = id.wrapping_add(1).max(1);
        }
        id
    }
    pub fn push(&mut self, kind: Kind, name: String, text: String, color: u8) -> u64 {
        let id = self.available_id(self.next_id);
        self.next_id = id.wrapping_add(1).max(1);
        self.items.insert(
            0,
            Item {
                id,
                kind,
                folder: false,
                collection: None,
                created: now(),
                text,
                name,
                color,
                sample: false,
                star: false,
            },
        );
        id
    }
    pub fn add_text(&mut self, text: String, color: u8) {
        if text.trim().is_empty() {
            return;
        }
        if let Some(idx) = self
            .items
            .iter()
            .position(|i| !i.sample && matches!(i.kind, Kind::Text | Kind::Link) && i.text == text)
        {
            let mut entry = self.items.remove(idx);
            entry.created = now();
            self.items.insert(0, entry);
        } else {
            self.push(Kind::of(&text), String::new(), text, color);
        }
    }
    /// Keep references distinct from plain text containing the same path.
    /// The ID zero signals that the dropped file is no longer available.
    pub fn add_file(&mut self, path: &str) -> u64 {
        let Some((file, folder)) = local_reference(path) else {
            return 0;
        };
        let Some(name) = file.file_name().and_then(|s| s.to_str()) else {
            return 0;
        };
        if let Some(index) = self.items.iter().position(|i| {
            i.kind == Kind::File
                && (Path::new(&i.text) == file
                    || (folder
                        && i.collection.as_ref().and_then(|c| c.origin.as_deref()) == Some(file)))
        }) {
            let mut item = self.items.remove(index);
            item.created = now();
            item.folder = folder;
            // Re-dropping the folder must not silently restore excluded files.
            if item.collection.is_none() {
                item.text = path.to_owned();
            }
            let id = item.id;
            self.items.insert(0, item);
            id
        } else {
            let id = self.push(Kind::File, name.to_owned(), path.to_owned(), 0);
            self.items[0].folder = folder;
            id
        }
    }
    /// Native clipboard lists are already ordered. Keep the first occurrence
    /// of a path and prepend the whole selection in a single history edit.
    pub fn add_files(&mut self, paths: &[PathBuf]) -> usize {
        let mut seen = BTreeSet::new();
        let unique: Vec<_> = paths
            .iter()
            .take(Self::LIMIT)
            .filter(|p| seen.insert(p.as_path()))
            .filter_map(|p| p.to_str())
            .collect();
        unique
            .into_iter()
            .rev()
            .filter(|path| self.add_file(path) != 0)
            .count()
    }
    fn prune(&mut self) {
        let mut count = 0;
        let mut stickies = BTreeMap::new();
        self.items.retain(|i| {
            if i.kind == Kind::Sticky {
                stickies.insert(i.id, self.stickies.remove(&i.id).unwrap_or_default());
            }
            if !i.counts_toward_limit() {
                return true;
            }
            count += 1;
            count <= Self::LIMIT
        });
        self.stickies = stickies;
    }
}

pub struct Store {
    root: PathBuf,
    pub data: Library,
    sweep: sweep::Sweep,
    // Keep the lock for the entire session, including while minimized.
    _lock: fs::File,
}
impl Store {
    pub fn open(root: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&root)?;
        let lock = fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".lock"))?;
        lock.try_lock()
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "晾剪已在运行"))?;
        let index = root.join("history.json");
        let data = match fs::read(&index) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Library {
                first_launch: true,
                ..Default::default()
            },
            Err(e) => return Err(e),
        };
        let mut store = Self {
            root,
            data,
            sweep: sweep::Sweep::default(),
            _lock: lock,
        };
        if !index.exists() {
            store.write_index(&store.data)?;
        }
        store.recover_sweep();
        Ok(store)
    }
    fn write_index(&self, data: &Library) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        {
            let mut index = io::BufWriter::new(&mut file);
            serde_json::to_writer(&mut index, data)?;
            index.flush()?;
        }
        file.persist(self.root.join("history.json"))?;
        Ok(())
    }
    pub fn change(&mut self, edit: impl FnOnce(&mut Library)) -> io::Result<()> {
        let mut next = self.data.clone();
        edit(&mut next);
        self.commit(next)
    }
    fn commit(&mut self, mut next: Library) -> io::Result<()> {
        next.prune();
        self.write_with_sweep(&mut next)?;
        let prev = std::mem::replace(&mut self.data, next);
        self.clean_sticky_images(&prev)?;
        for i in prev
            .items
            .iter()
            .filter(|i| i.kind.image() && !i.sample && self.data.find(i.id).is_none())
        {
            for path in self.paths(i.id) {
                if let Err(err) = fs::remove_file(path)
                    && err.kind() != io::ErrorKind::NotFound
                {
                    return Err(err);
                }
            }
        }
        Ok(())
    }
    // Keep successful drops readable for recipients which import after
    // the native drag has ended. Only touch our own generated staging files.
    pub fn clean_exports(&self) -> f64 {
        let Ok(files) = fs::read_dir(self.root.join("outgoing")) else {
            return f64::INFINITY;
        };
        let mut next = f64::INFINITY;
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("Clipline-")
                || !name.ends_with(".png")
                || !file.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            let Ok(modified) = file.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            let age = modified.elapsed().unwrap_or_default().as_secs_f64();
            if age < 3600. {
                next = next.min(3602. - age);
            } else if fs::remove_file(file.path()).is_err() {
                next = next.min(300.);
            }
        }
        next
    }
    // Text is offered directly to the native drag session, never as a
    // filename or a clipboard write. Preserve whitespace and line endings.
    pub fn drag(&self, id: u64) -> Result<Drag<'_>, String> {
        let item = self.data.find(id).ok_or("这条记录已被移除")?;
        if matches!(item.kind, Kind::Text | Kind::Link) {
            if item.text.is_empty() || item.text.contains('\0') {
                return Err("无法拖出空文本或包含空字符的文本".into());
            }
            return Ok(Drag::Text(&item.text));
        }
        self.export(id).map(Drag::File)
    }

    pub fn export(&self, id: u64) -> Result<Export, String> {
        let item = self.data.find(id).ok_or("这条记录已被移除")?;
        if item.kind == Kind::File {
            if item.collection.is_some() {
                return Err("请按清单拖出文件".into());
            }
            return local_reference(&item.text)
                .filter(|(_, folder)| *folder == item.folder)
                .map(|(path, _)| path)
                .map(|p| Export::Original(p.into()))
                .ok_or_else(|| {
                    if item.is_folder() {
                        "原文件夹已移动或无法访问".into()
                    } else {
                        "原文件已移动或无法访问".into()
                    }
                });
        }
        if !item.kind.image() {
            return Err("这张卡片无法作为文件拖出".into());
        }
        self.export_png(item)
            .map(Export::Staged)
            .map_err(|e| format!("无法准备图片 · {e}"))
    }
    fn export_png(&self, item: &Item) -> io::Result<tempfile::TempPath> {
        let dir = self.root.join("outgoing");
        fs::create_dir_all(&dir)?;
        let mut out = tempfile::Builder::new()
            .prefix(&format!("Clipline-{}-{}-", item.created, item.id))
            .suffix(".png")
            .tempfile_in(dir)?;
        if item.sample {
            write_png(
                &self.image(item.id, false).map_err(io::Error::other)?,
                &mut out,
            )?;
        } else {
            io::copy(&mut fs::File::open(&self.paths(item.id)[0])?, &mut out)?;
        }
        out.flush()?;
        Ok(out.into_temp_path())
    }
    fn paths(&self, id: u64) -> [PathBuf; 2] {
        [
            self.root.join(format!("{id}.png")),
            self.root.join(format!("{id}-thumb.png")),
        ]
    }
    pub fn add_image(&mut self, img: &RgbaImage, kind: Kind, name: String) -> io::Result<u64> {
        let id = self.data.available_id(self.data.next_id);
        let [orig, thumb] = self.paths(id);
        let result = (|| {
            save_png(img, &orig)?;
            save_png(&thumbnail(img), &thumb)?;
            self.change(move |data| {
                data.push(kind, name, String::new(), 0);
            })
        })();
        if result.is_err() && self.data.find(id).is_none() {
            let _ = fs::remove_file(orig);
            let _ = fs::remove_file(thumb);
        }
        result.map(|()| id)
    }
    pub fn image(&self, id: u64, thumb: bool) -> image::ImageResult<RgbaImage> {
        // Original installations used IDs 1, 4, 6 and 8 for bundled
        // images. New libraries assign those IDs to the user's own files.
        let legacy = self
            .data
            .find(id)
            .or_else(|| self.swept_item(id))
            .filter(|item| item.sample);
        let bytes: &[u8] = match legacy.map(|item| item.id) {
            Some(1) => include_bytes!("../assets/samples/alps.jpg"),
            Some(4) => include_bytes!("../assets/samples/cat.jpg"),
            Some(6) => include_bytes!("../assets/samples/coast.jpg"),
            Some(8) => include_bytes!("../assets/samples/chart.png"),
            _ => return image::open(&self.paths(id)[usize::from(thumb)]).map(|i| i.into_rgba8()),
        };
        let img = image::load_from_memory(bytes)?;
        Ok(if thumb { img.thumbnail(560, 560) } else { img }.into_rgba8())
    }
}

pub enum Drag<'a> {
    Text(&'a str),
    File(Export),
}

pub enum Export {
    Original(PathBuf),
    Staged(tempfile::TempPath),
}
impl Export {
    pub fn path(&self) -> &Path {
        match self {
            Self::Original(p) => p,
            Self::Staged(p) => p,
        }
    }
    pub fn accepted(self) -> io::Result<()> {
        if let Self::Staged(p) = self {
            p.keep()?;
        }
        Ok(())
    }
}
fn thumbnail(img: &RgbaImage) -> RgbaImage {
    if img.width().max(img.height()) > 560 {
        let scale = 560. / f64::from(img.width().max(img.height()));
        let fit = |pixels: u32| (scale * f64::from(pixels)).round().max(1.) as u32;
        image::imageops::thumbnail(img, fit(img.width()), fit(img.height()))
    } else {
        img.clone()
    }
}
pub fn save_png(img: &RgbaImage, path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    write_png(img, &mut file)?;
    file.flush()?;
    file.persist(path)?;
    Ok(())
}
fn write_png(img: &RgbaImage, file: &mut impl Write) -> io::Result<()> {
    let enc = image::codecs::png::PngEncoder::new_with_quality(
        file,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    image::ImageEncoder::write_image(
        enc,
        img,
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_library_starts_empty_and_early_images_always_use_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        assert!(db.data.items.is_empty());
        assert!(db.image(1, false).is_err());
        for id in 1..=8 {
            let image = RgbaImage::new(15 + id, 12);
            assert_eq!(
                db.add_image(&image, Kind::Image, "local".into()).unwrap(),
                u64::from(id)
            );
        }
        drop(db);
        let db = Store::open(dir.path().to_owned()).unwrap();
        assert_eq!(db.data.items.len(), 8);
        for item in &db.data.items {
            assert!(!item.sample);
            assert_eq!(
                db.image(item.id, false).unwrap().dimensions(),
                (15 + item.id as u32, 12)
            );
        }
    }

    #[test]
    fn upgrading_preserves_existing_samples_user_content_and_position() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        db.change(|s| {
            s.push(Kind::Shot, "legacy".into(), String::new(), 0);
            s.items[0].sample = true;
            s.pet_position = Some([0.61, 0.15]);
            s.add_text("keep".into(), 0);
        })
        .unwrap();
        drop(db);
        let db = Store::open(dir.path().to_owned()).unwrap();
        assert_eq!(db.data.pet_position, Some([0.61, 0.15]));
        assert_eq!(db.data.items[0].text, "keep");
        assert!(db.data.items[1].sample);
        assert!(db.image(1, true).is_ok());
    }

    #[test]
    fn text_drags_preserve_exact_unicode_and_never_create_a_file() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().join("db")).unwrap();
        for text in [
            "  第一行\r\n第二行 🪁  \n",
            "https://example.org/中文?q=1#test",
            "fn main() {\n    go();\n}",
        ] {
            store.data.add_text(text.into(), 0);
            let id = store.data.items[0].id;
            assert!(matches!(store.drag(id), Ok(Drag::Text(s)) if s==text));
        }
        store.data.add_text("before\0after".into(), 0);
        assert!(store.drag(store.data.items[0].id).is_err());
        assert!(!store.root.join("outgoing").exists());
    }

    #[test]
    fn export_is_full_size_and_cancel_only_removes_our_copy() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().join("data")).unwrap();
        let img = RgbaImage::new(921, 612);
        let id = store.add_image(&img, Kind::Shot, String::new()).unwrap();
        let staged = store.export(id).unwrap();
        let path = staged.path().to_owned();
        assert_eq!(image::image_dimensions(&path).unwrap(), (921, 612));
        drop(staged);
        assert!(!path.exists());
        assert_eq!(store.image(id, false).unwrap(), img);
        let ok = store.export(id).unwrap();
        let path = ok.path().to_owned();
        ok.accepted().unwrap();
        assert!(store.clean_exports().is_finite());
        assert!(path.exists());
        let other = path.with_file_name("unrelated.png");
        fs::write(&other, b"untouched").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000))
            .unwrap();
        assert!(store.clean_exports().is_infinite());
        assert!(!path.exists() && other.exists());
        let original = root.path().join("旅行 笔记.pdf");
        fs::write(&original, b"original").unwrap();
        let id = store.data.add_file(original.to_str().unwrap());
        assert_eq!(store.export(id).unwrap().path(), original);
        assert_eq!(fs::read(&original).unwrap(), b"original");
        fs::remove_file(original).unwrap();
        assert!(store.export(id).is_err());
    }
    #[test]
    fn duplicates_and_retention() {
        let mut data = Library::default();
        data.add_text("hello".into(), 1);
        data.items[0].star = true;
        for n in 0..250 {
            data.add_text(format!("line {n}"), 0)
        }
        data.add_text("line 10".into(), 1);
        data.prune();
        assert_eq!(data.items.len(), 201);
        assert_eq!(data.items[0].text, "line 10");
        assert!(data.items.iter().all(|i| !i.sample));
        assert!(data.items.iter().any(|i| i.text == "hello" && i.star))
    }
    #[test]
    fn links() {
        assert_eq!(Kind::of("https://example.org"), Kind::Link);
        for s in [
            "abc",
            "file:///x",
            "javascript:foo",
            "https://a/. a",
            "https://name:pass@example.org",
        ] {
            assert_eq!(Kind::of(s), Kind::Text)
        }
    }
    #[test]
    fn file_references_do_not_merge_with_copied_paths() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("季度报告 2.pdf");
        fs::write(&path, b"example").unwrap();
        let path = path.to_str().unwrap();
        let mut data = Library::default();
        let id = data.add_file(path);
        assert!(id > 0);
        data.items[0].star = true;
        data.add_text(path.into(), 0);
        assert_eq!(data.items[0].kind, Kind::Text);
        assert_eq!(data.add_file(path), id);
        assert!(data.items[0].star);
        assert_eq!(data.items[0].name, "季度报告 2.pdf");
        assert_eq!(data.items[0].kind, Kind::File);
        assert!(data.items[0].matches("文件 报告 pdf"));
        assert_eq!(data.items.iter().filter(|i| i.text == path).count(), 2);
    }

    #[test]
    fn native_file_lists_keep_first_occurrences_order_and_starred_folders() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("项目 A");
        let file = root.path().join("附件.pdf");
        let other = root.path().join("归档").join("项目 A");
        fs::create_dir(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(&file, b"document").unwrap();
        let mut data = Library::default();
        let id = data.add_file(folder.to_str().unwrap());
        data.get_mut(id).unwrap().star = true;
        data.add_text("项目 A".into(), 0);
        data.add_text(folder.to_str().unwrap().into(), 0);
        let paths = [
            folder.join(""),
            file.clone(),
            folder.clone(),
            root.path().join("missing"),
            other.clone(),
        ];
        for _ in 0..2 {
            assert_eq!(data.add_files(&paths), 3);
            assert_eq!(data.items.len(), 5);
            let records = &data.items[..3];
            assert!(records.iter().all(|item| item.kind == Kind::File));
            assert_eq!(Path::new(&records[0].text), folder);
            assert_eq!(Path::new(&records[1].text), file);
            assert_eq!(Path::new(&records[2].text), other);
            assert_eq!(records[0].id, id);
            assert!(records[0].star && records[0].matches("文件夹 项目"));
            assert!(records[0].is_folder() && records[2].is_folder());
            assert!(!records[1].is_folder());
            assert!(data.items[3..].iter().all(|i| i.kind == Kind::Text));
        }
    }

    #[test]
    fn folders_reopen_export_and_clear_as_references_without_touching_contents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        let folder = temp.path().join("素材 01");
        fs::create_dir(&folder).unwrap();
        let original = folder.join("未展开.txt");
        fs::write(&original, b"original").unwrap();
        let mut db = Store::open(root.clone()).unwrap();
        db.change(|s| {
            s.add_file(folder.to_str().unwrap());
        })
        .unwrap();
        drop(db);
        let mut db = Store::open(root.clone()).unwrap();
        assert_eq!(db.data.items.len(), 1);
        let record = &db.data.items[0];
        assert_eq!(record.name, "素材 01");
        assert!(record.is_folder());
        let id = record.id;
        let export = db.export(id).unwrap();
        assert_eq!(export.path(), folder);
        export.accepted().unwrap();
        assert!(!root.join("outgoing").exists());
        let moved = temp.path().join("素材 02");
        fs::rename(folder, &moved).unwrap();
        assert!(db.data.find(id).unwrap().is_folder());
        assert!(db.export(id).is_err());
        db.change(|s| s.items.clear()).unwrap();
        assert_eq!(fs::read(moved.join("未展开.txt")).unwrap(), b"original");
    }

    #[test]
    fn file_references_survive_restart_and_never_delete_originals() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("data");
        let file = temp.path().join("report.pdf");
        fs::write(&file, b"original").unwrap();
        let mut db = Store::open(root.clone()).unwrap();
        db.change(|s| {
            s.pet = 2;
            s.immersive = true;
            s.add_file(file.to_str().unwrap());
        })
        .unwrap();
        drop(db);
        let mut db = Store::open(root).unwrap();
        assert!(db.data.immersive);
        assert_eq!(db.data.pet, 2);
        assert_eq!(db.data.items[0].kind, Kind::File);
        db.change(|s| s.items.clear()).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"original");
        fs::remove_file(&file).unwrap();
        for invalid in [
            file.to_str().unwrap(),
            "relative",
            "https://example.org/a",
            "file:///example",
            "//server/share/dir",
            "/",
        ] {
            assert_eq!(db.data.add_file(invalid), 0);
        }
        assert!(db.data.items.is_empty());
    }
    #[test]
    fn thumbnail_preserves_portrait_aspect() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = Store::open(temp.path().to_owned()).unwrap();
        let image = RgbaImage::new(100, 2000);
        let id = db.add_image(&image, Kind::Shot, String::new()).unwrap();
        assert_eq!(db.image(id, true).unwrap().dimensions(), (28, 560));
        assert_eq!(db.image(id, false).unwrap().dimensions(), (100, 2000));
    }
    #[test]
    fn new_pet_preferences_are_backward_compatible_and_saved_independently() {
        let temp = tempfile::tempdir().unwrap();
        let mut legacy = serde_json::to_value(Library::default()).unwrap();
        for key in [
            "auto_perch_play",
            "auto_perch_sleep",
            "pet_quotas",
            "quota_minutes",
            "quota_alerts",
            "public_resets",
            "pet_metrics",
            "media_enabled",
            "usb_enabled",
            "usb_numbers",
            "media_light",
            "reminders",
            "first_launch",
            "media_style",
            "metric_opacity",
            "pomodoro_minutes",
            "quota_numbers",
            "metric_numbers",
            "quota_visible",
            "transparent_compat",
        ] {
            legacy.as_object_mut().unwrap().remove(key);
        }
        fs::write(temp.path().join("history.json"), legacy.to_string()).unwrap();
        let mut db = Store::open(temp.path().to_owned()).unwrap();
        assert!(db.data.auto_perch_play && db.data.auto_perch_sleep);
        assert_eq!(db.data.pet_quotas, [false; 4]);
        assert!(!db.data.usb_enabled && !db.data.usb_numbers);
        assert_eq!(db.data.quota_minutes, [5; 4]);
        assert_eq!(db.data.pet_metrics, [false; 3]);
        assert!(!db.data.media_enabled && !db.data.media_light && !db.data.first_launch);
        assert_eq!(db.data.reminders.enabled, [false; 6]);
        assert_eq!(db.data.media_style, crate::media::Style::Bars);
        assert_eq!(db.data.metric_opacity, 100);
        assert_eq!(db.data.pomodoro_minutes, [25, 5, 15]);
        assert!(!db.data.quota_numbers);
        assert_eq!(db.data.quota_visible, [[true; 2]; 4]);
        assert_eq!(db.data.metric_numbers, [true; 4]);
        assert!(db.data.quota_alerts && !db.data.public_resets && !db.data.transparent_compat);
        db.change(|s| {
            s.auto_perch_play = false;
            s.public_resets = true;
            s.pet_metrics = [true, false, true];
            s.media_enabled = true;
            s.media_light = true;
            s.reminders.enabled[1] = true;
            s.media_style = crate::media::Style::Wave;
            s.metric_opacity = 57;
            s.pomodoro_minutes = [45, 10, 20];
            s.usb_enabled = true;
            s.usb_numbers = true;
            s.quota_numbers = true;
            s.quota_visible[1][0] = false;
            s.metric_numbers = [false, true, false, false];
            s.quota_alerts = false;
            s.quota_minutes = [5, 10, 15, 30];
            s.pet_quotas = [true, false, true, false]
        })
        .unwrap();
        drop(db);
        let data = Store::open(temp.path().to_owned()).unwrap().data;
        assert!(!data.auto_perch_play && data.auto_perch_sleep);
        assert!(data.public_resets && !data.quota_alerts);
        assert_eq!(data.pet_metrics, [true, false, true]);
        assert!(data.media_enabled && data.media_light && data.reminders.enabled[1]);
        assert_eq!(data.media_style, crate::media::Style::Wave);
        assert!(data.quota_numbers);
        assert!(data.usb_enabled && data.usb_numbers);
        assert_eq!(data.quota_visible[1], [false, true]);
        assert_eq!(data.quota_visible[0], [true, true]);
        assert_eq!(data.metric_numbers, [false, true, false, false]);
        assert_eq!(data.sample_metrics(), [true, false, false]);
        assert_eq!(data.metric_opacity, 57);
        assert_eq!(data.pomodoro_minutes, [45, 10, 20]);
        assert_eq!(data.pet_quotas, [true, false, true, false]);
        assert_eq!(data.quota_minutes, [5, 10, 15, 30]);
    }

    #[test]
    fn motion_setting_is_backward_compatible() {
        let mut old = serde_json::to_value(Library::default()).unwrap();
        old.as_object_mut().unwrap().remove("reduce_motion");
        old.as_object_mut().unwrap().remove("pet");
        old.as_object_mut().unwrap().remove("pet_position");
        old.as_object_mut().unwrap().remove("pet_still");
        old.as_object_mut().unwrap().remove("immersive");
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_owned();
        fs::write(root.join("history.json"), old.to_string()).unwrap();
        let mut db = Store::open(root.clone()).unwrap();
        assert!(!db.data.reduce_motion);
        assert!(!db.data.immersive);
        assert_eq!(db.data.pet, 0);
        assert_eq!(db.data.pet_position, None);
        assert!(!db.data.pet_still);
        db.change(|data| data.reduce_motion = true).unwrap();
        drop(db);
        let db = Store::open(root).unwrap();
        assert!(db.data.reduce_motion);
        assert!(db.data.items.is_empty());
    }
    #[test]
    fn rope_scale_defaults_for_legacy_data_and_survives_reopening() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_owned();
        let mut legacy = serde_json::to_value(Library::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("rope_percent");
        fs::write(root.join("history.json"), legacy.to_string()).unwrap();
        let mut db = Store::open(root.clone()).unwrap();
        assert_eq!(db.data.rope_scale(), 1.);
        db.change(|s| s.rope_percent = 85).unwrap();
        drop(db);
        let mut data = Store::open(root).unwrap().data;
        assert_eq!(data.rope_scale(), 0.85);
        data.rope_percent = 0;
        assert_eq!(data.rope_scale(), 0.70);
        data.rope_percent = u16::MAX;
        assert_eq!(data.rope_scale(), 1.40);
    }

    #[test]
    fn rail_opacity_preserves_old_defaults_and_ignores_temporary_drag_values() {
        let mut legacy = serde_json::to_value(Library::default()).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("rail_opacity_percent");
        let mut data: Library = serde_json::from_value(legacy).unwrap();
        assert_eq!(data.rail_opacity(), 0.3);
        data.rail_opacity_percent = 65;
        data.rail_opacity_preview = Some(0);
        assert_eq!(data.rail_opacity(), 0.1);
        let raw = serde_json::to_value(&data).unwrap();
        assert!(raw.get("rail_opacity_preview").is_none());
        let mut saved: Library = serde_json::from_value(raw).unwrap();
        assert_eq!(saved.rail_opacity(), 0.65);
        saved.rail_opacity_percent = 255;
        assert_eq!(saved.rail_opacity(), 1.);
    }

    #[test]
    fn unrelated_commits_keep_the_live_scale_out_of_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        db.data.rope_preview = Some(135);
        db.change(|data| data.monitoring = false).unwrap();
        assert_eq!(db.data.rope_scale(), 1.35);
        let index = fs::read(dir.path().join("history.json")).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&index).unwrap();
        assert!(raw.get("rope_preview").is_none());
        let saved: Library = serde_json::from_slice(&index).unwrap();
        assert_eq!(saved.rope_scale(), 1.);
    }

    #[test]
    fn legacy_desktop_pin_does_not_pin_the_pet() {
        let mut legacy = serde_json::to_value(Library::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("pet_on_top");
        legacy["desktop_on_top"] = true.into();
        legacy["immersive"] = true.into();
        let data: Library = serde_json::from_value(legacy.clone()).unwrap();
        assert!(data.immersive && data.desktop_on_top && !data.pet_on_top);
        legacy.as_object_mut().unwrap().remove("desktop_on_top");
        legacy["on_top"] = true.into();
        let data: Library = serde_json::from_value(legacy).unwrap();
        assert!(data.on_top && data.immersive && !data.desktop_on_top && !data.pet_on_top);
    }

    #[test]
    fn each_window_keeps_its_own_pin_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        for mask in 0..8 {
            let expected = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
            let mut db = Store::open(dir.path().to_owned()).unwrap();
            db.change(|s| (s.on_top, s.desktop_on_top, s.pet_on_top) = expected)
                .unwrap();
            drop(db);
            let data = Store::open(dir.path().to_owned()).unwrap().data;
            assert_eq!(
                (data.on_top, data.desktop_on_top, data.pet_on_top),
                expected
            );
        }
    }

    #[test]
    fn persists() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_owned();
        let mut db = Store::open(root.clone()).unwrap();
        assert!(Store::open(root.clone()).is_err());
        db.change(|s| s.items.clear()).unwrap();
        let img = RgbaImage::new(5, 11);
        let id = db.add_image(&img, Kind::Shot, "test".into()).unwrap();
        drop(db);
        let mut db = Store::open(root.clone()).unwrap();
        assert_eq!(db.data.items.len(), 1);
        assert_eq!(img, db.image(id, false).unwrap());
        db.change(|s| s.items.clear()).unwrap();
        assert!(db.paths(id).iter().all(|p| !p.exists()));
        drop(db);
        assert!(Store::open(root).unwrap().data.items.is_empty())
    }
}
