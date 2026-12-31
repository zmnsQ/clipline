//! An immutable, text-only OLE source. Editors may enumerate the offered
//! formats, probe it repeatedly, or request a second copy after the drop.
//! OLE owns each successful HGLOBAL independently of the source's lifetime.
use ::windows::Win32::{
    Foundation::{
        DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, HGLOBAL, OLE_E_ADVISENOTSUPPORTED,
        S_OK,
    },
    System::Com::{
        DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
        IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    },
};
use windows_core::{BOOL, HRESULT, Interface, Ref, Result, implement};
use windows_sys::Win32::{
    Foundation::GlobalFree,
    System::{
        Memory::{GHND, GlobalAlloc, GlobalLock, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
    UI::Shell::SHCreateStdEnumFmtEtc,
};

#[implement(IDataObject)]
struct TextSource(Vec<u16>);

pub(super) fn object(text: &str) -> IDataObject {
    let mut units = Vec::with_capacity(text.len() + 1);
    for unit in text.encode_utf16() {
        if unit == 10 && units.last() != Some(&13) {
            units.push(13);
        }
        units.push(unit);
    }
    units.push(0);
    TextSource(units).into()
}

pub(super) fn format(kind: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: kind,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

impl IDataObject_Impl for TextSource_Impl {
    fn QueryGetData(&self, fmt: *const FORMATETC) -> HRESULT {
        // SAFETY: OLE lends this FORMATETC for the duration of the call.
        let Some(fmt) = (unsafe { fmt.as_ref() }) else {
            return E_POINTER;
        };
        if fmt.cfFormat == CF_UNICODETEXT
            && fmt.tymed & TYMED_HGLOBAL.0 as u32 != 0
            && fmt.dwAspect == DVASPECT_CONTENT.0
            && fmt.lindex == -1
        {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetData(&self, fmt: *const FORMATETC) -> Result<STGMEDIUM> {
        self.QueryGetData(fmt).ok()?;
        let units = &self.0;
        // SAFETY: allocate enough movable memory including the terminator.
        // On success the caller frees it through ReleaseStgMedium.
        unsafe {
            let handle = GlobalAlloc(GHND, std::mem::size_of_val(units.as_slice()));
            if handle.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            let dest = GlobalLock(handle).cast::<u16>();
            if dest.is_null() {
                GlobalFree(handle);
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), dest, units.len());
            GlobalUnlock(handle);
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: HGLOBAL(handle),
                },
                ..Default::default()
            })
        }
    }

    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let mut result = std::ptr::null_mut();
        // SAFETY: FORMATETC has the same C layout in both Windows binding
        // crates. The enumerator copies the entry and returns an owned ref.
        unsafe {
            let format = format(CF_UNICODETEXT);
            HRESULT(SHCreateStdEnumFmtEtc(
                1,
                (&raw const format).cast(),
                &mut result,
            ))
            .ok()?;
            if result.is_null() {
                return Err(E_POINTER.into());
            }
            Ok(IEnumFORMATETC::from_raw(result))
        }
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        // SAFETY: OLE supplies the output format. No target-device allocation.
        if let Some(out) = unsafe { out.as_mut() } {
            out.ptd = std::ptr::null_mut();
        }
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};

    #[test]
    fn editors_can_enumerate_and_read_the_unicode_payload_repeatedly() {
        let data = object("  晾剪 🌈\n换行\r\n  ");
        let expected: Vec<_> = "  晾剪 🌈\r\n换行\r\n  \0".encode_utf16().collect();
        // SAFETY: use OLE's returned medium while locked, release every copy.
        unsafe {
            assert!(data.QueryGetData(&format(CF_HDROP)).is_err());
            let formats = data.EnumFormatEtc(DATADIR_GET.0 as u32).unwrap();
            let mut entries = [FORMATETC::default(); 2];
            let mut count = 0;
            formats.Next(&mut entries, Some(&mut count)).ok().unwrap();
            assert_eq!(count, 1);
            assert_eq!(entries[0].cfFormat, CF_UNICODETEXT);
            for _ in 0..2 {
                let mut medium = data.GetData(&entries[0]).unwrap();
                let handle = medium.u.hGlobal.0;
                let text = GlobalLock(handle).cast::<u16>();
                assert!(!text.is_null());
                assert!(
                    windows_sys::Win32::System::Memory::GlobalSize(handle) >= expected.len() * 2
                );
                assert_eq!(std::slice::from_raw_parts(text, expected.len()), expected);
                GlobalUnlock(handle);
                ReleaseStgMedium((&raw mut medium).cast());
            }
        }
    }
}
