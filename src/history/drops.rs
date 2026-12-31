//! Desktop drops can outlive neither a screenshot thumbnail nor its temporary
//! URL. Hold the bytes or an open file immediately. Decode and stage a single
//! image at a time off the event thread, then publish the batch in one edit.
use super::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::{
    collections::HashSet,
    io::{BufRead, Cursor, Seek},
    sync::Arc,
};
use tempfile::TempPath;

enum Source {
    File(String),
    Image(String, fs::File),
    Bytes(String, Arc<[u8]>),
}

pub(crate) struct Batch(Vec<Source>);

pub(crate) struct Prepared(Vec<Entry>);

enum Entry {
    File(String),
    Picture(Kind, String, [TempPath; 2]),
}

fn supported(path: &Path) -> bool {
    path.extension().is_none_or(|ext| {
        ["jpg", "jpeg", "png", "jfif"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

fn picture_kind(name: &str) -> Kind {
    let stem = name.trim_start_matches('.').to_ascii_lowercase();
    if [
        "截屏",
        "截图",
        "螢幕截圖",
        "屏幕截图",
        "screenshot",
        "screen shot",
        "screen capture",
    ]
    .iter()
    .any(|s| stem.starts_with(s))
    {
        Kind::Shot
    } else {
        Kind::Image
    }
}

impl Batch {
    pub fn new(files: Vec<egui::DroppedFile>) -> Self {
        let mut seen = HashSet::new();
        let mut sources = vec![];
        for file in files.into_iter().take(Library::LIMIT) {
            let name = file
                .path
                .as_deref()
                .unwrap_or_else(|| Path::new(&file.name))
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let reference = file
                .path
                .as_deref()
                .and_then(Path::to_str)
                .and_then(local_reference);
            // A file manager may also supply preview bytes. Keep the
            // original path for a document or a folder (even "album.png").
            if let Some(bytes) = file.bytes
                && reference.is_none_or(|(path, folder)| !folder && supported(path))
            {
                // A provider may remove its temporary path immediately after
                // the drop. Its supplied data takes precedence over that URL.
                sources.push(Source::Bytes(name, bytes));
                continue;
            }
            let Some((path, folder)) = reference else {
                continue;
            };
            if !seen.insert(path.to_owned()) {
                continue;
            }
            if !folder
                && supported(path)
                && let Ok(input) = fs::File::open(path)
            {
                sources.push(Source::Image(path.to_string_lossy().into_owned(), input));
            } else {
                sources.push(Source::File(path.to_string_lossy().into_owned()));
            }
        }
        Self(sources)
    }

    pub fn prepare(self, dir: &Path) -> io::Result<Prepared> {
        let mut entries = vec![];
        for data in self.0 {
            let entry = match data {
                Source::File(path) => Entry::File(path),
                Source::Image(path, input) => {
                    let name = Path::new(&path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    match picture(io::BufReader::new(input), name, dir)? {
                        Some(image) => image,
                        // An unsupported local document remains usable as a file.
                        None => Entry::File(path),
                    }
                }
                Source::Bytes(name, bytes) => {
                    let Some(image) = picture(Cursor::new(bytes), name, dir)? else {
                        continue;
                    };
                    image
                }
            };
            entries.push(entry);
        }
        Ok(Prepared(entries))
    }
}

fn picture(input: impl BufRead + Seek, name: String, dir: &Path) -> io::Result<Option<Entry>> {
    let reader = ImageReader::new(input).with_guessed_format()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Ok(None);
    }
    let Ok(mut decoder) = reader.into_decoder() else {
        return Ok(None);
    };
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 50_000_000 {
        return Ok(None);
    }
    let orientation = decoder.orientation().ok();
    let Ok(mut decoded) = DynamicImage::from_decoder(decoder) else {
        return Ok(None);
    };
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    let rgba = decoded.into_rgba8();
    let stage = |image: &RgbaImage| -> io::Result<TempPath> {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        write_png(image, &mut file)?;
        file.flush()?;
        Ok(file.into_temp_path())
    };
    let pair = [stage(&rgba)?, stage(&thumbnail(&rgba))?];
    Ok(Some(Entry::Picture(picture_kind(&name), name, pair)))
}

impl Store {
    pub fn drop_directory(&self) -> PathBuf {
        self.root.clone()
    }

    pub fn accept_drop(&mut self, batch: Prepared) -> io::Result<Vec<u64>> {
        if batch.0.is_empty() {
            return Ok(vec![]);
        }
        // IDs are assigned here. Clipboard changes during decoding cannot
        // collide with this batch or be overwritten by an old history index.
        let mut next = self.data.clone();
        let mut added = vec![];
        let mut ids = vec![];
        let result = (|| {
            for entry in batch.0.into_iter().rev() {
                let id = match entry {
                    Entry::File(path) => next.add_file(&path),
                    Entry::Picture(kind, name, files) => {
                        let id = next.push(kind, name, String::new(), 0);
                        for (tmp, path) in files.into_iter().zip(self.paths(id)) {
                            tmp.persist(&path)?;
                            added.push((id, path));
                        }
                        id
                    }
                };
                if id != 0 {
                    ids.push(id);
                }
            }
            self.commit(next)
        })();
        if result.is_err() {
            for (id, path) in added {
                if self.data.find(id).is_none() {
                    let _ = fs::remove_file(path);
                }
            }
        }
        ids.reverse();
        result.map(|()| ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::DroppedFile;

    fn at(path: &Path) -> DroppedFile {
        DroppedFile {
            path: Some(path.into()),
            ..Default::default()
        }
    }

    #[test]
    fn screenshot_survives_file_removal_and_relaunch_including_alpha_and_export() {
        let root = tempfile::tempdir().unwrap();
        let shot = root.path().join("截屏 2026-12-30 12.59.08.png");
        let image = RgbaImage::from_fn(568, 37, |x, y| image::Rgba([x as u8, y as u8, 40, 135]));
        save_png(&image, &shot).unwrap();
        let db = root.path().join("store");
        let mut store = Store::open(db.clone()).unwrap();
        let batch = Batch::new(vec![at(&shot)]);
        fs::remove_file(shot).unwrap();
        let prepared = batch.prepare(&db).unwrap();
        store
            .change(|data| data.add_text("meanwhile".into(), 2))
            .unwrap();
        let ids = store.accept_drop(prepared).unwrap();
        drop(store);
        let store = Store::open(db).unwrap();
        assert_eq!(store.data.items[1].text, "meanwhile");
        let id = ids[0];
        assert_eq!(store.data.items[0].id, id);
        assert_eq!(store.data.items[0].kind, Kind::Shot);
        assert!(store.data.items[0].text.is_empty());
        assert_eq!(store.image(id, false).unwrap(), image);
        assert!(store.image(id, true).unwrap().width() < image.width());
        let copy = store.export(id).unwrap();
        assert_eq!(image::open(copy.path()).unwrap().into_rgba8(), image);
    }

    #[test]
    fn utf8_attachment_and_its_copied_text_remain_distinct_after_restart() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let doc = temp.path().join("晾剪 拍摄清单 01.txt");
        let contents = "  早上 🌈\n\n\t湖边空镜\r\n下一行\n";
        fs::write(&doc, contents).unwrap();
        let mut store = Store::open(root.clone()).unwrap();
        let batch = Batch::new(vec![at(&doc)]);
        let id = store
            .accept_drop(batch.prepare(&store.drop_directory()).unwrap())
            .unwrap()[0];
        store
            .change(|data| data.add_text(contents.into(), 0))
            .unwrap();
        let text_id = store.data.items[0].id;
        drop(store);
        let store = Store::open(root.clone()).unwrap();
        for _ in 0..2 {
            assert!(matches!(store.drag(id), Ok(Drag::File(Export::Original(p))) if p == doc));
            assert!(matches!(store.drag(text_id), Ok(Drag::Text(s)) if s == contents));
        }
        assert_eq!(fs::read_to_string(&doc).unwrap(), contents);
        assert!(!root.join("outgoing").exists());
        fs::rename(&doc, temp.path().join("moved.txt")).unwrap();
        assert!(store.drag(id).is_err());
        assert!(matches!(store.drag(text_id), Ok(Drag::Text(s)) if s == contents));
    }

    #[test]
    fn document_drop_keeps_original_even_with_preview_or_non_utf8_content() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().join("db")).unwrap();
        let doc = root.path().join("旅行 计划.txt");
        fs::write(&doc, b"\xff\xfe\x00").unwrap();
        let mut file = at(&doc);
        file.bytes = Some(Arc::from(
            &include_bytes!("../../assets/samples/chart.png")[..],
        ));
        let batch = Batch::new(vec![file, at(&doc)]);
        let ids = store
            .accept_drop(batch.prepare(&store.drop_directory()).unwrap())
            .unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(store.data.items[0].kind, Kind::File);
        let Drag::File(Export::Original(path)) = store.drag(ids[0]).unwrap() else {
            panic!("expected document")
        };
        assert_eq!(path, doc);
        assert_eq!(fs::read(&doc).unwrap(), b"\xff\xfe\x00");
        store.data.add_text(doc.to_str().unwrap().to_owned(), 0);
        assert!(
            matches!(store.drag(store.data.items[0].id),Ok(Drag::Text(text)) if text==doc.to_str().unwrap())
        );
    }

    #[test]
    fn mixed_drop_preserves_order_and_prefers_bytes_even_for_a_vanished_path() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().to_owned()).unwrap();
        let pdf = root.path().join("notes.pdf");
        fs::write(&pdf, b"doc").unwrap();
        let bytes = |name: &str, data: &'static [u8]| DroppedFile {
            name: name.into(),
            bytes: Some(Arc::from(data)),
            ..Default::default()
        };
        let mut shot = bytes("", include_bytes!("../../assets/samples/chart.png"));
        shot.path = Some(root.path().join("Screenshot 01.png"));
        let batch = Batch::new(vec![
            bytes("cat.jpg", include_bytes!("../../assets/samples/cat.jpg")),
            at(&pdf),
            at(&pdf),
            shot,
            bytes("broken.png", b"bad"),
            at(root.path()),
            at(&root.path().join("missing.png")),
        ]);
        let ids = store
            .accept_drop(batch.prepare(root.path()).unwrap())
            .unwrap();
        let kinds: Vec<_> = ids
            .iter()
            .map(|&id| store.data.find(id).unwrap().kind)
            .collect();
        assert_eq!(kinds, [Kind::Image, Kind::File, Kind::Shot, Kind::File]);
        assert_eq!(
            ids,
            store
                .data
                .items
                .iter()
                .take(4)
                .map(|i| i.id)
                .collect::<Vec<_>>()
        );
        assert_eq!(store.export(ids[1]).unwrap().path(), pdf);
        assert!(store.data.find(ids[3]).unwrap().is_folder());
        assert_eq!(store.export(ids[3]).unwrap().path(), root.path());
        assert!(store.image(ids[0], false).is_ok() && store.image(ids[2], true).is_ok());
    }

    #[test]
    fn directory_with_picture_extension_and_preview_remains_one_reference() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("素材.png");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("child.txt"), b"untouched").unwrap();
        let mut preview = at(&folder);
        preview.bytes = Some(Arc::from(
            include_bytes!("../../assets/samples/chart.png").as_slice(),
        ));
        let db = root.path().join("store");
        let mut store = Store::open(db.clone()).unwrap();
        let batch = Batch::new(vec![preview, at(&folder)]);
        let ids = store.accept_drop(batch.prepare(&db).unwrap()).unwrap();
        assert_eq!(ids.len(), 1);
        let item = store.data.find(ids[0]).unwrap();
        assert!(item.is_folder());
        assert_eq!(store.export(item.id).unwrap().path(), folder);
        assert!(store.paths(item.id).iter().all(|p| !p.exists()));
    }

    #[test]
    fn failed_thumbnail_publish_rolls_back_new_files_and_history() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(root.path().to_owned()).unwrap();
        let id = store.data.next_id;
        let [full, thumb] = store.paths(id);
        fs::create_dir(&thumb).unwrap();
        let prepared = Batch::new(vec![DroppedFile {
            name: "shot.png".into(),
            bytes: Some(Arc::from(
                include_bytes!("../../assets/samples/chart.png").as_slice(),
            )),
            ..Default::default()
        }])
        .prepare(root.path())
        .unwrap();
        assert!(store.accept_drop(prepared).is_err());
        assert_eq!(id, store.data.next_id);
        assert!(!full.exists() && thumb.is_dir());
    }
}
