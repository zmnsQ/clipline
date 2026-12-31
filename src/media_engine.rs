//! Local tools are preferred. Only an explicit conversion can request a
//! portable fallback. No uploaded media, remote configuration or shell.
use std::path::PathBuf;

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn bundled(_name: &str) -> Result<PathBuf, String> {
    Err("请先安装 FFmpeg 和 ffprobe".into())
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn bundled(name: &str) -> Result<PathBuf, String> {
    let pair = portable::pair(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or("请安装本机版本的 FFmpeg 和 ffprobe")?;
    let root = directories::BaseDirs::new()
        .ok_or("找不到本机缓存目录")?
        .cache_dir()
        .join("Clipline")
        .join("media-9.1")
        .join(std::env::consts::ARCH);
    portable::resolve(&root, pair, name, portable::fetch).map_err(str::to_owned)
}

#[cfg(any(test, target_os = "macos", windows))]
mod portable {
    use super::*;
    use ring::digest::{Context, SHA256};
    use std::{
        fs,
        io::{self, Read, Seek, Write},
        path::Path,
    };
    type Result<T> = std::result::Result<T, &'static str>;

    #[derive(Clone, Copy)]
    pub(super) struct Component {
        name: &'static str,
        url: &'static str,
        archive_bytes: u64,
        archive_hash: &'static str,
        entry: &'static str,
        bytes: u64,
        hash: &'static str,
    }
    pub(super) fn pair(os: &str, arch: &str) -> Option<[Component; 2]> {
        match (os, arch) {
            ("macos", "aarch64") => Some([
                Component {
                    name: "ffmpeg",
                    url: "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/ffmpeg.zip",
                    archive_bytes: 28623086,
                    archive_hash: "1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1",
                    entry: "ffmpeg",
                    bytes: 66848272,
                    hash: "bc18dd239c4e699e080f0d92d3707004a160da54e12f8d4946e4145080143d40",
                },
                Component {
                    name: "ffprobe",
                    url: "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/ffprobe.zip",
                    archive_bytes: 28541295,
                    archive_hash: "6ef2df5f575042923a28537ab37adf936f28bf3e7b85de23a1447ed447ec1dbd",
                    entry: "ffprobe",
                    bytes: 66656944,
                    hash: "9f0f5582b5d59c26279309b71fa8d7e2cec23910a2dfb0212e6724f2e18a521d",
                },
            ]),
            ("macos", "x86_64") => Some([
                Component {
                    name: "ffmpeg",
                    url: "https://ffmpeg.martin-riedl.de/download/macos/amd64/1795212433_9.1/ffmpeg.zip",
                    archive_bytes: 34064287,
                    archive_hash: "35b3d82cccc2c1d644d49d15f5e57eb913a08ef68f798042c90eecec62c51f1e",
                    entry: "ffmpeg",
                    bytes: 95329264,
                    hash: "1d6e304464619a50c36dfc9a6a2f08bc124cef7f7901fa66158b9d5df1da9be2",
                },
                Component {
                    name: "ffprobe",
                    url: "https://ffmpeg.martin-riedl.de/download/macos/amd64/1795212433_9.1/ffprobe.zip",
                    archive_bytes: 33959464,
                    archive_hash: "41ca7b7cba7992e33f1da3f1bf54db8ec103a4d387b1bfac3162062e8b1074ad",
                    entry: "ffprobe",
                    bytes: 95121072,
                    hash: "08628babfba2b69c83f5071586d75207feb698594304e4bee0c5c134a258f1d1",
                },
            ]),
            ("windows", "x86_64") => Some([
                Component {
                    name: "ffmpeg",
                    url: "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip",
                    archive_bytes: 119467219,
                    archive_hash: "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
                    entry: "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe",
                    bytes: 110590976,
                    hash: "ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07",
                },
                Component {
                    name: "ffprobe",
                    url: "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip",
                    archive_bytes: 119467219,
                    archive_hash: "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
                    entry: "ffmpeg-9.1-essentials_build/bin/ffprobe.exe",
                    bytes: 110374912,
                    hash: "df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08",
                },
            ]),

            _ => None,
        }
    }
    const CACHE: &str = "无法写入转换缓存，请检查空间和权限";
    const CORRUPT: &str = "转换组件校验失败，已停止";
    const OFFLINE: &str = "组件下载失败，请联网重试或安装 FFmpeg";

    fn hash(reader: impl Read) -> Result<String> {
        let mut h = Context::new(&SHA256);
        let mut rd = reader;
        let mut buf = [0; 65536];
        loop {
            let n = rd.read(&mut buf).map_err(|_| CORRUPT)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(h.finish()
            .as_ref()
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect())
    }
    fn path(root: &Path, c: Component) -> PathBuf {
        root.join(c.entry.rsplit('/').next().unwrap())
    }
    fn valid(p: &Path, c: Component) -> bool {
        fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() == c.bytes)
            && fs::File::open(p).ok().and_then(|f| hash(f).ok()).as_deref() == Some(c.hash)
    }
    #[cfg(any(target_os = "macos", windows))]
    pub(super) fn fetch(c: Component, dest: &mut fs::File) -> Result<()> {
        #[allow(deprecated, reason = "same platform TLS verifier as release checks")]
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
            .build();
        let mut response = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(std::time::Duration::from_secs(480)))
            .build()
            .new_agent()
            .get(c.url)
            .header(
                "User-Agent",
                concat!("Clipline/", env!("CARGO_PKG_VERSION")),
            )
            .call()
            .map_err(|_| OFFLINE)?;
        if response.status().as_u16() != 200 {
            return Err(OFFLINE);
        }
        io::copy(
            &mut response.body_mut().as_reader().take(c.archive_bytes + 1),
            dest,
        )
        .map_err(|_| OFFLINE)?;
        Ok(())
    }
    pub(super) fn resolve(
        root: &Path,
        pair: [Component; 2],
        name: &str,
        download: impl FnOnce(Component, &mut fs::File) -> Result<()>,
    ) -> Result<PathBuf> {
        let part = pair.into_iter().find(|c| c.name == name).ok_or(CORRUPT)?;
        if !root.is_absolute() {
            return Err(CACHE);
        }
        fs::create_dir_all(root).map_err(|_| CACHE)?;
        if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
            return Err(CACHE);
        }
        let dst = path(root, part);
        if dst.try_exists().map_err(|_| CACHE)? {
            return valid(&dst, part).then_some(dst).ok_or(CORRUPT);
        }
        let mut archive = tempfile::tempfile_in(root).map_err(|_| CACHE)?;
        download(part, &mut archive)?;
        archive.rewind().map_err(|_| CACHE)?;
        if archive.metadata().map_err(|_| CACHE)?.len() != part.archive_bytes
            || hash(&mut archive)? != part.archive_hash
        {
            return Err(CORRUPT);
        }
        archive.rewind().map_err(|_| CACHE)?;
        let mut z = zip::ZipArchive::new(archive).map_err(|_| CORRUPT)?;
        // The Windows package contains both tools. Only publish fixed file
        // names, never any archive-supplied paths or installer.
        for c in pair.into_iter().filter(|c| c.url == part.url) {
            let to = path(root, c);
            if valid(&to, c) {
                continue;
            }
            let mut input = z.by_name(c.entry).map_err(|_| CORRUPT)?;
            if !input.is_file() || input.is_symlink() || input.size() != c.bytes {
                return Err(CORRUPT);
            }
            let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|_| CACHE)?;
            if io::copy(&mut (&mut input).take(c.bytes + 1), &mut tmp).map_err(|_| CACHE)?
                != c.bytes
            {
                return Err(CORRUPT);
            }
            tmp.flush().map_err(|_| CACHE)?;
            if !valid(tmp.path(), c) {
                return Err(CORRUPT);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o700))
                    .map_err(|_| CACHE)?;
            }
            if tmp.persist_noclobber(&to).is_err() && !valid(&to, c) {
                return Err(CACHE);
            }
        }
        valid(&dst, part).then_some(dst).ok_or(CORRUPT)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn unknown_request_and_bad_download_cannot_install_or_replace_a_tool() {
            let tmp = tempfile::tempdir().unwrap();
            assert!(pair("macos", "other").is_none());
            for (os, arch) in [
                ("macos", "x86_64"),
                ("macos", "aarch64"),
                ("windows", "x86_64"),
            ] {
                let pair = pair(os, arch).unwrap();
                let root = tmp.path().join(arch).join(os);
                assert!(resolve(&root, pair, "other", |_, _| panic!()).is_err());
                assert_eq!(
                    resolve(&root, pair, "ffmpeg", |_, _| Err(OFFLINE)).unwrap_err(),
                    OFFLINE
                );
                assert!(
                    resolve(&root, pair, "ffprobe", |_, out| {
                        out.write_all(b"bad").unwrap();
                        Ok(())
                    })
                    .is_err()
                );
                assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
                let p = path(&root, pair[0]);
                fs::write(&p, b"wrong").unwrap();
                assert!(resolve(&root, pair, "ffmpeg", |_, _| panic!()).is_err());
                assert_eq!(fs::read(&p).unwrap(), b"wrong");
            }
        }
    }
}
