//! Auxiliary Linux desktop inventory. Keep lsblk's tree: a logical volume
//! is eligible only if every backing device is positively identified as USB.
use super::{Kind, Volume};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const LIMIT: usize = 2 * 1024 * 1024;

pub(super) fn scan() -> Result<Vec<Volume>, String> {
    let data = lsblk()?;
    // The block device can be writable while the mount itself is read-only.
    let mut mounts = String::new();
    if let Ok(file) = std::fs::File::open("/proc/self/mounts") {
        let _ = file.take(LIMIT as u64).read_to_string(&mut mounts);
    }
    parse(&data, &mounts)
}

fn lsblk() -> Result<Vec<u8>, String> {
    let mut child = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,TYPE,TRAN,RM,RO,FSTYPE,UUID,LABEL,MOUNTPOINT,FSSIZE,FSAVAIL",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "无法启动 lsblk")?;
    let (tx, rx) = mpsc::channel();
    let result = (|| {
        let output = child.stdout.take().ok_or("无法读取磁盘列表")?;
        thread::Builder::new()
            .name("lsblk-output".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                if output
                    .take(LIMIT as u64 + 1)
                    .read_to_end(&mut bytes)
                    .is_ok()
                {
                    let _ = tx.send(bytes);
                }
            })
            .map_err(|_| "无法读取磁盘列表")?;
        let bytes = rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "读取磁盘列表超时或中断")?;
        if bytes.len() > LIMIT {
            return Err("磁盘列表过大");
        }
        // A child that closes stdout but never exits must also be reaped.
        for _ in 0..30 {
            if let Ok(Some(status)) = child.try_wait() {
                return status.success().then_some(bytes).ok_or("无法读取磁盘列表");
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err("读取磁盘列表超时")
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.map_err(String::from)
}

fn parse(data: &[u8], mounts: &str) -> Result<Vec<Volume>, String> {
    let tree: Value = serde_json::from_slice(data).map_err(|_| "磁盘列表格式错误")?;
    let roots = tree["blockdevices"].as_array().ok_or("磁盘列表格式错误")?;
    let mut found = Vec::new();
    let mut excluded = HashSet::new();
    for root in roots {
        let kind = if root["type"] == "disk" && root["tran"] == "usb" {
            Some(if flag(&root["rm"]) {
                Kind::Flash
            } else {
                Kind::Drive
            })
        } else {
            None
        };
        collect(root, kind, false, &mut found, &mut excluded);
    }
    // lsblk repeats a shared LVM node under each of its physical parents.
    found.retain(|v| !excluded.contains(v.device.as_str()));
    for line in mounts.lines() {
        let mut columns = line.split_ascii_whitespace();
        if let Some(path) = columns.nth(1)
            && columns
                .nth(1)
                .is_some_and(|opts| opts.split(',').any(|opt| opt == "ro"))
        {
            let mount = path.replace(r"\040", " ").replace(r"\134", "\\");
            for v in found.iter_mut().filter(|v| v.mount == mount) {
                v.read_only = true;
            }
        }
    }
    Ok(found)
}

fn flag(v: &Value) -> bool {
    v == true || v == 1 || v == "1"
}

fn collect<'a>(
    row: &'a Value,
    kind: Option<Kind>,
    locked: bool,
    found: &mut Vec<Volume>,
    excluded: &mut HashSet<&'a str>,
) {
    let ro = locked || flag(&row["ro"]);
    if let Some(device) = row["path"].as_str() {
        if let Some(k) = kind {
            if let Some(v) = mounted(row, device, k, ro) {
                found.push(v);
            }
        } else {
            excluded.insert(device);
        }
    }
    if let Some(children) = row["children"].as_array() {
        for child in children {
            let source = kind.filter(|_| {
                matches!(child["type"].as_str(), Some("part" | "lvm" | "crypt"))
                    && matches!(child["tran"].as_str(), None | Some("" | "usb"))
            });
            collect(child, source, ro, found, excluded);
        }
    }
}

fn mounted(row: &Value, device: &str, kind: Kind, read_only: bool) -> Option<Volume> {
    let mount = row["mountpoint"].as_str()?;
    if !device.starts_with("/dev/")
        || !mount.starts_with('/')
        || matches!(mount, "/" | "/boot" | "/boot/efi")
        || mount.chars().any(char::is_control)
    {
        return None;
    }
    let bytes = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
    let total = bytes(&row["fssize"]).filter(|n| *n > 0)?;
    let free = bytes(&row["fsavail"]).filter(|n| *n <= total)?;
    let fs = row["fstype"].as_str().filter(|v| !v.is_empty())?;
    let name = row["label"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| mount.rsplit('/').next().unwrap_or(device));
    let filesystem = match fs {
        "ntfs" | "ntfs3" => "NTFS".into(),
        "exfat" => "exFAT".into(),
        _ => fs.to_ascii_uppercase(),
    };
    Some(Volume {
        device: device.into(),
        id: row["uuid"].as_str().unwrap_or(device).into(),
        name: name.into(),
        mount: mount.into(),
        filesystem,
        kind,
        total,
        free,
        read_only,
        media_locked: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn disk(tran: &str, children: Vec<Value>) -> Value {
        json!({"type":"disk","tran":tran,"rm":true,"children":children})
    }

    fn volume(kind: &str) -> Value {
        json!({"type":kind,"path":"/dev/test","mountpoint":"/mnt/USB Disk","fstype":"ntfs","fssize":"100","fsavail":74})
    }

    fn inventory(disks: Vec<Value>) -> Vec<Volume> {
        let json = json!({"blockdevices":disks}).to_string();
        parse(
            json.as_bytes(),
            r"/dev/test /mnt/USB\040Disk ntfs ro,nosuid 0 0",
        )
        .unwrap()
    }

    #[test]
    fn requires_usb_for_every_ancestor_of_a_logical_volume() {
        for bus in ["sata", "nvme", "", "virtio"] {
            assert!(inventory(vec![disk(bus, vec![volume("part")])]).is_empty());
            let shared = volume("lvm");
            assert!(
                inventory(vec![
                    disk(bus, vec![shared.clone()]),
                    disk("usb", vec![shared])
                ])
                .is_empty()
            );
        }
        let mut physical = volume("part");
        physical["mountpoint"] = Value::Null;
        physical["children"] = json!([volume("lvm")]);
        let result = inventory(vec![disk("usb", vec![physical])]);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].free, 74);
        assert_eq!(result[0].name, "USB Disk");
        assert_eq!(result[0].kind, Kind::Flash);
        assert!(result[0].read_only);
    }

    #[test]
    fn accepts_formatted_usb_disk_and_skips_empty_or_invalid_metadata() {
        let mut drive = volume("disk");
        drive["tran"] = json!("usb");
        drive["mountpoint"] = json!("/media/资料");
        drive["fstype"] = json!("exfat");
        let result = inventory(vec![drive.clone()]);
        assert_eq!(result[0].kind, Kind::Drive);
        assert_eq!(result[0].filesystem, "exFAT");
        assert!(!result[0].read_only);
        for (k, v) in [
            ("fsavail", json!(110)),
            ("fssize", Value::Null),
            ("mountpoint", json!("[SWAP]")),
        ] {
            let mut invalid = drive.clone();
            invalid[k] = v;
            assert!(inventory(vec![invalid]).is_empty());
        }
        assert!(parse(b"{}", "").is_err());
        assert!(parse(b"{", "").is_err());
    }
}
