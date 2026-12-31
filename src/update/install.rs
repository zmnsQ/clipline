//! A copy of the *current* executable waits outside the installation for
//! normal GUI shutdown, so Windows can release the running .exe first.
use super::package::Staged;
use super::{HELPER, PREFIX, Package, Result};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const FLAG: &str = "--clipline-update-helper";
const COMPLETE: &str = "--clipline-update-started";
const ERROR: &str = "更新失败，未能完成替换";
const ROLLBACK: &str = "新版未能启动，已恢复旧版";
const RECOVER: &str = "请从更新临时目录的 previous 恢复旧版";

pub(super) struct Restart {
    stage: Staged,
    input: std::process::ChildStdin,
}

impl Restart {
    pub fn new(stage: Staged) -> Result<Self> {
        let work = &stage.work;
        let mut child = Command::new(work.path().join(HELPER))
            .arg(FLAG)
            .current_dir(work.path())
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| "无法启动更新助手")?;
        let input = child.stdin.take().ok_or(ERROR)?;
        Ok(Self { stage, input })
    }
    pub fn commit(mut self) {
        let Ok(exe) = env::current_exe() else { return };
        let Some(name) = exe.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        if writeln!(
            self.input,
            "{}:{}:{name}",
            std::process::id(),
            self.stage.hash
        )
        .is_ok()
        {
            let _ = self.stage.work.keep();
        }
    }
}

fn is_workspace(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(PREFIX))
        .is_some_and(|n| n.len() == 6 && n.bytes().all(|b| b.is_ascii_alphanumeric()))
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn swap(target: &Path, new: &Path, backup: &Path, start: impl FnOnce() -> bool) -> Result<()> {
    if backup.try_exists().map_err(|_| ERROR)? {
        return Err(ERROR);
    }
    fs::rename(target, backup).map_err(|_| ERROR)?;
    if fs::rename(new, target).is_err() {
        fs::rename(backup, target).map_err(|_| RECOVER)?;
        return Err(ERROR);
    }
    if start() {
        return Ok(());
    }
    fs::rename(target, new)
        .and_then(|_| fs::rename(backup, target))
        .map_err(|_| RECOVER)?;
    Err(ROLLBACK)
}

fn launch(pkg: Package, target: &Path, work: &Path) -> bool {
    let mut cmd = match pkg {
        Package::Mac => {
            let mut c = Command::new("/usr/bin/open");
            c.args(["-n", "-W"]).arg(target).arg("--args");
            c
        }
        Package::Windows => Command::new(target),
    };
    let Ok(mut child) = cmd
        .arg(COMPLETE)
        .arg(work.file_name().unwrap())
        .current_dir(target.parent().unwrap())
        .stdin(Stdio::null())
        .spawn()
    else {
        return false;
    };
    for _ in 0..150 {
        if work.join("started").exists() {
            return true;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    // Never replace a possibly running, slow-starting binary. Keep backup.
    true
}

fn run(pkg: Package) -> Result<()> {
    let helper = env::current_exe().map_err(|_| ERROR)?;
    let work = helper.parent().filter(|p| is_workspace(p)).ok_or(ERROR)?;
    if helper != work.join(HELPER) {
        return Err(ERROR);
    }
    let mut message = String::new();
    io::stdin()
        .take(512)
        .read_to_string(&mut message)
        .map_err(|_| ERROR)?;
    let (pid, tail) = message.trim_end().split_once(':').ok_or(ERROR)?;
    let (hash, name) = tail.split_once(':').ok_or(ERROR)?;
    let pid = sysinfo::Pid::from_u32(pid.parse().map_err(|_| ERROR)?);
    if Path::new(name).file_name() != Some(name.as_ref()) {
        return Err(ERROR);
    }
    let parent = work.parent().ok_or(ERROR)?;
    let exe = match pkg {
        Package::Mac => pkg.candidate(parent).join(pkg.binary()),
        Package::Windows => parent.join(name),
    };
    let target = pkg.target(&exe)?;
    let candidate = pkg.candidate(work);
    let backup = work.join("previous");
    let mut system = sysinfo::System::new();
    for _ in 0..150 {
        if system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true) == 0 {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if system.process(pid).is_some() {
        return Err("请先退出旧版再更新");
    }
    pkg.inspect(&target)?;
    pkg.inspect(&candidate)?;
    // Guard against another installation replacing the target while waiting.
    if fs::read(&exe).map_err(|_| ERROR)? != fs::read(&helper).map_err(|_| ERROR)? {
        return Err(ERROR);
    }
    if pkg.fingerprint(&candidate).as_deref() != Ok(hash) {
        launch(pkg, &target, work);
        return Err("更新文件已变化，已取消安装");
    }
    let result = swap(&target, &candidate, &backup, || launch(pkg, &target, work));
    if result.is_err() && result != Err(RECOVER) {
        launch(pkg, &target, work);
    }
    if result.is_ok() && work.join("started").exists() && pkg.inspect(&backup).is_ok() {
        match pkg {
            Package::Mac => {
                let _ = fs::remove_dir_all(backup);
            }
            Package::Windows => {
                let _ = fs::remove_file(backup);
            }
        }
    }
    result
}

pub(crate) fn helper() -> bool {
    if env::args_os().nth(1).as_deref() != Some(FLAG.as_ref()) {
        return false;
    }
    if let Some((pkg, _)) = Package::current()
        && let Err(e) = run(pkg)
    {
        #[cfg(any(windows, target_os = "macos"))]
        rfd::MessageDialog::new()
            .set_title("Clipline 更新")
            .set_description(e)
            .show();
        eprintln!("{e}");
    }
    true
}

// Only acknowledge after the window and the existing data store have opened.
pub(crate) fn started() {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(COMPLETE.as_ref()) {
        return;
    }
    let (Some(name), Ok(exe), Some((pkg, _))) =
        (args.next(), env::current_exe(), Package::current())
    else {
        return;
    };
    if Path::new(&name).file_name() != Some(&name) {
        return;
    }
    let Ok(root) = pkg.target(&exe) else { return };
    let Some(work) = root.parent().map(|p| p.join(name)) else {
        return;
    };
    if !is_workspace(&work)
        || !work.join(HELPER).is_file()
        || fs::File::create_new(work.join("started")).is_err()
    {
        return;
    }
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(4));
        let _ = fs::remove_file(work.join(HELPER));
        let _ = fs::remove_file(work.join("started"));
        let _ = fs::remove_dir(work);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swap_rolls_back_before_and_after_install() {
        for folder in [false, true] {
            let w = tempfile::tempdir().unwrap();
            let target = w.path().join("Clipline");
            let candidate = w.path().join("new");
            let backup = w.path().join("previous");
            let file = |p: &Path| {
                if folder {
                    p.join("bin")
                } else {
                    p.to_path_buf()
                }
            };
            if folder {
                fs::create_dir(&target).unwrap();
            }
            fs::write(file(&target), "old").unwrap();
            assert_eq!(swap(&target, &candidate, &backup, || true), Err(ERROR));
            assert_eq!(fs::read(file(&target)).unwrap(), b"old");
            if folder {
                fs::create_dir(&candidate).unwrap();
            }
            fs::write(file(&candidate), "new").unwrap();
            assert_eq!(swap(&target, &candidate, &backup, || false), Err(ROLLBACK));
            assert_eq!(fs::read(file(&target)).unwrap(), b"old");
            swap(&target, &candidate, &backup, || true).unwrap();
            assert_eq!(fs::read(file(&target)).unwrap(), b"new");
            assert_eq!(fs::read(file(&backup)).unwrap(), b"old");
        }
    }
}
