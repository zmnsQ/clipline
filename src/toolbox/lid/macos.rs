//! A normal caffeinate assertion does not stop lid sleep. Apple's
//! AppliesOnLidClose assertion requires com.apple.private.iokit.assertonlidclose.
//! Use the system's own pmset with explicit administrator consent. A separate
//! process owns both the operation and the rollback, even if Clipline exits.
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(super) struct Guard {
    lease: Child,
    watcher: Option<JoinHandle<()>>,
}

// Apple PowerManagement, pmset/pmset.m, show_system_power_settings():
// SleepDisabled is omitted on a fresh installation. Only infer the normal
// default from a recognizable, successful report, never from empty output.
const READ_POWER: &str = r#"
export LC_ALL=C
state() {
    settings=$(/usr/bin/pmset -g) || return 1
    printf '%s\n' "$settings" | /usr/bin/awk '
        $1 == "SleepDisabled" {
            if (++seen != 1 || NF != 2 || $2 !~ /^[01]$/) bad = 1
            value = $2
        }
        $1 == "Currently" && $2 == "in" && $3 == "use:" { active = 1 }
        $1 == "sleep" && $2 ~ /^[0-9]+$/ { sleep = 1 }
        END {
            if (bad || !active || !sleep) exit 1
            print seen ? value : "0"
        }'
}
"#;

// This fixed script executes in a separate system authorization session.
// The only variable supplied by Rust is a decimal child PID, never a path,
// executable, command or user string. The lock is in root-owned /var/run.
// A second instance must not reset another instance's live session.
const SESSION: &str = r#"
lock=/var/run/clipline-lid
umask 022
/bin/mkdir "$lock" || exit 1
changed=0
restore() {
    trap - EXIT
    trap '' HUP INT TERM
    /bin/rmdir "$lock/$lease" 2>/dev/null || :
    if [ "$changed" = 1 ]; then
        for delay in 1 1 2 3 5; do
            /usr/bin/pmset -a disablesleep 0 && [ "$(state)" = 0 ] && { changed=0; break; }
            /bin/sleep "$delay"
        done
    fi
    /bin/rmdir "$lock"
    [ "$changed" = 0 ] || exit 78
}
trap restore EXIT || exit 1
trap 'exit 1' HUP INT TERM || exit 1
kill -0 "$lease" 2>/dev/null || exit 1
[ "$(state)" = 0 ] || exit 1
# Test the actual restore operation before allowing any change to sleep.
/usr/bin/pmset -a disablesleep 0 && [ "$(state)" = 0 ] || exit 1
kill -0 "$lease" 2>/dev/null || exit 1
start=$(/bin/date +%s) || exit 1
changed=1
/usr/bin/pmset -a disablesleep 1 && [ "$(state)" = 1 ] || exit 1
/bin/mkdir "$lock/$lease" || exit 1
ticks=0
while kill -0 "$lease" 2>/dev/null && [ "$ticks" -lt 3600 ]; do
    if [ $((ticks % 15)) -eq 0 ]; then
        now=$(/bin/date +%s) || exit 1
        [ "$now" -lt $((start + 3600)) ] || break
        [ "$(state)" = 1 ] || break
    fi
    /bin/sleep 1 || break
    ticks=$((ticks + 1))
done
"#;

fn authorization(lease: u32) -> String {
    let script = format!("{READ_POWER}\nlease={lease}\n{SESSION}")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!(
        r#"with timeout of 3900 seconds
    try
        do shell script "{script}" with prompt "晾剪将临时暂停系统睡眠，合盖后继续运行，最长 1 小时。" with administrator privileges
    on error number 78
        display alert "未能恢复系统睡眠" message "请打开终端，运行 sudo pmset -a disablesleep 0 恢复系统睡眠。"
    end try
end timeout"#
    )
}

impl Guard {
    pub(super) fn start() -> Result<Self, String> {
        let power = Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .output()
            .map_err(|_| "无法检查电脑电源")?;
        if !power.status.success()
            || !String::from_utf8_lossy(&power.stdout).contains("InternalBattery")
        {
            return Err("未检测到 Mac 笔记本电池".into());
        }
        let status = Command::new("/bin/sh")
            .args(["-c", &format!("{READ_POWER}\nstate")])
            .output()
            .map_err(|_| "无法读取系统睡眠设置")?;
        match (status.status.success(), status.stdout.as_slice()) {
            (true, b"0\n") => {}
            (true, b"1\n") => return Err("系统已禁止睡眠，保留原有设置".into()),
            _ => return Err("无法确认睡眠设置，未做更改".into()),
        }

        // cat receives no data. Its stdin exists solely as a lifetime signal:
        // Drop and even SIGKILL of this app close the last pipe writer. The
        // privileged watcher never needs access to a user-writable file.
        let lease = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|_| "无法启动睡眠恢复保护")?;
        let id = lease.id();
        let mut guard = Self {
            lease,
            watcher: None,
        };
        let script = authorization(id);
        guard.watcher = Some(
            thread::Builder::new()
                .name("clipline-lid-watch".into())
                .spawn(move || {
                    let _ = Command::new("/usr/bin/osascript")
                        .args(["-e", &script])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .status();
                })
                .map_err(|_| "无法启动睡眠恢复保护")?,
        );
        // Only signal success after pmset both accepted and read back the
        // setting. This method runs on the toolbox's authorization worker.
        let ready = Path::new("/var/run/clipline-lid").join(id.to_string());
        let since = Instant::now();
        while !guard.finished() && since.elapsed() < Duration::from_secs(300) {
            if ready.is_dir() {
                return Ok(guard);
            }
            thread::sleep(Duration::from_millis(150));
        }
        Err("授权已取消或系统未允许更改睡眠设置".into())
    }

    pub(super) fn finished(&self) -> bool {
        self.watcher.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Reap the short-lived pipe reader, *not* the privileged restorer.
        // Its independent process must be free to finish even on app exit.
        drop(self.lease.stdin.take());
        let _ = self.lease.wait();
    }
}
