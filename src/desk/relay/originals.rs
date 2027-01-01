//! The relay bag keeps the identity of each selected item. Only inspect the
//! filesystem when adding or exporting, and never keep a drive open between them.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    volume: u64,
    file: u128,
    // A deleted inode may be recycled. Creation time, where available,
    // distinguishes generations without rejecting ordinary in-place edits.
    created: Option<SystemTime>,
    folder: bool,
}

#[cfg(unix)]
fn identify(path: &Path) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;

    let meta = path.symlink_metadata().ok()?;
    (meta.is_file() || meta.is_dir()).then(|| Identity {
        volume: meta.dev(),
        file: meta.ino().into(),
        created: meta.created().ok(),
        folder: meta.is_dir(),
    })
}

#[cfg(windows)]
fn identify(path: &Path) -> Option<Identity> {
    use std::os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FileIdInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
    };

    let handle = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = handle.metadata().ok()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !(meta.is_file() || meta.is_dir())
    {
        return None;
    }
    let mut info = FILE_ID_INFO::default();
    let raw = handle.as_raw_handle();
    // SAFETY: Both calls borrow the same live handle and fill a correctly
    // sized output structure. ReFS needs the full 128-bit identifier.
    let (volume, file) = unsafe {
        if GetFileInformationByHandleEx(
            raw,
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) != 0
        {
            (
                info.VolumeSerialNumber,
                u128::from_le_bytes(info.FileId.Identifier),
            )
        } else {
            // Some removable volumes only supply the legacy file index.
            let mut legacy = BY_HANDLE_FILE_INFORMATION::default();
            if GetFileInformationByHandle(raw, &raw mut legacy) == 0 {
                return None;
            }
            (
                u64::from(legacy.dwVolumeSerialNumber),
                (u128::from(legacy.nFileIndexHigh) << 32) | u128::from(legacy.nFileIndexLow),
            )
        }
    };
    (file != 0).then(|| Identity {
        volume,
        file,
        created: meta.created().ok(),
        folder: meta.is_dir(),
    })
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(['\r', '\n'], " ")
}

fn changed(path: &Path) -> String {
    format!("「{}」原件已变更或不可用，请移除旧项后重新加入", name(path))
}

#[derive(Default)]
pub(super) struct Originals(Vec<(PathBuf, Identity)>);

impl Originals {
    pub(super) fn collect(&mut self, paths: Vec<PathBuf>) -> Result<(), String> {
        let mut known: HashMap<_, _> = self.0.iter().map(|(path, id)| (path, *id)).collect();
        let mut pending = Vec::new();
        for path in &paths {
            let current = identify(path);
            if let Some(previous) = known.get(path) {
                if current != Some(*previous) {
                    return Err(changed(path));
                }
                continue;
            }
            let id = current
                .ok_or_else(|| format!("无法确认「{}」的原件，本批未加入接力袋", name(path)))?;
            known.insert(path, id);
            pending.push((path.clone(), id));
        }
        self.0.extend(pending);
        Ok(())
    }

    pub(super) fn checked(&self) -> Result<Vec<PathBuf>, usize> {
        self.0
            .iter()
            .enumerate()
            .map(|(index, (path, id))| {
                if identify(path) != Some(*id) {
                    return Err(index);
                }
                Ok(path.clone())
            })
            .collect()
    }

    pub(super) fn remove(&mut self, index: usize) {
        if index < self.len() {
            self.0.remove(index);
        }
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn path(&self, index: usize) -> &Path {
        &self.0[index].0
    }

    pub(super) fn is_folder(&self, index: usize) -> bool {
        self.0[index].1.folder
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = &PathBuf> + DoubleEndedIterator {
        self.0.iter().map(|(path, _)| path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn changed_type_stops_the_whole_drag_and_restoring_the_original_recovers_it() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("第一份.pdf");
        let b = dir.path().join("第二份.pdf");
        let saved = dir.path().join("原件");
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"two").unwrap();
        let mut bag = Originals::default();
        bag.collect(vec![a.clone(), b.clone(), a.clone()]).unwrap();
        fs::rename(&b, &saved).unwrap();
        assert!(bag.checked().is_err());
        fs::create_dir(&b).unwrap();
        assert_eq!(bag.checked(), Err(1));
        assert_eq!(bag.iter().collect::<Vec<_>>(), [&a, &b]);
        fs::remove_dir(&b).unwrap();
        fs::rename(saved, &b).unwrap();
        assert_eq!(bag.checked().unwrap(), [a, b]);
    }

    #[test]
    fn same_name_and_type_never_silently_refresh_a_stale_entry() {
        let dir = tempfile::tempdir().unwrap();
        for folder in [false, true] {
            let path = dir.path().join(format!("合同-{folder}"));
            let saved = path.with_extension("saved");
            let create = || {
                if folder {
                    fs::create_dir(&path).unwrap();
                } else {
                    fs::write(&path, b"same contents").unwrap();
                }
            };
            create();
            let mut bag = Originals::default();
            bag.collect(vec![path.clone()]).unwrap();
            fs::rename(&path, &saved).unwrap();
            create();
            assert!(bag.checked().is_err());
            let error = bag.collect(vec![saved.clone(), path.clone()]).unwrap_err();
            assert!(error.contains("移除旧项"));
            assert_eq!(bag.len(), 1);
            assert!(bag.checked().is_err());
            bag.remove(0);
            bag.remove(0);
            assert!(bag.is_empty());
            bag.collect(vec![path.clone()]).unwrap();
            assert_eq!(bag.checked().unwrap(), [path]);
            assert!(saved.exists());
        }
    }

    #[test]
    fn in_place_edits_and_new_directory_contents_keep_the_selection_valid() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("资料");
        let file = dir.path().join("说明.txt");
        fs::create_dir(&folder).unwrap();
        fs::write(&file, b"draft").unwrap();
        let mut bag = Originals::default();
        bag.collect(vec![file.clone(), folder.clone()]).unwrap();
        fs::write(&file, b"final").unwrap();
        fs::write(folder.join("photo.png"), b"image").unwrap();
        assert_eq!(bag.checked().unwrap(), [file, folder]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_back_to_the_original_cannot_replace_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("summary");
        let saved = dir.path().join("old");
        fs::write(&path, b"data").unwrap();
        let mut bag = Originals::default();
        bag.collect(vec![path.clone()]).unwrap();
        fs::rename(&path, &saved).unwrap();
        std::os::unix::fs::symlink(&saved, &path).unwrap();
        assert!(bag.checked().is_err());
        let mut empty = Originals::default();
        assert!(empty.collect(vec![saved, path]).is_err());
        assert!(empty.is_empty());
    }
}
