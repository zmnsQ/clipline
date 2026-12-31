//! Native clipboard file lists. Finder also publishes the selection as a
//! display name and sometimes an icon. Neither is the item the user copied.
use super::Event;
use arboard::{Clipboard, Error};
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;

pub(super) fn read(
    clipboard: &mut Clipboard,
    preview: impl FnOnce(&mut Clipboard) -> Result<Option<Event>, Error>,
) -> Result<Option<Event>, Error> {
    #[cfg(target_os = "macos")]
    let files = objc2::rc::autoreleasepool(|_| {
        macos::files(&objc2_app_kit::NSPasteboard::generalPasteboard())
    });
    #[cfg(windows)]
    let files = {
        use windows_sys::Win32::System::{DataExchange::IsClipboardFormatAvailable, Ole::CF_HDROP};
        // SAFETY: the format id is a Win32 constant; no clipboard handle is required.
        if unsafe { IsClipboardFormatAvailable(CF_HDROP.into()) } == 0 {
            None
        } else {
            match clipboard.get().file_list() {
                Ok(paths) => Some(paths),
                Err(Error::ClipboardOccupied) => return Err(Error::ClipboardOccupied),
                Err(_) => Some(Vec::new()),
            }
        }
    };
    #[cfg(target_os = "linux")]
    let files = match clipboard.get().file_list() {
        // text/uri-list may contain only web links. Keep their text fallback.
        Ok(paths) if !paths.is_empty() => Some(paths),
        Err(Error::ClipboardOccupied) => return Err(Error::ClipboardOccupied),
        _ => None,
    };
    prefer_files(files, || preview(clipboard))
}

fn prefer_files(
    files: Option<Vec<PathBuf>>,
    preview: impl FnOnce() -> Result<Option<Event>, Error>,
) -> Result<Option<Event>, Error> {
    match files {
        // An advertised but unreadable file list must not create a card
        // from an alternate display name or thumbnail.
        Some(paths) => Ok((!paths.is_empty()).then_some(Event::Files(paths))),
        None => preview(),
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn write(clipboard: &mut Clipboard, paths: &[PathBuf]) -> Result<(), Error> {
    clipboard.set().file_list(paths)
}

#[cfg(target_os = "macos")]
pub(super) fn write(_: &mut Clipboard, paths: &[PathBuf]) -> Result<(), Error> {
    objc2::rc::autoreleasepool(|_| {
        macos::write(&objc2_app_kit::NSPasteboard::generalPasteboard(), paths)
    })
}

#[cfg(target_os = "macos")]
pub(super) mod macos {
    use super::*;
    use objc2::{rc::Retained, runtime::ProtocolObject};
    use objc2_app_kit::{NSPasteboard, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString, NSURL, ns_string};

    pub(crate) fn file_url(path: &Path) -> Option<Retained<NSURL>> {
        if path.is_dir() {
            NSURL::from_directory_path(path)
        } else {
            NSURL::from_file_path(path)
        }
    }

    fn local_path(url: &NSURL) -> Option<PathBuf> {
        if !url.isFileURL()
            || url.host().is_some_and(|h| {
                let host = h.to_string();
                !host.is_empty() && !host.eq_ignore_ascii_case("localhost")
            })
        {
            return None;
        }
        // A Finder file reference (/.file/id=...) is not a persistent path.
        let path = url.filePathURL()?.to_file_path()?;
        (!path.starts_with("/.file")).then_some(path)
    }

    pub(super) fn files(board: &NSPasteboard) -> Option<Vec<PathBuf>> {
        let file = ns_string!("public.file-url");
        let legacy = ns_string!("NSFilenamesPboardType");
        let types = board.types()?;
        if types.containsObject(file) {
            let paths = board
                .pasteboardItems()
                .map(|items| {
                    items
                        .iter()
                        .take(200)
                        .filter_map(|item| {
                            let raw = item.stringForType(file)?;
                            let url = NSURL::URLWithString(&raw)?;
                            local_path(&url)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !paths.is_empty() || !types.containsObject(legacy) {
                return Some(paths);
            }
        }
        if !types.containsObject(legacy) {
            return None;
        }
        // Older sources store an NSArray of absolute paths, not URLs.
        let mut paths = Vec::new();
        if let Some(list) = board.propertyListForType(legacy)
            && let Some(names) = list.downcast_ref::<NSArray>()
        {
            for value in names.iter().take(200) {
                if let Some(path) = value.downcast_ref::<NSString>() {
                    paths.push(PathBuf::from(path.to_string()));
                }
            }
        }
        Some(paths)
    }

    pub(super) fn write(board: &NSPasteboard, paths: &[PathBuf]) -> Result<(), Error> {
        let writers = paths
            .iter()
            .map(|p| file_url(p).map(ProtocolObject::<dyn NSPasteboardWriting>::from_retained))
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::ConversionFailure)?;
        let objects = NSArray::from_retained_slice(&writers);
        board.clearContents();
        board
            .writeObjects(&objects)
            .then_some(())
            .ok_or(Error::ClipboardOccupied)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::rc::autoreleasepool;

        #[test]
        fn finder_folder_round_trip_preserves_escaped_name_and_resolves_references() {
            autoreleasepool(|_| {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().canonicalize().unwrap().join("资料 #1 %");
                std::fs::create_dir(&path).unwrap();
                let url = file_url(&path).unwrap();
                assert!(url.hasDirectoryPath());
                let reference = url.fileReferenceURL().unwrap();
                assert_eq!(local_path(&reference).as_deref(), Some(path.as_path()));
                let board = NSPasteboard::pasteboardWithUniqueName();
                let files_to_copy = vec![path.clone(), path.join("图 #2.png")];
                std::fs::write(&files_to_copy[1], b"test").unwrap();
                write(&board, &files_to_copy).unwrap();
                assert_eq!(files(&board), Some(files_to_copy));
                board.clearContents();
            })
        }

        #[test]
        fn a_name_is_plain_text_unless_the_pasteboard_advertises_files() {
            autoreleasepool(|_| {
                let board = NSPasteboard::pasteboardWithUniqueName();
                assert!(
                    board.setString_forType(
                        ns_string!("资料"),
                        ns_string!("public.utf8-plain-text")
                    )
                );
                assert_eq!(files(&board), None);
                assert!(board.setString_forType(
                    ns_string!("https://example.com"),
                    ns_string!("public.file-url")
                ));
                assert_eq!(files(&board), Some(Vec::new()));
                board.clearContents();
                let names = NSArray::from_slice(&[
                    ns_string!("/Users/Example/资料"),
                    ns_string!("/Users/Example/doc.pdf"),
                ]);
                // SAFETY: NSString values are valid property list members.
                assert!(unsafe {
                    board.setPropertyList_forType(&names, ns_string!("NSFilenamesPboardType"))
                });
                assert_eq!(
                    files(&board),
                    Some(vec![
                        PathBuf::from("/Users/Example/资料"),
                        PathBuf::from("/Users/Example/doc.pdf")
                    ])
                );
                board.clearContents();
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_selection_wins_over_name_and_icon_but_plain_text_is_not_guessed() {
        let files = vec![PathBuf::from("资料"), PathBuf::from("两个 字.pdf")];
        let event = prefer_files(Some(files.clone()), || panic!("read file previews")).unwrap();
        assert!(matches!(event, Some(Event::Files(paths)) if paths == files));
        assert!(
            prefer_files(Some(Vec::new()), || panic!("read name"))
                .unwrap()
                .is_none()
        );
        let event = prefer_files(None, || Ok(Some(Event::Text("资料".into())))).unwrap();
        assert!(matches!(event, Some(Event::Text(name)) if name == "资料"));
        assert!(matches!(
            prefer_files(None, || Err(Error::ClipboardOccupied)),
            Err(Error::ClipboardOccupied)
        ));
    }
}
