//! Hide cards immediately, but keep them in the durable index until expiry.
//! A crash during the grace period behaves like Undo, including newer clips.
use super::*;

#[derive(Default)]
pub(super) struct Sweep {
    items: Vec<Item>,
    stickies: BTreeMap<u64, StickyData>,
}

// Only generated paths can be queued. File references never enter this list.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) enum Asset {
    Photo(u64),
    Attachment(u64, u64),
}

impl Asset {
    pub(super) fn owns(self, id: u64) -> bool {
        match self {
            Self::Photo(photo) => id == photo,
            Self::Attachment(note, image) => id == note || id == image,
        }
    }
}

impl Library {
    fn queue_removed_photos(&mut self, items: &[Item]) {
        for item in items {
            if item.kind.image() && !item.sample && self.find(item.id).is_none() {
                self.pending_cleanup.push(Asset::Photo(item.id));
            }
        }
    }
}

impl Store {
    pub fn swept(&self) -> usize {
        self.sweep.items.len()
    }

    pub fn swept_item(&self, id: u64) -> Option<&Item> {
        self.sweep.items.iter().find(|item| item.id == id)
    }

    pub fn swept_sticky(&self, id: u64) -> Option<&StickyData> {
        self.sweep.stickies.get(&id)
    }

    fn check_sweep_ids(&self, data: &Library) -> io::Result<()> {
        if data
            .items
            .iter()
            .any(|item| self.data.swept_ids.contains(&item.id))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "新记录与待恢复的记录编号冲突",
            ));
        }
        Ok(())
    }

    /// A second sweep before expiry extends the same undo batch.
    pub fn sweep(&mut self) -> io::Result<usize> {
        self.check_sweep_ids(&self.data)?;
        let data = &mut self.data;
        let (keep, mut taken): (Vec<_>, Vec<_>) = std::mem::take(&mut data.items)
            .into_iter()
            .partition(|item| {
                item.kind == Kind::Sticky
                    && data.stickies.get(&item.id).is_some_and(|note| note.desktop)
            });
        data.items = keep;
        let count = taken.len();
        if count != 0 {
            for item in &taken {
                data.swept_ids.insert(item.id);
                if let Some(note) = data.stickies.remove(&item.id) {
                    data.swept_ids.extend(&note.images);
                    self.sweep.stickies.insert(item.id, note);
                }
            }
            taken.append(&mut self.sweep.items);
            self.sweep.items = taken;
        }
        Ok(count)
    }

    /// Do not clone large clipboard strings on every interim settings change.
    /// Put the hidden records back in memory even when writing the index fails.
    pub(super) fn write_with_sweep(&mut self, next: &mut Library) -> io::Result<()> {
        if self.swept() == 0 {
            return self.write_index(next);
        }
        self.check_sweep_ids(next)?;
        let visible = next.items.len();
        next.items.append(&mut self.sweep.items);
        next.stickies.append(&mut self.sweep.stickies);
        let result = self.write_index(next);
        self.sweep.items.extend(next.items.drain(visible..));
        for item in &self.sweep.items {
            if let Some(note) = next.stickies.remove(&item.id) {
                self.sweep.stickies.insert(item.id, note);
            }
        }
        result
    }

    pub fn undo_sweep(&mut self) -> io::Result<()> {
        if self.swept() == 0 {
            return Ok(());
        }
        self.check_sweep_ids(&self.data)?;
        // These records are still in history.json. Restore them immediately
        // even if a full disk prevented the final deletion from committing.
        self.data.items.append(&mut self.sweep.items);
        self.data.stickies.append(&mut self.sweep.stickies);
        self.data.swept_ids.clear();
        self.trim_restored()?;
        self.retry_cleanup()
    }

    pub fn finish_sweep(&mut self) -> io::Result<()> {
        if self.swept() == 0 {
            return self.retry_cleanup();
        }
        self.check_sweep_ids(&self.data)?;
        let mut next = self.data.clone();
        next.swept_ids.clear();
        next.queue_removed_photos(&self.sweep.items);
        for (&id, note) in &self.sweep.stickies {
            if !next.stickies.contains_key(&id) {
                next.pending_cleanup
                    .extend(note.images.iter().map(|&img| Asset::Attachment(id, img)));
            }
        }
        // The first durable edit commits the operation and the cleanup list
        // together. Until it succeeds neither the undo batch nor files change.
        self.write_index(&next)?;
        self.data = next;
        self.sweep = Sweep::default();
        self.retry_cleanup()
    }

    fn retry_cleanup(&mut self) -> io::Result<()> {
        if self.data.pending_cleanup.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut self.data.pending_cleanup);
        let mut failed = None;
        for &asset in &pending {
            let paths = match asset {
                Asset::Photo(id) if self.data.find(id).is_none() => self.paths(id),
                Asset::Attachment(note, image) if self.data.find(note).is_none() => {
                    self.sticky_paths(note, image)
                }
                _ => continue,
            };
            let mut retry = false;
            for path in paths {
                if let Err(error) = fs::remove_file(path)
                    && error.kind() != io::ErrorKind::NotFound
                {
                    failed.get_or_insert(error);
                    retry = true;
                }
            }
            if retry {
                self.data.pending_cleanup.push(asset);
            }
        }
        if self.data.pending_cleanup.len() != pending.len()
            && let Err(error) = self.write_index(&self.data)
        {
            self.data.pending_cleanup = pending;
            return Err(error);
        }
        failed.map_or(Ok(()), Err)
    }

    fn trim_restored(&mut self) -> io::Result<()> {
        // Interim edits preserve every hidden clip. Restoring them can
        // evict an old, unstarred photo at the ordinary history limit.
        if self
            .data
            .items
            .iter()
            .filter(|item| item.counts_toward_limit())
            .nth(Library::LIMIT)
            .is_some()
        {
            let mut next = self.data.clone();
            next.prune();
            next.queue_removed_photos(&self.data.items);
            self.write_index(&next)?;
            self.data = next;
        }
        Ok(())
    }

    pub(super) fn recover_sweep(&mut self) {
        // A locked image must not prevent launching the app. Its ID stays
        // reserved for another attempt even if the user changes settings.
        let _ = self.trim_restored();
        let _ = self.retry_cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(db: &Store) -> Vec<u64> {
        db.data.items.iter().map(|item| item.id).collect()
    }

    fn note(db: &mut Store, desktop: bool) -> (u64, u64) {
        let id = db.data.create_sticky();
        let image = db.attach_sticky(id, &RgbaImage::new(12, 11)).unwrap();
        db.change(|data| {
            let sticky = data.stickies.get_mut(&id).unwrap();
            sticky.pinned = true;
            sticky.tasks.push(Task {
                text: "清单".into(),
                done: false,
            });
            if !desktop {
                data.hang_sticky(id);
            }
        })
        .unwrap();
        (id, image)
    }

    #[test]
    fn undo_restores_hidden_cards_in_order_after_new_clips_preserving_desktop_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().into()).unwrap();
        let sample = db.data.push(Kind::Shot, "示例".into(), String::new(), 0);
        db.data.get_mut(sample).unwrap().sample = true;
        db.data.add_text("重复复制".into(), 2);
        db.data.items[0].star = true;
        let (hung, image) = note(&mut db, false);
        let hidden = ids(&db);
        let (open, open_image) = note(&mut db, true);
        let index = dir.path().join("history.json");
        let before = fs::read(&index).unwrap();
        assert_eq!(db.sweep().unwrap(), 3);
        assert_eq!(db.sweep().unwrap(), 0);
        assert_eq!(db.swept(), 3);
        assert_eq!(ids(&db), [open]);
        assert_eq!(fs::read(&index).unwrap(), before);
        assert!(db.swept_item(sample).unwrap().sample);
        assert!(db.image(sample, true).is_ok());
        assert!(db.swept_sticky(hung).unwrap().pinned);
        assert!(db.sticky_image(hung, image, true).is_ok());
        assert!(db.attach_sticky(hung, &RgbaImage::new(3, 4)).is_err());
        db.change(|data| {
            data.stickies.get_mut(&open).unwrap().tasks[0].done = true;
            data.desktop_on_top = true;
            data.add_text("重复复制".into(), 1);
        })
        .unwrap();
        let mut expected = ids(&db);
        expected.extend(hidden);
        db.undo_sweep().unwrap();
        db.undo_sweep().unwrap();
        assert_eq!(ids(&db), expected);
        assert_eq!(db.swept(), 0);
        drop(db);
        let db = Store::open(dir.path().into()).unwrap();
        assert_eq!(ids(&db), expected);
        assert!(db.data.desktop_on_top && db.data.stickies[&open].tasks[0].done);
        assert!(db.data.items[3].star);
        assert!(db.sticky_image(open, open_image, false).is_ok());
        assert!(db.sticky_image(hung, image, false).is_ok());
    }

    #[test]
    fn finish_deletes_only_managed_files_once_and_never_reuses_a_reserved_id() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().into()).unwrap();
        let folder = dir.path().join("原文件夹");
        fs::create_dir(&folder).unwrap();
        let source = folder.join("原始文件.txt");
        fs::write(&source, b"untouched").unwrap();
        assert_eq!(db.data.add_files(&[folder, source.clone()]), 2);
        let old = db
            .add_image(&RgbaImage::new(9, 5), Kind::Shot, String::new())
            .unwrap();
        let (hung, image) = note(&mut db, false);
        let (open, kept) = note(&mut db, true);
        assert_eq!(db.sweep().unwrap(), 4);
        db.change(|data| data.add_text("新复制".into(), 2)).unwrap();
        assert_eq!(db.sweep().unwrap(), 1);
        assert_eq!(db.swept(), 5);
        db.data.next_id = old;
        let new = db
            .add_image(&RgbaImage::new(7, 8), Kind::Image, String::new())
            .unwrap();
        assert_ne!(new, old);
        assert_eq!(db.image(old, false).unwrap().dimensions(), (9, 5));
        assert!(db.sticky_image(hung, image, true).is_ok());
        db.finish_sweep().unwrap();
        db.finish_sweep().unwrap();
        db.undo_sweep().unwrap();
        assert_eq!(db.swept(), 0);
        assert!(db.paths(old).iter().all(|p| !p.exists()));
        assert!(db.sticky_paths(hung, image).iter().all(|p| !p.exists()));
        drop(db);
        let db = Store::open(dir.path().into()).unwrap();
        assert_eq!(ids(&db), [new, open]);
        assert!(db.sticky_image(open, kept, true).is_ok());
        assert_eq!(db.image(new, false).unwrap().dimensions(), (7, 8));
        assert_eq!(fs::read(source).unwrap(), b"untouched");
        assert!(db.data.pending_cleanup.is_empty());
    }

    #[test]
    fn failed_index_write_keeps_undo_and_every_attachment_available() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().into()).unwrap();
        let (id, image) = note(&mut db, false);
        db.sweep().unwrap();
        let index = dir.path().join("history.json");
        let backup = dir.path().join("backup.json");
        fs::rename(&index, &backup).unwrap();
        fs::create_dir(&index).unwrap();
        assert!(
            db.change(|data| data.add_text("写入失败".into(), 0))
                .is_err()
        );
        assert!(db.finish_sweep().is_err());
        assert_eq!(db.swept(), 1);
        assert!(db.data.items.is_empty());
        assert!(db.sticky_image(id, image, true).is_ok());
        db.undo_sweep().unwrap();
        assert_eq!(ids(&db), [id]);
        assert_eq!(db.swept(), 0);
        fs::remove_dir(&index).unwrap();
        fs::rename(backup, index).unwrap();
        assert!(db.sticky_image(id, image, false).is_ok());
    }

    #[test]
    fn failed_delete_keeps_only_numeric_cleanup_ids_and_retries_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().into()).unwrap();
        let (id, image) = note(&mut db, false);
        let [file, thumb] = db.sticky_paths(id, image);
        db.sweep().unwrap();
        // A directory in place of a file gives a deterministic unlink error
        // on all supported platforms, even when the test runs as root.
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(db.finish_sweep().is_err());
        assert!(file.is_dir() && !thumb.exists());
        assert_eq!(db.swept(), 0);
        db.change(|data| data.add_text("保留新记录".into(), 1))
            .unwrap();
        let contents = fs::read_to_string(dir.path().join("history.json")).unwrap();
        assert!(contents.contains("pending_cleanup") && !contents.contains("清单"));
        drop(db);
        fs::remove_dir(&file).unwrap();
        fs::write(&file, b"unlocked").unwrap();
        let db = Store::open(dir.path().into()).unwrap();
        assert!(!file.exists() && db.data.pending_cleanup.is_empty());
        assert_eq!(db.data.items[0].text, "保留新记录");
    }

    #[test]
    fn undo_and_crash_recovery_both_apply_normal_retention_after_new_copies() {
        for crash in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut db = Store::open(dir.path().into()).unwrap();
            let photo = db
                .add_image(&RgbaImage::new(5, 7), Kind::Image, String::new())
                .unwrap();
            let (hung, image) = note(&mut db, false);
            db.change(|data| {
                data.add_text("收藏".into(), 0);
                data.items[0].star = true;
                for n in 1..Library::LIMIT {
                    data.add_text(format!("旧记录{n}"), 2);
                }
            })
            .unwrap();
            assert_eq!(db.sweep().unwrap(), Library::LIMIT + 2);
            db.change(|data| data.add_text("新记录".into(), 3)).unwrap();
            assert!(db.paths(photo).iter().all(|p| p.exists()));
            if !crash {
                db.undo_sweep().unwrap();
            }
            drop(db);
            let db = Store::open(dir.path().into()).unwrap();
            assert_eq!(db.data.items.len(), Library::LIMIT + 2);
            assert_eq!(db.data.items[0].text, "新记录");
            assert!(db.data.items[Library::LIMIT].star);
            assert_eq!(db.data.items.last().unwrap().id, hung);
            assert!(db.sticky_image(hung, image, true).is_ok());
            assert!(db.paths(photo).iter().all(|p| !p.exists()));
        }
    }
}
