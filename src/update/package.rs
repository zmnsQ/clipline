//! Match scripts/package.sh exactly. Do not let an archive choose arbitrary
//! output paths, executable permissions, or a destination directory.
use super::Result;
use std::{
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub(super) struct Staged {
    pub work: TempDir,
    pub hash: String,
}

const INVALID: &str = "更新包结构不正确";
const LAYOUT: &str = "请在完整安装目录中更新";
const IO: &str = "请检查安装目录权限和空间";
const LIMIT: u64 = 320 * 1024 * 1024;
const NOTICES: &[&str] = &[
    "LICENSE",
    "credits.txt",
    "THIRD_PARTY_NOTICES.txt",
    "Lucide-LICENSE.txt",
    "Noto-LICENSE.txt",
    "Plus-Jakarta-Sans-LICENSE.txt",
];

#[derive(Clone, Copy)]
pub(super) enum Package {
    Mac,
    Windows,
}

impl Package {
    pub fn current() -> Option<(Self, &'static str)> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some((Self::Mac, "darwin-arm64")),
            ("macos", "x86_64") => Some((Self::Mac, "darwin-x64")),
            ("windows", "x86_64") => Some((Self::Windows, "win32-x64")),
            _ => None,
        }
    }
    fn root(self) -> &'static str {
        match self {
            Self::Mac => "Clipline.app",
            Self::Windows => "Clipline.exe",
        }
    }
    pub fn binary(self) -> &'static str {
        match self {
            Self::Mac => "Contents/MacOS/Clipline",
            Self::Windows => "Clipline.exe",
        }
    }
    fn files(self) -> Vec<String> {
        let (prefix, other) = match self {
            Self::Mac => (
                "Contents/Resources/",
                vec![
                    "Contents/Info.plist",
                    "Contents/Resources/Clipline.icns",
                    "Contents/_CodeSignature/CodeResources",
                ],
            ),
            Self::Windows => unreachable!(),
        };
        let mut files: Vec<_> = NOTICES.iter().map(|f| format!("{prefix}{f}")).collect();
        files.extend(other.into_iter().chain([self.binary()]).map(str::to_owned));
        files
    }

    fn extract(self, bytes: &[u8], work: &Path) -> Result<PathBuf> {
        if matches!(self, Self::Windows) {
            if bytes.get(..2) != Some(b"MZ") {
                return Err(INVALID);
            }
            let offset =
                u32::from_le_bytes(bytes.get(60..64).ok_or(INVALID)?.try_into().unwrap()) as usize;
            if bytes.get(offset..offset + 6) != Some(b"PE\0\0\x64\x86") {
                return Err(INVALID);
            }
            let path = work.join(self.root());
            let mut file = fs::File::create_new(&path).map_err(|_| IO)?;
            use io::Write;
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| IO)?;
            return Ok(path);
        }
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
        if zip.len() > 48 {
            return Err(INVALID);
        }
        let mut remaining = LIMIT;
        let mut files: Vec<_> = self
            .files()
            .iter()
            .map(|f| format!("{}/{f}", self.root()))
            .collect();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|_| INVALID)?;
            let name = entry.name();
            if entry.is_symlink()
                || entry.name_raw() != name.as_bytes()
                || entry
                    .unix_mode()
                    .is_some_and(|m| !matches!(m & 0o170000, 0 | 0o040000 | 0o100000))
            {
                return Err(INVALID);
            }
            if entry.is_dir() {
                if !name.ends_with('/')
                    || !self
                        .files()
                        .iter()
                        .any(|f| format!("{}/{f}", self.root()).starts_with(name))
                {
                    return Err(INVALID);
                }
                continue;
            }
            let index = files.iter().position(|f| f == name).ok_or(INVALID)?;
            let path = work.join(files.swap_remove(index));
            let size = entry.size();
            if size == 0 || size > remaining {
                return Err(INVALID);
            }
            remaining -= size;
            fs::create_dir_all(path.parent().ok_or(INVALID)?).map_err(|_| IO)?;
            let mut out = fs::File::create_new(&path).map_err(|_| IO)?;
            if io::copy(&mut (&mut entry).take(size + 1), &mut out).map_err(|_| INVALID)? != size {
                return Err(INVALID);
            }
            out.sync_all().map_err(|_| IO)?;
        }
        if !files.is_empty() {
            return Err(INVALID);
        }
        let root = work.join(self.root());
        #[cfg(unix)]
        if matches!(self, Self::Mac) {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join(self.binary()), fs::Permissions::from_mode(0o755))
                .map_err(|_| IO)?;
        }
        Ok(root)
    }

    // Refuse to overwrite a folder containing a user's own files.
    pub fn inspect(self, root: &Path) -> Result<()> {
        if matches!(self, Self::Windows) {
            return ordinary(root, false).then_some(()).ok_or(LAYOUT);
        }
        let mut expected = self.files();
        let mut pending = vec![root.to_owned()];
        while let Some(dir) = pending.pop() {
            if !ordinary(&dir, true) {
                return Err(LAYOUT);
            }
            for e in fs::read_dir(&dir).map_err(|_| LAYOUT)? {
                let path = e.map_err(|_| LAYOUT)?.path();
                if expected
                    .iter()
                    .any(|f| root.join(f).parent().is_some_and(|p| p.starts_with(&path)))
                {
                    pending.push(path);
                } else {
                    let i = expected
                        .iter()
                        .position(|f| root.join(f) == path)
                        .ok_or(LAYOUT)?;
                    if !ordinary(&path, false) {
                        return Err(LAYOUT);
                    }
                    expected.swap_remove(i);
                }
            }
        }
        if !expected.is_empty() {
            return Err(LAYOUT);
        }
        Ok(())
    }

    pub fn candidate(self, work: &Path) -> PathBuf {
        work.join(self.root())
    }
    pub fn target(self, exe: &Path) -> Result<PathBuf> {
        if matches!(self, Self::Windows) {
            let name = exe
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or(LAYOUT)?
                .to_ascii_lowercase();
            if name != "clipline.exe"
                && !(name.starts_with("clipline-") && name.ends_with("-win32-x64.exe"))
            {
                return Err(LAYOUT);
            }
            return Ok(exe.to_owned());
        }
        let root = exe.ancestors().nth(3).ok_or(LAYOUT)?;
        if root.file_name() != Some(self.root().as_ref()) || root.join(self.binary()) != exe {
            return Err(LAYOUT);
        }
        Ok(root.to_owned())
    }
    // Bind the bytes extracted on the download worker to the helper's
    // transaction. Detect changes even if installation waited for an edit.
    pub fn fingerprint(self, path: &Path) -> Result<String> {
        use ring::digest::{Context, SHA256};
        let mut ctx = Context::new(&SHA256);
        let files = match self {
            Self::Windows => vec![path.to_owned()],
            Self::Mac => self.files().iter().map(|f| path.join(f)).collect(),
        };
        for f in files {
            let mut file = fs::File::open(&f).map_err(|_| IO)?;
            let len = file.metadata().map_err(|_| IO)?.len();
            if len > LIMIT {
                return Err(INVALID);
            }
            ctx.update(&len.to_le_bytes());
            let mut buffer = [0u8; 65536];
            loop {
                let n = file.read(&mut buffer).map_err(|_| IO)?;
                if n == 0 {
                    break;
                }
                ctx.update(&buffer[..n]);
            }
        }
        Ok(ctx
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    }
    pub fn stage(self, data: impl FnOnce() -> Result<Vec<u8>>, version: &str) -> Result<Staged> {
        let exe = std::env::current_exe().map_err(|_| LAYOUT)?;
        if cfg!(debug_assertions)
            || exe
                .ancestors()
                .any(|p| p.ends_with("target/release") || p.ends_with("target/debug"))
        {
            return Err(LAYOUT);
        }
        let root = self.target(&exe)?;
        self.inspect(&root)?;
        let work = tempfile::Builder::new()
            .prefix(super::PREFIX)
            .tempdir_in(root.parent().ok_or(LAYOUT)?)
            .map_err(|_| IO)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(work.path(), fs::Permissions::from_mode(0o700)).map_err(|_| IO)?;
        }
        let new = self.extract(&data()?, work.path())?;
        self.inspect(&new)?;
        if matches!(self, Self::Mac) {
            verify_mac(&new, version)?;
        }
        fs::copy(&exe, work.path().join(super::HELPER)).map_err(|_| IO)?;
        Ok(Staged {
            work,
            hash: self.fingerprint(&new)?,
        })
    }
}

fn ordinary(path: &Path, dir: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        if dir { m.is_dir() } else { m.is_file() }
    })
}

fn verify_mac(app: &Path, version: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let v = plist::Value::from_file(app.join("Contents/Info.plist")).map_err(|_| INVALID)?;
        let dict = v.as_dictionary().ok_or(INVALID)?;
        for (key, value) in [
            ("CFBundleIdentifier", "com.clipline.desktop"),
            ("CFBundleExecutable", "Clipline"),
            ("CFBundleShortVersionString", version),
        ] {
            if dict.get(key).and_then(plist::Value::as_string) != Some(value) {
                return Err(INVALID);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = version;
    if !Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(app)
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err("应用签名校验失败");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn zip(pkg: Package, extra: Option<&str>) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for f in pkg
            .files()
            .iter()
            .map(|f| format!("{}/{f}", pkg.root()))
            .chain(extra.map(String::from))
        {
            z.start_file(f, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"payload").unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    #[test]
    fn unpack_and_reject_nonstandard_layouts() {
        let pkg = Package::Mac;
        {
            let w = tempfile::tempdir().unwrap();
            let root = pkg.extract(&zip(pkg, None), w.path()).unwrap();
            pkg.inspect(&root).unwrap();
            fs::write(root.join("notes.txt"), "user data").unwrap();
            assert!(pkg.inspect(&root).is_err());
        }
    }
    #[test]
    fn windows_replaces_only_the_running_exe_and_detects_changes() {
        let pkg = Package::Windows;
        let w = tempfile::tempdir().unwrap();
        let mut exe = [0; 128];
        exe[..2].copy_from_slice(b"MZ");
        exe[60] = 64;
        exe[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        let new = pkg.extract(&exe, w.path()).unwrap();
        let before = pkg.fingerprint(&new).unwrap();
        fs::write(&new, b"changed").unwrap();
        assert_ne!(before, pkg.fingerprint(&new).unwrap());
        let target = w.path().join("Clipline-1.15.1-win32-x64.exe");
        assert_eq!(pkg.target(&target).unwrap(), target);
        assert!(pkg.target(&w.path().join("unrelated.exe")).is_err());
    }

    #[test]
    fn unsafe_paths_or_wrong_platform_fail() {
        let pkg = Package::Mac;
        for name in [
            "../outside",
            "Clipline/../a",
            "/etc/ini",
            "Clipline/file:stream",
            r"Clipline\file",
            "Clipline/other.exe",
        ] {
            let w = tempfile::tempdir().unwrap();
            assert!(pkg.extract(&zip(pkg, Some(name)), w.path()).is_err());
        }
        assert!(
            Package::Windows
                .extract(
                    &zip(Package::Mac, None),
                    tempfile::tempdir().unwrap().path()
                )
                .is_err()
        );
    }
}
