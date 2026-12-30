//! A short, user-initiated cleaning session. Native filters live only on
//! the worker. Neither key events nor text are sent to the application.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
#[path = "clean/linux.rs"]
mod native;
#[cfg(target_os = "macos")]
#[path = "clean/macos.rs"]
mod native;
#[cfg(windows)]
#[path = "clean/windows.rs"]
mod native;

const LIMIT: Duration = Duration::from_secs(180);
const TICK: Duration = Duration::from_millis(40);

pub(super) struct Guard {
    stop: Arc<AtomicBool>,
    worker: JoinHandle<()>,
}

struct Session {
    ready: SyncSender<Result<(), String>>,
    stop: Arc<AtomicBool>,
    deadline: Instant,
}

impl Session {
    // Report success only once the OS has actually granted the request.
    // A closed receiver means the caller timed out or left the tool.
    fn activate(&self) -> bool {
        self.running() && self.ready.send(Ok(())).is_ok()
    }

    fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && Instant::now() < self.deadline
    }
}

impl Guard {
    pub(super) fn start() -> Result<Self, String> {
        Self::spawn(LIMIT, native::run)
    }

    fn spawn(
        limit: Duration,
        run: impl FnOnce(&Session) -> Result<(), String> + Send + 'static,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, wait) = mpsc::sync_channel(0);
        let session = Session {
            ready,
            stop: stop.clone(),
            deadline: Instant::now() + limit,
        };
        let worker = thread::Builder::new()
            .name("clipline-clean".into())
            .spawn(move || {
                if let Err(error) = run(&session) {
                    let _ = session.ready.send(Err(error));
                }
            })
            .map_err(|_| "无法启动清洁模式")?;
        let guard = Self { stop, worker };
        wait.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "清洁模式启动失败，请重试")??;
        Ok(guard)
    }

    pub(super) fn finished(&self) -> bool {
        self.worker.is_finished()
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.worker.thread().unpark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // No native blocking is installed in unit tests.
    #[test]
    fn setup_failures_never_report_the_keyboard_as_protected() {
        let result = Guard::spawn(LIMIT, |_| Err("denied".into()));
        assert!(matches!(result, Err(e) if e == "denied"));
    }

    #[test]
    fn mouse_exit_releases_worker_even_before_deadline() {
        let (sent, received) = mpsc::channel();
        let guard = Guard::spawn(LIMIT, move |session| {
            assert!(session.activate());
            while session.running() {
                thread::park_timeout(TICK);
            }
            sent.send(()).unwrap();
            Ok(())
        })
        .unwrap();
        assert!(!guard.finished());
        drop(guard);
        received.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn worker_has_a_deadline_independent_of_repainting() {
        let guard = Guard::spawn(LIMIT, |session| {
            assert!(session.activate());
            // Simulate expiry without waiting three minutes.
            let expired = Session {
                ready: session.ready.clone(),
                stop: session.stop.clone(),
                deadline: Instant::now(),
            };
            assert!(!expired.running());
            Ok(())
        })
        .unwrap();
        guard.worker.thread().unpark();
        let until = Instant::now() + Duration::from_secs(2);
        while !guard.finished() && Instant::now() < until {
            thread::yield_now();
        }
        assert!(guard.finished());
    }
}
