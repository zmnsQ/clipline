use super::*;
use std::{
    io::{self, BufRead, Read, Write},
    process::{Command, Stdio},
    thread,
};

const WATCH: &str = "--clipline-storage-watch";
const MANAGE: &str = "--clipline-storage-action";
const LIMIT: u64 = 256 * 1024;
const INTERVAL: Duration = Duration::from_secs(6);

pub(crate) fn helper() -> bool {
    let arg = std::env::args_os().nth(1);
    if arg.as_deref() == Some(std::ffi::OsStr::new(MANAGE)) {
        #[cfg(target_os = "macos")]
        if let Ok(action) = serde_json::from_reader::<_, Action>(io::stdin().take(8192)) {
            println!("{}", ntfs::perform(action));
        }
        return true;
    }
    if arg.as_deref() != Some(std::ffi::OsStr::new(WATCH)) {
        return false;
    }
    // Closing the parent's pipe ends even a blocked enumeration. This thread
    // belongs to the disposable process and performs no filesystem operations.
    if thread::Builder::new()
        .name("storage-lease".into())
        .spawn(|| {
            let _ = io::stdin().read_exact(&mut [0]);
            std::process::exit(0)
        })
        .is_err()
    {
        return true;
    }
    loop {
        let result = Report::scan();
        let mut out = io::stdout().lock();
        if serde_json::to_writer(&mut out, &result).is_err()
            || out.write_all(b"\n").is_err()
            || out.flush().is_err()
        {
            break;
        }
        drop(out);
        thread::sleep(INTERVAL);
    }
    true
}

fn worker(mode: &str) -> io::Result<std::process::Child> {
    let mut cmd = Command::new(std::env::current_exe()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.arg(mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}
type Event = Result<Report, String>;
pub(super) struct Watch {
    pub(super) results: mpsc::Receiver<Event>,
    _lease: mpsc::Sender<()>,
}

fn read_message(reader: &mut impl BufRead) -> Option<Event> {
    let mut line = Vec::new();
    reader.take(LIMIT).read_until(b'\n', &mut line).ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&line).ok()
}

impl Watch {
    pub(super) fn start(ctx: &Context) -> Option<Self> {
        let (send, results) = mpsc::channel();
        let (lease, stop) = mpsc::channel();
        let wake = ctx.clone();
        thread::Builder::new()
            .name("usb-supervisor".into())
            .spawn(move || {
                let mut previous = None;
                loop {
                    let failed = Err("USB 检测超时或中断，正在重试".to_owned());
                    let mut publish = |event: Event| {
                        if previous.as_ref() != Some(&event) {
                            previous = Some(event.clone());
                            if send.send(event).is_ok() {
                                wake.request_repaint_of(ViewportId::ROOT);
                            }
                        }
                    };
                    if let Ok(mut child) = worker(WATCH) {
                        let (tx, rx) = mpsc::sync_channel(1);
                        if let Some(out) = child.stdout.take() {
                            let _ = thread::Builder::new().name("usb-reports".into()).spawn(
                                move || {
                                    let mut reader = io::BufReader::new(out);
                                    while let Some(event) = read_message(&mut reader) {
                                        if tx.send(event).is_err() {
                                            break;
                                        }
                                    }
                                },
                            );
                        }
                        let mut beat = Instant::now();
                        loop {
                            if stop.recv_timeout(Duration::from_millis(250))
                                != Err(mpsc::RecvTimeoutError::Timeout)
                            {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                            match rx.try_recv() {
                                Ok(report) => {
                                    beat = Instant::now();
                                    publish(report);
                                }
                                Err(mpsc::TryRecvError::Disconnected) => break,
                                Err(mpsc::TryRecvError::Empty) => {
                                    if beat.elapsed() > Duration::from_secs(20) {
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    publish(failed);
                    if stop.recv_timeout(Duration::from_secs(12))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self {
            results,
            _lease: lease,
        })
    }
}

pub(super) fn perform(ctx: &Context, action: Action) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    let wake = ctx.clone();
    let _ = thread::Builder::new()
        .name("usb-action".into())
        .spawn(move || {
            let result = (|| {
                let mut child = worker(MANAGE).ok()?;
                let sent = child
                    .stdin
                    .take()
                    .is_some_and(|pipe| serde_json::to_writer(pipe, &action).is_ok());
                let out = child.wait_with_output().ok()?;
                if !sent || !out.status.success() || out.stdout.len() > 4096 {
                    return None;
                }
                let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
                (!text.is_empty()).then_some(text)
            })();
            if tx
                .send(result.unwrap_or_else(|| "未完成操作，请重新检查设备".into()))
                .is_ok()
            {
                wake.request_repaint_of(ViewportId::ROOT);
            }
        });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn damaged_incomplete_and_unbounded_reports_are_rejected() {
        assert!(read_message(&mut b"{}\n".as_slice()).is_none());
        assert!(read_message(&mut b"{\"Err\":\"device offline\"}".as_slice()).is_none());
        assert!(read_message(&mut io::BufReader::new(io::repeat(65))).is_none());
        assert!(
            read_message(&mut b"{\"Err\":\"offline\"}\n".as_slice())
                .unwrap()
                .is_err()
        );
    }
}
