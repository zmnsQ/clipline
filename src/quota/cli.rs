//! Run only installed CLI binaries, without a shell or a project directory.
//! Bound stdout, close the input stream and reap stalled commands.
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub(super) fn binary(name: &str) -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?;
    let mut dirs = vec![base.home_dir().join(".local/bin")];
    if name == "grok" {
        dirs.insert(0, base.home_dir().join(".grok/bin"));
    }
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    #[cfg(windows)]
    if name == "agy" {
        // Windows' official installer uses LOCALAPPDATA, even if .local/bin
        // contains an unrelated executable from a Unix compatibility layer.
        dirs.insert(0, base.data_local_dir().join("agy/bin"));
    }
    #[cfg(windows)]
    if name == "codex" {
        dirs.push(base.home_dir().join(".codex/bin"));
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
    dirs.into_iter().map(|dir| dir.join(&file)).find(|p| {
        let Ok(meta) = p.metadata() else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        meta.is_file()
    })
}

pub(super) fn run_cli(path: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = Command::new(path);
    cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .env_remove("AGY_ADC_AUTH")
        .env_remove("GEMINI_API_KEY")
        .env_remove("ANTIGRAVITY_GEMINI_DIR");
    launch(&mut cmd, args, None, false)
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

pub(super) fn invoke(name: &str, args: &[&str], input: Option<&[u8]>) -> Option<Vec<u8>> {
    launch(
        &mut Command::new(binary(name)?),
        args,
        input,
        name == "grok",
    )
}

fn launch(
    cmd: &mut Command,
    args: &[&str],
    input: Option<&[u8]>,
    handshake: bool,
) -> Option<Vec<u8>> {
    cmd.args(args)
        .current_dir(directories::BaseDirs::new()?.home_dir())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let result = (|| {
        let out = child.stdout.take()?;
        let rpc = input.is_some();
        let mut deferred = None;
        if let Some(bytes) = input {
            // The ACP server must acknowledge initialize before a billing
            // query. Keep both exchanges under the same timeout and byte cap.
            let bytes = if handshake {
                let end = bytes.iter().position(|&b| b == b'\n')? + 1;
                deferred = Some(bytes[end..].to_vec());
                &bytes[..end]
            } else {
                bytes
            };
            child.stdin.as_mut()?.write_all(bytes).ok()?;
        }
        let mut stdin = child.stdin.take();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("clipline-usage-stdout".into())
            .spawn(move || {
                let pending = stdin
                    .as_mut()
                    .zip(deferred.as_deref())
                    .map(|(pipe, query)| (pipe as &mut dyn Write, query));
                let _ = tx.send(response(out, rpc, pending));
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

fn response(
    out: impl Read,
    rpc: bool,
    mut pending: Option<(&mut dyn Write, &[u8])>,
) -> Option<Vec<u8>> {
    const CAP: usize = 256 * 1024;
    let mut rd = BufReader::new(out.take((CAP + 1) as u64));
    let mut bytes = Vec::new();
    if rpc {
        loop {
            let begin = bytes.len();
            if rd.read_until(b'\n', &mut bytes).ok()? == 0 || bytes.len() > CAP {
                return None;
            }
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes[begin..]) else {
                continue;
            };
            if v.get("method").is_some() {
                continue;
            }
            if v["id"] == 1
                && let Some((pipe, query)) = pending.take()
            {
                if !v["error"].is_null() || !v["result"].is_object() {
                    return None;
                }
                pipe.write_all(query).ok()?;
                pipe.flush().ok()?;
            } else if v["id"] == 2 || v["id"] == 1 && !v["error"].is_null() {
                if pending.is_some() {
                    return None;
                }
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
        assert_eq!(response(buf.as_slice(), true, None).unwrap(), input);
        assert!(response(std::io::repeat(1), true, None).is_none());
        assert!(response(std::io::repeat(1), false, None).is_none());
    }

    #[test]
    fn acp_query_follows_one_valid_initialize_response_only() {
        let mut sent = Vec::new();
        for bad in [
            r#"{"id":1,"error":{"code":-32000}}"#,
            r#"{"method":"notice","id":1,"result":{}}"#,
            r#"{"id":1,"result":false}"#,
            r#"{"id":2,"result":{}}"#,
        ] {
            assert!(response(bad.as_bytes(), true, Some((&mut sent, b"billing\n"))).is_none());
            assert!(sent.is_empty());
        }
        let transcript = br#"{"method":"notice","id":2}
{"id":1,"result":{}}
{"id":1,"result":{}}
{"id":2,"result":{}}
"#;
        let got = response(transcript.as_slice(), true, Some((&mut sent, b"billing\n")));
        assert_eq!(got.unwrap(), transcript);
        assert_eq!(sent, b"billing\n");
    }
}
