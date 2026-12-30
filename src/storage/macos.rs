//! Read-only USB inventory. All calls run inside the bounded storage helper.
//! Only validated BSD identifiers, never a volume label or path, become argv.
use super::{Kind, Volume};
use plist::{Dictionary, Value};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    process::{Command, Stdio},
};

const PHYSICAL: &[&str] = &["list", "-plist", "external", "physical"];
const EXTERNAL: &[&str] = &["list", "-plist", "external"];

type Reply = Result<Dictionary, String>;

fn diskutil(args: &[&str]) -> Reply {
    let reply = Command::new("/usr/sbin/diskutil")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "无法启动磁盘工具")?;
    if !reply.status.success() || reply.stdout.len() > 8 * 1024 * 1024 {
        return Err("无法读取外接磁盘，请重新扫描".into());
    }
    Value::from_reader(Cursor::new(reply.stdout))
        .ok()
        .and_then(Value::into_dictionary)
        .ok_or_else(|| "无法识别磁盘工具返回的信息".into())
}

fn text<'a>(d: &'a Dictionary, key: &str) -> Option<&'a str> {
    d.get(key)?.as_string().filter(|s| !s.is_empty())
}

fn flag(d: &Dictionary, key: &str) -> Option<bool> {
    d.get(key)?.as_boolean()
}

fn rows<'a>(d: &'a Dictionary, key: &str) -> impl Iterator<Item = &'a Dictionary> {
    d.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_dictionary)
}

// Accept diskN and diskNsM, excluding snapshots, alternate device nodes,
// paths, leading zeroes and strings that could be parsed as options.
fn whole(id: &str) -> Option<&str> {
    let digits = |s: &str| {
        !s.is_empty()
            && s.len() <= 9
            && (s == "0" || !s.starts_with('0'))
            && s.bytes().all(|b| b.is_ascii_digit())
    };
    let suffix = id.strip_prefix("disk")?;
    let (disk, part) = suffix.split_once('s').unwrap_or((suffix, ""));
    if !digits(disk) || (disk != suffix && (!digits(part) || part == "0")) {
        return None;
    }
    Some(&id[..4 + disk.len()])
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
        && id.bytes().any(|b| b != b'0' && b != b'-')
}

fn info(query: &mut impl FnMut(&[&str]) -> Reply, device: &str) -> Option<Dictionary> {
    whole(device)?;
    let d = query(&["info", "-plist", device]).ok()?;
    if text(&d, "DeviceIdentifier")? != device
        || text(&d, "DeviceNode").is_some_and(|v| v.strip_prefix("/dev/") != Some(device))
        || flag(&d, "Internal") == Some(true)
        || flag(&d, "OSInternalMedia") == Some(true)
        || flag(&d, "APFSSnapshot") == Some(true)
    {
        return None;
    }
    Some(d)
}

fn usb(d: &Dictionary) -> bool {
    flag(d, "Internal") == Some(false)
        && flag(d, "WholeDisk") != Some(false)
        && text(d, "VirtualOrPhysical").is_none_or(|v| v.eq_ignore_ascii_case("Physical"))
        && text(d, "BusProtocol").is_some_and(|v| v.eq_ignore_ascii_case("USB"))
}

fn writable_media(d: &Dictionary) -> Option<bool> {
    flag(d, "WritableMedia").or_else(|| flag(d, "ReadOnlyMedia").map(|v| !v))
}

fn mount_name(mount: &str) -> Option<&str> {
    let name = mount.strip_prefix("/Volumes/")?;
    (!matches!(name, "" | "." | "..") && !name.contains('/') && !name.chars().any(char::is_control))
        .then_some(name)
}

const MANAGED_PREFIX: &str = "/Volumes/Clipline-";

struct FuseMount {
    device: String,
    mount: String,
    read_only: bool,
    space: Option<(u64, u64)>,
}

fn fuse_type(fs: &str) -> bool {
    matches!(
        fs,
        "macfuse" | "osxfuse" | "fusefs" | "ntfs-3g" | "fuse.ntfs-3g"
    )
}

impl FuseMount {
    fn from_mount(
        from: &str,
        to: &str,
        fs: &str,
        read_only: bool,
        blocks: u64,
        available: u64,
        block_size: u32,
    ) -> Option<Self> {
        let device = from.strip_prefix("/dev/")?;
        if whole(device)? == device || !fuse_type(fs) || !uuid(to.strip_prefix(MANAGED_PREFIX)?) {
            return None;
        }
        let unit = u64::from(block_size);
        let total = blocks.checked_mul(unit)?;
        let free = available.checked_mul(unit)?;
        Some(Self {
            device: device.to_owned(),
            mount: to.to_owned(),
            read_only,
            space: (total > 0 && free <= total).then_some((total, free)),
        })
    }

    fn matches(&self, parent: &Dictionary, d: &Dictionary) -> bool {
        let root = whole(&self.device);
        usb(parent)
            && text(parent, "DeviceIdentifier") == root
            && text(d, "ParentWholeDisk") == root
            && text(d, "DeviceIdentifier") == Some(self.device.as_str())
            && text(d, "MountPoint").is_none_or(|path| path == self.mount)
            && text(d, "VolumeUUID").is_some_and(|v| {
                self.mount
                    .strip_prefix(MANAGED_PREFIX)
                    .is_some_and(|id| id.eq_ignore_ascii_case(v))
            })
            && text(d, "FilesystemType")
                .is_some_and(|s| s.eq_ignore_ascii_case("ntfs") || fuse_type(s))
    }
}

#[cfg(target_os = "macos")]
fn fuse_mounts() -> Vec<FuseMount> {
    fn field(buf: &[libc::c_char]) -> Option<&str> {
        // SAFETY: c_char and u8 share size and alignment. Never scan beyond
        // the fixed kernel buffer if an entry is truncated or lacks a NUL.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len()) };
        std::ffi::CStr::from_bytes_until_nul(bytes)
            .ok()?
            .to_str()
            .ok()
    }
    let mut base = std::ptr::null_mut();
    // SAFETY: scan is the only mount-table reader in the storage subprocess.
    // The system owns this array until the next call. Copy all fields before
    // invoking another API. NOWAIT never probes an offline network mount.
    let count = unsafe { libc::getmntinfo(&mut base, libc::MNT_NOWAIT) };
    if count <= 0 || base.is_null() {
        return vec![];
    }
    let rows = unsafe { std::slice::from_raw_parts(base, count as usize) };
    rows.iter()
        .filter_map(|m| {
            FuseMount::from_mount(
                field(&m.f_mntfromname)?,
                field(&m.f_mntonname)?,
                field(&m.f_fstypename)?,
                m.f_flags & libc::MNT_RDONLY as u32 != 0,
                m.f_blocks,
                m.f_bavail,
                m.f_bsize,
            )
        })
        .collect()
}

// Some diskutil versions report a partition size but omit available
// space for NTFS. Read filesystem metadata only in the disposable child.
// Reject a path that was unmounted and now resolves to the system volume.
#[cfg(target_os = "macos")]
fn mounted_space(device: &str, mount: &str) -> Option<(u64, u64)> {
    use std::{ffi::CString, mem::MaybeUninit};
    let path = CString::new(mount).ok()?;
    let mut buffer = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: path is NUL-terminated and statfs initializes the struct on success.
    if unsafe { libc::statfs(path.as_ptr(), buffer.as_mut_ptr()) } != 0 {
        return None;
    }
    let stats = unsafe { buffer.assume_init() };
    let from = stats.f_mntfromname.map(|b| b as u8);
    let to = stats.f_mntonname.map(|b| b as u8);
    if std::ffi::CStr::from_bytes_until_nul(&from).ok()?.to_bytes()
        != format!("/dev/{device}").as_bytes()
        || std::ffi::CStr::from_bytes_until_nul(&to).ok()? != path.as_c_str()
    {
        return None;
    }
    let block = u64::from(stats.f_bsize);
    let total = stats.f_blocks.checked_mul(block)?;
    let free = stats.f_bavail.checked_mul(block)?;
    (total > 0 && free <= total).then_some((total, free))
}
#[cfg(not(target_os = "macos"))]
fn mounted_space(_: &str, _: &str) -> Option<(u64, u64)> {
    None
}

fn volume(parent: &Dictionary, d: &Dictionary, fuse: Option<&FuseMount>) -> Option<Volume> {
    let device = text(d, "DeviceIdentifier")?;
    let mount = if let Some(m) = fuse {
        if !m.matches(parent, d) {
            return None;
        }
        &m.mount
    } else {
        text(d, "MountPoint")?
    };
    let leaf = mount_name(mount)?;
    // A managed path seen in an old Disk Arbitration snapshot is not proof
    // of a current FUSE mount. Do not infer writable access from that alone.
    if (fuse.is_none()
        && (flag(d, "Mounted") == Some(false)
            || mount.strip_prefix(MANAGED_PREFIX).is_some_and(uuid)))
        || text(d, "ParentWholeDisk").is_some_and(|p| Some(p) != whole(device))
        || matches!(
            text(d, "Content"),
            Some("EFI" | "Apple_Boot" | "Apple_APFS_Recovery")
        )
    {
        return None;
    }
    let kind = if flag(parent, "RemovableMedia").or_else(|| flag(parent, "Removable")) == Some(true)
    {
        Kind::Flash
    } else {
        Kind::Drive
    };
    let name = text(d, "VolumeName")
        .filter(|n| !n.chars().any(char::is_control))
        .unwrap_or(leaf);
    let id = text(d, "VolumeUUID")
        .or_else(|| text(d, "APFSVolumeUUID"))
        .filter(|v| uuid(v))
        .unwrap_or("")
        .to_ascii_uppercase();
    let fs = if fuse.is_some() {
        "ntfs"
    } else {
        text(d, "FilesystemType").or_else(|| text(d, "FilesystemName"))?
    };
    let filesystem = match fs.to_ascii_lowercase().as_str() {
        "ntfs" | "windows nt file system (ntfs)" => "NTFS".into(),
        "exfat" => "exFAT".into(),
        "msdos" => text(d, "FilesystemName").unwrap_or("FAT").into(),
        "hfs" => text(d, "FilesystemName").unwrap_or("HFS+").into(),
        _ => fs.to_ascii_uppercase(),
    };
    let bytes = |key: &str| d.get(key)?.as_unsigned_integer();
    let (total, free) = if let Some(space) = fuse.and_then(|m| m.space) {
        space
    } else {
        let total = [
            "APFSContainerSize",
            "VolumeTotalSpace",
            "VolumeSize",
            "TotalSize",
            "Size",
        ]
        .into_iter()
        .filter_map(bytes)
        .find(|&n| n > 0);
        let free = [
            "APFSContainerFree",
            "VolumeFreeSpace",
            "FreeSpace",
            "VolumeAvailableSpace",
        ]
        .into_iter()
        .find_map(bytes);
        match (total, free) {
            (Some(size), Some(space)) => (size, space.min(size)),
            _ => mounted_space(device, mount)?,
        }
    };
    let media_locked = [parent, d].iter().any(|v| writable_media(v) == Some(false));
    let writable = flag(d, "WritableVolume")
        .or_else(|| flag(d, "ReadOnlyVolume").map(|v| !v))
        .or_else(|| flag(d, "Writable"));
    Some(Volume {
        id,
        device: device.into(),
        name: name.into(),
        mount: mount.into(),
        filesystem,
        kind,
        total,
        free,
        media_locked,
        read_only: media_locked || fuse.map_or(writable != Some(true), |m| m.read_only),
    })
}

pub(super) fn scan() -> Result<Vec<Volume>, String> {
    #[cfg(target_os = "macos")]
    let mounts = fuse_mounts();
    #[cfg(not(target_os = "macos"))]
    let mounts = vec![];
    inventory(&mounts, diskutil)
}

fn inventory(
    mounts: &[FuseMount],
    mut query: impl FnMut(&[&str]) -> Reply,
) -> Result<Vec<Volume>, String> {
    let disks = query(PHYSICAL)?;
    if disks
        .get("AllDisksAndPartitions")
        .and_then(Value::as_array)
        .is_none()
    {
        return Err("磁盘列表格式不受支持".into());
    }
    let mut volumes = Vec::new();
    let mut stores = HashMap::new();
    let mut seen = HashSet::new();
    for disk in rows(&disks, "AllDisksAndPartitions") {
        let Some(root) = text(disk, "DeviceIdentifier").filter(|v| whole(v) == Some(*v)) else {
            continue;
        };
        if !seen.insert(root.to_owned()) {
            continue;
        }
        let Some(parent) = info(&mut query, root).filter(usb) else {
            continue;
        };
        // A flash drive formatted without a partition table mounts directly.
        if let Some(v) = volume(&parent, &parent, None) {
            volumes.push(v);
        }
        for part in rows(disk, "Partitions").chain(std::iter::once(disk)) {
            let Some(device) = text(part, "DeviceIdentifier").filter(|v| whole(v) == Some(root))
            else {
                continue;
            };
            let mut mounted = mounts.iter().filter(|m| m.device == device);
            let fuse = mounted.next();
            if mounted.next().is_some() {
                continue;
            }
            if matches!(
                text(part, "Content"),
                Some("Apple_APFS" | "7C3457EF-0000-11AA-AA11-00306543ECAC")
            ) || text(part, "APFSContainerReference").is_some()
            {
                stores.insert(device.to_owned(), parent.clone());
            } else if (text(part, "MountPoint").is_some() || fuse.is_some())
                && seen.insert(device.to_owned())
                && let Some(d) = info(&mut query, device)
                && let Some(v) = volume(&parent, &d, fuse)
            {
                volumes.push(v);
            }
        }
    }
    // Ordinary USB media never incur an APFS query. A synthesized volume is
    // eligible only through a single physical store on a verified USB disk.
    if !stores.is_empty() {
        let all = query(EXTERNAL)?;
        for container in rows(&all, "AllDisksAndPartitions") {
            let Some(root) = text(container, "DeviceIdentifier").filter(|v| whole(v) == Some(*v))
            else {
                continue;
            };
            let Some([store]) = container
                .get("APFSPhysicalStores")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            else {
                continue;
            };
            let Some(store) = store.as_string().or_else(|| {
                let entry = store.as_dictionary()?;
                text(entry, "DeviceIdentifier").or_else(|| text(entry, "APFSPhysicalStore"))
            }) else {
                continue;
            };
            let Some(parent) = stores.get(store) else {
                continue;
            };
            for row in rows(container, "APFSVolumes") {
                if let Some(device) = text(row, "DeviceIdentifier")
                    && whole(device) == Some(root)
                    && device != root
                    && text(row, "MountPoint").is_some()
                    && seen.insert(device.to_owned())
                    && let Some(d) = info(&mut query, device)
                    && let Some(v) = volume(parent, &d, None)
                    && v.filesystem == "APFS"
                {
                    volumes.push(v);
                }
            }
        }
    }
    volumes.sort_by(|a, b| a.mount.cmp(&b.mount));
    Ok(volumes)
}

/// Re-query the two device nodes immediately before requesting authorization.
/// The privileged operation must also recheck identity after any user prompt.
pub(super) fn verified(volume: &Volume) -> bool {
    confirm(volume, diskutil)
}

fn confirm(expected: &Volume, mut query: impl FnMut(&[&str]) -> Reply) -> bool {
    let device = expected.device.as_str();
    let Some(root) = whole(device).filter(|s| *s != device) else {
        return false;
    };
    if !expected.read_only
        || expected.media_locked
        || expected.filesystem != "NTFS"
        || !uuid(&expected.id)
        || mount_name(&expected.mount).is_none()
        || expected
            .mount
            .strip_prefix(MANAGED_PREFIX)
            .is_some_and(uuid)
    {
        return false;
    }
    let Some(parent) = info(&mut query, root).filter(usb) else {
        return false;
    };
    let Some(d) = info(&mut query, device) else {
        return false;
    };
    text(&parent, "VirtualOrPhysical").is_some_and(|s| s.eq_ignore_ascii_case("Physical"))
        && text(&d, "ParentWholeDisk") == Some(root)
        && text(&d, "FilesystemType").is_some_and(|s| s.eq_ignore_ascii_case("ntfs"))
        && writable_media(&parent) == Some(true)
        && flag(&d, "WritableVolume") == Some(false)
        && volume(&parent, &d, None).is_some_and(|v| {
            !v.media_locked
                && v.id.eq_ignore_ascii_case(&expected.id)
                && v.mount == expected.mount
                && v.total == expected.total
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "CE90AD92-9EA1-4B84-9B99-34408731D99C";

    fn dict(v: serde_json::Value) -> Dictionary {
        plist::to_value(&v).unwrap().into_dictionary().unwrap()
    }

    fn physical() -> Dictionary {
        dict(json!({
            "DeviceIdentifier":"disk4", "DeviceNode":"/dev/disk4", "WholeDisk":true,
            "Internal":false, "VirtualOrPhysical":"Physical", "BusProtocol":"USB",
            "RemovableMedia":false, "WritableMedia":true
        }))
    }

    fn ntfs() -> Dictionary {
        dict(json!({
            "DeviceIdentifier":"disk4s2", "ParentWholeDisk":"disk4", "DeviceNode":"/dev/disk4s2",
            "VolumeUUID":ID, "MountPoint":"/Volumes/Field notes", "Mounted":true,
            "VolumeName":"Field notes", "FilesystemType":"ntfs",
            "VolumeSize":8000, "VolumeFreeSpace":3000, "Writable":true, "WritableVolume":false
        }))
    }

    #[test]
    fn rejects_options_paths_snapshots_and_malformed_disk_names() {
        for bad in [
            "",
            "-plist",
            "/dev/disk1",
            "disk",
            "disk0s",
            "disk1s0",
            "disk4s2s1",
            "disk01s3",
            "disk4s2;disk1",
            "disk4s２",
            "disk2s1\n",
        ] {
            assert!(whole(bad).is_none());
            assert!(info(&mut |_| panic!("unexpected invocation"), bad).is_none());
        }
        assert_eq!(whole("disk12s20"), Some("disk12"));
        assert_eq!(whole("disk0"), Some("disk0"));
        assert!(!uuid("00000000-0000-0000-0000-000000000000"));
    }

    #[test]
    fn only_mounted_usb_slices_are_inspected_once() {
        let mut calls = vec![];
        let result = inventory(&[], |args| {
            calls.push(args.join(" "));
            Ok(match args {
                ["list", "-plist", "external", "physical"] => dict(json!({
                    "AllDisksAndPartitions":[
                        {"DeviceIdentifier":"disk4","Partitions":[
                            {"DeviceIdentifier":"disk4s1","Content":"EFI"},
                            {"DeviceIdentifier":"disk4s2","MountPoint":"/Volumes/Field notes"},
                            {"DeviceIdentifier":"disk4s2","MountPoint":"/Volumes/Field notes"},
                            {"DeviceIdentifier":"disk1s1","MountPoint":"/Volumes/Fake"}
                        ]},
                        {"DeviceIdentifier":"disk6","Partitions":[
                            {"DeviceIdentifier":"disk6s1","MountPoint":"/Volumes/Not USB"}
                        ]}
                    ]
                })),
                ["info", "-plist", "disk4"] => physical(),
                ["info", "-plist", "disk4s2"] => ntfs(),
                ["info", "-plist", "disk6"] => dict(json!({
                    "DeviceIdentifier":"disk6","Internal":false,"BusProtocol":"PCI-Express"
                })),
                _ => panic!("unexpected query: {args:?}"),
            })
        })
        .unwrap();
        assert_eq!(calls.len(), 4);
        assert_eq!(result.len(), 1);
        let v = &result[0];
        assert!(matches!(v.kind, Kind::Drive));
        assert_eq!(v.id, ID);
        assert_eq!(v.filesystem, "NTFS");
        assert!(v.read_only && !v.media_locked);
        assert_eq!((v.total, v.free), (8000, 3000));
    }

    #[test]
    fn apfs_requires_a_known_single_usb_store_and_uses_shared_capacity() {
        let result = inventory(&[], |args| Ok(match args {
            ["list", "-plist", "external", "physical"] => dict(json!({
                "AllDisksAndPartitions":[{"DeviceIdentifier":"disk4","Partitions":[
                    {"DeviceIdentifier":"disk4s1","Content":"Apple_APFS"}
                ]}]
            })),
            ["info", "-plist", "disk4"] => physical(),
            ["list", "-plist", "external"] => dict(json!({
                "AllDisksAndPartitions":[
                    {"DeviceIdentifier":"disk5","APFSPhysicalStores":[{"DeviceIdentifier":"disk4s1"}],
                     "APFSVolumes":[{"DeviceIdentifier":"disk5s1","MountPoint":"/Volumes/Video"}]},
                    {"DeviceIdentifier":"disk7","APFSPhysicalStores":[{"DeviceIdentifier":"disk1s1"}],
                     "APFSVolumes":[{"DeviceIdentifier":"disk7s1","MountPoint":"/Volumes/Internal"}]},
                    {"DeviceIdentifier":"disk8","APFSPhysicalStores":["disk4s1", "disk1s2"],
                     "APFSVolumes":[{"DeviceIdentifier":"disk8s1","MountPoint":"/Volumes/Fusion"}]}
                ]
            })),
            ["info", "-plist", "disk5s1"] => dict(json!({
                "DeviceIdentifier":"disk5s1","ParentWholeDisk":"disk5","VirtualOrPhysical":"Virtual",
                "FilesystemType":"apfs","VolumeUUID":ID,"MountPoint":"/Volumes/Video",
                "APFSContainerSize":3000,"APFSContainerFree":2000,"VolumeSize":500,
                "WritableVolume":true
            })),
            _ => panic!("unexpected query: {args:?}"),
        })).unwrap();
        assert_eq!(result.len(), 1);
        let v = &result[0];
        assert_eq!((v.total, v.free), (3000, 2000));
        assert_eq!(v.name, "Video");
        assert_eq!(v.filesystem, "APFS");
        assert!(!v.read_only);
    }

    #[test]
    fn whole_usb_media_can_be_listed_without_a_uuid_but_never_remounted() {
        let mut d = physical();
        for (key, value) in dict(json!({
            "MountPoint":"/Volumes/My USB", "RemovableMedia":true, "FilesystemType":"exfat",
            "WritableMedia":false, "WritableVolume":true, "VolumeSize":500, "VolumeFreeSpace":600,
            "DiskUUID":ID
        })) {
            d.insert(key, value);
        }
        let v = volume(&d, &d, None).unwrap();
        assert!(v.id.is_empty());
        assert!(matches!(v.kind, Kind::Flash));
        assert!(v.media_locked && v.read_only);
        assert_eq!(v.free, 500);
        assert!(!confirm(&v, |_| panic!("must not query whole drives")));
    }

    #[test]
    fn mounted_macfuse_volume_survives_diskutil_reporting_it_unmounted() {
        let path = format!("{MANAGED_PREFIX}{ID}");
        let mut mounted =
            FuseMount::from_mount("/dev/disk4s2", &path, "macfuse", false, 200, 50, 512).unwrap();
        let mut d = ntfs();
        d.remove("MountPoint");
        d.insert("Mounted".into(), false.into());
        let query = |args: &[&str]| {
            Ok(match args {
                ["list", "-plist", "external", "physical"] => dict(json!({
                    "AllDisksAndPartitions":[{"DeviceIdentifier":"disk4","Partitions":[
                        {"DeviceIdentifier":"disk4s2","Content":"Microsoft Basic Data"}
                    ]}]
                })),
                ["info", "-plist", "disk4"] => physical(),
                ["info", "-plist", "disk4s2"] => d.clone(),
                _ => panic!("unexpected query: {args:?}"),
            })
        };
        assert!(inventory(&[], query).unwrap().is_empty());
        let result = inventory(std::slice::from_ref(&mounted), query).unwrap();
        assert_eq!(result.len(), 1);
        let v = &result[0];
        assert_eq!(v.mount, path);
        let mut stale = ntfs();
        stale.insert("MountPoint".into(), Value::from(path.clone()));
        assert!(volume(&physical(), &stale, None).is_none());
        assert_eq!(v.filesystem, "NTFS");
        assert_eq!((v.total, v.free), (102_400, 25_600));
        assert!(!v.read_only);
        mounted.read_only = true;
        let v = volume(&physical(), &d, Some(&mounted)).unwrap();
        assert!(v.read_only);
        assert!(!confirm(&v, |_| panic!(
            "do not remount an existing FUSE volume"
        )));
        mounted.read_only = false;
        d.insert("WritableMedia".into(), false.into());
        let v = volume(&physical(), &d, Some(&mounted)).unwrap();
        assert!(v.media_locked && v.read_only);
    }

    #[test]
    fn mount_table_alone_never_confers_usb_identity() {
        let path = format!("{MANAGED_PREFIX}{ID}");
        let from = "/dev/disk4s2";
        for (src, dest, fs) in [
            ("/dev/disk4", path.as_str(), "macfuse"),
            ("/dev/disk4s2/../disk7", &path, "macfuse"),
            ("disk4s2", &path, "macfuse"),
            (from, "/Volumes/Clipline-not-a-uuid", "macfuse"),
            (from, "/Volumes/Data", "macfuse"),
            (from, &path, "smbfs"),
        ] {
            assert!(FuseMount::from_mount(src, dest, fs, false, 100, 10, 512).is_none());
        }
        let m = FuseMount::from_mount(from, &path, "macfuse", false, 100, 10, 512).unwrap();
        let mut drive = physical();
        let mut part = ntfs();
        assert!(!m.matches(&drive, &part));
        part.remove("MountPoint");
        assert!(m.matches(&drive, &part));
        drive.insert("Internal".into(), true.into());
        assert!(!m.matches(&drive, &part));
        part.insert(
            "VolumeUUID".into(),
            "20646B8C-4D78-47BC-93F7-12FDE1D8D478".into(),
        );
        assert!(!m.matches(&physical(), &part));
        part.remove("VolumeUUID");
        assert!(!m.matches(&physical(), &part));
    }

    #[test]
    fn reuse_of_a_bsd_name_is_not_proof_of_identity() {
        let mut expected = volume(&physical(), &ntfs(), None).unwrap();
        let valid = |v: &Volume, parent: Dictionary, child: Dictionary| {
            confirm(v, |args| {
                Ok(match args {
                    ["info", "-plist", "disk4"] => parent.clone(),
                    ["info", "-plist", "disk4s2"] => child.clone(),
                    _ => panic!("unexpected query: {args:?}"),
                })
            })
        };
        assert!(valid(&expected, physical(), ntfs()));
        for (key, value) in [
            (
                "VolumeUUID",
                Value::from("A80A95DE-B47B-4E9D-8C18-31AD4160D4D0"),
            ),
            ("MountPoint", Value::from("/Volumes/Replaced")),
            ("ParentWholeDisk", Value::from("disk3")),
            ("FilesystemType", Value::from("apfs")),
            ("Mounted", Value::from(false)),
            ("WritableVolume", Value::from(true)),
            ("WritableMedia", Value::from(false)),
        ] {
            let mut d = ntfs();
            d.insert(key.into(), value);
            assert!(!valid(&expected, physical(), d));
        }
        for (key, value) in [
            ("Internal", Value::from(true)),
            ("VirtualOrPhysical", Value::from("Virtual")),
            ("WritableMedia", Value::from(false)),
            ("BusProtocol", Value::from("Thunderbolt")),
        ] {
            let mut parent = physical();
            parent.insert(key.into(), value);
            assert!(!valid(&expected, parent, ntfs()));
        }
        expected.id.clear();
        assert!(!confirm(&expected, |_| panic!(
            "must not query without a UUID"
        )));
    }
}
