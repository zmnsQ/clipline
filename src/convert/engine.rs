//! Local media conversion. No shell, playlists, URL inputs or user-supplied switches.
use serde::Deserialize;
use std::{
    env,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn candidate(path: &Path, cwd: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    #[cfg(windows)]
    if path.to_string_lossy().starts_with(r"\\") {
        return None;
    }
    if !path.is_file() {
        return None;
    }
    let actual = path.canonicalize().ok()?;
    if actual.parent()? == cwd || path.parent()?.canonicalize().ok()? == cwd {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if actual.metadata().ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(actual)
}

pub(super) fn installed(name: &str) -> Option<PathBuf> {
    let cwd = env::current_dir().ok()?.canonicalize().ok()?;
    let exe = format!("{name}{}", env::consts::EXE_SUFFIX);
    #[cfg(unix)]
    let known = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
    ];
    #[cfg(windows)]
    let known = [r"C:\Program Files\ffmpeg\bin"];
    known
        .into_iter()
        .map(PathBuf::from)
        .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default()))
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| candidate(&dir.join(&exe), &cwd))
}

fn tool(name: &str, progress: &dyn Fn(&str)) -> Result<PathBuf, String> {
    if let Some(bin) = installed(name) {
        return Ok(bin);
    }
    progress("准备引擎…");
    let bin = crate::media_engine::bundled(name)?;
    if !bin.is_absolute() || !bin.is_file() {
        return Err(format!("未找到 {name}"));
    }
    Ok(bin)
}

fn command(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    cmd.env_remove("FFREPORT");
    // Only ordinary containers may be demuxed: no concat, image sequences, HLS or DASH.
    cmd.args(["-hide_banner","-v","error","-protocol_whitelist","file","-format_whitelist"]).arg(
        "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,asf,flv,mpeg,mpegts,mpegvideo,mxf,rm,h264,hevc,wav,flac,mp3,aac,ogg,aiff,caf,ac3,dts,amr,ape");
    cmd
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Track {
    codec_type: String,
    codec_name: String,
    width: u32,
    height: u32,
    pix_fmt: String,
    avg_frame_rate: String,
    r_frame_rate: String,
    channels: u32,
    sample_rate: String,
    sample_fmt: String,
    bits_per_raw_sample: String,
    disposition: Disposition,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Disposition {
    attached_pic: u8,
}
#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
}
#[derive(Deserialize)]
struct Media {
    streams: Vec<Track>,
    format: Format,
}
fn fps(rate: &str) -> Option<f64> {
    let (n, d) = rate.split_once('/')?;
    let fps = n.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
    (fps.is_finite() && fps > 0.).then_some(fps)
}
impl Media {
    fn video(&self) -> impl Iterator<Item = &Track> {
        self.streams
            .iter()
            .filter(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
    }
    fn audio(&self) -> impl Iterator<Item = &Track> {
        self.streams.iter().filter(|s| s.codec_type == "audio")
    }
    fn duration(&self) -> Option<f64> {
        self.format
            .duration
            .as_deref()?
            .parse::<f64>()
            .ok()
            .filter(|v| *v > 0.)
    }
    fn matches(&self, other: &Self) -> bool {
        let same_video = self
            .video()
            .map(|s| (s.width, s.height))
            .eq(other.video().map(|s| (s.width, s.height)));
        let same_audio = self
            .audio()
            .map(|s| (s.channels, &s.sample_rate))
            .eq(other.audio().map(|s| (s.channels, &s.sample_rate)));
        let good_duration = match (self.duration(), other.duration()) {
            (Some(a), Some(b)) => (a - b).abs() < 0.5 + a * 0.001,
            _ => true,
        };
        // Container time-base rounding may perturb reported rates. Compare
        // averages where available, otherwise the nominal frame rates.
        let same_rate = self.video().zip(other.video()).all(|(a, b)| {
            let rate = |v: &Track| fps(&v.avg_frame_rate).or_else(|| fps(&v.r_frame_rate));
            match (rate(a), rate(b)) {
                (Some(before), Some(after)) => (before - after).abs() < before * 0.002,
                (Some(_), None) => false,
                _ => true,
            }
        });
        same_video && same_audio && good_duration && same_rate
    }
}

fn probe(bin: &Path, path: &Path) -> Result<Media, String> {
    const ENTRIES: &str = "stream=codec_type,codec_name,width,height,pix_fmt,avg_frame_rate,r_frame_rate,channels,sample_rate,sample_fmt,bits_per_raw_sample:stream_disposition=attached_pic:format=duration";
    let output = command(bin)
        .args(["-show_entries", ENTRIES, "-of", "json", "-i"])
        .arg(path)
        .output()
        .map_err(|_| "无法启动 ffprobe")?;
    if !output.status.success() {
        return Err("无法读取媒体，请检查格式或文件完整性".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| "无法读取媒体信息".into())
}

fn transcode(
    bin: &Path,
    src: &Path,
    out: &Path,
    options: &[&str],
    duration: Option<f64>,
    progress: &dyn Fn(&str),
) -> Result<bool, String> {
    let mut child = command(bin)
        .args(["-nostdin", "-n", "-xerror", "-noautorotate", "-i"])
        .arg(src)
        .args(options)
        .args(["-map_metadata", "0", "-progress", "pipe:1", "-nostats"])
        .arg(out)
        .spawn()
        .map_err(|_| "无法启动 FFmpeg")?;
    let mut last = 0;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(seconds) = duration
                && let Some(micros) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|t| t.parse::<f64>().ok())
            {
                let percent = ((micros / 10_000.0 / seconds) as u8).min(99);
                if percent > last {
                    last = percent;
                    progress(&format!("{percent}%"))
                }
            }
        }
    }
    child
        .wait()
        .map(|s| s.success())
        .map_err(|_| "转换进程中断".into())
}

fn has_alpha(fmt: &str) -> bool {
    fmt.starts_with("yuva")
        || fmt.starts_with("gbrap")
        || fmt.starts_with("ya")
        || ["rgba", "bgra", "argb", "abgr", "ayuv", "pal8"]
            .iter()
            .any(|prefix| fmt.starts_with(prefix))
}

fn encoding(source: &Media, target: &str) -> Result<(Vec<&'static str>, bool), String> {
    let floating = source
        .audio()
        .any(|s| s.sample_fmt.starts_with("flt") || s.sample_fmt.starts_with("dbl"));
    let alpha = source.video().any(|s| has_alpha(&s.pix_fmt));
    let mut opts = vec!["-map", "0:a"];
    match target {
        "WAV" => opts.extend([
            "-c:a",
            if floating { "pcm_f64le" } else { "pcm_s32le" },
            "-rf64",
            "auto",
        ]),
        "FLAC" => opts.extend(["-c:a", "flac"]),
        "MP3" => opts.extend(["-c:a", "libmp3lame", "-q:a", "0"]),
        "AAC" => opts.extend(["-c:a", "aac", "-b:a", "320k"]),
        "M4A" => opts.extend(["-c:a", "alac"]),
        "ProRes" | "MOV" | "MP4" => {
            // Preserve subtitles and other muxed content or fail, never silently strip tracks.
            opts = vec!["-map", "0", "-c", "copy", "-fps_mode:v", "passthrough"];
            if target == "MP4" {
                if alpha {
                    return Err("含透明通道，建议转 ProRes".into());
                }
                opts.extend(["-c:v", "libx264", "-crf", "14", "-preset", "medium"]);
                if source.audio().any(|s| {
                    !matches!(
                        s.codec_name.as_str(),
                        "aac" | "mp3" | "alac" | "ac3" | "eac3"
                    )
                }) {
                    opts.extend(["-c:a", "aac", "-b:a", "320k"]);
                }
            } else {
                let high = alpha
                    || source.video().any(|s| {
                        s.pix_fmt.contains("444")
                            || s.pix_fmt.contains("rgb")
                            || s.pix_fmt.contains("gbr")
                    });
                opts.extend([
                    "-c:v",
                    "prores_ks",
                    "-profile:v",
                    if high { "4" } else { "3" },
                    "-pix_fmt",
                    if alpha {
                        "yuva444p10le"
                    } else if high {
                        "yuv444p10le"
                    } else {
                        "yuv422p10le"
                    },
                ]);
                if source.audio().any(|s| {
                    !s.codec_name.starts_with("pcm_")
                        && !matches!(
                            s.codec_name.as_str(),
                            "aac" | "alac" | "mp3" | "ac3" | "eac3"
                        )
                }) {
                    opts.extend(["-c:a", if floating { "pcm_f32le" } else { "pcm_s32le" }]);
                }
            }
        }
        "MKV" => return Err("无法无损封装为 MKV，请改选其他格式".into()),
        _ => return Err("不支持的格式".into()),
    }
    let precision_loss = source
        .audio()
        .any(|s| s.bits_per_raw_sample.parse::<u8>().unwrap_or_default() > 24);
    let lossy = match target {
        "WAV" => false,
        "M4A" | "FLAC" => floating || precision_loss,
        _ => true,
    };
    Ok((opts, lossy))
}

pub(super) fn write(
    src: &Path,
    out: &Path,
    target: &str,
    progress: &dyn Fn(&str),
) -> Result<bool, String> {
    let inspector = tool("ffprobe", progress)?;
    let before = probe(&inspector, src)?;
    let is_video = super::kind(src) == Some(super::Kind::Video);
    if is_video && before.video().next().is_none() {
        return Err("未检测到视频轨道".into());
    }
    if !is_video && (before.audio().next().is_none() || before.video().next().is_some()) {
        return Err("不是纯音频文件".into());
    }
    if !is_video && before.audio().count() > 1 && matches!(target, "MP3" | "AAC" | "WAV" | "FLAC") {
        return Err("多音轨文件请选 M4A，不会仅保留第一轨".into());
    }
    let bin = tool("ffmpeg", progress)?;
    let valid = |dest: &Path| probe(&inspector, dest).is_ok_and(|after| before.matches(&after));
    // When only the audio codec prevents a remux, try a lossless audio
    // replacement before resorting to a full video encode.
    let copy = |opts: &[&str]| -> Result<bool, String> {
        let remux = out.with_file_name(format!(
            "copy.{}",
            out.extension().unwrap().to_string_lossy()
        ));
        if transcode(&bin, src, &remux, opts, before.duration(), progress)? && valid(&remux) {
            std::fs::rename(remux, out).map_err(|_| "无法保存转换结果")?;
            return Ok(true);
        }
        if remux.exists() {
            std::fs::remove_file(remux).map_err(|_| "无法释放临时空间")?
        }
        Ok(false)
    };
    if matches!(target, "MOV" | "MP4" | "MKV" | "M4A" | "AAC")
        && copy(&["-map", "0", "-c", "copy"])?
    {
        return Ok(false);
    }
    if matches!(target, "MOV" | "MP4")
        && before.audio().next().is_some()
        && copy(&["-map", "0", "-c", "copy", "-c:a", "alac"])?
    {
        return Ok(encoding(&before, "M4A")?.1);
    }
    let (opts, changed) = encoding(&before, target)?;
    if !transcode(&bin, src, out, &opts, before.duration(), progress)? {
        return Err("转换失败，请检查磁盘空间或改选兼容格式".into());
    }
    if !valid(out) {
        return Err("未能保留原始轨道、尺寸、帧率或时长".into());
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_cwd_or_relative_lookup() {
        let exe = env::current_exe().unwrap().canonicalize().unwrap();
        assert!(candidate(&exe, exe.parent().unwrap()).is_none());
        assert!(candidate(Path::new("ffmpeg"), exe.parent().unwrap()).is_none());
    }
}
