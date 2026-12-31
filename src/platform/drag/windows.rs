//! Copy a file out through the Windows Shell's OLE drag loop. The Shell builds
//! the real filesystem IDataObject (including CF_HDROP) and supplies the native
//! drag image. No clipboard writes, thumbnail decoding, or file moves.
use super::Finish;
use raw_window_handle::RawWindowHandle;
use std::{
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_NOINTERFACE,
            E_POINTER, HWND, POINT, S_OK,
        },
        System::{
            Ole::{DROPEFFECT_COPY, OleInitialize, OleUninitialize},
            SystemServices::{MK_LBUTTON, MK_RBUTTON},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetActiveWindow, GetAsyncKeyState, GetCapture, ReleaseCapture, VK_LBUTTON,
                VK_RBUTTON,
            },
            Shell::{BHID_DataObject, SHCreateItemFromParsingName, SHDoDragDrop},
            WindowsAndMessaging::{
                GetCursorPos, GetSystemMetrics, GetWindowThreadProcessId, PostMessageW,
                SM_SWAPBUTTON, WM_LBUTTONUP, WindowFromPoint,
            },
        },
    },
    core::{BOOL, GUID, HRESULT, IID_IUnknown, IUnknown_Vtbl},
};

#[derive(Default)]
pub struct Source {}

impl Source {
    pub fn prepare(&mut self, _handle: RawWindowHandle) {}

    pub fn pressed(&self) -> bool {
        // GetAsyncKeyState reports physical buttons, unlike OLE's logical
        // MK_LBUTTON. Respect the user's primary button setting.
        unsafe {
            let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                VK_RBUTTON
            } else {
                VK_LBUTTON
            };
            GetAsyncKeyState(i32::from(primary)) < 0
        }
    }

    pub fn start(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        path: &Path,
        done: Finish,
    ) -> Result<(), String> {
        let RawWindowHandle::Win32(window) = handle else {
            return Err("无法获取拖动窗口".into());
        };
        if !path.is_absolute() || !path.metadata().is_ok_and(|m| m.is_file() || m.is_dir()) {
            return Err("找不到原文件或文件夹，请重新拖入".into());
        }
        if !self.pressed() {
            done.finish(false);
            return Ok(());
        }
        let root = window.hwnd.get() as HWND;
        let hwnd = if secondary {
            // SAFETY: winit captures mouse-down on this UI thread. The
            // active window on the same thread is a fallback if capture
            // ended. Never send a synthetic release to another process.
            unsafe {
                let capture = GetCapture();
                let sender = if capture.is_null() {
                    GetActiveWindow()
                } else {
                    capture
                };
                if sender.is_null()
                    || sender == root
                    || GetWindowThreadProcessId(sender, null_mut())
                        != GetWindowThreadProcessId(root, null_mut())
                {
                    return Err("找不到拖放窗口".into());
                }
                sender
            }
        } else {
            root
        };
        let copied = self.drag(hwnd, path)?;
        done.finish(copied);
        Ok(())
    }

    fn drag(&self, hwnd: HWND, path: &Path) -> Result<bool, String> {
        // winit also initializes OLE for incoming drops. S_FALSE is success
        // and requires the same balancing OleUninitialize as S_OK.
        if unsafe { OleInitialize(null()) } < 0 {
            return Err("无法初始化 Windows 拖放服务".into());
        }
        let _ole = Apartment;
        let data = file_data(path)?;
        let source = Interface(
            Box::into_raw(Box::new(DropSource {
                vtable: &DROP_SOURCE,
                references: AtomicU32::new(1),
            }))
            .cast(),
        );
        if !self.pressed() {
            return Ok(false);
        }
        let mut effect = 0;
        // SAFETY: Called on the owning UI thread with two live COM references.
        // SHDoDragDrop runs DoDragDrop's modal message pump and supplies a
        // default shell drag image for windows without DI_GETDRAGIMAGE.
        let result = unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            let hr = SHDoDragDrop(hwnd, data.0, source.0, DROPEFFECT_COPY, &mut effect);
            // The nested OLE loop consumes the real button-up. End winit's
            // pointer gesture, including when Escape cancelled the drop.
            PostMessageW(hwnd, WM_LBUTTONUP, 0, 0);
            hr
        };
        if result < 0 {
            return Err(format!("Windows 拖放失败（0x{result:08X}）"));
        }
        Ok(result == DRAGDROP_S_DROP && effect & DROPEFFECT_COPY != 0)
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The guard is local to drag(), created after successful init
        // and dropped on that same thread after all interface references.
        unsafe { OleUninitialize() }
    }
}

type Raw = *mut c_void;
const SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const DATA_OBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
const DROP_SOURCE_ID: GUID = GUID::from_u128(0x00000121_0000_0000_c000_000000000046);

// Each Interface owns exactly one non-null IUnknown reference.
struct Interface(Raw);
impl Drop for Interface {
    fn drop(&mut self) {
        // SAFETY: COM interfaces all start with the IUnknown vtable prefix.
        unsafe {
            ((**self.0.cast::<*const IUnknown_Vtbl>()).Release)(self.0);
        }
    }
}

// Only the prefix up to IShellItem::BindToHandler is needed.
#[repr(C)]
struct ShellItemVtable {
    unknown: IUnknown_Vtbl,
    bind_to_handler:
        unsafe extern "system" fn(Raw, Raw, *const GUID, *const GUID, *mut Raw) -> HRESULT,
}

fn file_data(path: &Path) -> Result<Interface, String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut item = null_mut();
    // SAFETY: The NUL-terminated path and output storage outlive the call.
    let status =
        unsafe { SHCreateItemFromParsingName(wide.as_ptr(), null_mut(), &SHELL_ITEM, &mut item) };
    if status < 0 || item.is_null() {
        return Err("Windows 无法识别这个文件".into());
    }
    let item = Interface(item);
    let mut data = null_mut();
    // SAFETY: The factory above returned the requested IShellItem. The bound
    // IDataObject owns its own reference independent of the parsing item.
    let status = unsafe {
        let methods = &**item.0.cast::<*const ShellItemVtable>();
        (methods.bind_to_handler)(
            item.0,
            null_mut(),
            &BHID_DataObject,
            &DATA_OBJECT,
            &mut data,
        )
    };
    if status < 0 || data.is_null() {
        return Err("无法创建文件拖放对象".into());
    }
    Ok(Interface(data))
}

// IDropSource, per oleidl.h. OLE can retain this interface via AddRef, so
// the callbacks use a reference-counted allocation, never stack addresses.
#[repr(C)]
struct DropSource {
    vtable: &'static DropSourceVtable,
    references: AtomicU32,
}
#[repr(C)]
struct DropSourceVtable {
    unknown: IUnknown_Vtbl,
    query_continue_drag: unsafe extern "system" fn(Raw, BOOL, u32) -> HRESULT,
    give_feedback: unsafe extern "system" fn(Raw, u32) -> HRESULT,
}

static DROP_SOURCE: DropSourceVtable = DropSourceVtable {
    unknown: IUnknown_Vtbl {
        QueryInterface: query_interface,
        AddRef: add_ref,
        Release: release,
    },
    query_continue_drag,
    give_feedback,
};

unsafe extern "system" fn query_interface(this: Raw, iid: *const GUID, out: *mut Raw) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies an output pointer and a borrowed interface ID.
    unsafe { *out = null_mut() };
    let Some(id) = (unsafe { iid.as_ref() }) else {
        return E_POINTER;
    };
    let matches = |v: GUID| {
        id.data1 == v.data1 && id.data2 == v.data2 && id.data3 == v.data3 && id.data4 == v.data4
    };
    if !matches(IID_IUnknown) && !matches(DROP_SOURCE_ID) {
        return E_NOINTERFACE;
    }
    // SAFETY: Both supported interfaces share the same address and vtable.
    unsafe {
        add_ref(this);
        *out = this;
    }
    S_OK
}

unsafe extern "system" fn add_ref(this: Raw) -> u32 {
    // SAFETY: The caller holds a live reference to our DropSource.
    let refs = unsafe { &(*this.cast::<DropSource>()).references };
    refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: Raw) -> u32 {
    // SAFETY: Each caller releases one owned reference; only the last frees
    // the allocation originally created with Box::into_raw.
    let ptr = this.cast::<DropSource>();
    let remaining = unsafe { (*ptr).references.fetch_sub(1, Ordering::AcqRel) } - 1;
    if remaining == 0 {
        unsafe { drop(Box::from_raw(ptr)) };
    }
    remaining
}

unsafe extern "system" fn query_continue_drag(_: Raw, escape: BOOL, keys: u32) -> HRESULT {
    if escape != 0 || keys & MK_RBUTTON != 0 {
        return DRAGDROP_S_CANCEL;
    }
    if keys & MK_LBUTTON != 0 {
        return S_OK;
    }
    // Dropping onto either of our windows would import the same file again.
    // Resolve only the actual window under the pointer, not its bounding box:
    // transparent portions of the desktop overlay belong to other apps.
    let mut point = POINT::default();
    // SAFETY: Both output variables remain live through their Win32 calls.
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return DRAGDROP_S_CANCEL;
        }
        let hit = WindowFromPoint(point);
        let mut process = 0;
        if GetWindowThreadProcessId(hit, &mut process) == 0 || process == std::process::id() {
            return DRAGDROP_S_CANCEL;
        }
    }
    DRAGDROP_S_DROP
}

unsafe extern "system" fn give_feedback(_: Raw, _: u32) -> HRESULT {
    DRAGDROP_S_USEDEFAULTCURSORS
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::{
        Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
        Ole::CF_HDROP,
    };

    #[test]
    fn shell_advertises_file_drop_for_unicode_paths() {
        #[repr(C)]
        struct DataObjectVtable {
            unknown: IUnknown_Vtbl,
            get_data: unsafe extern "system" fn(Raw, *mut FORMATETC, Raw) -> HRESULT,
            get_data_here: unsafe extern "system" fn(Raw, *mut FORMATETC, Raw) -> HRESULT,
            query_get_data: unsafe extern "system" fn(Raw, *mut FORMATETC) -> HRESULT,
        }

        let tmp = tempfile::Builder::new()
            .prefix("晾剪 拖放 ")
            .suffix(".png")
            .tempfile()
            .unwrap();
        // SAFETY: The test holds one OLE initialization until the data object
        // has been released. No window or interactive drag is required.
        assert!(unsafe { OleInitialize(null()) } >= 0);
        let _ole = Apartment;
        let data = file_data(tmp.path()).unwrap();
        let mut format = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };
        // SAFETY: The returned interface is IDataObject, and the prefix up to
        // QueryGetData matches objidl.h. The format lives throughout the call.
        let result = unsafe {
            let methods = &**data.0.cast::<*const DataObjectVtable>();
            (methods.query_get_data)(data.0, &mut format)
        };
        assert_eq!(result, S_OK);
    }
}
