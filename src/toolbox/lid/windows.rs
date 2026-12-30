//! A bounded helper owns the temporary settings, not the GUI process. Closing
//! its input pipe (including on GUI failure) requests immediate restoration.
use std::{
    cell::Cell,
    env,
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, LocalFree,
        },
        System::{
            Power::{
                ACCESS_AC_POWER_SETTING_INDEX, ACCESS_DC_POWER_SETTING_INDEX, ES_CONTINUOUS,
                ES_SYSTEM_REQUIRED, GetPwrCapabilities, PowerGetActiveScheme,
                PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme,
                PowerSettingAccessCheck, PowerWriteACValueIndex, PowerWriteDCValueIndex,
                SYSTEM_POWER_CAPABILITIES, SetThreadExecutionState,
            },
            SystemServices::{GUID_LIDCLOSE_ACTION, GUID_SYSTEM_BUTTON_SUBGROUP},
            Threading::CreateMutexW,
        },
        UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW},
    },
    core::{GUID, w},
};

const REQUEST: &[u8] = b"clipline-lid-v1\n";
const START_ERROR: &str = "无法启动合盖保护，请稍后重试";
const CHANGED: &str = "电源方案已变更，请重新开启";

pub(super) struct Guard(Mutex<Child>);

impl Guard {
    pub(super) fn start() -> Result<Self, String> {
        let mut child = Command::new(env::current_exe().map_err(|_| START_ERROR)?)
            .arg("--clipline-lid-helper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| START_ERROR)?;
        let stdout = child.stdout.take().ok_or(START_ERROR)?;
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("clipline-power-reply".into())
            .spawn(move || {
                let mut response = String::new();
                if BufReader::new(stdout).read_line(&mut response).is_ok() {
                    let _ = tx.send(response);
                }
            })
            .map_err(|_| START_ERROR)?;
        child
            .stdin
            .as_mut()
            .ok_or(START_ERROR)?
            .write_all(REQUEST)
            .map_err(|_| START_ERROR)?;
        let result = rx
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| START_ERROR)?;
        match result.trim() {
            "ready" => Ok(Self(Mutex::new(child))),
            "" => Err(START_ERROR.into()),
            message => Err(message.into()),
        }
    }

    pub(super) fn finished(&self) -> bool {
        !matches!(self.0.lock().map(|mut p| p.try_wait()), Ok(Ok(None)))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Never terminate the helper: it must finish restoring the plan.
        if let Ok(child) = self.0.get_mut() {
            drop(child.stdin.take());
        }
    }
}

pub(crate) fn helper() {
    let warning = Cell::new(false);
    if let Err(reason) = serve(&warning) {
        let _ = writeln!(io::stdout(), "{reason}");
    }
    if warning.get() {
        // The execution-state request and mutex have both been released, so
        // waiting for the user to acknowledge this cannot keep the PC awake.
        // SAFETY: No owner window, both strings are terminated and static.
        unsafe {
            MessageBoxW(
                null_mut(),
                w!(
                    "请在控制面板的「电源选项 → 选择关闭笔记本计算机盖的功能」中检查电池和接通电源时的合盖设置。"
                ),
                w!("晾剪未能确认合盖设置已恢复"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}

fn serve(warning: &Cell<bool>) -> Result<(), &'static str> {
    // The command-line switch alone must not alter power settings.
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("clipline-lid-link".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            let mut request = [0; REQUEST.len()];
            if input.read_exact(&mut request).is_ok() && request == REQUEST && tx.send(()).is_ok() {
                // EOF, an explicit stop byte, and pipe failure all drop tx.
                let _ = input.read_exact(&mut [0]);
            }
        })
        .map_err(|_| START_ERROR)?;
    rx.recv_timeout(Duration::from_secs(5))
        .map_err(|_| START_ERROR)?;
    let _single = Single::acquire()?;
    let plan = WindowsPlan::current(warning)?;
    let _awake = Awake::request()?;
    let changed = Temporary::start(plan)?;
    let start = Instant::now();
    let mut output = io::stdout().lock();
    if writeln!(output, "ready")
        .and_then(|()| output.flush())
        .is_err()
    {
        return Ok(());
    }
    let limit = Duration::from_secs(3600);
    while let Some(left) = limit.checked_sub(start.elapsed()) {
        if !matches!(
            rx.recv_timeout(left.min(Duration::from_secs(2))),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) || !changed.current()
        {
            break;
        }
    }
    Ok(())
}

// Separate GUI instances must not both claim the same temporary value.
struct Single(HANDLE);
impl Single {
    fn acquire() -> Result<Self, &'static str> {
        // SAFETY: Non-inheritable handle and a static terminated UTF-16 name.
        unsafe {
            let h = CreateMutexW(null(), 0, w!("Local\\Clipline.Lid"));
            if h.is_null() {
                return Err(START_ERROR);
            }
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let single = Self(h);
            if exists {
                Err("合盖保护已在运行或正在恢复")
            } else {
                Ok(single)
            }
        }
    }
}

impl Drop for Single {
    fn drop(&mut self) {
        // SAFETY: This wrapper exclusively owns the CreateMutexW handle.
        unsafe { CloseHandle(self.0) };
    }
}

struct Awake;
impl Awake {
    fn request() -> Result<Self, &'static str> {
        // SAFETY: The request is scoped to this thread. Do not keep the
        // display on or change idle timers in the power plan.
        if unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) } == 0 {
            Err("系统拒绝了保持唤醒请求")
        } else {
            Ok(Self)
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: Called on the same helper thread as request().
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

#[derive(Clone, Copy)]
enum Supply {
    Ac,
    Dc,
}
const BOTH: [Supply; 2] = [Supply::Ac, Supply::Dc];

trait Plan {
    fn active(&self) -> Result<bool, &'static str>;
    fn read(&self, supply: Supply) -> Result<u32, &'static str>;
    fn write(&self, supply: Supply, value: u32) -> Result<(), &'static str>;
    fn refresh(&self) -> Result<(), &'static str>;
    fn warn(&self);
}

struct Temporary<P: Plan> {
    plan: P,
    restore: [Option<u32>; 2],
}

impl<P: Plan> Temporary<P> {
    fn start(plan: P) -> Result<Self, &'static str> {
        // Snapshot both values before touching either one. On partial failure
        // the transaction's Drop will restore only the completed writes.
        let saved = [plan.read(Supply::Ac)?, plan.read(Supply::Dc)?];
        let mut change = Self {
            plan,
            restore: [None; 2],
        };
        for supply in BOTH {
            let previous = saved[supply as usize];
            if previous != 0 {
                if !change.plan.active()? || change.plan.read(supply)? != previous {
                    return Err(CHANGED);
                }
                change.plan.write(supply, 0)?;
                change.restore[supply as usize] = Some(previous);
            }
        }
        if change.restore != [None; 2] {
            change.plan.refresh()?;
        }
        if !change.current() {
            return Err(CHANGED);
        }
        Ok(change)
    }

    fn current(&self) -> bool {
        self.plan.active() == Ok(true) && BOTH.into_iter().all(|s| self.plan.read(s) == Ok(0))
    }
}

impl<P: Plan> Drop for Temporary<P> {
    fn drop(&mut self) {
        let mut dirty = false;
        for attempt in 0..3 {
            for supply in BOTH {
                let value = &mut self.restore[supply as usize];
                if let Some(previous) = *value {
                    match self.plan.read(supply) {
                        Ok(0) => {
                            if self.plan.write(supply, previous).is_ok() {
                                dirty = true;
                                if self.plan.read(supply) == Ok(previous) {
                                    *value = None;
                                }
                            }
                        }
                        // Respect a new action selected in Windows Settings.
                        Ok(_) => *value = None,
                        Err(_) => {}
                    }
                }
            }
            // Writes above address the saved GUID even when it is inactive.
            // Never switch back to an abandoned power plan.
            if dirty && (self.plan.active() == Ok(false) || self.plan.refresh().is_ok()) {
                dirty = false;
            }
            if !dirty && self.restore == [None; 2] {
                return;
            }
            if attempt < 2 {
                thread::sleep(Duration::from_millis(100));
            }
        }
        self.plan.warn();
    }
}

struct WindowsPlan<'a>(GUID, &'a Cell<bool>);

impl<'a> WindowsPlan<'a> {
    fn current(warning: &'a Cell<bool>) -> Result<Self, &'static str> {
        // SAFETY: The output buffer has the SDK layout. Policy checks are
        // read-only and precede both writes. No elevation is requested.
        unsafe {
            let mut capabilities = SYSTEM_POWER_CAPABILITIES::default();
            if !GetPwrCapabilities(&mut capabilities) || !capabilities.LidPresent {
                return Err("未检测到受支持的笔记本上盖");
            }
            for access in [ACCESS_AC_POWER_SETTING_INDEX, ACCESS_DC_POWER_SETTING_INDEX] {
                if PowerSettingAccessCheck(access, &GUID_LIDCLOSE_ACTION) != ERROR_SUCCESS {
                    return Err("系统策略不允许调整合盖行为");
                }
            }
        }
        Self::guid()
            .map(|id| Self(id, warning))
            .ok_or("无法读取当前电源方案")
    }

    fn guid() -> Option<GUID> {
        // SAFETY: PowerGetActiveScheme allocates one GUID with LocalAlloc.
        unsafe {
            let mut output = null_mut();
            if PowerGetActiveScheme(null_mut(), &mut output) != ERROR_SUCCESS || output.is_null() {
                return None;
            }
            let guid = *output;
            LocalFree(output.cast());
            Some(guid)
        }
    }
}

impl Plan for WindowsPlan<'_> {
    fn warn(&self) {
        self.1.set(true);
    }

    fn active(&self) -> Result<bool, &'static str> {
        Self::guid()
            .map(|g| {
                (g.data1, g.data2, g.data3, g.data4)
                    == (self.0.data1, self.0.data2, self.0.data3, self.0.data4)
            })
            .ok_or("无法读取当前电源方案")
    }

    fn read(&self, supply: Supply) -> Result<u32, &'static str> {
        let read = match supply {
            Supply::Ac => PowerReadACValueIndex,
            Supply::Dc => PowerReadDCValueIndex,
        };
        let mut value = 0;
        // SAFETY: All GUIDs are live, and the output index is writable.
        let result = unsafe {
            read(
                null_mut(),
                &self.0,
                &GUID_SYSTEM_BUTTON_SUBGROUP,
                &GUID_LIDCLOSE_ACTION,
                &mut value,
            )
        };
        if result == ERROR_SUCCESS {
            Ok(value)
        } else {
            Err("无法读取合盖设置")
        }
    }

    fn write(&self, supply: Supply, value: u32) -> Result<(), &'static str> {
        let write = match supply {
            Supply::Ac => PowerWriteACValueIndex,
            Supply::Dc => PowerWriteDCValueIndex,
        };
        // SAFETY: All GUIDs remain live for the duration of the call.
        let result = unsafe {
            write(
                null_mut(),
                &self.0,
                &GUID_SYSTEM_BUTTON_SUBGROUP,
                &GUID_LIDCLOSE_ACTION,
                value,
            )
        };
        if result == ERROR_SUCCESS {
            Ok(())
        } else {
            Err("系统未允许调整合盖设置")
        }
    }

    fn refresh(&self) -> Result<(), &'static str> {
        if !self.active()? {
            return Err(CHANGED);
        }
        // SAFETY: The plan GUID was rechecked immediately before applying.
        if unsafe { PowerSetActiveScheme(null_mut(), &self.0) } == ERROR_SUCCESS {
            Ok(())
        } else {
            Err("无法应用合盖设置")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    // All tests operate on in-memory values, never the machine's plans.
    struct Fake {
        values: Cell<[u32; 2]>,
        active: Cell<bool>,
        refreshes: Cell<u32>,
        warning: Cell<bool>,
        deny_restore: bool,
        deny_dc: bool,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                values: Cell::new([1, 2]),
                active: Cell::new(true),
                refreshes: Cell::new(0),
                warning: Cell::new(false),
                deny_restore: false,
                deny_dc: false,
            }
        }
    }
    impl Plan for &Fake {
        fn active(&self) -> Result<bool, &'static str> {
            Ok(self.active.get())
        }
        fn warn(&self) {
            self.warning.set(true);
        }
        fn read(&self, s: Supply) -> Result<u32, &'static str> {
            Ok(self.values.get()[s as usize])
        }
        fn write(&self, s: Supply, v: u32) -> Result<(), &'static str> {
            if (self.deny_dc && matches!(s, Supply::Dc)) || (self.deny_restore && v != 0) {
                return Err("denied");
            }
            let mut next = self.values.get();
            next[s as usize] = v;
            self.values.set(next);
            Ok(())
        }
        fn refresh(&self) -> Result<(), &'static str> {
            assert!(self.active.get());
            self.refreshes.set(self.refreshes.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn both_values_are_restored_even_after_switching_plans() {
        for switched in [false, true] {
            let fake = Fake::new();
            let guard = Temporary::start(&fake).unwrap();
            assert_eq!(fake.values.get(), [0, 0]);
            fake.active.set(!switched);
            assert_eq!(guard.current(), !switched);
            drop(guard);
            assert_eq!(fake.values.get(), [1, 2]);
            assert!(!fake.warning.get());
            assert_eq!(fake.refreshes.get(), if switched { 1 } else { 2 });
        }
    }

    #[test]
    fn a_partial_failure_rolls_back_without_overwriting_user_changes() {
        let denied = Fake {
            deny_dc: true,
            ..Fake::new()
        };
        assert!(Temporary::start(&denied).is_err());
        assert_eq!(denied.values.get(), [1, 2]);
        let fake = Fake::new();
        let guard = Temporary::start(&fake).unwrap();
        fake.values.set([3, 0]);
        assert!(!guard.current());
        drop(guard);
        assert_eq!(fake.values.get(), [3, 2]);
    }

    #[test]
    fn failure_to_restore_is_reported() {
        let fake = Fake {
            deny_restore: true,
            ..Fake::new()
        };
        drop(Temporary::start(&fake).unwrap());
        assert!(fake.warning.get());
    }

    #[test]
    fn existing_no_action_plan_is_never_reapplied() {
        let fake = Fake::new();
        fake.values.set([0, 0]);
        drop(Temporary::start(&fake).unwrap());
        assert_eq!(fake.refreshes.get(), 0);
    }
}
