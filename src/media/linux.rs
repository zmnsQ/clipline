//! MPRIS via busctl. Inspect existing owners only, never activate a player.
use super::Track;
use serde_json::Value;
use std::{fs::File, io::Read, path::Path, process::Command};

fn call(args: &[&str]) -> Option<Value> {
    let result = Command::new("busctl")
        .args([
            "--user",
            "--json=short",
            "--timeout=350ms",
            "--auto-start=no",
            "call",
        ])
        .args(args)
        .output()
        .ok()?;
    if !result.status.success() || result.stdout.len() > 512 * 1024 {
        return None;
    }
    let mut json: Value = serde_json::from_slice(&result.stdout).ok()?;
    Some(json.get_mut("data")?.get_mut(0)?.take())
}

fn properties(service: &str, interface: &str) -> Option<Value> {
    call(&[
        service,
        "/org/mpris/MediaPlayer2",
        "org.freedesktop.DBus.Properties",
        "GetAll",
        "s",
        interface,
    ])
}

// MPRIS artwork URIs come from another process. Accept local cache images
// only, never arbitrary files, remote URLs or symlinks outside that cache.
fn thumbnail(path: &Path, root: &Path) -> Option<Vec<u8>> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") || !path.starts_with(root) {
        return None;
    }
    let resolved = path.canonicalize().ok()?;
    if !resolved.starts_with(root.canonicalize().ok()?) {
        return None;
    }
    let meta = resolved.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut file = File::open(resolved).ok()?;
    let mut header = [0; 8];
    file.read_exact(&mut header).ok()?;
    if &header != b"\x89PNG\r\n\x1a\n" && !header.starts_with(b"\xff\xd8\xff") {
        return None;
    }
    let mut data = header.to_vec();
    file.take(LIMIT + 1 - header.len() as u64)
        .read_to_end(&mut data)
        .ok()?;
    (data.len() as u64 <= LIMIT).then_some(data)
}

fn cover(art: &str) -> Option<Vec<u8>> {
    let path = url::Url::parse(art).ok()?.to_file_path().ok()?;
    thumbnail(&path, directories::BaseDirs::new()?.cache_dir())
}

fn logo(name: &str) -> Option<Vec<u8>> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"._-".contains(&ch))
    {
        return None;
    }
    let root = Path::new("/usr/share/icons/hicolor");
    [96, 64, 128, 48, 256, 32]
        .into_iter()
        .find_map(|size| thumbnail(&root.join(format!("{size}x{size}/apps/{name}.png")), root))
}

fn playing(service: &str, previous: Option<&str>) -> Option<Track> {
    let state = properties(service, "org.mpris.MediaPlayer2.Player")?;
    if state["PlaybackStatus"]["data"] != "Playing" {
        return None;
    }
    let meta = &state["Metadata"]["data"];
    let text = |field: &str| meta[field]["data"].as_str().unwrap_or_default().trim();
    let title = text("xesam:title");
    let artist = meta["xesam:artist"]["data"][0].as_str().unwrap_or_default();
    let art = text("mpris:artUrl");
    let id = text("mpris:trackid");
    let key = format!("{service}\0{id}\0{title}\0{artist}\0{art}");
    let fallback = service
        .trim_start_matches("org.mpris.MediaPlayer2.")
        .split('.')
        .next()?;
    let mut track = Track {
        key,
        title: title.to_owned(),
        artist: artist.to_owned(),
        source: fallback.to_owned(),
        image: None,
    };
    if Some(track.key.as_str()) != previous {
        let app = properties(service, "org.mpris.MediaPlayer2").unwrap_or_default();
        track.source = app["Identity"]["data"]
            .as_str()
            .unwrap_or(fallback)
            .to_owned();
        track.image =
            cover(art).or_else(|| logo(app["DesktopEntry"]["data"].as_str().unwrap_or(fallback)));
    }
    Some(track)
}

pub(super) fn current(previous: Option<&str>) -> Option<Track> {
    call(&[
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
    ])?
    .as_array()?
    .iter()
    .filter_map(Value::as_str)
    .filter(|s| s.starts_with("org.mpris.MediaPlayer2."))
    .take(8)
    .find_map(|s| playing(s, previous))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artwork_cannot_fetch_remote_images_or_escape_the_local_cache() {
        assert!(cover("https://example.org/picture.jpg").is_none());
        assert!(logo("../other").is_none());
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        let file = dir.path().join("image.png");
        std::fs::write(&file, include_bytes!("../../assets/logo.png")).unwrap();
        let linked = cache.join("linked.png");
        std::os::unix::fs::symlink(&file, &linked).unwrap();
        assert!(thumbnail(&linked, &cache).is_none());
        assert!(thumbnail(&file, dir.path()).is_some());
    }
}
