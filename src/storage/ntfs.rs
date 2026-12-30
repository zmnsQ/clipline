//! Explicitly requested actions only, inside the one-shot storage helper.
//! Discovery never starts Terminal or requests administrator privileges.
use super::{Action, Driver, Volume, macos};
use std::{
    fs,
    io::Write,
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
};

const BREW: [&str; 2] = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"];
const BINS: [&str; 4] = [
    "/opt/homebrew/opt/ntfs-3g-mac/bin",
    "/usr/local/opt/ntfs-3g-mac/bin",
    "/opt/homebrew/bin",
    "/usr/local/bin",
];
const FUSE: &str = "/Library/Filesystems/macfuse.fs/Contents/Info.plist";

fn brew() -> Option<&'static str> {
    BREW.into_iter().find(|path| Path::new(path).is_file())
}

#[cfg(target_os = "macos")]
fn owner() -> (u32, u32) {
    // SAFETY: these functions have no preconditions or pointer arguments.
    unsafe { (libc::getuid(), libc::getgid()) }
}

#[cfg(not(target_os = "macos"))]
fn owner() -> (u32, u32) {
    (0, 0)
}

struct Tools {
    bin: &'static str,
    probe: String,
    mount: String,
}

// Homebrew links both programs into the same keg. Reject unrelated links
// and writable-by-others programs. Pin file identity across the OS prompt.
fn program(bin: &str, name: &str, uid: u32) -> Option<(String, String)> {
    let prefix = if bin.starts_with("/opt/homebrew/") {
        "/opt/homebrew"
    } else {
        "/usr/local"
    };
    let path = fs::canonicalize(Path::new(bin).join(name)).ok()?;
    let rel = path
        .strip_prefix(Path::new(prefix).join("Cellar/ntfs-3g-mac"))
        .ok()?;
    let mut parts = rel.iter();
    let keg = parts.next()?.to_str()?;
    if parts.next()?.to_str()? != "bin" || parts.next()?.to_str()? != name || parts.next().is_some()
    {
        return None;
    }
    let m = path.metadata().ok()?;
    if !m.is_file()
        || (m.uid() != uid && m.uid() != 0)
        || m.mode() & 0o111 == 0
        || m.mode() & 0o6022 != 0
    {
        return None;
    }
    let stamp = format!(
        "{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.uid(),
        m.len(),
        m.mtime(),
        m.ctime()
    );
    Some((keg.into(), stamp))
}

fn tools() -> Option<Tools> {
    if !Path::new(FUSE).is_file() {
        return None;
    }
    let (uid, _) = owner();
    BINS.into_iter().find_map(|bin| {
        let (a, probe) = program(bin, "ntfs-3g.probe", uid)?;
        let (b, mount) = program(bin, "ntfs-3g", uid)?;
        (a == b).then_some(Tools { bin, probe, mount })
    })
}

pub(super) fn driver() -> Driver {
    if tools().is_some() {
        Driver::Installed
    } else if brew().is_some() {
        Driver::Missing
    } else {
        Driver::NoBrew
    }
}

const TERMINAL: &str = r#"on run argv
    set installCommand to item 1 of argv
    tell application "Terminal"
        activate
        do script installCommand
    end tell
    return "opened"
end run"#;

const ADMIN: &str = r#"on run argv
    set mountCommand to item 1 of argv
    try
        return do shell script mountCommand with prompt "晾剪将卸载已选的只读 USB 卷，检查 NTFS 状态后，使用本机 Homebrew 驱动重新挂载。" with administrator privileges
    on error number -128
        return "cancelled"
    end try
end run"#;

// Pass the shell script as a single AppleScript argument, never as source.
fn run(script: &str, argument: &str) -> Option<String> {
    let reply = Command::new("/usr/bin/osascript")
        .args(["-e", script, argument])
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !reply.status.success() || reply.stdout.len() > 128 {
        return None;
    }
    Some(std::str::from_utf8(&reply.stdout).ok()?.trim().to_owned())
}

fn install_command(path: &str, has_fuse: bool) -> Option<String> {
    if !BREW.contains(&path) {
        return None;
    }
    let driver = format!("{path} install gromgit/fuse/ntfs-3g-mac");
    Some(if has_fuse {
        driver
    } else {
        format!("{path} install --cask macfuse && {driver}")
    })
}

fn install() -> &'static str {
    if tools().is_some() {
        return "读写组件已安装";
    }
    let Some(command) = brew().and_then(|p| install_command(p, Path::new(FUSE).is_file())) else {
        return "请先安装 Homebrew";
    };
    if run(TERMINAL, &command).as_deref() == Some("opened") {
        "请在终端完成安装，按系统提示允许扩展"
    } else {
        "无法打开终端，请检查自动化权限"
    }
}

fn mount_hash(mount: &str) -> Option<String> {
    // The original mount point may contain shell syntax. Only the digest
    // goes into the administrator request, even for seemingly simple labels.
    let mut cmd = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let sent = cmd
        .stdin
        .take()
        .is_some_and(|mut input| input.write_all(mount.as_bytes()).is_ok());
    let out = cmd.wait_with_output().ok()?;
    if !sent || !out.status.success() {
        return None;
    }
    Some(
        std::str::from_utf8(&out.stdout)
            .ok()?
            .split_whitespace()
            .next()?
            .into(),
    )
}

fn decimal(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn partition(device: &str) -> Option<&str> {
    let (disk, part) = device.strip_prefix("disk")?.split_once('s')?;
    if !decimal(disk)
        || !decimal(part)
        || disk.len() > 9
        || part.len() > 9
        || (disk != "0" && disk.starts_with('0'))
        || part.starts_with('0')
    {
        return None;
    }
    Some(&device[..4 + disk.len()])
}

fn safe_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
        && id.bytes().any(|b| b != b'0' && b != b'-')
}

fn mount_command(v: &Volume, tools: &Tools, digest: &str, user: (u32, u32)) -> Option<String> {
    let root = partition(&v.device)?;
    let (uid, gid) = user;
    if !v.can_remount()
        || !safe_id(&v.id)
        || uid == 0
        || gid == 0
        || !BINS.contains(&tools.bin)
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || [&tools.probe, &tools.mount]
            .iter()
            .any(|s| s.split(':').count() != 6 || !s.split(':').all(decimal))
    {
        return None;
    }
    Some(format!(
        "whole={root}\nslice={}\nuuid={}\nowner={uid}\ngroup={gid}\nlocation={digest}\nbin={}\nprobe_stamp={}\nmount_stamp={}\n{REMOUNT}",
        v.device,
        v.id.to_ascii_uppercase(),
        tools.bin,
        tools.probe,
        tools.mount
    ))
}

// Re-read the live device metadata after authorization, after unmounting and
// again after the probe. Keep the old volume path out of all command lines.
// Do not reuse, chown, recursively remove or mount on an existing directory.
const REMOUNT: &str = r#"
set -uf
umask 077
PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH
unset ENV BASH_ENV CDPATH PERL5LIB PERL5OPT
cd / || exit 1
dev="/dev/$slice"
target="/Volumes/Clipline-$uuid"
probe="$bin/ntfs-3g.probe"
tool="$bin/ntfs-3g"
result=changed
detached=0
created=
driver_stamp() { /usr/bin/stat -L -f '%d:%i:%u:%z:%m:%c' "$1"; }
check_driver() {
    [ -x "$probe" ] && [ -x "$tool" ] &&
    [ "$(driver_stamp "$probe")" = "$probe_stamp" ] &&
    [ "$(driver_stamp "$tool")" = "$mount_stamp" ]
}
plist_field() {
    value=$(printf '%s' "$1" | /usr/bin/plutil -extract "$2" raw -o - - 2>/dev/null) || return 1
    printf '%s' "$value"
}
is_true() { [ "$1" = true ] || [ "$1" = 1 ]; }
is_false() { [ "$1" = false ] || [ "$1" = 0 ]; }
load_usb_identity() {
    [ -b "$dev" ] && [ ! -L "$dev" ] || return 1
    parent=$(/usr/sbin/diskutil info -plist "$whole") || return 1
    part=$(/usr/sbin/diskutil info -plist "$slice") || return 1
    [ "$(plist_field "$parent" DeviceIdentifier)" = "$whole" ] &&
    [ "$(plist_field "$parent" BusProtocol)" = USB ] &&
    [ "$(plist_field "$parent" VirtualOrPhysical)" = Physical ] &&
    is_false "$(plist_field "$parent" Internal)" &&
    ! is_true "$(plist_field "$part" Internal)" &&
    ! is_true "$(plist_field "$part" OSInternalMedia)" &&
    [ "$(plist_field "$part" DeviceIdentifier)" = "$slice" ] &&
    [ "$(plist_field "$part" DeviceNode)" = "$dev" ] &&
    [ "$(plist_field "$part" ParentWholeDisk)" = "$whole" ] &&
    [ "$(plist_field "$part" VolumeUUID | /usr/bin/tr '[:lower:]' '[:upper:]')" = "$uuid" ]
}
ntfs_ready() {
    load_usb_identity &&
    is_true "$(plist_field "$parent" WritableMedia)" &&
    ! is_false "$(plist_field "$part" WritableMedia)" &&
    [ "$(plist_field "$part" FilesystemType)" = ntfs ]
}
not_mounted() {
    [ -z "$(plist_field "$part" MountPoint)" ] && ! is_true "$(plist_field "$part" Mounted)"
}
same_directory() {
    [ -n "$created" ] && [ -d "$target" ] && [ ! -L "$target" ] &&
    [ "$(/usr/bin/stat -f '%d:%i:%u' "$target")" = "$created" ]
}
cleanup_on_exit() {
    trap - EXIT HUP INT TERM
    if [ "$detached" = 1 ]; then
        result=check
        if same_directory && load_usb_identity && not_mounted && /usr/sbin/diskutil mount readOnly "$dev" >/dev/null 2>&1; then
            result=restored
        fi
    fi
    if same_directory; then /bin/rmdir "$target" >/dev/null 2>&1 || :; fi
    printf '%s' "$result"
}
trap cleanup_on_exit EXIT || exit 1
trap 'exit 1' HUP INT TERM || exit 1
check_driver && ntfs_ready || exit 0
is_false "$(plist_field "$part" WritableVolume)" || exit 0
point=$(plist_field "$part" MountPoint) || exit 0
[ -n "$point" ] || exit 0
actual=$(printf '%s' "$point" | /usr/bin/shasum -a 256 | /usr/bin/cut -d' ' -f1)
[ "$actual" = "$location" ] || exit 0
result=directory
[ -d /Volumes ] && [ ! -L /Volumes ] && [ "$(/usr/bin/stat -f %u /Volumes)" = 0 ] || exit 0
/bin/mkdir -m 700 "$target" || exit 0
created=$(/usr/bin/stat -f '%d:%i:%u' "$target") || exit 0
same_directory && [ "$(/usr/bin/stat -f %u "$target")" = 0 ] || exit 0
result=busy
/usr/sbin/diskutil unmount "$dev" >/dev/null 2>&1 || exit 0
detached=1
ntfs_ready && not_mounted && check_driver || exit 0
"$probe" --readwrite "$dev" </dev/null >/dev/null 2>&1 || exit 0
ntfs_ready && not_mounted && same_directory && check_driver || exit 0
"$tool" "$dev" "$target" -o "rw,norecover,windows_names,local,uid=$owner,gid=$group,umask=077,fsname=$dev,nosuid,nodev" </dev/null >/dev/null 2>&1 || exit 0
trap - EXIT HUP INT TERM
printf '%s' done
"#;

fn writable(original: &Volume, current: &Volume) -> bool {
    current.device == original.device
        && current.id.eq_ignore_ascii_case(&original.id)
        && current.mount == format!("/Volumes/Clipline-{}", original.id.to_ascii_uppercase())
        && current.ntfs()
        && !current.read_only
        && !current.media_locked
}

#[cfg(target_os = "macos")]
fn user_can_write(path: &str) -> bool {
    let Ok(path) = std::ffi::CString::new(path) else {
        return false;
    };
    // SAFETY: a live NUL-terminated path. access checks the invoking user's
    // effective ability to write without creating a file on the volume.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}
#[cfg(not(target_os = "macos"))]
fn user_can_write(_: &str) -> bool {
    false
}

fn mount(v: &Volume) -> &'static str {
    if !v.can_remount() || !macos::verified(v) {
        return "设备或挂载状态已变化，请重新确认";
    }
    let Some(tools) = tools() else {
        return "未找到完整的读写组件";
    };
    let Some(cmd) = mount_hash(&v.mount).and_then(|hash| mount_command(v, &tools, &hash, owner()))
    else {
        return "未能核对磁盘与驱动信息";
    };
    match run(ADMIN, &cmd).as_deref() {
        Some("done") => {
            std::thread::sleep(std::time::Duration::from_millis(350));
            if macos::scan().is_ok_and(|all| {
                all.iter()
                    .any(|item| writable(v, item) && user_can_write(&item.mount))
            }) {
                "已确认该卷可读写"
            } else {
                "尚未确认可写，请检查卷状态"
            }
        }
        Some("changed") => "设备或驱动已变化，请重新确认",
        Some("cancelled") => "已取消授权",
        Some("busy") => "无法卸载，请先关闭占用该卷的文件",
        Some("directory") => "挂载目录不可用，已保留原卷",
        Some("restored") => "未通过读写检查，已恢复只读挂载",
        Some("check") => "请检查磁盘状态，必要时手动挂载",
        _ => "操作未完成，请检查授权和磁盘状态",
    }
}

pub(super) fn perform(action: Action) -> String {
    match action {
        Action::Install => install(),
        Action::Mount(v) => mount(&v),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Kind;
    const HASH: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn selection() -> Volume {
        Volume {
            id: "D814A943-52C5-4F2A-AEC3-BC0C57646FA9".into(),
            device: "disk42s3".into(),
            name: "A 'quoted' label".into(),
            mount: "/Volumes/$(do-not-run); field notes".into(),
            filesystem: "NTFS".into(),
            kind: Kind::Drive,
            total: 100,
            free: 40,
            read_only: true,
            media_locked: false,
        }
    }

    fn programs() -> Tools {
        Tools {
            bin: BINS[0],
            probe: "1:2:501:410:50000:50000".into(),
            mount: "1:3:501:610:50000:50000".into(),
        }
    }

    // Parse only. No installer, disk utility, mount or authorization is run.
    fn check_syntax(s: &str) {
        let mut sh = Command::new("/bin/sh")
            .env_clear()
            .arg("-n")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        sh.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
        assert!(sh.wait().unwrap().success());
    }

    #[test]
    fn install_uses_only_fixed_homebrew_commands_in_a_new_terminal() {
        for path in BREW {
            let both = install_command(path, false).unwrap();
            check_syntax(&both);
            assert_eq!(
                both,
                format!("{path} install --cask macfuse && {path} install gromgit/fuse/ntfs-3g-mac")
            );
            let driver = install_command(path, true).unwrap();
            check_syntax(&driver);
            assert_eq!(driver, format!("{path} install gromgit/fuse/ntfs-3g-mac"));
        }
        assert!(install_command("/tmp/brew", false).is_none());
        assert!(!TERMINAL.contains("administrator privileges"));
        assert!(ADMIN.contains("with administrator privileges"));
    }

    #[test]
    fn script_rejects_invalid_identifiers_owners_and_changed_tools() {
        for bad in [
            "disk4",
            "disk04s1",
            "disk4s0",
            "disk4s1s1",
            "/dev/disk4s1",
            "disk4s1;exit",
            "disk4s1\n",
            "disk4s☃",
        ] {
            let mut v = selection();
            v.device = bad.into();
            assert!(mount_command(&v, &programs(), HASH, (501, 20)).is_none());
        }
        for id in [
            "",
            "D814A943-52C5-4F2A-AEC3-BC0C57646FA;",
            "00000000-0000-0000-0000-000000000000",
        ] {
            let mut v = selection();
            v.id = id.into();
            assert!(mount_command(&v, &programs(), HASH, (501, 20)).is_none());
        }
        assert!(mount_command(&selection(), &programs(), HASH, (0, 20)).is_none());
        assert!(mount_command(&selection(), &programs(), "x;exit", (501, 20)).is_none());
        let mut tools = programs();
        tools.bin = "/tmp/fake-driver";
        assert!(mount_command(&selection(), &tools, HASH, (501, 20)).is_none());
        tools = programs();
        tools.probe.push_str(";exit");
        assert!(mount_command(&selection(), &tools, HASH, (501, 20)).is_none());
        let mut v = selection();
        v.media_locked = true;
        assert!(mount_command(&v, &programs(), HASH, (501, 20)).is_none());
    }

    #[test]
    fn script_checks_identity_before_switching_and_preserves_data() {
        let v = selection();
        let script = mount_command(&v, &programs(), HASH, (501, 20)).unwrap();
        check_syntax(&script);
        for value in [&v.name, &v.mount] {
            assert!(!script.contains(value.as_str()));
        }
        for required in [
            "whole=disk42\nslice=disk42s3\n",
            "VolumeUUID",
            "WritableMedia",
            "WritableVolume",
            "VirtualOrPhysical",
            "BusProtocol",
            "fsname=$dev,nosuid,nodev",
            "umask=077",
            "norecover",
            "windows_names",
            "diskutil mount readOnly",
            "same_directory",
            "/bin/rmdir",
        ] {
            assert!(script.contains(required));
        }
        for forbidden in [
            "force",
            "remove_hiberfile",
            "ntfsfix",
            "mkdir -p",
            "rm -r",
            "eval ",
            "sudo ",
        ] {
            assert!(!script.contains(forbidden));
        }
        let unmount = script.find("diskutil unmount").unwrap();
        let probe = script.find("--readwrite").unwrap();
        let write = script.find("rw,norecover").unwrap();
        assert!(script[..unmount].contains("trap cleanup_on_exit EXIT"));
        assert!(script[..unmount].contains("check_driver && ntfs_ready"));
        assert!(script[unmount..probe].contains("ntfs_ready && not_mounted"));
        assert!(script[probe..write].contains("ntfs_ready && not_mounted && same_directory"));
    }

    #[test]
    fn user_message_requires_the_same_volume_under_the_expected_mount() {
        let before = selection();
        let mut after = before.clone();
        after.read_only = false;
        assert!(!writable(&before, &after));
        after.mount = format!("/Volumes/Clipline-{}", before.id);
        assert!(writable(&before, &after));
        after.read_only = true;
        assert!(!writable(&before, &after));
        after.read_only = false;
        after.id.clear();
        assert!(!writable(&before, &after));
    }
}
