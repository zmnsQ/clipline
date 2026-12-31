use super::{Kind, Library, Store, now, thumbnail, write_png};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub done: bool,
    pub text: String,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickyData {
    pub tasks: Vec<Task>,
    pub images: Vec<u64>,
    pub desktop: bool,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    pub position: Option<[f32; 2]>,
    pub size: Option<[f32; 2]>,
}

impl StickyData {
    pub const MAX_IMAGES: usize = 6;

    pub fn is_blank(&self, text: &str) -> bool {
        text.trim().is_empty()
            && self.tasks.iter().all(|task| task.text.trim().is_empty())
            && self.images.is_empty()
    }
}

impl Library {
    pub fn create_sticky(&mut self) -> u64 {
        let id = self.push(Kind::Sticky, String::new(), String::new(), 0);
        self.stickies.insert(
            id,
            StickyData {
                desktop: true,
                ..Default::default()
            },
        );
        id
    }

    pub fn hang_sticky(&mut self, id: u64) {
        let Some(index) = self
            .items
            .iter()
            .position(|item| item.id == id && item.kind == Kind::Sticky)
        else {
            return;
        };
        let mut note = self.items.remove(index);
        let sticky = self.stickies.entry(id).or_default();
        if sticky.is_blank(&note.text) {
            self.stickies.remove(&id);
        } else {
            sticky.desktop = false;
            note.created = now();
            self.items.insert(0, note);
        }
    }
}

impl Store {
    pub(super) fn sticky_paths(&self, id: u64, image: u64) -> [PathBuf; 2] {
        [
            self.root.join(format!("sticky-{id}-{image}.png")),
            self.root.join(format!("sticky-{id}-{image}-thumb.png")),
        ]
    }

    fn sticky(&self, id: u64) -> io::Result<&StickyData> {
        self.data
            .find(id)
            .filter(|item| item.kind == Kind::Sticky)
            .and_then(|_| self.data.stickies.get(&id))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "便利贴已移除"))
    }

    pub fn attach_sticky(&mut self, id: u64, image: &RgbaImage) -> io::Result<u64> {
        let sticky = self.sticky(id)?;
        if sticky.images.len() >= StickyData::MAX_IMAGES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "每张便利贴最多添加 6 张图片",
            ));
        }
        if image.width() == 0 || image.height() == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "图片为空"));
        }

        // A crash before the index was committed can leave an old file behind.
        // Reserve a fresh pair without ever overwriting or adopting an orphan.
        let mut img_id = self.data.available_id(self.data.next_id);
        let [original, thumb] = loop {
            let paths = self.sticky_paths(id, img_id);
            if !paths[0].try_exists()? && !paths[1].try_exists()? {
                break paths;
            }
            img_id = self.data.available_id(img_id.wrapping_add(1));
        };
        self.write_attachment(&original, image)?;
        if let Err(error) = self.write_attachment(&thumb, &thumbnail(image)) {
            let _ = fs::remove_file(original);
            return Err(error);
        }
        let result = self.change(|data| {
            data.next_id = img_id.wrapping_add(1).max(1);
            data.stickies.entry(id).or_default().images.push(img_id);
        });
        if result.is_err() && !self.data.stickies[&id].images.contains(&img_id) {
            let _ = fs::remove_file(original);
            let _ = fs::remove_file(thumb);
        }
        result.map(|()| img_id)
    }

    fn write_attachment(&self, path: &Path, image: &RgbaImage) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        write_png(image, &mut file)?;
        file.flush()?;
        file.persist_noclobber(path)?;
        Ok(())
    }

    pub fn sticky_image(&self, id: u64, image: u64, thumb: bool) -> image::ImageResult<RgbaImage> {
        let note = self.swept_sticky(id).map_or_else(|| self.sticky(id), Ok)?;
        if !note.images.contains(&image) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "图片已移除").into());
        }
        image::open(&self.sticky_paths(id, image)[usize::from(thumb)]).map(|img| img.into_rgba8())
    }

    // Only called after replacing history.json. This covers both removing one
    // attachment from an existing note and deleting the entire note.
    pub(super) fn clean_sticky_images(&self, prev: &Library) -> io::Result<()> {
        for (&id, note) in &prev.stickies {
            let current = self.data.stickies.get(&id);
            for &image in &note.images {
                if current.is_some_and(|n| n.images.contains(&image)) {
                    continue;
                }
                for path in self.sticky_paths(id, image) {
                    if let Err(error) = fs::remove_file(path)
                        && error.kind() != io::ErrorKind::NotFound
                    {
                        return Err(error);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_history_and_sparse_notes_have_safe_defaults() {
        let mut library = Library::default();
        library.add_text("早期记录".into(), 2);
        let mut legacy = serde_json::to_value(library).unwrap();
        legacy.as_object_mut().unwrap().remove("stickies");
        let mut library: Library = serde_json::from_value(legacy).unwrap();
        assert!(library.stickies.is_empty());
        let clip = library.items[0].id;
        library.hang_sticky(clip);
        assert_eq!(library.items[0].text, "早期记录");
        let note: StickyData = serde_json::from_str(r#"{"tasks":[{"text":"采购"}]}"#).unwrap();
        assert!(!note.tasks[0].done && note.images.is_empty());
        assert!(!note.desktop && !note.pinned);
        assert_eq!(note.position, None);
    }

    #[test]
    fn desktop_notes_restore_on_restart_until_hung_without_losing_pin_or_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        let mut id = 0;
        db.change(|data| {
            id = data.create_sticky();
            data.get_mut(id).unwrap().text = "清单".into();
            let note = data.stickies.get_mut(&id).unwrap();
            assert!(note.desktop && !note.pinned);
            note.pinned = true;
            note.position = Some([125.5, 90.]);
        })
        .unwrap();
        drop(db);
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        assert!(db.data.stickies[&id].desktop && db.data.stickies[&id].pinned);
        db.change(|data| data.hang_sticky(id)).unwrap();
        drop(db);
        let db = Store::open(dir.path().to_owned()).unwrap();
        let note = &db.data.stickies[&id];
        assert!(!note.desktop && note.pinned);
        assert_eq!(note.position, Some([125.5, 90.]));
    }

    #[test]
    fn hanging_keeps_real_content_and_only_discards_empty_notes() {
        let mut data = Library::default();
        let blank = data.create_sticky();
        data.get_mut(blank).unwrap().text = " \n".into();
        data.stickies.get_mut(&blank).unwrap().tasks.push(Task {
            done: true,
            text: "　".into(),
        });
        data.hang_sticky(blank);
        assert!(data.items.is_empty() && data.stickies.is_empty());

        let tasks_only = data.create_sticky();
        data.stickies
            .get_mut(&tasks_only)
            .unwrap()
            .tasks
            .push(Task {
                done: true,
                text: "已完成".into(),
            });
        let body_only = data.create_sticky();
        data.get_mut(body_only).unwrap().text = "保留正文".into();
        data.hang_sticky(body_only);
        data.add_text("保留正文".into(), 1);
        assert_eq!(data.items.len(), 3);
        for i in 0..210 {
            data.add_text(i.to_string(), 0);
        }
        data.prune();
        assert_eq!(data.items.len(), 202);
        assert_eq!(data.find(body_only).unwrap().text, "保留正文");
        data.hang_sticky(tasks_only);
        data.hang_sticky(tasks_only);
        assert_eq!(data.items[0].id, tasks_only);
        assert_eq!(data.items.len(), 202);
        assert_eq!(data.stickies.len(), 2);
    }

    #[test]
    fn attachments_round_trip_and_are_cleaned_on_individual_or_whole_note_removal() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        let note = db.data.create_sticky();
        assert_eq!(db.data.items[0].kind.label(), "便利贴");
        assert_eq!(db.data.items[0].color, 0);
        let full = RgbaImage::from_pixel(900, 450, image::Rgba([42, 15, 255, 91]));
        let first = db.attach_sticky(note, &full).unwrap();
        let second = db.attach_sticky(note, &RgbaImage::new(9, 12)).unwrap();
        db.change(|data| {
            data.hang_sticky(note);
            let item = data.get_mut(note).unwrap();
            item.color = 3;
            item.star = true;
            item.text = "购物".into();
            let meta = data.stickies.get_mut(&note).unwrap();
            meta.position = Some([-952.5, 87.]);
            meta.size = Some([340., 413.5]);
            meta.tasks.push(Task {
                done: true,
                text: "番茄".into(),
            });
            data.add_text("分享".into(), 0);
            data.hang_sticky(note);
        })
        .unwrap();
        let meta = db.data.stickies[&note].clone();
        drop(db);

        let mut db = Store::open(dir.path().to_owned()).unwrap();
        let item = &db.data.items[0];
        assert_eq!((item.id, item.color), (note, 3));
        assert!(item.star && item.name.is_empty() && item.text == "购物");
        assert_eq!(db.data.stickies[&note], meta);
        assert_eq!(meta.images, [first, second]);
        assert_eq!(db.sticky_image(note, first, false).unwrap(), full);
        assert_eq!(
            db.sticky_image(note, first, true).unwrap().dimensions(),
            (560, 280)
        );
        db.change(|data| {
            data.stickies
                .get_mut(&note)
                .unwrap()
                .images
                .retain(|&id| id != first)
        })
        .unwrap();
        assert!(
            db.sticky_paths(note, first)
                .iter()
                .all(|path| !path.exists())
        );
        assert!(db.sticky_image(note, first, false).is_err());
        assert!(db.sticky_image(note, second, true).is_ok());
        db.change(|data| data.items.retain(|item| item.id != note))
            .unwrap();
        assert!(db.data.stickies.is_empty());
        assert!(
            db.sticky_paths(note, second)
                .iter()
                .all(|path| !path.exists())
        );
        assert_eq!(db.data.items[0].text, "分享");
    }

    #[test]
    fn attachment_ids_avoid_orphans_and_limits_are_per_note() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        let image = RgbaImage::new(9, 12);
        let note = db.data.create_sticky();
        let orphan = db.data.next_id;
        let path = &db.sticky_paths(note, orphan)[0];
        fs::write(path, b"preserve").unwrap();
        assert!(db.sticky_image(note, orphan, false).is_err());
        assert!(db.attach_sticky(note, &RgbaImage::new(0, 0)).is_err());
        assert!(db.attach_sticky(orphan, &image).is_err());
        let first = db.attach_sticky(note, &image).unwrap();
        assert_ne!(first, orphan);
        db.data.next_id = first;
        for _ in 1..StickyData::MAX_IMAGES {
            assert_ne!(db.attach_sticky(note, &image).unwrap(), first);
        }
        assert!(db.attach_sticky(note, &image).is_err());
        assert_eq!(db.data.stickies[&note].images.len(), 6);
        db.data.next_id = u64::MAX;
        let other = db.data.create_sticky();
        assert_ne!(other, note);
        assert!(db.sticky_image(other, first, false).is_err());
        db.attach_sticky(other, &image).unwrap();
        db.change(|data| data.items.clear()).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"preserve");
    }

    #[test]
    fn failed_index_write_rolls_back_new_files_and_preserves_old_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().to_owned()).unwrap();
        let note = db.data.create_sticky();
        let image = RgbaImage::new(9, 12);
        let saved = db.attach_sticky(note, &image).unwrap();
        let index = dir.path().join("history.json");
        fs::rename(&index, dir.path().join("backup.json")).unwrap();
        fs::create_dir(index).unwrap();
        let next = db.data.next_id;
        assert!(db.attach_sticky(note, &image).is_err());
        assert!(
            db.sticky_paths(note, next)
                .iter()
                .all(|path| !path.exists())
        );
        assert!(db.change(|data| data.items.clear()).is_err());
        assert_eq!(db.data.next_id, next);
        assert_eq!(db.data.stickies[&note].images, [saved]);
        assert_eq!(db.sticky_image(note, saved, false).unwrap(), image);
    }
}
