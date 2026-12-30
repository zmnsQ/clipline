//! Mounted USB volumes only. Query device metadata without requesting
//! read/write access to the underlying disk or changing its mount state.
use super::{Kind, Volume};
use std::{
    mem::{offset_of, size_of},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_MORE_DATA, ERROR_NO_MORE_FILES, ERROR_WRITE_PROTECT, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::{
        BusTypeUsb, CreateFileW, FILE_DEVICE_DISK, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetDiskFreeSpaceExW, GetDriveTypeW,
        GetVolumeInformationW, GetVolumePathNamesForVolumeNameW, OPEN_EXISTING,
    },
    System::{
        Diagnostics::Debug::{GetThreadErrorMode, SEM_FAILCRITICALERRORS, SetThreadErrorMode},
        IO::DeviceIoControl,
        Ioctl::{
            IOCTL_DISK_IS_WRITABLE, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY,
            PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
            STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
        },
        SystemServices::FILE_READ_ONLY_VOLUME,
        WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
    },
};

pub(super) fn scan() -> Result<Vec<Volume>, String> {
    // Suppress system dialogs for empty card readers on this worker only.
    let old_mode = unsafe { GetThreadErrorMode() };
    unsafe { SetThreadErrorMode(old_mode | SEM_FAILCRITICALERRORS, null_mut()) };
    let result = mounted_volumes();
    unsafe { SetThreadErrorMode(old_mode, null_mut()) };
    result
}

fn mounted_volumes() -> Result<Vec<Volume>, String> {
    let mut volumes = Vec::new();
    let mut path = [0u16; 64]; // \\?\Volume{GUID}\ plus NUL
    // SAFETY: the enumeration handle is only used for this loop and closed
    // with FindVolumeClose. All metadata queries use the volume GUID, not
    // a drive letter that could be reused after the device was unplugged.
    unsafe {
        let search = FindFirstVolumeW(path.as_mut_ptr(), path.len() as u32);
        if search == INVALID_HANDLE_VALUE {
            return Err("无法枚举 Windows 磁盘卷".into());
        }
        loop {
            if let Some(volume) = inspect(&path) {
                volumes.push(volume);
            }
            if FindNextVolumeW(search, path.as_mut_ptr(), path.len() as u32) == 0 {
                let error = GetLastError();
                FindVolumeClose(search);
                if error != ERROR_NO_MORE_FILES {
                    return Err("磁盘列表发生变化，请重新扫描".into());
                }
                break;
            }
        }
    }
    volumes.sort_by(|a, b| a.mount.cmp(&b.mount));
    Ok(volumes)
}

fn mount_path(root: &[u16]) -> Option<String> {
    let mut paths = vec![0u16; 512];
    let mut count = 0;
    loop {
        let success = unsafe {
            GetVolumePathNamesForVolumeNameW(
                root.as_ptr(),
                paths.as_mut_ptr(),
                paths.len() as u32,
                &mut count,
            )
        };
        if success != 0 {
            return preferred_mount(&paths);
        }
        if unsafe { GetLastError() } != ERROR_MORE_DATA
            || count as usize <= paths.len()
            || count > 524_288
        {
            return None;
        }
        paths.resize(count as usize, 0);
    }
}

fn preferred_mount(paths: &[u16]) -> Option<String> {
    // MULTI_SZ can contain both a drive letter and directory mount points.
    paths
        .split(|n| *n == 0)
        .take_while(|part| !part.is_empty())
        .min_by_key(|part| part.len())
        .map(String::from_utf16_lossy)
}

fn open_device(path: &str) -> Option<OwnedHandle> {
    let path = path.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe {
        let h = CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        (h != INVALID_HANDLE_VALUE).then(|| OwnedHandle::from_raw_handle(h))
    }
}

fn disk_number(handle: HANDLE) -> Option<u32> {
    let mut disk = STORAGE_DEVICE_NUMBER::default();
    let mut size = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            null(),
            0,
            (&raw mut disk).cast(),
            size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            &mut size,
            null_mut(),
        )
    };
    (ok != 0
        && size as usize >= size_of::<STORAGE_DEVICE_NUMBER>()
        && disk.DeviceType == FILE_DEVICE_DISK
        && disk.DeviceNumber != u32::MAX)
        .then_some(disk.DeviceNumber)
}

fn descriptor(handle: HANDLE) -> Option<(i32, bool)> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut bytes = [0u8; 4096];
    let mut size = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            bytes.as_mut_ptr().cast(),
            bytes.len() as u32,
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    descriptor_bytes(bytes.get(..size as usize)?)
}

// Only read the fixed prefix of the variable-length descriptor.
fn descriptor_bytes(bytes: &[u8]) -> Option<(i32, bool)> {
    let offset = offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType);
    let bus = i32::from_le_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?);
    let removable = *bytes.get(offset_of!(STORAGE_DEVICE_DESCRIPTOR, RemovableMedia))? != 0;
    Some((bus, removable))
}

fn usb_kind(drive_type: u32, bus: i32, removable: bool) -> Option<Kind> {
    if bus != BusTypeUsb || !matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE) {
        return None;
    }
    // Windows exposes the removable-media bit, not the actual flash technology.
    Some(if removable || drive_type == DRIVE_REMOVABLE {
        Kind::Flash
    } else {
        Kind::Drive
    })
}

fn write_protected(handle: HANDLE) -> bool {
    let mut size = 0;
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_IS_WRITABLE,
            null(),
            0,
            null_mut(),
            0,
            &mut size,
            null_mut(),
        ) == 0
            && GetLastError() == ERROR_WRITE_PROTECT
    }
}

fn text(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(buf.len())])
}

fn inspect(root: &[u16]) -> Option<Volume> {
    let mount = mount_path(root)?;
    let ty = unsafe { GetDriveTypeW(root.as_ptr()) };
    if !matches!(ty, DRIVE_FIXED | DRIVE_REMOVABLE) {
        return None;
    }
    let path = text(root);
    let volume = path.strip_suffix('\\')?;
    let id = volume
        .strip_prefix(r"\\?\Volume{")?
        .strip_suffix('}')?
        .to_owned();
    let handle = open_device(volume)?;
    let h = handle.as_raw_handle();
    let disk = disk_number(h).map(|n| format!("PhysicalDrive{n}"));
    // Some volume drivers only forward the device number. In that case,
    // ask the corresponding physical drive for its bus before accepting it.
    let (bus, removable) = descriptor(h).or_else(|| {
        let physical = open_device(&format!(r"\\.\{}", disk.as_ref()?))?;
        descriptor(physical.as_raw_handle())
    })?;
    let kind = usb_kind(ty, bus, removable)?;
    let mut label = [0u16; 261];
    let mut fs = [0u16; 261];
    let (mut flags, mut total, mut free) = (0, 0, 0);
    unsafe {
        if GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            &mut flags,
            fs.as_mut_ptr(),
            fs.len() as u32,
        ) == 0
            || GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, null_mut()) == 0
            || total == 0
        {
            return None;
        }
    }
    let name = text(&label);
    Some(Volume {
        id,
        device: disk.unwrap_or_else(|| volume.to_owned()),
        name: if name.trim().is_empty() {
            "USB 存储".into()
        } else {
            name
        },
        mount,
        filesystem: text(&fs),
        kind,
        total,
        free: free.min(total),
        read_only: flags & FILE_READ_ONLY_VOLUME != 0 || write_protected(h),
        // A read-only flag alone doesn't prove a physical write-protect switch.
        media_locked: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{
        Storage::FileSystem::{BusTypeNvme, BusTypeSata, BusTypeSd, BusTypeUnknown},
        System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE},
    };

    #[test]
    fn require_the_full_bus_field_from_the_driver() {
        // STORAGE_DEVICE_DESCRIPTOR in the Windows SDK has a one-byte
        // RemovableMedia at 10, followed by BusType at 28.
        let mut bytes = [0u8; 32];
        bytes[10] = 1;
        bytes[28..].copy_from_slice(&BusTypeUsb.to_le_bytes());
        assert_eq!(descriptor_bytes(&bytes), Some((BusTypeUsb, true)));
        assert_eq!(descriptor_bytes(&bytes[..31]), None);
    }

    #[test]
    fn include_both_usb_media_types_and_require_bus_evidence() {
        assert!(matches!(
            usb_kind(DRIVE_FIXED, BusTypeUsb, false),
            Some(Kind::Drive)
        ));
        assert!(matches!(
            usb_kind(DRIVE_REMOVABLE, BusTypeUsb, true),
            Some(Kind::Flash)
        ));
        for bus in [BusTypeNvme, BusTypeSata, BusTypeSd, BusTypeUnknown] {
            assert!(usb_kind(DRIVE_FIXED, bus, false).is_none());
            assert!(usb_kind(DRIVE_REMOVABLE, bus, true).is_none());
        }
        for ty in [DRIVE_CDROM, DRIVE_REMOTE] {
            assert!(usb_kind(ty, BusTypeUsb, true).is_none());
        }
    }

    #[test]
    fn one_mounted_volume_one_result_even_without_a_drive_letter() {
        let mounts = |s: &str| preferred_mount(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(mounts("C:\\素材\\\0E:\\\0\0").as_deref(), Some("E:\\"));
        assert_eq!(mounts("C:\\素材\\\0\0").as_deref(), Some("C:\\素材\\"));
        assert_eq!(mounts("\0\0"), None);
    }
}
