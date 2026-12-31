//! A card owns references, never the files. The first exclusion freezes an
//! allow-list of the entries shown, not a deny-list of items to skip next time.
use super::*;
use std::sync::Arc;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Manifest {
    pub origin: Option<PathBuf>,
    pub entries: Vec<Member>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Member {
    pub path: PathBuf,
    pub folder: bool,
}

impl Member {
    pub fn name(&self) -> &str {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("未知文件")
    }

    pub fn checked(&self, origin: Option<&Path>) -> Result<PathBuf, String> {
        // Don't accidentally send the parent, follow a substituted symlink,
        // or pass a directory where the user picked a single file.
        if origin.map_or(!self.folder, |root| self.path.parent() == Some(root))
            && self.path.symlink_metadata().is_ok_and(|m| !m.is_symlink())
            && self
                .path
                .to_str()
                .and_then(local_reference)
                .is_some_and(|(_, folder)| folder == self.folder)
        {
            Ok(self.path.clone())
        } else {
            Err(format!("「{}」不可用，请检查原件或从卡片移除", self.name()))
        }
    }
}

impl Manifest {
    pub fn scan(dir: PathBuf) -> Result<Self, String> {
        let Some((_, true)) = dir.to_str().and_then(local_reference) else {
            return Err("原文件夹已移动或无法访问".into());
        };
        let mut entries = fs::read_dir(&dir)
            .and_then(|iter| {
                iter.map(|entry| {
                    let entry = entry?;
                    let path = entry.path();
                    if path.to_str().is_none() {
                        return Err(io::Error::other("无法识别文件名"));
                    }
                    Ok(Member {
                        folder: entry.file_type()?.is_dir(),
                        path,
                    })
                })
                .collect::<io::Result<Vec<_>>>()
            })
            .map_err(|e| format!("无法完整读取文件夹 · {e}"))?;
        entries.sort_unstable_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.path.cmp(&b.path)));
        Ok(Self {
            origin: Some(dir),
            entries,
        })
    }

    fn group_name(&self) -> String {
        let names = self
            .entries
            .iter()
            .take(3)
            .map(Member::name)
            .collect::<Vec<_>>()
            .join("、");
        match self.entries.len() {
            0 => "空文件组".into(),
            n @ 1..=3 => format!("{names} · {n} 个文件"),
            n => format!("{names} 等 {n} 个文件"),
        }
    }
}

impl Library {
    pub(crate) fn collection_paths(&self, id: u64) -> Result<Option<Vec<PathBuf>>, String> {
        let item = self.find(id).ok_or("卡片已移除")?;
        let Some(list) = &item.collection else {
            return Ok(None);
        };
        if list.entries.is_empty() {
            return Err("这张卡片里没有可用文件".into());
        }
        list.entries
            .iter()
            .map(|m| m.checked(list.origin.as_deref()))
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    pub(crate) fn remove_member(
        &mut self,
        id: u64,
        snapshot: &Arc<Manifest>,
        index: usize,
    ) -> Result<(), String> {
        let item = self.get_mut(id).ok_or("卡片已移除")?;
        let same = match &item.collection {
            Some(list) => Arc::ptr_eq(list, snapshot),
            None => item.is_folder() && snapshot.origin.as_deref() == Some(Path::new(&item.text)),
        };
        if !same || index >= snapshot.entries.len() {
            return Err("清单已更改，请重新展开".into());
        }
        let mut list = (**snapshot).clone();
        list.entries.remove(index);
        if list.origin.is_none() {
            item.name = list.group_name();
        }
        // Even older single-file export paths must fail closed.
        item.text.clear();
        item.collection = Some(Arc::new(list));
        Ok(())
    }

    fn converted(&mut self, paths: Vec<PathBuf>) -> Result<u64, String> {
        let mut seen = BTreeSet::new();
        let entries = paths
            .into_iter()
            .filter(|p| seen.insert(p.clone()))
            .map(|path| {
                let entry = Member {
                    path,
                    folder: false,
                };
                entry.checked(None)?;
                Ok(entry)
            })
            .collect::<Result<Vec<_>, String>>()?;
        match entries.as_slice() {
            [] => return Err("没有转换结果".into()),
            [entry] => {
                let path = entry.path.to_str().ok_or("无法识别文件名")?;
                let id = self.add_file(path);
                return (id != 0 && !self.items[0].folder)
                    .then_some(id)
                    .ok_or_else(|| "转换结果已不可用".into());
            }
            _ => (),
        }
        let list = Manifest {
            origin: None,
            entries,
        };
        if let Some(idx) = self
            .items
            .iter()
            .position(|i| i.collection.as_deref() == Some(&list))
        {
            let mut item = self.items.remove(idx);
            item.created = now();
            let id = item.id;
            self.items.insert(0, item);
            Ok(id)
        } else {
            let id = self.push(Kind::File, list.group_name(), String::new(), 0);
            self.items[0].folder = true;
            self.items[0].collection = Some(Arc::new(list));
            Ok(id)
        }
    }
}

impl Store {
    pub(crate) fn record_results(&mut self, paths: Vec<PathBuf>) -> Result<(), String> {
        let mut data = self.data.clone();
        data.converted(paths)?;
        self.commit(data)
            .map_err(|e| format!("无法保存转换记录 · {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(root: &Path, name: &str) -> PathBuf {
        let path = root.join(name);
        fs::write(&path, name.as_bytes()).unwrap();
        path
    }

    #[test]
    fn exclusion_freezes_visible_members_across_restart_and_repeat_drop() {
        let root = tempfile::tempdir().unwrap();
        let index = root.path().join("index");
        let folder = root.path().join("资料 #1");
        fs::create_dir(&folder).unwrap();
        let mut store = Store::open(index.clone()).unwrap();
        let id = store.data.add_file(folder.to_str().unwrap());
        assert_eq!(store.export(id).unwrap().path(), folder);
        assert_eq!(store.data.collection_paths(id), Ok(None));
        assert!(Manifest::scan(folder.clone()).unwrap().entries.is_empty());
        let kept = file(&folder, "a.m4a");
        let excluded = file(&folder, "b.png");
        let snapshot = Arc::new(Manifest::scan(folder.clone()).unwrap());
        let later = file(&folder, "c.log");
        store
            .change(|data| data.remove_member(id, &snapshot, 1).unwrap())
            .unwrap();
        assert!(store.data.remove_member(id, &snapshot, 0).is_err());
        drop(store);
        let mut store = Store::open(index).unwrap();
        assert_eq!(store.data.add_file(folder.to_str().unwrap()), id);
        assert_eq!(store.data.items.len(), 1);
        assert_eq!(
            store.data.collection_paths(id),
            Ok(Some(vec![kept.clone()]))
        );
        assert!(store.drag(id).is_err());
        let frozen = store.data.find(id).unwrap().collection.clone().unwrap();
        store
            .change(|data| data.remove_member(id, &frozen, 0).unwrap())
            .unwrap();
        assert!(store.data.collection_paths(id).is_err());
        assert!(store.export(id).is_err());
        store.change(|data| data.items.clear()).unwrap();
        assert!(store.data.collection_paths(id).is_err());
        for f in [kept, excluded, later] {
            assert_eq!(
                fs::read_to_string(&f).unwrap(),
                f.file_name().unwrap().to_str().unwrap()
            );
        }
    }

    #[test]
    fn converted_files_keep_order_group_and_real_originals() {
        let root = tempfile::tempdir().unwrap();
        let index = root.path().join("index");
        let mut store = Store::open(index.clone()).unwrap();
        let other = root.path().join("另一目录");
        fs::create_dir(&other).unwrap();
        let single = file(root.path(), "片头.png");
        store
            .record_results(vec![single.clone(), single.clone()])
            .unwrap();
        let item = &store.data.items[0];
        assert_eq!(item.kind, Kind::File);
        assert!(!item.is_folder());
        assert_eq!(store.export(item.id).unwrap().path(), single);
        let paths = vec![
            single,
            file(&other, "片头.png"),
            file(&other, "A.wav"),
            file(root.path(), "B.mov"),
        ];
        for _ in 0..2 {
            store.record_results(paths.clone()).unwrap();
        }
        assert_eq!(store.data.items.len(), 2);
        let group = &store.data.items[0];
        assert_eq!(group.name, "片头.png、片头.png、A.wav 等 4 个文件");
        assert!(group.matches("b.mov"));
        let id = group.id;
        let old = group.collection.clone().unwrap();
        assert_eq!(store.data.collection_paths(id), Ok(Some(paths.clone())));
        store
            .change(|data| data.remove_member(id, &old, 0).unwrap())
            .unwrap();
        drop(store);
        let mut store = Store::open(index).unwrap();
        assert_eq!(
            store.data.collection_paths(id),
            Ok(Some(paths[1..].to_vec()))
        );
        assert!(store.drag(id).is_err());
        store.change(|data| data.items.clear()).unwrap();
        assert!(paths.iter().all(|p| p.is_file()));
    }

    #[test]
    fn no_partial_export_or_directory_substitution_when_a_file_disappears() {
        let root = tempfile::tempdir().unwrap();
        let a = file(root.path(), "a");
        let b = file(root.path(), "b");
        let mut store = Store::open(root.path().join("index")).unwrap();
        store.record_results(vec![a.clone(), b.clone()]).unwrap();
        let id = store.data.items[0].id;
        fs::rename(&b, root.path().join("moved")).unwrap();
        assert!(store.data.collection_paths(id).is_err());
        assert!(store.record_results(vec![a.clone(), b.clone()]).is_err());
        assert_eq!(store.data.items.len(), 1);
        fs::create_dir(&b).unwrap();
        assert!(store.data.collection_paths(id).is_err());
        let list = store.data.items[0].collection.clone().unwrap();
        store
            .change(|data| data.remove_member(id, &list, 1).unwrap())
            .unwrap();
        assert_eq!(store.data.collection_paths(id), Ok(Some(vec![a])));
    }
}
