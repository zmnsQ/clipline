use super::*;
use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn compatible_only() {
    assert!(targets(&[]).is_empty());
    assert!(targets(&["x.MOV".into(), "y.jpg".into()]).is_empty());
    assert!(!targets(&["x.jpeg".into()]).contains(&"JPG"));
    assert!(targets(&["x.mov".into()]).contains(&"ProRes"));
    assert!(targets(&["x.wav".into()]).contains(&"FLAC"));
    assert!(lossy("JPG") && lossy("MP3") && !lossy("PNG"));
}

#[test]
fn alpha_is_preserved_or_refused() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("alpha.png");
    let img = image::RgbaImage::from_pixel(7, 6, image::Rgba([255, 0, 195, 103]));
    img.save(&p).unwrap();
    for target in ["WebP", "TIFF"] {
        let (out, loss) = convert_one(&p, target, &|_| {}).unwrap();
        assert!(!loss);
        assert_eq!(image::open(out).unwrap().to_rgba8(), img)
    }
    for target in ["JPG", "BMP"] {
        assert!(
            convert_one(&p, target, &|_| {})
                .unwrap_err()
                .contains("透明")
        )
    }
    assert_eq!(d.path().read_dir().unwrap().count(), 3);
}

#[test]
fn queued_same_stem_and_invalid_source_are_safe() {
    let d = tempfile::tempdir().unwrap();
    let sub = d.path().join("新文件夹");
    fs::create_dir(&sub).unwrap();
    let a = d.path().join("片段.1.bmp");
    let b = d.path().join("片段.1.jpg");
    let c = sub.join("片段.1.jpg");
    let broken = d.path().join("坏图.jpg");
    let existing = d.path().join("片段.1.png");
    fs::write(&existing, b"keep me").unwrap();
    fs::write(&broken, b"not an image").unwrap();
    let img = image::RgbImage::from_pixel(10, 7, image::Rgb([80, 93, 200]));
    for path in [&a, &b, &c] {
        img.save(path).unwrap()
    }
    let src = fs::read(&a).unwrap();
    let mut queue = Queue::default();
    let ctx = Context::default();
    let paths = vec![a.clone(), broken, b, c, existing.clone()];
    queue.start(&ctx, paths.clone(), "PNG").unwrap();
    assert!(queue.label().is_some());
    assert!(queue.start(&ctx, paths, "PNG").is_err());
    let start = Instant::now();
    let (out, text) = loop {
        if let Some(results) = queue.poll() {
            break results;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(queue.label().is_none() && queue.poll().is_none());
    assert_eq!(
        out,
        [
            d.path().join("片段.1 (2).png"),
            d.path().join("片段.1 (3).png"),
            sub.join("片段.1.png")
        ]
    );
    assert!(text.contains("1 个失败") && text.contains("跳过 1"));
    assert_eq!(fs::read(existing).unwrap(), b"keep me");
    assert_eq!(fs::read(a).unwrap(), src);
    assert_eq!(image::open(&out[0]).unwrap().to_rgb8(), img);
    assert_eq!(d.path().read_dir().unwrap().count(), 7);
}

#[test]
fn ffmpeg_remux_and_prores_keep_both_audio_tracks() {
    let (Some(ffmpeg), Some(ffprobe)) = (engine::installed("ffmpeg"), engine::installed("ffprobe"))
    else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("- a'b; 样片.mp4");
    assert!(
        Command::new(ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=green:s=128x72:r=25:d=0.4",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:d=0.4",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "1:a",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac"
            ])
            .arg(&p)
            .status()
            .unwrap()
            .success()
    );
    let src = fs::read(&p).unwrap();
    for (target, codec, loss) in [
        ("MOV", "mpeg4", false),
        ("MKV", "mpeg4", false),
        ("ProRes", "prores", true),
    ] {
        let (out, changed) = convert_one(&p, target, &|_| {}).unwrap();
        assert_eq!(changed, loss);
        let info = Command::new(&ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,r_frame_rate,width,height",
                "-of",
                "csv=p=0",
            ])
            .arg(out)
            .output()
            .unwrap();
        let streams = String::from_utf8(info.stdout).unwrap();
        assert!(
            streams.contains(&format!("{codec},128,72,25/1")),
            "{streams}"
        );
        assert_eq!(streams.matches("aac").count(), 2);
    }
    assert_eq!(fs::read(&p).unwrap(), src);
    assert_eq!(d.path().read_dir().unwrap().count(), 4);
}

#[test]
fn ffmpeg_audio_roundtrip_and_cleanup() {
    let (Some(ffmpeg), Some(_)) = (engine::installed("ffmpeg"), engine::installed("ffprobe"))
    else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("silence.wav");
    assert!(
        Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:d=0.6",
                "-c:a",
                "pcm_s16le"
            ])
            .arg(&p)
            .status()
            .unwrap()
            .success()
    );
    let mut flac = None;
    for target in ["FLAC", "M4A", "MP3", "AAC"] {
        let (out, changed) = convert_one(&p, target, &|_| {}).unwrap();
        assert_eq!(changed, matches!(target, "MP3" | "AAC"));
        if target == "FLAC" {
            flac = Some(out)
        }
    }
    let (wav, changed) = convert_one(&flac.unwrap(), "WAV", &|_| {}).unwrap();
    assert!(!changed);
    assert_eq!(wav, d.path().join("silence (2).wav"));
    let invalid = d.path().join("wrong.mp4");
    fs::write(&invalid, b"not a movie").unwrap();
    assert!(convert_one(&invalid, "MOV", &|_| {}).is_err());
    assert_eq!(d.path().read_dir().unwrap().count(), 7);
}

#[test]
fn playlists_are_not_media() {
    if engine::installed("ffprobe").is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("playlist.mkv");
    fs::write(&p, b"ffconcat version 1.0\nfile invalid.wav\n").unwrap();
    assert!(
        convert_one(&p, "MP4", &|_| {})
            .unwrap_err()
            .contains("无法读取媒体")
    );
    assert_eq!(d.path().read_dir().unwrap().count(), 1);
}

#[test]
fn multipage_tiff_is_not_flattened() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pages.tiff");
    {
        let mut t = tiff::encoder::TiffEncoder::new(fs::File::create_new(&file).unwrap()).unwrap();
        for pixel in [10, 20] {
            t.write_image::<tiff::encoder::colortype::Gray8>(1, 1, &[pixel])
                .unwrap();
        }
    }
    assert!(
        convert_one(&file, "PNG", &|_| {})
            .unwrap_err()
            .contains("多页")
    );
    assert_eq!(dir.path().read_dir().unwrap().count(), 1);
}
