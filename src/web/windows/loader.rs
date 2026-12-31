//! Microsoft ships a static loader for MSVC, but the GNU SDK binding
//! normally needs a sidecar DLL. Keep the checked SDK loader inside the
//! portable EXE. It is only needed when opening the first web pin.
use super::{
    HSTRING, ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler, Interface, RUNTIME,
};
use std::{
    ffi::c_void,
    fs,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows::core::HRESULT;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

const BYTES: &[u8] = include_bytes!(env!("CLIPLINE_WEBVIEW2_LOADER"));
type Create =
    unsafe extern "system" fn(*const u16, *const u16, *mut c_void, *mut c_void) -> HRESULT;

fn sdk() -> Option<Create> {
    // Use a versioned path in this user's cache. Never search the current
    // working directory, or write a new module next to the user's executable.
    let dir = directories::BaseDirs::new()?
        .cache_dir()
        .join("Clipline")
        .join("WebView2Loader")
        .join("1.0.3650.58-x64");
    if !dir.is_absolute() {
        return None;
    }
    fs::create_dir_all(&dir).ok()?;
    let dll = dir.join("WebView2Loader.dll");
    if !dll.try_exists().ok()? {
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).ok()?;
        tmp.write_all(BYTES).ok()?;
        if let Err(e) = tmp.persist_noclobber(&dll)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return None;
        }
    }
    if !fs::symlink_metadata(&dll).ok()?.is_file() {
        return None;
    }
    // Deny write/delete sharing through verification and load. Do not trust a
    // pre-existing cache entry, even when it has the expected length.
    let mut file = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&dll)
        .ok()?;
    let mut data = Vec::new();
    (&mut file)
        .take(BYTES.len() as u64 + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data != BYTES {
        return None;
    }
    let path = HSTRING::from(dll.as_os_str());
    // SAFETY: absolute NUL-terminated path to the exact SDK image. Retain
    // this module for the process lifetime, including all async callbacks.
    let module = unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return None;
    }
    // SAFETY: static export name; Create matches the SDK's COM entry point.
    let function = unsafe {
        GetProcAddress(
            module,
            c"CreateCoreWebView2EnvironmentWithOptions".as_ptr().cast(),
        )
    }?;
    Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(function) })
}

pub(super) fn create(
    folder: &Path,
    handler: &ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler,
) -> Result<(), &'static str> {
    static LOADER: OnceLock<Option<Create>> = OnceLock::new();
    let start = LOADER
        .get_or_init(sdk)
        .ok_or("未能加载内置的 WebView2 组件，请检查本机缓存目录权限")?;
    let folder = HSTRING::from(folder.as_os_str());
    // SAFETY: arguments remain valid for this synchronous call. WebView2
    // copies the folder path and retains the asynchronous COM callback.
    unsafe { start(null(), folder.as_ptr(), null_mut(), handler.as_raw()) }
        .ok()
        .map_err(|_| RUNTIME)
}
