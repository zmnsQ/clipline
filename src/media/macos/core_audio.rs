//! Core Audio HAL process properties. Only inspect output activity and
//! application identity, never create an audio tap or request audio data.
use objc2::rc::Retained;
use objc2_foundation::NSString;
use std::{ffi::c_void, ptr};

const SYSTEM: u32 = 1;
const PROCESSES: u32 = u32::from_be_bytes(*b"prs#");
const OUTPUT: u32 = u32::from_be_bytes(*b"piro");
const PID: u32 = u32::from_be_bytes(*b"ppid");
const BUNDLE: u32 = u32::from_be_bytes(*b"pbid");

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

fn global(selector: u32) -> Address {
    Address {
        selector,
        scope: u32::from_be_bytes(*b"glob"),
        element: 0,
    }
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        property: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        property: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

fn clients() -> Vec<u32> {
    let address = global(PROCESSES);
    let mut bytes = 0;
    // Probe the property itself. Older macOS versions may not implement
    // process objects, but these two HAL functions predate them.
    let size_status =
        unsafe { AudioObjectGetPropertyDataSize(SYSTEM, &address, 0, ptr::null(), &mut bytes) };
    if size_status != 0 || bytes == 0 || bytes > 4096 * 4 || bytes % 4 != 0 {
        return Vec::new();
    }
    let mut ids = vec![0u32; bytes as usize / 4];
    // SAFETY: the allocated slice is exactly the number of bytes supplied.
    // Processes can disappear between calls. Only read the returned IDs.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            &address,
            0,
            ptr::null(),
            &mut bytes,
            ids.as_mut_ptr().cast(),
        )
    };
    if status != 0 || bytes as usize > size_of_val(&ids[..]) || bytes % 4 != 0 {
        return Vec::new();
    }
    ids.truncate(bytes as usize / 4);
    ids
}

// SAFETY: T must match the property type defined by AudioHardware.h.
unsafe fn scalar<T: Default>(object: u32, selector: u32) -> Option<T> {
    let mut value = T::default();
    let mut bytes = size_of::<T>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &global(selector),
            0,
            ptr::null(),
            &mut bytes,
            ptr::from_mut(&mut value).cast(),
        )
    };
    (status == 0 && bytes as usize == size_of::<T>()).then_some(value)
}

pub(super) fn outputs() -> impl Iterator<Item = (i32, String)> {
    clients().into_iter().filter_map(|object| {
        // SAFETY: kAudioProcessPropertyIsRunningOutput is a UInt32, not
        // the combined input/output flag. kAudioProcessPropertyPID is pid_t.
        if object == 0 || unsafe { scalar::<u32>(object, OUTPUT) } != Some(1) {
            return None;
        }
        let pid = unsafe { scalar::<i32>(object, PID) }?;
        if pid <= 0 || pid == std::process::id() as i32 {
            return None;
        }
        // SAFETY: kAudioProcessPropertyBundleID returns a caller-owned
        // CFStringRef, toll-free bridged to NSString. Drop its +1 exactly once.
        let id =
            unsafe { scalar::<*mut NSString>(object, BUNDLE).and_then(|s| Retained::from_raw(s)) };
        Some((pid, id.map(|s| s.to_string()).unwrap_or_default()))
    })
}
