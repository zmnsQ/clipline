//! Run only installed CLI binaries, without a shell or a project directory.
//! Bound stdout, close the input stream and reap stalled commands.
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

fn binary(name: &str) -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?;
    let mut dirs = vec![base.home_dir().join(".local/bin")];
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    #[cfg(windows)]
    dirs.extend([
        base.data_local_dir().join("agy/bin"),
        base.home_dir().join(".codex/bin"),
    ]);
    #[cfg(windows)]
    if name == "codex" {
        // The official npm bundle also ships a native executable next to
        // its .cmd wrapper. Run it directly without spawning a shell.
        let package = base.data_dir().join("npm/node_modules/@openai/codex");
        for relative in ["node_modules/@openai/codex-win32-x64/vendor", "vendor"] {
            dirs.push(package.join(relative).join("x86_64-pc-windows-msvc/codex"));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).filter(|dir| dir.is_absolute()));
    }
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    dirs.into_iter()
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
}

pub(super) fn run_cli(name: &str, args: &[&str]) -> Option<Vec<u8>> {
    if name != "agy" {
        return None;
    }
    invoke(name, args, None)
}
pub(super) fn run_codex(input: &[u8]) -> Option<Vec<u8>> {
    let help = invoke("codex", &["--help"], None)?;
    if !std::str::from_utf8(&help)
        .ok()?
        .lines()
        .any(|line| line.split_whitespace().next() == Some("app-server"))
    {
        return None;
    }
    invoke("codex", &["app-server"], Some(input))
}

fn invoke(name: &str, args: &[&str], input: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut cmd = Command::new(binary(name)?);
    cmd.args(args)
        .current_dir(directories::BaseDirs::new()?.home_dir())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    if name == "agy" {
        cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
            .env_remove("AGY_ADC_AUTH")
            .env_remove("GEMINI_API_KEY")
            .env_remove("ANTIGRAVITY_GEMINI_DIR");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let result = (|| {
        let out = child.stdout.take()?;
        let rpc = input.is_some();
        if let Some(bytes) = input {
            child.stdin.as_mut()?.write_all(bytes).ok()?;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("clipline-usage-stdout".into())
            .spawn(move || {
                let _ = tx.send(response(out, rpc));
            })
            .ok()?;
        rx.recv_timeout(Duration::from_secs(9)).ok()?
    })();
    drop(child.stdin.take());
    // Single-shot commands must exit successfully. A JSON-RPC server is
    // expected to keep running after the requested response.
    if result.is_some() && input.is_none() {
        for _ in 0..30 {
            if let Ok(Some(code)) = child.try_wait() {
                return if code.success() { result } else { None };
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if input.is_some() { result } else { None }
}

fn response(out: impl Read, rpc: bool) -> Option<Vec<u8>> {
    const CAP: usize = 256 * 1024;
    let mut rd = BufReader::new(out.take((CAP + 1) as u64));
    let mut bytes = Vec::new();
    if rpc {
        loop {
            let begin = bytes.len();
            if rd.read_until(b'\n', &mut bytes).ok()? == 0 || bytes.len() > CAP {
                return None;
            }
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes[begin..])
                && v.get("method").is_none()
                && (v["id"] == 2 || v["id"] == 1 && !v["error"].is_null())
            {
                break;
            }
        }
    } else {
        rd.read_to_end(&mut bytes).ok()?;
    }
    (bytes.len() <= CAP).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rpc_stops_at_the_requested_response_and_caps_output() {
        let input = b"{\"id\":1}\n{\"method\":\"notice\",\"id\":2}\n{\"id\":2,\"result\":{}}\n";
        let mut buf = input.to_vec();
        buf.extend_from_slice(b"do not consume more notifications");
        assert_eq!(response(buf.as_slice(), true).unwrap(), input);
        assert!(response(std::io::repeat(1), true).is_none());
        assert!(response(std::io::repeat(1), false).is_none());
    }
}
